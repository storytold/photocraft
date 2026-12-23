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

use std::collections::VecDeque;

use egui::{Event, Modifiers, PointerButton, Pos2, TouchDeviceId, TouchId, TouchPhase};

use super::{CONTACTS, PenContacts};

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

/// What egui-winit's pointer events after a touch event are: the ones it made from a dropped finger go with it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Follows {
    Nothing,
    /// The press of a contact.
    Press(Maker),
    /// A dropped finger's pointer events at `pos`.
    Dropped {
        pos: Pos2,
    },
}

/// See the module docs.
#[derive(Clone, Debug, Default)]
pub(crate) struct TouchDrawing {
    /// Preferences › Tools › Disable Touch Drawing.
    pub disabled: bool,
    fingers: Vec<Finger>,
    /// The contact egui-winit makes the pointer from (its `pointer_touch_id`).
    owner: Option<TouchId>,
    /// The primary presses no pass has taken yet, in order: where, and what made it.
    presses: VecDeque<(Pos2, Maker)>,
    /// The last presses the passes took, the newest last.
    taken: VecDeque<(Pos2, Maker)>,
    /// How many passes ago the last press came.
    quiet: u32,
    /// The pass [`Self::note_pass`] last read.
    pass: Option<(egui::ViewportId, u64)>,
}

impl TouchDrawing {
    /// What made the primary press at `pos` that the canvas gets in this pass.
    pub fn maker(&self, pos: Pos2) -> Maker {
        self.taken.iter().rev().find(|(at, _)| *at == pos).map_or(Maker::Mouse, |(_, maker)| *maker)
    }

    /// Whether the primary press at `pos` is a finger's that must not reach a tool.
    pub fn blocks(&self, pos: Pos2) -> bool {
        self.disabled && self.maker(pos) == Maker::Finger
    }

    /// Whether a press that may come in this pass is such a finger's.
    pub fn blocks_now(&self) -> bool {
        self.disabled && self.quiet <= LATE_PASSES && self.taken.back().is_some_and(|(_, maker)| *maker == Maker::Finger)
    }

    /// Follows a frame's `events` before the app sees them, and drops the fingers' while the pen touches. `known` are
    /// the touch ids the platform knows as a pen's ([`PenContacts::follow`]); `feed_down` says the tablet feed's pen
    /// touches (WinTab, whose pen arrives as a mouse). True when a pen contact was down at any point of the frame.
    pub fn route(&mut self, events: &mut Vec<Event>, contacts: &mut PenContacts, known: Option<&[TouchId]>, feed_down: bool, modifiers: Modifiers) -> bool {
        let mut pen = contacts.pen_down();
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
            let before = contacts.is_pen(id);
            contacts.follow(&event, known);
            let is_pen = if ends { before } else { contacts.is_pen(id) };
            pen |= is_pen == Some(true);
            let owns = self.owner.is_none_or(|owner| owner == id);
            match phase {
                TouchPhase::Start if owns => self.owner = Some(id),
                TouchPhase::End | TouchPhase::Cancel if owns => self.owner = None,
                _ => {}
            }
            follows = Follows::Nothing;
            if is_pen == Some(false) {
                let dropped = self.finger(device_id, id, phase, pos, self.disabled && (feed_down || contacts.pen_down()));
                if dropped {
                    if owns {
                        follows = Follows::Dropped { pos };
                    }
                    continue;
                }
            }
            if is_pen == Some(true) {
                // Without known ids a contact can turn out to be the pen's only at its first force.
                self.fingers.retain(|finger| finger.id != id);
                if self.disabled && phase == TouchPhase::Start {
                    self.yield_to_pen(&mut out, modifiers);
                }
            }
            if phase == TouchPhase::Start && owns {
                follows = Follows::Press(if is_pen == Some(true) { pen_maker(force) } else { Maker::Finger });
            }
            out.push(event);
            // The finger still counts as egui-winit's pointer, so the pen's pointer events are missing.
            if self.disabled && is_pen == Some(true) && !owns {
                self.pen_pointer(phase, pos, force, modifiers, &mut out);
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
            (Event::PointerMoved(_), Follows::Press(_)) => follows,
            _ => Follows::Nothing,
        };
        if let Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. } = &event {
            self.pressed(*pos, if let Follows::Press(maker) = follows { maker } else { Maker::Mouse });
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

    /// The pointer events egui-winit makes from a contact, for a pen it did not make them from.
    fn pen_pointer(&mut self, phase: TouchPhase, pos: Pos2, force: Option<f32>, modifiers: Modifiers, out: &mut Vec<Event>) {
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        match phase {
            TouchPhase::Start => {
                self.pressed(pos, pen_maker(force));
                out.extend([Event::PointerMoved(pos), button(true)]);
            }
            TouchPhase::Move => out.push(Event::PointerMoved(pos)),
            TouchPhase::End => out.extend([button(false), Event::PointerGone]),
            TouchPhase::Cancel => out.push(Event::PointerGone),
        }
    }

    fn pressed(&mut self, pos: Pos2, maker: Maker) {
        if self.presses.len() >= CONTACTS {
            self.presses.pop_front();
        }
        self.presses.push_back((pos, maker));
    }

    /// Takes over the press the running pass carries, once per pass, before a tool gets it. The runtime gives a pass at
    /// most one press and keeps their order; a press nothing announced (automation) is no finger's.
    pub fn note_pass(&mut self, ctx: &egui::Context) {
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
        let at = self.presses.iter().position(|(at, _)| *at == pos);
        let maker = at.and_then(|at| self.presses.drain(..=at).next_back()).map_or(Maker::Mouse, |(_, maker)| maker);
        if self.taken.len() >= CONTACTS {
            self.taken.pop_front();
        }
        self.taken.push_back((pos, maker));
        self.quiet = 0;
    }
}

/// A pen that reports no force at its press touches lighter than its first pressure level.
fn pen_maker(force: Option<f32>) -> Maker {
    Maker::Pen { force: force.filter(|force| force.is_finite()).unwrap_or(0.0) }
}

#[cfg(test)]
mod tests;
