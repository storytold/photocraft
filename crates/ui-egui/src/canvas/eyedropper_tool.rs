//! The Eyedropper tool and the Alt stand-in that samples with a painting tool: PhotoCraft's two
//! uses of the framework's `EyedropperTool`.
//!
//! As the Eyedropper tool, a press and each drag sample the foreground (Alt: the background), and a
//! Shift press places a colour sampler instead, or grabs the one it is on, and the drag moves it
//! (Shift+Alt on a sampler deletes it, #11748). As
//! the Alt stand-in, every sample goes to the foreground, because Alt is the key that called the
//! stand-in, and Shift+Alt adds a colour sampler at the clicked pixel instead (#11890). As the
//! Triangle or Custom Shape stand-in, a sample also becomes the tool's solid Fill, and Shift+Alt
//! samples as Alt does (#13364, #15856).

use craft::behavior::{CancelReason, Cursor, IconId, PaintedCursor, PointerButton};
use craft::color_ui::ui::{EyedropperTool, SampleSize, SampleSource};
use craft::keymap::Mods;
use craft::theme::Srgba;
use craft::ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolHostResponse, ToolPath, ToolPointer};
use craft::ui::primitives::Draw;
use serde_json::json;

use super::cursor_policy::shape_alt_sets_fill;
use super::document_display::CanvasHost;
use super::sampling;
use super::tools::{FamilyTool, ToolScope};
use crate::PhotocraftApp;

#[cfg(test)]
#[path = "../eyedropper_cmyk_tests.rs"]
mod cmyk_tests;

#[cfg(test)]
#[path = "other_precise_cursor_tests.rs"]
mod other_precise_cursor_tests;

/// The tip of the Color Sampler tool's pipette in its 24-unit icon box, as the framework places it.
const SAMPLER_HOTSPOT: [f32; 2] = [2.0, 22.0];

/// The gesture's flags, kept in `CanvasTools::eyedropper`.
#[derive(Debug, Default)]
pub(crate) struct EyedropperState {
    /// The running press added (or, with the Eyedropper, deleted) a colour sampler, so its drags
    /// sample nothing.
    sampler_added: bool,
    /// The colour sampler the running Shift press grabbed or placed; its drags move it (#11748).
    grabbed: Option<usize>,
    /// What Escape does to that sampler: a grabbed one goes back where it was, an added one is
    /// removed (#17994 review).
    undo: Option<SamplerUndo>,
}

/// How Escape undoes a Shift drag on a colour sampler: `index` is the sampler the press grabbed
/// (`original` is where it was) or added (`original` is `None`), `at` is where the drag last left
/// it and `moved` whether it has moved at all. `others` are the document's other samplers as the
/// press left them: once they differ (a command deleted, added or moved one meanwhile) `index` may
/// name another sampler, so the drag lets go of the gesture and Escape touches nothing.
#[derive(Debug, Clone)]
struct SamplerUndo {
    index: usize,
    original: Option<[f64; 2]>,
    at: [f64; 2],
    moved: bool,
    others: Vec<[f64; 2]>,
}

impl SamplerUndo {
    /// Whether the document's samplers other than the grabbed one are as the press left them.
    fn holds(&self, samplers: &[[f64; 2]]) -> bool {
        samplers.len() == self.others.len() + 1
            && self.index < samplers.len()
            && samplers.iter().enumerate().filter(|(i, _)| *i != self.index).map(|(_, q)| q).eq(self.others.iter())
    }
}

/// The Eyedropper over PhotoCraft's sampling, options and colours. A pick applies only in the
/// `press` or `drag` call that took it, so a second pass in a frame, which gets no new pointer
/// input, picks nothing again.
pub(crate) struct PcEyedropper<'a> {
    scope: &'a ToolScope<'a>,
    state: &'a mut EyedropperState,
    inner: EyedropperTool<'a>,
    native: std::rc::Rc<std::cell::Cell<Option<[f32; 4]>>>,
    /// Runs as the Alt stand-in of a painting tool.
    stand_in: bool,
    /// Runs as a shape tool's Alt stand-in: a pick also sets the tool's Fill.
    shape_fill: bool,
    /// The named Eyedropper uses a target for the Precise Other Cursors preference.
    precise_target: bool,
}

