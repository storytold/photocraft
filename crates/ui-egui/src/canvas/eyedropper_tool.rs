//! The Eyedropper tool and the Alt stand-in that samples with a painting tool: PhotoCraft's two
//! uses of the framework's `EyedropperTool`.
//!
//! As the Eyedropper tool, a press and each drag sample the foreground (Alt: the background), and a
//! Shift press places a colour sampler instead (Shift+Alt on a sampler deletes it, #11748). As
//! the Alt stand-in, every sample goes to the foreground, because Alt is the key that called the
//! stand-in, and Shift+Alt adds a colour sampler at the clicked pixel instead (#11890). As the
//! Triangle or Custom Shape stand-in, a sample also becomes the tool's solid Fill, and Shift+Alt
//! samples as Alt does (#13364, #15856).

use craft::behavior::{CancelReason, Cursor, IconId, PaintedCursor, PointerButton};
use craft::color_ui::ui::{EyedropperRing, EyedropperTool, SampleSize, SampleSource};
use craft::keymap::Mods;
use craft::theme::Srgba;
use craft::ui::canvas::{CanvasTool, ToolAction, ToolContext, ToolHost, ToolHostResponse, ToolPath, ToolPointer};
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
#[path = "../eyedropper_32bit_tests.rs"]
mod eyedropper_32bit_tests;

#[cfg(test)]
#[path = "other_precise_cursor_tests.rs"]
mod other_precise_cursor_tests;

#[cfg(test)]
#[path = "eyedropper_ring_drawn_tests.rs"]
mod ring_drawn_tests;

#[cfg(test)]
#[path = "eyedropper_ring_no_sample_tests.rs"]
mod ring_no_sample_tests;

#[cfg(test)]
#[path = "eyedropper_ring_look_tests.rs"]
mod ring_look_tests;

/// The tip of the Color Sampler tool's pipette in its 24-unit icon box, as the framework places it.
const SAMPLER_HOTSPOT: [f32; 2] = [2.0, 22.0];

/// The gesture's flags, kept in `CanvasTools::eyedropper`.
#[derive(Debug, Default)]
pub(crate) struct EyedropperState {
    /// The running press added (or, with the Eyedropper, deleted) a colour sampler, so its drags
    /// sample nothing.
    sampler_added: bool,
    /// A Shift press on a colour sampler: the sampler, where the press was and where the pointer is
    /// now (document points). A release away from the press moves the sampler there.
    sampler_drag: Option<SamplerDrag>,
    /// The sampling ring the held button shows, with the canvas it shows on. The tool is built anew each pass, so
    /// the next pass's tool takes it back and a pass with no pointer input still paints it (#17931).
    ring: Option<(egui::Id, EyedropperRing)>,
}

/// A Shift drag that started on a colour sampler.
#[derive(Debug, Clone, Copy)]
struct SamplerDrag {
    index: usize,
    from: [f64; 2],
    to: [f64; 2],
}

impl EyedropperState {
    /// Whether a Shift drag of a colour sampler is running (for the Info panel's hint, #17728).
    pub(crate) fn dragging_sampler(&self) -> bool {
        self.sampler_drag.is_some()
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
    /// The canvas the tool runs on, which keeps the sampling ring.
    canvas: egui::Id,
}

/// The Eyedropper tool, for `Tool::Eyedropper`.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut EyedropperState, host: CanvasHost) -> FamilyTool<'a> {
    Box::new(PcEyedropper::new(scope, state, host, false))
}

/// The Alt stand-in of the tools where `cursor_policy::alt_eyedropper` holds, registered as
/// `stand_in(StandInKey::Alt, ..)`.
pub(crate) fn stand_in_tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut EyedropperState, host: CanvasHost) -> FamilyTool<'a> {
    Box::new(PcEyedropper::new(scope, state, host, true))
}

/// Nothing to drain: `press`, `release` and `cancel` clear the gesture's flags themselves. Kept for
/// the family shape of `CanvasTools`.
pub(crate) fn drain(_app: &mut PhotocraftApp, _state: &mut EyedropperState, _response: &ToolHostResponse) {}

impl<'a> PcEyedropper<'a> {
    fn new(scope: &'a ToolScope<'a>, state: &'a mut EyedropperState, host: CanvasHost, stand_in: bool) -> Self {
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
        // Only this canvas's running gesture keeps the ring: one that ended without reaching the tool leaves none.
        let canvas = host.canvas_id();
        let ring = state.ring.filter(|(on, _)| *on == canvas && ToolHost::in_gesture(scope.ctx(), canvas)).map(|(_, ring)| ring);
        PcEyedropper {
            scope,
            state,
            inner: EyedropperTool::new(options, sample).foreground(foreground).held(ring),
            native,
            stand_in,
            shape_fill: stand_in && shape_fill,
            precise_target: precise && !stand_in,
            canvas,
        }
    }

