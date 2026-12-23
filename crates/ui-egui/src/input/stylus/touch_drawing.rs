//! Preferences › Tools › Disable Touch Drawing: fingers never use a tool on the canvas; the pen and the mouse do.
//!
//! egui turns one contact at a time into the pointer, and the runtime hands a press to the canvas in the pass that
//! takes it, which can be a later one than the frame it arrived in: a tap's press and release come in two passes, and a
//! press that follows a release in one pass comes in the next, which has no touch event. So each press is tied to the
//! contact that made it where the events arrive ([`TouchDrawing::route`]) and looked up when the canvas gets it
//! ([`TouchDrawing::maker`]): neither a tap that ended before the pass nor an earlier pen stroke changes whose press it is.
//!
//! While the pen touches, it owns the pointer: fingers that rest on the screen or come down then are dropped until they
//! lift, so they neither move the stroke, lend it their force, nor pinch the view under it.
//!
//! egui-winit follows the contacts of each OS window on its own, so each window has its own state ([`TouchWindows`]).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use egui::{Event, Modifiers, PointerButton, Pos2, TouchDeviceId, TouchId, TouchPhase};

use super::{CONTACTS, PenContacts, StylusFeed};

/// Most passes after its event's own that the canvas gets a press in.
const LATE_PASSES: u32 = 1;

/// A finger on the screen.
#[derive(Clone, Copy, Debug)]
struct Finger {
    device: TouchDeviceId,
    id: TouchId,
    pos: Pos2,
    /// Its events are kept from the app until it lifts.
    dropped: bool,
}

/// What made a primary press.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Maker {
    /// The mouse, or a WinTab pen, which arrives as one.
    Mouse,
    Finger,
    /// A pen's touch contact, with the force it came down with.
    Pen {
        force: f32,
    },
}

/// A primary press, and the contact it came from.
#[derive(Clone, Copy, Debug)]
struct Press {
    pos: Pos2,
    maker: Maker,
    contact: Option<TouchId>,
}

/// What egui-winit's pointer events after a touch event are: the ones it made from a dropped finger go with it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Follows {
    Nothing,
    /// The press of a contact.
    Press(TouchId, Maker),
    /// A dropped finger's pointer events at `pos`, or a pen's that [`TouchDrawing::pen_pointer`] made already.
    Dropped {
        pos: Pos2,
    },
}

/// See the module docs.
#[derive(Clone, Debug, Default)]
pub(crate) struct TouchDrawing {
    /// Preferences › Tools › Disable Touch Drawing.
    disabled: bool,
    contacts: PenContacts,
    fingers: Vec<Finger>,
    /// The contact egui-winit makes the pointer from (its `pointer_touch_id`).
    owner: Option<TouchId>,
    /// The pen contact whose pointer events are made here, as egui-winit follows another contact.
    driven: Option<TouchId>,
    /// The contact down whose press the canvas last refused.
    refused: Option<TouchId>,
    /// The primary presses no pass has taken yet, in order.
    presses: VecDeque<Press>,
    /// The last presses the passes took, the newest last.
    taken: VecDeque<Press>,
    /// How many passes ago the last press came.
    quiet: u32,
    /// The pass [`Self::note_pass`] last read.
    pass: Option<(egui::ViewportId, u64)>,
}

impl TouchDrawing {
    /// What made the primary press at `pos` that the canvas gets in this pass.
    fn maker(&self, pos: Pos2) -> Maker {
        self.taken.iter().rev().find(|press| press.pos == pos).map_or(Maker::Mouse, |press| press.maker)
    }

    /// Whether the primary press at `pos` is a finger's that must not reach a tool.
    fn blocks(&self, pos: Pos2) -> bool {
        self.disabled && self.maker(pos) == Maker::Finger
    }

    /// The canvas gave the press at `pos` to no tool.
    fn refuse(&mut self, pos: Pos2) {
        self.refused = self.taken.iter().rev().find(|press| press.pos == pos).and_then(|press| press.contact);
    }

    /// Whether a press that may come in this pass is such a finger's.
    fn blocks_now(&self) -> bool {
        self.disabled && self.quiet <= LATE_PASSES && self.taken.back().is_some_and(|press| press.maker == Maker::Finger)
    }

