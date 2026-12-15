//! The Gradient tool's canvas gesture: a drag draws a gradient. In live mode it makes a Gradient Fill layer
//! (`gradient.fill.create`) or redraws the active one (`gradient.fill.set`); in classic mode it paints the pixels
//! (`paint.gradient`). The handles of an existing gradient are the canvas body's (`live_overlay`), which takes a press
//! on them before it reaches this tool.

use craft::behavior::kurbo::Point;
use craft::behavior::{Buttons, CancelReason, Cursor, CursorIcon, GesturePhase, PointerButton, PointerEvent};
use craft::keymap::{Key, Mods};
use craft::ui::canvas::{CanvasTool, ToolAccess, ToolAction, ToolContext, ToolHostResponse, ToolPass, ToolPath, ToolPointer};
use craft::ui::primitives::{DataWidth, Draw, PaintShape};
use craft::ui::runtime::pointer;
use craft::ui::style::DataColor;
use egui::{Color32, Pos2};
use photocraft_doc::LayerId;
use serde_json::json;

use super::{active_gradient, cmds, create_params, dist, live_mode};
use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::canvas::tools::{FamilyTool, ToolScope};

/// The Info panel instructions for Gradient and its temporary Move tool.
pub(crate) fn info_hint(mods: Mods) -> [Option<&'static str>; 2] {
    if mods.cmd && cfg!(target_os = "macos") {
        [Some(tl!("Drag to move the layer or selection.")), Some(tl!("Shift and Option change the move options."))]
    } else if mods.cmd {
        [Some(tl!("Drag to move the layer or selection.")), Some(tl!("Shift and Alt change the move options."))]
    } else if mods.is_none() {
        [Some(tl!("Drag to fill with a gradient.")), None]
    } else {
        [None, None]
    }
}

/// How far, in screen points, the pointer must move from the press before the drag starts, as in the reference
/// application (#17520): a press, a smaller move and a release change nothing. At 100 % zoom on a 1x display that is
/// 4 document pixels; on other displays and at other zooms it stays 4 points (#17858).
const MIN_DRAG: f32 = 4.0;

/// The drag in progress, kept in `CanvasTools::gradient`. Points are document pixels.
#[derive(Debug, Default)]
pub(crate) struct GradientDraw {
    /// Where the press landed; `None` while no drag runs.
    pub(crate) from: Option<[f32; 2]>,
    /// Where the pointer is now, ⇧-snapped to 45° from `from`.
    pub(crate) to: [f32; 2],
    /// The active gradient layer the drag redraws (live mode), else it makes a new one.
    pub(crate) redraw: Option<LayerId>,
    /// Whether the last sample snapped to 45°.
    pub(crate) shift: bool,
    /// Whether this press draws or redraws a live fill, which Space can translate.
    live: bool,
    /// The previous unsnapped pointer sample, for translating both endpoints by the same delta.
    last_pointer: [f32; 2],
    /// Whether the pointer has moved `MIN_DRAG` screen points from the press: only then does the release draw (unless
    /// it ends back on the press point).
    pub(crate) started: bool,
    /// The first qualifying line, before any Space translation: a new fill keeps it on Escape (#17522).
    first: Option<([f32; 2], [f32; 2])>,
    /// Whether the secondary button still belongs to the drag that it ended.
    pub(super) consumed_secondary: bool,
}

impl GradientDraw {
    fn clear(&mut self) {
        *self = GradientDraw { consumed_secondary: self.consumed_secondary, ..GradientDraw::default() };
    }
}

/// The Gradient tool for one pass.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut GradientDraw, _host: CanvasHost) -> FamilyTool<'a> {
    Box::new(GradientTool { scope, state })
}