/// The Eyedropper tool, for `Tool::Eyedropper`.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut EyedropperState, _host: CanvasHost) -> FamilyTool<'a> {
    Box::new(PcEyedropper::new(scope, state, false))
}

/// The Alt stand-in of the tools where `cursor_policy::alt_eyedropper` holds, registered as
/// `stand_in(StandInKey::Alt, ..)`.
pub(crate) fn stand_in_tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut EyedropperState, _host: CanvasHost) -> FamilyTool<'a> {
    Box::new(PcEyedropper::new(scope, state, true))
}

/// Nothing to drain: `press`, `release` and `cancel` clear the gesture's flags themselves. Kept for
/// the family shape of `CanvasTools`.
pub(crate) fn drain(_app: &mut PhotocraftApp, _state: &mut EyedropperState, _response: &ToolHostResponse) {}

impl<'a> PcEyedropper<'a> {
    fn new(scope: &'a ToolScope<'a>, state: &'a mut EyedropperState, stand_in: bool) -> Self {
        let (mut options, foreground, precise, shape_fill) = scope.with_app(|app| {
            let [r, g, b, _] = app.session.tools.foreground;
            let precise = app.session.prefs().cursors.other == photocraft_engine::prefs::OtherCursor::Precise;
            (app.ui.tool_options.eyedropper, Srgba::rgb(r, g, b), precise, shape_alt_sets_fill(app.ui.tool))
        });
        // The sampling ring is the colour preview while held, separate from the pointer.
        options.show_ring &= !precise;
        let native = std::rc::Rc::new(std::cell::Cell::new(None));
        let sampled_native = native.clone();
        let sample = move |at: [f64; 2], size: SampleSize, source: SampleSource| {
            scope
                .with_app(|app| {
                    let picked = sampling::native_pick(app, at, size, source);
                    sampled_native.set(picked.map(|(_, inks)| inks));
                    picked.map(|(rgb, _)| rgb).or_else(|| sampling::pick(app, at, size, source))
                })
                .map(|c| Srgba::rgb(c[0], c[1], c[2]))
        };
        PcEyedropper {
            scope,
            state,
            inner: EyedropperTool::new(options, sample).foreground(foreground),
            native,
            stand_in,
            shape_fill: stand_in && shape_fill,
            precise_target: precise && !stand_in,
        }
    }

    /// Writes the newest pick to its swatch; as a shape tool's stand-in, also makes the tool's Fill
    /// solid, so it follows the foreground (`vector_ui::shapes::tool_paint`).
    fn apply(&mut self) {
        let Some(pick) = self.inner.take() else { return };
        let key = if !self.stand_in && pick.background { "background" } else { "foreground" };
        let c = pick.color;
        let shape_fill = self.shape_fill;
        let inks = self.native.get();
        self.scope.with_app(|app| {
            let mut params = json!({ key: [c.r, c.g, c.b, 1.0] });
            if let Some(inks) = inks {
                params[format!("{key}Cmyk")] = json!(inks);
            }
            if app.run("tools.setColors", params).is_ok() && shape_fill {
                app.ui.tool_options.shape_fill = true;
                app.ui.tool_options.shape_fill_gradient = None;
            }
        });
    }

    /// The painting tools' Shift+Alt stand-in adds a colour sampler.
    fn shift_adds_samplers(&self) -> bool {
        self.stand_in && !self.shape_fill
    }

    /// The Eyedropper tool's Shift press places or deletes a colour sampler (#11748).
    fn shift_edits_samplers(&self) -> bool {
        !self.stand_in
    }

    /// The Eyedropper tool's Shift press at the pointer (#11748). Returns the sampler the drag
    /// that follows moves: the one the press is on, or the one it placed.
    fn shift_press(&mut self, pointer: &ToolPointer, cx: &ToolContext<'_>) -> Option<usize> {
        let space = cx.space()?;
        let p = space.view.to_doc(pointer.pos);
        let alt = pointer.mods.alt;
        self.scope.with_app(|app| shift_click(app, p.x, p.y, alt))
    }