    /// Follows a frame's `events` before the app sees them, and drops the fingers' while the pen touches. `known` are
    /// the touch ids the platform knows as a pen's ([`PenContacts::follow`]); `feed_down` says the tablet feed's pen
    /// touches (WinTab, whose pen arrives as a mouse). True when a pen contact was down at any point of the frame.
    fn route(&mut self, events: &mut Vec<Event>, known: Option<&[TouchId]>, feed_down: bool, modifiers: Modifiers) -> bool {
        let mut pen = self.contacts.pen_down();
        let mut out = Vec::with_capacity(events.len());
        if self.disabled && feed_down {
            self.yield_to_pen(&mut out, modifiers);
        }
        let mut follows = Follows::Nothing;
        for event in events.drain(..) {
            let Event::Touch { device_id, id, phase, pos, force } = event else {
                follows = self.pointer_event(event, follows, &mut out);
                continue;
            };
            let ends = matches!(phase, TouchPhase::End | TouchPhase::Cancel);
            let before = self.contacts.is_pen(id);
            self.contacts.follow(&event, known);
            let is_pen = if ends { before } else { self.contacts.is_pen(id) };
            pen |= is_pen == Some(true);
            // Without known ids a contact can turn out to be the pen's only at its first force.
            let late = phase == TouchPhase::Move && before == Some(false) && is_pen == Some(true);
            let comes_down = is_pen == Some(true) && (late || phase == TouchPhase::Start);
            let owns = self.owner.is_none_or(|owner| owner == id);
            match phase {
                TouchPhase::Start if owns => self.owner = Some(id),
                TouchPhase::End | TouchPhase::Cancel if owns => self.owner = None,
                _ => {}
            }
            follows = Follows::Nothing;
            if is_pen == Some(false) {
                let dropped = self.finger(device_id, id, phase, pos, self.disabled && (feed_down || self.contacts.pen_down()));
                if dropped {
                    if owns {
                        follows = Follows::Dropped { pos };
                    }
                    continue;
                }
            }
            if is_pen == Some(true) {
                self.fingers.retain(|finger| finger.id != id);
                if self.disabled && comes_down {
                    self.yield_to_pen(&mut out, modifiers);
                }
            }
            if phase == TouchPhase::Start && owns {
                follows = Follows::Press(id, if is_pen == Some(true) { pen_maker(force) } else { Maker::Finger });
            }
            out.push(event);
            if self.disabled && late && owns {
                self.press_again(id, pos, force, modifiers, &mut out);
            }
            // The finger still counts as egui-winit's pointer, so the pen's pointer events are missing.
            if self.disabled && comes_down && !owns {
                self.driven = Some(id);
                self.pen_pointer(TouchPhase::Start, id, pos, force, modifiers, &mut out);
            } else if self.driven == Some(id) && !owns {
                self.pen_pointer(phase, id, pos, force, modifiers, &mut out);
            } else if self.driven == Some(id) && ends {
                // The finger lifted first, so egui-winit ends the pen, but without a release when it is cancelled or did
                // not move since. The end made here takes the place of its own.
                self.pen_pointer(phase, id, pos, force, modifiers, &mut out);
                follows = Follows::Dropped { pos };
            }
            if ends {
                self.driven = self.driven.filter(|driven| *driven != id);
                self.refused = self.refused.filter(|refused| *refused != id);
            }
        }
        *events = out;
        pen
    }