/// Ends a Gradient drag at the secondary press (#18703, #19050), before the host handles any later drag movement or
/// release: the gradient is what a release at the press point would make, and the rest of both buttons changes nothing.
/// With a modifier or the reposition key held (`reposition`, read from the pass's live tool state) the press is left
/// to the host.
///
/// `after_press` is for the check run once the host handled this pass's primary press, which is what started the drag
/// when both buttons went down in one pass: only the secondary presses after that primary press count.
pub(crate) fn secondary_press(
    app: &mut PhotocraftApp,
    state: &mut GradientDraw,
    ctx: &egui::Context,
    pass: &ToolPass,
    after_press: bool,
    reposition: bool,
) -> bool {
    if let (Some(from), Some(space)) = (state.from, &pass.space)
        && !reposition
        && let Some(pos) = pointer::with_pass_pointer(ctx, |input| {
            let frame = input.frame.as_ref()?;
            if input.focus_lost || !frame.press_mods.unwrap_or(frame.mods).is_none() {
                return None;
            }
            let mut events = input.events.iter();
            if after_press {
                events.find(|event| matches!(event, PointerEvent::Pressed { button: PointerButton::Primary, .. }))?;
            }
            events.take_while(|event| !matches!(event, PointerEvent::Released { button: PointerButton::Primary, .. } | PointerEvent::Gone)).find_map(|event| {
                match event {
                    PointerEvent::Pressed { button: PointerButton::Secondary, pos, .. } => Some(*pos),
                    _ => None,
                }
            })
        })
    {
        let (redraw, started) = (state.redraw, state.started);
        state.clear();
        state.consumed_secondary = true;
        let start = space.view.to_screen(Point::new(f64::from(from[0]), f64::from(from[1])));
        if started || start.distance(pos) >= MIN_DRAG {
            let end = space.view.to_doc(pos);
            let to = [end.x as f32, end.y as f32];
            // A drag back on its press point has no direction, as at a release.
            if from != to {
                commit(app, from, to, redraw);
            }
        }
    }
    let consumed = state.consumed_secondary;
    forget_released_secondary(state, ctx);
    consumed
}

/// Lets go of a consumed secondary press once the secondary button is no longer held, whether or not a gesture runs:
/// the left button can come up first, which ends the gesture before the right one is released.
pub(crate) fn forget_released_secondary(state: &mut GradientDraw, ctx: &egui::Context) {
    if state.consumed_secondary && !pointer::press_state(ctx).buttons.contains(Buttons::SECONDARY) {
        state.consumed_secondary = false;
    }
}

/// Discards a gesture the host ended without calling release or cancel on the tool.
pub(crate) fn drain(state: &mut GradientDraw, response: &ToolHostResponse) {
    if matches!(response.gesture, Some(GesturePhase::Commit | GesturePhase::Cancel)) {
        state.clear();
    }
}

struct GradientTool<'a> {
    scope: &'a ToolScope<'a>,
    state: &'a mut GradientDraw,
}

/// The document point under screen position `pos`.
fn doc_at(cx: &ToolContext<'_>, pos: Pos2) -> Option<[f32; 2]> {
    let p = cx.space()?.view.to_doc(pos);
    Some([p.x as f32, p.y as f32])
}

/// `to` moved onto the nearest 45° ray from `from` while ⇧ is held (the classic drag's snap).
fn snapped(from: [f32; 2], to: [f32; 2], shift: bool) -> [f32; 2] {
    if !shift {
        return to;
    }
    let c = crate::stroke_constraint::snap45([f64::from(from[0]), f64::from(from[1])], [f64::from(to[0]), f64::from(to[1])]);
    [c[0] as f32, c[1] as f32]
}