    /// Keeps the ring the inner tool holds after a pointer call, for the next pass's tool.
    fn keep_ring(&mut self) {
        self.state.ring = self.inner.ring().map(|ring| (self.canvas, ring));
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

    /// The Eyedropper tool's Shift press at the pointer (#11748). Without Alt, a press on a colour
    /// sampler waits for the release: dragged, it moves the sampler; clicked, it adds one as before.
    fn shift_press(&mut self, pointer: &ToolPointer, cx: &ToolContext<'_>) {
        let Some(space) = cx.space() else { return };
        let p = space.view.to_doc(pointer.pos);
        let alt = pointer.mods.alt;
        let at = [p.x, p.y];
        let grabbed = (!alt).then(|| self.scope.with_app(|app| crate::analysis::sampler_at(app, at))).flatten();
        match grabbed {
            Some(index) => self.state.sampler_drag = Some(SamplerDrag { index, from: at, to: at }),
            None => self.scope.with_app(|app| shift_click(app, p.x, p.y, alt)),
        }
    }

    /// Ends a Shift press on a colour sampler: moves the sampler to the release point when the
    /// pointer moved, otherwise adds a sampler at the press as a Shift click does. A release off
    /// the canvas leaves the sampler where it was.
    fn finish_sampler_drag(&mut self, pointer: &ToolPointer, cx: &ToolContext<'_>) {
        let Some(SamplerDrag { index, from, mut to }) = self.state.sampler_drag.take() else { return };
        if let Some(space) = cx.space() {
            let p = space.view.to_doc(pointer.pos);
            to = [p.x, p.y];
        }
        self.scope.with_app(|app| {
            let inside = app
                .session
                .active()
                .is_some_and(|d| (0.0..f64::from(d.doc.size.width)).contains(&to[0]) && (0.0..f64::from(d.doc.size.height)).contains(&to[1]));
            if to == from {
                shift_click(app, from[0], from[1], false);
            } else if inside && let Err(e) = app.run("view.colorSamplers.move", json!({"index": index, "x": to[0], "y": to[1]})) {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        });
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
/// on an existing sampler it deletes that one instead. At the 10-sampler limit the Color Sampler
/// tool's alert opens and nothing is added; off the canvas nothing happens.
fn shift_click(app: &mut PhotocraftApp, x: f64, y: f64, alt: bool) {
    if alt && let Some(index) = crate::analysis::sampler_at(app, [x, y]) {
        if let Err(e) = app.run("view.colorSamplers.delete", json!({"index": index})) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        return;
    }
    let Some((size, full)) = app.session.active().map(|d| (d.doc.size, d.color_samplers.len() >= photocraft_engine::sampler_cmds::MAX_SAMPLERS)) else {
        return;
    };
    if !((0.0..f64::from(size.width)).contains(&x) && (0.0..f64::from(size.height)).contains(&y)) {
        return;
    }
    if full {
        crate::analysis::canvas::open_max_samplers_alert(app);
    } else if let Err(e) = app.run("view.colorSamplers.add", json!({"x": x, "y": y})) {
        app.ui.status = e;
        app.ui.status_error = true;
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
        self.state.sampler_drag = None;
        self.state.ring = None;
        if self.shift_edits_samplers() && pointer.mods.shift {
            self.shift_press(pointer, cx);
            self.state.sampler_added = true;
            return ToolAction::Claimed;
        }
        if self.shift_adds_samplers() && pointer.mods.shift && self.add_sampler(pointer, cx) {
            self.state.sampler_added = true;
            return ToolAction::Claimed;
        }
        let action = self.inner.press(pointer, cx);
        self.keep_ring();
        self.apply();
        action
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if let Some(drag) = self.state.sampler_drag.as_mut() {
            if let Some(space) = cx.space() {
                let p = space.view.to_doc(pointer.pos);
                drag.to = [p.x, p.y];
            }
            return;
        }
        // The moves of a press that added a sampler sample nothing, Shift held or not; Shift
        // pressed in the middle of a sampling drag keeps the Eyedropper sampling. While Shift+Alt
        // stay held, the painting tools' stand-in samples nothing either.
        if self.state.sampler_added || (self.shift_adds_samplers() && pointer.mods.shift) {
            return;
        }
        self.inner.drag(pointer, cx);
        self.keep_ring();
        self.apply();
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.state.sampler_added = false;
        self.finish_sampler_drag(pointer, cx);
        self.inner.release(pointer, cx);
        self.keep_ring();
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.state.sampler_added = false;
        self.state.sampler_drag = None;
        self.inner.cancel(reason, cx);
        self.keep_ring();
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