    /// The drag of a Shift press moves the sampler it holds to the pixel under the pointer, as the
    /// Color Sampler tool's drag does; off the canvas it stays on the last pixel inside.
    fn move_grabbed(&mut self, index: usize, pointer: &ToolPointer, cx: &ToolContext<'_>) {
        let Some(space) = cx.space() else { return };
        let p = space.view.to_doc(pointer.pos);
        // A command that changed the list since the press leaves `index` naming another sampler (or
        // none): the gesture lets go instead of dragging that one.
        let intact = self.state.undo.as_ref().is_none_or(|undo| self.scope.with_app(|app| app.session.active().is_some_and(|d| undo.holds(&d.color_samplers))));
        if !intact {
            self.state.grabbed = None;
            self.state.undo = None;
            return;
        }
        let at = self.scope.with_app(|app| {
            let _ = app.run("view.colorSamplers.move", json!({"index": index, "x": p.x, "y": p.y}));
            app.session.active().and_then(|d| d.color_samplers.get(index).copied())
        });
        if let (Some(undo), Some(at)) = (self.state.undo.as_mut(), at) {
            undo.at = at;
            undo.moved = true;
        }
    }

    /// Shift+Alt: adds a colour sampler at the clicked pixel, as the Color Sampler tool places one.
    /// Returns whether the press did; a press on an existing point is not measured again and samples
    /// instead.
    fn add_sampler(&mut self, pointer: &ToolPointer, cx: &ToolContext<'_>) -> bool {
        let Some(space) = cx.space() else { return false };
        let p = space.view.to_doc(pointer.pos);
        let (x, y) = (p.x, p.y);
        self.scope.with_app(|app| {
            if on_sampler(app, x, y) {
                return false;
            }
            let size = app.session.active().map(|d| d.doc.size);
            let inside = size.is_some_and(|s| (0.0..f64::from(s.width)).contains(&x) && (0.0..f64::from(s.height)).contains(&y));
            // The Color Sampler tool places no point off the canvas and says nothing.
            if inside && let Err(e) = app.run("view.colorSamplers.add", json!({"x": x, "y": y})) {
                // Only the limit is a plain report; any other refusal (a failed Pen draft left in
                // another document) stays an error, also when the document is full.
                let limit = e == photocraft_engine::sampler_cmds::limit_message();
                app.ui.status = e;
                app.ui.status_error = !limit;
            }
            true
        })
    }
}

/// An Eyedropper Shift+click at document point (`x`, `y`) (#11748): adds a colour sampler on the
/// clicked pixel, as the Color Sampler tool places one, and leaves the foreground alone. With Alt
/// on an existing sampler it deletes that one instead; without Alt on an existing sampler it grabs
/// that one, and adds nothing. At the 10-sampler limit the Color Sampler tool's alert opens and
/// nothing is added; off the canvas nothing happens. Returns the sampler the press grabbed or
/// placed, which the press's drag moves.
fn shift_click(app: &mut PhotocraftApp, x: f64, y: f64, alt: bool) -> Option<usize> {
    if let Some(index) = crate::analysis::sampler_at(app, [x, y]) {
        if !alt {
            return Some(index);
        }
        if let Err(e) = app.run("view.colorSamplers.delete", json!({"index": index})) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        return None;
    }
    let (size, count) = app.session.active().map(|d| (d.doc.size, d.color_samplers.len()))?;
    if !((0.0..f64::from(size.width)).contains(&x) && (0.0..f64::from(size.height)).contains(&y)) {
        return None;
    }
    if count >= photocraft_engine::sampler_cmds::MAX_SAMPLERS {
        crate::analysis::canvas::open_max_samplers_alert(app);
        None
    } else if let Err(e) = app.run("view.colorSamplers.add", json!({"x": x, "y": y})) {
        app.ui.status = e;
        app.ui.status_error = true;
        None
    } else {
        Some(count)
    }
}

/// Whether document point (x, y) is on a colour sampler, within the Color Sampler tool's reach of one.
fn on_sampler(app: &PhotocraftApp, x: f64, y: f64) -> bool {
    let tol = app.tool_reach();
    app.session.active().is_some_and(|d| d.color_samplers.iter().any(|q| (q[0] - x).hypot(q[1] - y) <= tol))
}