/// Runs the drag `from`→`to` as the active mode does: the live Gradient Fill layer, or the classic paint.
fn commit(app: &mut PhotocraftApp, from: [f32; 2], to: [f32; 2], redraw: Option<LayerId>) {
    let target = crate::canvas::paint_target(app);
    if live_mode(app) {
        if target.as_str() == Some("pixels")
            && let Some(message) = app.session.active().and_then(|state| cmds::create_mode_refusal(state.doc.mode))
        {
            let _ = crate::dialogs::alerts::alert(app, tl!(message));
            return;
        }
        let status = (app.ui.status.clone(), app.ui.status_error);
        let result = match redraw {
            Some(id) => app.run(cmds::SET, json!({"layer": id.0, "from": from, "to": to})),
            None => {
                let mut p = create_params(app, from, to);
                p["respectTargetLocks"] = json!(true);
                app.run(cmds::CREATE, p)
            }
        };
        if matches!(&result, Err(message) if message == cmds::LOCK_ALL_REFUSAL) {
            (app.ui.status, app.ui.status_error) = status;
            crate::dialogs::alerts::alert(app, tl!(cmds::LOCK_ALL_REFUSAL));
            return;
        }
        report(app, result);
        return;
    }
    let o = app.ui.tool_options.clone();
    // A stored Behind paints Normal where the bar greys it (mask/channel/Quick Mask, Background,
    // locked pixels, solid fill): the choice stays and comes back on a layer that takes Behind (#18633).
    let behind_live = o.gradient_behind && target == json!("pixels") && crate::brush_mode_menu::gradient_behind_enabled(app);
    let mode = if behind_live { "behind" } else { o.gradient_blend_mode.label() };
    let params = json!({
        "from": from, "to": to, "style": o.gradient_style, "reverse": o.gradient_reverse, "dither": o.gradient_dither,
        "opacity": o.fill_opacity, "mode": mode, "target": target, "classic": o.gradient_classic,
    });
    let status = (app.ui.status.clone(), app.ui.status_error);
    let result = app.run("paint.gradient", params);
    // In Gradient mode a hidden or Lock All layer's mask is refused with the reference's alert (#18637); Classic keeps
    // its press-time alerts and the status bar.
    if !o.gradient_classic
        && let Err(error) = &result
    {
        use photocraft_engine::hidden_target::{GRADIENT_MASK_HIDDEN, GRADIENT_MASK_LOCKED};
        let text = error.to_string();
        if let Some(message) = [GRADIENT_MASK_HIDDEN, GRADIENT_MASK_LOCKED].into_iter().find(|m| text.contains(m)) {
            // The alert says it; `run` put it on the status bar too.
            (app.ui.status, app.ui.status_error) = status;
            let _ = crate::dialogs::alerts::alert(app, tl!(message).to_string());
            return;
        }
    }
    report(app, result);
}

#[cfg(test)]
#[path = "../gradient_live_lock_all_tests.rs"]
mod gradient_live_lock_all_tests;

#[cfg(test)]
#[path = "../gradient_live_multi_lock_all_tests.rs"]
mod gradient_live_multi_lock_all_tests;

/// Says in the status line why a drag changed nothing (a locked layer, no pixels to paint).
fn report<T, E: std::fmt::Display>(app: &mut PhotocraftApp, result: Result<T, E>) {
    if let Err(error) = result {
        app.ui.status = error.to_string();
        app.ui.status_error = true;
    }
}