    /// One event that is no touch event, after a touch event that `follows` says.
    fn pointer_event(&mut self, event: Event, follows: Follows, out: &mut Vec<Event>) -> Follows {
        let next = match (&event, follows) {
            (Event::PointerMoved(at), Follows::Dropped { pos }) if *at == pos => return follows,
            (Event::PointerButton { button: PointerButton::Primary, .. }, Follows::Dropped { .. }) => return follows,
            (Event::PointerGone, Follows::Dropped { .. }) => return Follows::Nothing,
            (Event::PointerMoved(_), Follows::Press(..)) => follows,
            _ => Follows::Nothing,
        };
        if let Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } = &event {
            let (contact, maker) = if let Follows::Press(id, maker) = follows { (Some(id), maker) } else { (None, Maker::Mouse) };
            self.pressed(Press { pos: *pos, maker, contact });
        }
        out.push(event);
        next
    }

    /// Follows finger `id`; `rejected` drops one that comes down now. Whether its event is dropped.
    fn finger(&mut self, device: TouchDeviceId, id: TouchId, phase: TouchPhase, pos: Pos2, rejected: bool) -> bool {
        let at = self.fingers.iter().position(|finger| finger.id == id);
        match (phase, at) {
            (TouchPhase::Start, _) => {
                self.fingers.retain(|finger| finger.id != id);
                if self.fingers.len() >= CONTACTS {
                    self.fingers.remove(0);
                }
                self.fingers.push(Finger { device, id, pos, dropped: rejected });
                rejected
            }
            (TouchPhase::Move, Some(at)) => {
                self.fingers[at].pos = pos;
                self.fingers[at].dropped
            }
            (TouchPhase::End | TouchPhase::Cancel, Some(at)) => self.fingers.remove(at).dropped,
            (_, None) => false,
        }
    }

    /// The pen touches: every finger on the screen ends for the app and stays dropped until it lifts.
    fn yield_to_pen(&mut self, out: &mut Vec<Event>, modifiers: Modifiers) {
        for finger in self.fingers.iter_mut().filter(|finger| !finger.dropped) {
            finger.dropped = true;
            out.push(Event::Touch { device_id: finger.device, id: finger.id, phase: TouchPhase::Cancel, pos: finger.pos, force: None });
            if self.owner == Some(finger.id) {
                out.push(Event::PointerButton { pos: finger.pos, button: PointerButton::Primary, pressed: false, modifiers });
                out.push(Event::PointerGone);
            }
        }
    }

    /// Contact `id` came down as a finger and is the pen's: its press counts as the pen's when the canvas has yet to
    /// get it, and comes again when the canvas refused it. A press something else took, such as a button, stays.
    fn press_again(&mut self, id: TouchId, pos: Pos2, force: Option<f32>, modifiers: Modifiers, out: &mut Vec<Event>) {
        if let Some(press) = self.presses.iter_mut().find(|press| press.contact == Some(id)) {
            press.maker = pen_maker(force);
        } else if self.refused == Some(id) {
            self.refused = None;
            out.push(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers });
            self.pen_pointer(TouchPhase::Start, id, pos, force, modifiers, out);
        }
    }

    /// The pointer events egui-winit makes from a contact, for a pen it did not make them from.
    fn pen_pointer(&mut self, phase: TouchPhase, id: TouchId, pos: Pos2, force: Option<f32>, modifiers: Modifiers, out: &mut Vec<Event>) {
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        match phase {
            TouchPhase::Start => {
                self.pressed(Press { pos, maker: pen_maker(force), contact: Some(id) });
                out.extend([Event::PointerMoved(pos), button(true)]);
            }
            TouchPhase::Move => out.push(Event::PointerMoved(pos)),
            TouchPhase::End | TouchPhase::Cancel => out.extend([button(false), Event::PointerGone]),
        }
    }

    fn pressed(&mut self, press: Press) {
        if self.presses.len() >= CONTACTS {
            self.presses.pop_front();
        }
        self.presses.push_back(press);
    }

    /// Takes over the press the running pass carries, once per pass, before a tool gets it. The runtime gives a pass at
    /// most one press and keeps their order; a press nothing announced (automation) is no finger's.
    fn note_pass(&mut self, ctx: &egui::Context) {
        let pass = (ctx.viewport_id(), ctx.cumulative_pass_nr());
        if self.pass == Some(pass) {
            return;
        }
        self.pass = Some(pass);
        self.quiet = self.quiet.saturating_add(1);
        let press = ctx.input(|input| {
            input.raw.events.iter().rev().find_map(|event| match event {
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } => Some(*pos),
                _ => None,
            })
        });
        let Some(pos) = press else { return };
        let at = self.presses.iter().position(|press| press.pos == pos);
        let press = at.and_then(|at| self.presses.drain(..=at).next_back()).unwrap_or(Press { pos, maker: Maker::Mouse, contact: None });
        if self.taken.len() >= CONTACTS {
            self.taken.pop_front();
        }
        self.taken.push_back(press);
        self.quiet = 0;
    }
}