impl CanvasTool for PcEyedropper<'_> {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.state.sampler_added = false;
        self.state.grabbed = None;
        self.state.undo = None;
        if self.shift_edits_samplers() && pointer.mods.shift {
            let before = self.scope.with_app(|app| app.session.active().map(|d| d.color_samplers.clone()).unwrap_or_default());
            self.state.grabbed = self.shift_press(pointer, cx);
            self.state.undo = self.state.grabbed.and_then(|index| {
                let now = self.scope.with_app(|app| app.session.active().map(|d| d.color_samplers.clone()))?;
                let at = now.get(index).copied()?;
                let others = now.iter().enumerate().filter(|(i, _)| *i != index).map(|(_, q)| *q).collect();
                Some(SamplerUndo { index, original: before.get(index).copied(), at, moved: false, others })
            });
            self.state.sampler_added = true;
            return ToolAction::Claimed;
        }
        if self.shift_adds_samplers() && pointer.mods.shift && self.add_sampler(pointer, cx) {
            self.state.sampler_added = true;
            return ToolAction::Claimed;
        }
        let action = self.inner.press(pointer, cx);
        self.apply();
        action
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        // The moves of a press that added a sampler sample nothing, Shift held or not; Shift
        // pressed in the middle of a sampling drag keeps the Eyedropper sampling. While Shift+Alt
        // stay held, the painting tools' stand-in samples nothing either.
        if let Some(index) = self.state.grabbed {
            self.move_grabbed(index, pointer, cx);
            return;
        }
        if self.state.sampler_added || (self.shift_adds_samplers() && pointer.mods.shift) {
            return;
        }
        self.inner.drag(pointer, cx);
        self.apply();
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        // A drag that moved the sampler ends on the release pixel, also when the last move and the
        // release came in one frame (the host calls `drag` once for a gesture that has dragged). A
        // click that never moved it leaves it where it was.
        if let (Some(index), Some(undo)) = (self.state.grabbed, self.state.undo.as_ref())
            && undo.moved
        {
            self.move_grabbed(index, pointer, cx);
        }
        self.state.sampler_added = false;
        self.state.grabbed = None;
        self.state.undo = None;
        self.inner.release(pointer, cx);
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.state.sampler_added = false;
        self.state.grabbed = None;
        // Escape leaves the document as it was before the press; any other cancel (a tool or
        // document change) leaves the sampler where the drag put it.
        if let (CancelReason::Escape, Some(undo)) = (reason, self.state.undo.as_ref()) {
            self.scope.with_app(|app| {
                let still_there = app.session.active().is_some_and(|d| undo.holds(&d.color_samplers) && d.color_samplers[undo.index] == undo.at);
                if !still_there {
                    return;
                }
                let _ = match undo.original {
                    Some([x, y]) => app.run("view.colorSamplers.move", json!({"index": undo.index, "x": x, "y": y})),
                    None => app.run("view.colorSamplers.delete", json!({"index": undo.index})),
                };
            });
        }
        self.state.undo = None;
        self.inner.cancel(reason, cx);
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        self.inner.paint(draw, cx);
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        if self.precise_target && cx.precise() {
            return super::cursor_policy::sample_target();
        }
        // With Shift held a click places a colour sampler, so the cursor is the Color Sampler
        // tool's eyedropper with the target (#11748).
        if self.shift_edits_samplers() && cx.mods.shift && !cx.precise() {
            return PaintedCursor::tool(IconId::new("sampler"), egui::Vec2::from(SAMPLER_HOTSPOT), None).into();
        }
        self.inner.cursor(cx)
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        // ⌘ is the Move stand-in's, here as with the painting tools.
        button == PointerButton::Primary && (self.stand_in || !mods.cmd)
    }

    fn autoscrolls(&self) -> bool {
        false
    }

    fn command_form(&self) -> ToolPath {
        self.inner.command_form()
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../brush_shift_alt_sampler_tests.rs"]
mod brush_shift_alt_sampler_tests;