impl CanvasTool for GradientTool<'_> {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let Some(at) = doc_at(cx, pointer.pos) else { return ToolAction::Ignored };
        let (live, redraw) = self.scope.with_app(|app| {
            let live = live_mode(app);
            (live, if live { active_gradient(app).map(|(layer, ..)| layer.id) } else { None })
        });
        self.state.live = live;
        self.state.redraw = redraw;
        self.state.from = Some(at);
        self.state.to = at;
        self.state.last_pointer = at;
        self.state.started = false;
        self.state.shift = pointer.mods.shift;
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let (Some(mut from), Some(at)) = (self.state.from, doc_at(cx, pointer.pos)) else { return };
        let previous = std::mem::replace(&mut self.state.last_pointer, at);
        let translate_live = self.state.live && self.state.started && cx.held(Key::Space);
        if !self.state.started {
            let Some(space) = cx.space() else { return };
            let press = space.view.to_screen(Point::new(f64::from(from[0]), f64::from(from[1])));
            // Both are screen points: the threshold does not scale with the display's pixels per point (#17858).
            if press.distance(pointer.pos) < MIN_DRAG {
                return;
            }
            self.state.started = true;
        }
        if translate_live {
            let delta = [at[0] - previous[0], at[1] - previous[1]];
            let translate = |p: [f32; 2]| [p[0] + delta[0], p[1] + delta[1]];
            from = translate(from);
            self.state.from = Some(from);
            self.state.to = translate(self.state.to);
        } else {
            self.state.shift = pointer.mods.shift;
            self.state.to = snapped(from, at, pointer.mods.shift);
        }
        self.state.first.get_or_insert((from, self.state.to));
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.drag(pointer, cx);
        let (from, to, redraw, started) = (self.state.from, self.state.to, self.state.redraw, self.state.started);
        self.state.clear();
        let Some(from) = from.filter(|_| started) else { return };
        // A drag that came back to its press point has no direction: it draws nothing, as on main.
        if from == to {
            return;
        }
        self.scope.with_app(|app| commit(app, from, to, redraw));
    }

    /// Escape in Gradient mode, once the drag has started, keeps the gradient as the reference application does
    /// (#17522): a new fill ends where the drag started, a redrawn one where the pointer is now. The gesture is over, so
    /// later moves and the release change nothing. Classic mode, a drag that has not started and any other cancel make
    /// nothing.
    fn cancel(&mut self, reason: CancelReason, _cx: &mut ToolContext<'_>) {
        let state = std::mem::take(&mut *self.state);
        self.state.consumed_secondary = state.consumed_secondary;
        let (CancelReason::Escape, Some(from), Some(first)) = (reason, state.from, state.first) else { return };
        let (from, to) = if state.redraw.is_some() { (from, state.to) } else { first };
        if from != to {
            self.scope.with_app(|app| {
                if live_mode(app) {
                    commit(app, from, to, state.redraw);
                }
            });
        }
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let (Some(from), Some(space)) = (self.state.from, cx.space()) else { return };
        let screen = |p: [f32; 2]| space.view.to_screen(Point::new(f64::from(p[0]), f64::from(p[1])));
        let (a, b) = (screen(from), screen(self.state.to));
        if a == b {
            return;
        }
        draw.stroke(&PaintShape::Path(vec![a, b]), DataWidth::points(3.0), DataColor::new(Color32::from_black_alpha(140)));
        draw.stroke(&PaintShape::Path(vec![a, b]), DataWidth::points(1.0), DataColor::new(Color32::WHITE));
        for end in [a, b] {
            draw.data_fill(&PaintShape::Circle(end, 3.0), DataColor::new(Color32::WHITE));
        }
    }

    fn cursor(&self, _cx: &ToolContext<'_>) -> Cursor {
        Cursor::System(CursorIcon::Crosshair)
    }

    /// ⌘ is the Move tool's stand-in and ⌥ the Eyedropper's: with either held the press belongs to the stand-in.
    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        button == PointerButton::Primary && !mods.cmd && !crate::canvas::alt_samples(crate::state::Tool::Gradient, mods)
    }

    fn access(&self, _cx: &ToolContext<'_>) -> Option<ToolAccess> {
        let from = self.state.from?;
        let access = ToolAccess::new(tl!("Gradient").to_string()).value(format!("{:.0} px", dist(from, self.state.to)));
        Some(if self.state.shift { access.description(tl!("Snapped to 45°").to_string()) } else { access })
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the New Gradient Fill Layer command")
    }
}

#[cfg(test)]
#[path = "../gradient_mask_target_alerts_tests.rs"]
mod gradient_mask_target_alerts_tests;

#[cfg(test)]
#[path = "drag_threshold_tests.rs"]
mod drag_threshold_tests;

#[cfg(test)]
#[path = "escape_drag_tests.rs"]
mod escape_drag_tests;

#[cfg(test)]
#[path = "space_move_tests.rs"]
mod space_move_tests;