/// The state of every OS window. Cloning shares it: the windows' input is followed in an egui plugin
/// ([`WindowTouches`]), which has no app.
#[derive(Clone, Debug, Default)]
pub(crate) struct TouchWindows(Arc<Mutex<Windows>>);

#[derive(Debug, Default)]
struct Windows {
    disabled: bool,
    /// The touch ids the platform knew as a pen's since the main window's last pass, which the windows it draws share.
    known: Option<Vec<TouchId>>,
    /// The main window's pass has used `known`.
    used: bool,
    by_id: egui::ViewportIdMap<TouchDrawing>,
    /// The window whose canvas runs.
    current: egui::ViewportId,
}

impl Windows {
    fn route(&mut self, raw: &mut egui::RawInput, feed_down: bool, modifiers: Modifiers) -> bool {
        let window = self.by_id.entry(raw.viewport_id).or_default();
        window.disabled = self.disabled;
        self.used |= raw.viewport_id == egui::ViewportId::ROOT;
        window.route(&mut raw.events, self.known.as_deref(), feed_down, modifiers)
    }
}

impl TouchWindows {
    /// The state of `ctx`, which its app and its plugin share.
    pub fn of(ctx: &egui::Context) -> Self {
        ctx.data_mut(|data| data.get_temp_mut_or_default::<Self>(egui::Id::unique("photocraft::stylus::touch_windows")).clone())
    }

    fn lock(&self) -> MutexGuard<'_, Windows> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The main window's input comes in, with the Disable Touch Drawing preference and the touch ids the platform knows
    /// as a pen's ([`crate::Services::pen_touches`]). Without a pass, as when the window missed its repaint, the input
    /// waits for the next one, and so do the ids.
    pub fn begin_frame(&self, disabled: bool, known: Option<Vec<TouchId>>) {
        let mut windows = self.lock();
        windows.disabled = disabled;
        let waiting = if std::mem::take(&mut windows.used) { None } else { windows.known.take() };
        windows.known = known.map(|known| waiting.into_iter().flatten().chain(known).collect());
    }

    /// See [`TouchDrawing::note_pass`]. The calls below are about the window of this pass.
    pub fn note_pass(&self, ctx: &egui::Context) {
        let mut windows = self.lock();
        windows.current = ctx.viewport_id();
        windows.by_id.entry(ctx.viewport_id()).or_default().note_pass(ctx);
    }

    fn with<R>(&self, read: impl FnOnce(&mut TouchDrawing) -> R) -> R {
        let mut windows = self.lock();
        let current = windows.current;
        read(windows.by_id.entry(current).or_default())
    }

    /// See [`TouchDrawing::maker`].
    pub fn maker(&self, pos: Pos2) -> Maker {
        self.with(|window| window.maker(pos))
    }

    /// See [`TouchDrawing::blocks`].
    pub fn blocks(&self, pos: Pos2) -> bool {
        self.with(|window| window.blocks(pos))
    }

    /// See [`TouchDrawing::blocks_now`].
    pub fn blocks_now(&self) -> bool {
        self.with(|window| window.blocks_now())
    }

    /// See [`TouchDrawing::refuse`].
    pub fn refuse(&self, pos: Pos2) {
        self.with(|window| window.refuse(pos));
    }
}

/// Follows the touches of every OS window as its pass takes them. `App::raw_input_hook` would be the wrong place: eframe
/// runs it for the main window only, and again for input that no pass took. It must be added ahead of the plugins that
/// read or append presses (`app::framework::install`).
pub(crate) struct WindowTouches;

impl egui::Plugin for WindowTouches {
    fn debug_name(&self) -> &'static str {
        "photocraft.window_touches"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let feed_down = StylusFeed::of(ctx).pen_down();
        let modifiers = ctx.input_for(input.viewport_id, |i| i.modifiers);
        let pen_down = TouchWindows::of(ctx).lock().route(input, feed_down, modifiers);
        // A pen held still is no touch screen's press-and-hold right click (stylus.rs).
        super::pen_hold_is_no_right_click(ctx, pen_down);
    }
}

/// A pen that reports no force at its press touches lighter than its first pressure level.
fn pen_maker(force: Option<f32>) -> Maker {
    Maker::Pen { force: force.filter(|force| force.is_finite()).unwrap_or(0.0) }
}

#[cfg(test)]
mod tests;
