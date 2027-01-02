//! The paint tool: every painting tool as one canvas tool for the tool host (`CanvasTool`).
//!
//! It serves the tools for which `tools::family` answers `Family::Paint`: the brush-like tools plus
//! Remove and Spot Healing. The host gives it each pointer move of a pass (`takes_every_move`); it
//! pushes them into the running [`PaintStroke`], and [`drain`] feeds the live stroke once per pass,
//! after the host has run, so the stroke shows the pass's moves in the same pass.
//!
//! The tool holds the [`ToolScope`] and reaches the app one call at a time (`with_app`), never two
//! at once. `PaintResize` lives in `app.brush_resize`: each call that needs the app too takes it out
//! with `std::mem::take` first.

use std::time::Duration;

use craft::behavior::geometry::{SnapKind, SnapKinds};
use craft::behavior::kurbo::Point;
use craft::behavior::{CancelReason, Cursor, CursorIcon, PaintedCursor, PointerButton, PointerKind};
use craft::keymap::{Chord, Key, Mods};
use craft::ui::canvas::{CanvasTool, ToolAction, ToolClaims, ToolContext, ToolKey, ToolPath, ToolPointer};
use craft::ui::primitives::Draw;

use super::cursor_policy::{alt_loads_mixer, alt_samples, blocked_paint_cursor, click_tool_cursor, paint_cursor_blocked, sample_target};
use super::document_display::CanvasHost;

use super::PhotocraftApp;
use super::paint_mouse::{SecondaryUse, clears, secondary_takes, sync_tool_brush};
use super::strokes::{
    HOLD_REPEAT_MS, aliased_point, begin_live_stroke, feed_live_stroke, live_stroke, live_stroke_busy, paint_target, rebase_live_stroke, snap_aliased_tip,
    stroke_params, stroke_wants_time, strokes_live, tap_at_peak_pressure,
};
use super::tools::{FamilyTool, ToolScope};
use crate::state::Tool;
use serde_json::json;

/// Plain Enter and Escape: what applies or drops the Remove tool's pending strokes.
const PENDING_KEYS: &[Chord] = &[Chord::plain(Key::Enter), Chord::plain(Key::Escape)];

/// A tool stroke being drawn: the fields of the gesture a painting press starts.
#[derive(Clone, Debug)]
pub(crate) struct PaintStroke {
    /// The tool the stroke paints with (after the Alt flips and Erase to History).
    pub(crate) tool: Tool,
    /// A History Brush or Erase to History stroke's options as at the press: a tool key during the
    /// drag changes the tool and its brush, not the stroke (`retouch_ui::history_brush_params`).
    /// For the Art History Brush, params added to the options bar's.
    pub(crate) history_params: Option<serde_json::Value>,
    /// Where the stroke began (the ⇧-click line's first point when it has one).
    pub(crate) start: [f64; 2],
    /// The stroke's points: x, y and pressure, in document pixels.
    pub(crate) points: Vec<[f64; 3]>,
    /// The modifiers held at the press (the latched ones included).
    pub(crate) modifiers: Mods,
    /// The modifiers held now (updated on every pointer of the gesture).
    pub(crate) live: Mods,
    /// Which of the modifiers held at the press have been released since.
    pub(crate) released: Mods,
    /// A Brush/Eraser stroke that erases: the Eraser, or a right-button Brush drag with
    /// Preferences › Tools › Right-click with painting tools set to Erase.
    pub(crate) erase: bool,
    /// A Brush or Pencil stroke in Photoshop's Clear mode (`paint_mouse::clears`, #3439): it
    /// erases, sent as `"mode": "clear"` so History names the tool rather than the Eraser.
    pub(crate) clear: bool,
    pub(super) pencil_auto_erase_chain: Option<super::strokes::PencilAutoEraseChain>,
    /// ⇧ constraint of the stroke (`stroke_constraint`).
    pub(crate) constrain: Option<crate::stroke_constraint::Axis>,
    /// A ⇧-click line from the previous stroke's end. Smoothing doesn't apply to it, so it ends
    /// at the click whatever Catch-up on Stroke End is set to, as in Photoshop (#11887).
    pub(crate) line: bool,
    /// A confirmed Background Eraser Shift-click begun with a mouse or trackpad.
    pub(crate) background_mouse_line: bool,
    /// The pointer's last constrained position in the drag, also when the move was too small to add
    /// a point: Escape ends the stroke there, as a release would (#17608).
    pub(crate) pointer_at: Option<[f64; 2]>,
    /// The view's rotation at the press for a Brush or Eraser stroke (`brush_cursor::tip_view_angle`), else 0. The
    /// engine decides which tips turn by it.
    pub(crate) view_angle: f64,
    /// The press came from a pen, by the pointer's own kind: with Windows Ink the tablet feed reads
    /// nothing, so the feed alone does not tell a pen from a mouse.
    pub(crate) pen: bool,
    /// The button the stroke was pressed with: its release ends the stroke, another button's does not.
    pub(crate) button: PointerButton,
    /// The pressure an Eraser tap ended with, set at its release: the next erasing ⇧-click line starts from it, while the
    /// tap's dab has the peak pressure (#28526).
    pub(super) tap_end_pressure: Option<f64>,
    /// The brush's Build-up (Airbrush) as at the press: a tool key during the drag swaps the session
    /// brush, but not what the stroke is, so Escape reads this and not the live brush.
    pub(crate) build_up: bool,
    /// Where the pointer pressed, before a guide moved it (`guide_snapped`). A Pencil ⇧ constraint
    /// reads the hand's movement from here, not from the guide's.
    raw_start: [f64; 2],
    /// The pointer position of the last drag move, before a guide moved it. It follows the pointer also
    /// when a guide kept the move from adding a point.
    raw_last: [f64; 2],
    /// Where a Pencil ⇧ constraint began on the canvas: the last point painted when ⇧ went down. The
    /// constraint's own `Axis` runs on the pointer's unsnapped positions.
    shift_origin: Option<[f64; 2]>,
    /// The press was injected by automation: its live preview renders under the automation gate,
    /// also when it restarts in a later pass that carries no injected input.
    pub(crate) automated: bool,
    /// The press ended the edit of a text field, and its value brought up no alert (#27170).
    pub(crate) ended_edit: bool,
}

impl PaintStroke {
    /// A stroke of `tool` that began at `start` with `points`, pressed with `modifiers`.
    pub(crate) fn new(tool: Tool, start: [f64; 2], points: Vec<[f64; 3]>, modifiers: Mods, erase: bool) -> Self {
        Self {
            tool,
            history_params: None,
            start,
            points,
            modifiers,
            live: modifiers,
            released: Mods::NONE,
            erase,
            clear: false,
            pencil_auto_erase_chain: None,
            constrain: None,
            line: false,
            background_mouse_line: false,
            pointer_at: None,
            view_angle: 0.0,
            pen: false,
            button: PointerButton::Primary,
            tap_end_pressure: None,
            build_up: false,
            raw_start: start,
            raw_last: start,
            shift_origin: None,
            automated: false,
            ended_edit: false,
        }
    }

    /// The Pencil's ⇧-constrained point for the pointer at `raw` (`snapped` is where the guides put
    /// it) and the pointer position the stroke now stands at. The lock distance and direction come
    /// from the pointer's own movement, so a guide near the press cannot turn the line; the guide
    /// only places the paint, on the locked line through the point ⇧ began at. Without ⇧ the
    /// guide's point passes through and the lock is dropped.
    fn constrain_pencil(&mut self, raw: [f64; 2], snapped: [f64; 2], shift: bool, zoom: f32) -> ([f64; 2], [f64; 2]) {
        let fresh = self.constrain.is_none();
        let at = crate::stroke_constraint::constrain(self.tool, &mut self.constrain, self.raw_start, self.raw_last, raw, shift, zoom);
        if !shift {
            self.shift_origin = None;
            return (snapped, at);
        }
        if fresh || self.shift_origin.is_none() {
            self.shift_origin = Some(self.points.last().map_or(self.start, |p| [p[0], p[1]]));
        }
        let origin = self.shift_origin.unwrap_or(snapped);
        let painted = match self.constrain.and_then(|axis| axis.dir) {
            Some(dir) => crate::stroke_constraint::project(origin, dir, snapped),
            None => origin,
        };
        (painted, at)
    }

    /// Where the Background Eraser was pressed, including when a ⇧-click line has an earlier point.
    fn constraint_start(&self) -> [f64; 2] {
        if self.tool == Tool::BackgroundEraser && self.line { self.points.get(1).map_or(self.start, |p| [p[0], p[1]]) } else { self.start }
    }

    /// Makes this Background Eraser stroke a confirmed ⇧-click: it starts at the previous stroke's end.
    fn connect(&mut self, line: BackgroundConnection) {
        self.points.insert(0, line.from);
        self.line = true;
        self.background_mouse_line = line.mouse;
    }

    /// The tool whose ⇧ lock the stroke takes: Erase to History paints as the History Brush but locks as the Eraser (#28497).
    fn constraint_tool(&self) -> Tool {
        if self.tool == Tool::HistoryBrush && self.erase { Tool::Eraser } else { self.tool }
    }

    /// Records the modifiers of a pointer of the gesture.
    pub(crate) fn track(&mut self, mods: Mods) {
        self.live = mods;
        self.released.shift |= !mods.shift;
        self.released.alt |= !mods.alt;
    }
}

/// The paint family's state, in `CanvasTools::paint`.
#[derive(Debug, Default)]
pub(crate) struct PaintState {
    /// The stroke being drawn, from the press to the release.
    pub(crate) stroke: Option<PaintStroke>,
    /// Where the Paint Bucket was pressed: it fills there on the release (#17744).
    pub(crate) bucket: Option<[f64; 2]>,
    /// The previous stroke's end, held outside the Background Eraser's live stroke until a ⇧-click is confirmed.
    background_connection: Option<BackgroundConnection>,
}

#[derive(Debug)]
struct BackgroundConnection {
    press: egui::Pos2,
    from: [f64; 3],
    mouse: bool,
}

impl PaintState {
    fn discard_background_connection_on_drag(&mut self, pos: egui::Pos2, slop: f32) {
        if self.background_connection.as_ref().is_some_and(|line| line.press.distance(pos) > slop) {
            self.background_connection = None;
        }
    }
}

/// The paint tool for one pass.
pub(crate) struct PaintTool<'a> {
    scope: &'a ToolScope<'a>,
    state: &'a mut PaintState,
    /// The canvas this pass runs on: the blocked-cursor rule reads the pointer's place against the active document's size,
    /// so only that document's canvas supplies it.
    host: CanvasHost,
}

/// The paint family's tool for this pass.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut PaintState, host: CanvasHost) -> FamilyTool<'a> {
    Box::new(PaintTool { scope, state, host })
}

/// The stroke being drawn, for readers outside the host's run (tests, `retouch_ui`, the clone
/// overlay's auto-hide). During the run the family state is out of the app.
pub(crate) fn stroking(app: &PhotocraftApp) -> Option<&PaintStroke> {
    app.canvas_tools.paint.stroke.as_ref()
}

/// Feeds the live stroke the points the pass's moves added, once per pass and after the host ran,
/// so the stroke shows them in the same pass. Only the points not yet fed are fed, so a second
/// pass of the same frame (which sees only its own moves) never repeats the first one's.
pub(crate) fn drain(app: &mut PhotocraftApp, state: &mut PaintState, primary: bool) {
    let Some(stroke) = state.stroke.as_mut() else { return };
    let ctx = app.ctx().clone();
    // Erase to History clocks stationary dabs only. Wait until this pass's moves have been
    // delivered, so a move does not get a repeat at the old position first.
    if primary && stroke.tool == Tool::HistoryBrush {
        repeat_held_point(app, stroke, ctx.input(|i| i.time) * 1000.0);
    }
    feed_live_stroke(app, stroke);
    // The stroke is still painting what it was given: show its steps as they finish.
    if live_stroke_busy(app) {
        craft::ui::runtime::frame::request_repaint(&ctx);
    }
    // A held pen keeps the clock running for airbrush build-up and smoothing catch-up (asked
    // after the feed, which brings in what the stroke's thread last painted).
    if wants_time(app, stroke.tool) {
        craft::ui::runtime::frame::request_repaint_after(&ctx, Duration::from_millis(HOLD_REPEAT_MS as u64).as_secs_f64());
    }
}

/// The document point under screen position `pos`.
fn doc_point(cx: &ToolContext<'_>, pos: egui::Pos2) -> Option<[f64; 2]> {
    let p = cx.space()?.view.to_doc(pos);
    Some([p.x, p.y])
}

/// Native mouse positions name a physical pixel's corner. Brush dabs use its centre, before
/// mapping through the view, so zoom, scrolling and interface scale all share the same placement.
fn brush_doc_point(app: &PhotocraftApp, cx: &ToolContext<'_>, pointer: &ToolPointer, tool: Tool, pen_stroke: bool) -> Option<[f64; 2]> {
    let mut pos = pointer.pos;
    let ctx = app.ctx();
    if tool == Tool::Brush
        && pointer.button == PointerButton::Primary
        && pointer.kind == craft::behavior::PointerKind::Mouse
        // Proximity exit can clear the current pen feed before its final pointer event.
        && !pen_stroke
        // Injected document coordinates already name their exact dab position.
        && !craft::ui::runtime::windows::WindowHost::of(ctx).injected_pass()
    {
        let scale = cx.space()?.pixels_per_point;
        if scale.is_finite() && scale > 0.0 {
            pos += egui::Vec2::splat(0.5 / scale);
        }
    }
    doc_point(cx, pos)
}

/// The pointer's document point for a point of the running `stroke` as `(raw, at)`: `raw` as [`brush_doc_point`] has it,
/// `at` where the Pencil's guides put it ([`guide_snapped`]), on the Pencil's grid like its press ([`aliased_point`]).
fn stroke_doc_point(app: &PhotocraftApp, cx: &ToolContext<'_>, pointer: &ToolPointer, stroke: &PaintStroke) -> Option<([f64; 2], [f64; 2])> {
    let raw = brush_doc_point(app, cx, pointer, stroke.tool, stroke.pen)?;
    let [x, y] = guide_snapped(app, cx, stroke.tool, raw);
    Some((raw, aliased_point(app, stroke.tool, stroke.history_params.as_ref(), x, y).into()))
}

/// `at` on the guide within View › Snap To's reach for a Pencil point, as in the reference application (#33047).
/// Guides only: the grid and the other targets were not measured, nor were the other painting tools.
///
/// A guide runs along a pixel boundary, where a drag's pieces could fall into the pixel on either side: a point on it
/// takes the aliased tip's grid, as the press does. Only a point the guide snapping holds on the guide takes it: with
/// Snap off, the guide's snapping suspended or the guides hidden, a point that happens to lie on a guide stays as it is.
///
/// A guide on the canvas's right or bottom edge has no pixel after it, so a point on it takes the last pixel inside.
fn guide_snapped(app: &PhotocraftApp, cx: &ToolContext<'_>, tool: Tool, at: [f64; 2]) -> [f64; 2] {
    /// How far a point is moved to ask whether the guide snapping would pull it (document pixels).
    const PROBE: f64 = 1e-6;
    let Some(st) = app.session.active().filter(|_| tool == Tool::Pencil) else { return at };
    let kinds = SnapKinds::only(SnapKind::Guide);
    let p = cx.snap_to(Point::new(at[0], at[1]), kinds);
    let guides = &st.doc.guides;
    // A point the snapping left where it was lies on a guide by chance, unless the snapping would still pull it.
    let probe = std::cell::LazyCell::new(|| cx.snap_to(Point::new(at[0] + PROBE, at[1] + PROBE), kinds));
    let on_x = guides.vertical.contains(&p.x) && (p.x != at[0] || probe.x == p.x);
    let on_y = guides.horizontal.contains(&p.y) && (p.y != at[1] || probe.y == p.y);
    // The pixel after a guide at the far edge is outside the canvas: aim half a pixel back, which an odd tip takes to
    // the last column or row and an even tip leaves on the edge.
    let (width, height) = (f64::from(st.doc.size.width), f64::from(st.doc.size.height));
    let inside = |v: f64, far: f64| if v == far { v - 0.5 } else { v };
    let (x, y) = snap_aliased_tip(app, tool, None, inside(p.x, width), inside(p.y, height));
    [if on_x { x } else { p.x }, if on_y { y } else { p.y }]
}

/// Ends the running stroke without a commit.
fn drop_stroke(app: &mut PhotocraftApp, state: &mut PaintState) {
    state.stroke = None;
    state.background_connection = None;
    app.live_stroke = None;
    app.session.clear_live_stroke();
    app.trail = None;
    crate::selection_brush_preview::clear(app);
    crate::rasterize_prompt::forget_brush_new_layer_step(app);
}

fn editing_before_pass_id() -> egui::Id {
    egui::Id::unique("a_field_was_edited_before_the_pass")
}

fn press_in_field_id() -> egui::Id {
    egui::Id::unique("press_while_a_field_was_edited")
}

/// Notes, before the pass handles its input, whether a text field has the keyboard.
pub(crate) fn note_editing(ctx: &egui::Context) {
    let editing = ctx.text_edit_focused();
    ctx.data_mut(|data| data.insert_temp(editing_before_pass_id(), editing));
}

/// Notes at the start of a pass, which carries one press at most, whether its primary press ends the edit of a text
/// field: one had the keyboard, and Enter, Escape or Tab (which moves the focus away) did not end the edit before the
/// press. It reads the UI runtime's events of the pass: the runtime can take such a key out of egui's, and can hold a
/// Tab, and the press after it, for a later frame.
pub(crate) fn note_press(ctx: &egui::Context) {
    let is_press = |e: &egui::Event| matches!(e, egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: true, .. });
    let ends_edit = |e: &egui::Event| match e {
        egui::Event::Key { key: egui::Key::Enter | egui::Key::Escape, pressed: true, .. } => true,
        // With Ctrl, Cmd or Alt, Tab does not move the focus.
        egui::Event::Key { key: egui::Key::Tab, pressed: true, modifiers, .. } => !(modifiers.command || modifiers.ctrl || modifiers.alt),
        _ => false,
    };
    let events = craft::ui::runtime::keys::pass_events(ctx);
    let press = events.iter().position(|(_, e)| is_press(e));
    let ended_before = press.map(|press| events.iter().take(press).any(|(_, e)| ends_edit(e)));
    ctx.data_mut(|data| match ended_before {
        Some(ended_before) => {
            let editing = data.get_temp(editing_before_pass_id()).unwrap_or(false);
            data.insert_temp(press_in_field_id(), editing && !ended_before);
        }
        // The note of a press no paint tool took is not for a later press in a floating window, which has no note.
        None => data.remove::<bool>(press_in_field_id()),
    });
}

/// Whether the press that starts now ended a text field's edit.
fn take_ended_edit(ctx: &egui::Context) -> bool {
    ctx.data_mut(|data| data.remove_temp(press_in_field_id())).unwrap_or(false)
}

/// Did the pointer stay beside the image for the whole stroke, also between two samples of a fast drag?
fn stayed_beside_image(app: &PhotocraftApp, stroke: &PaintStroke) -> bool {
    app.session.active().is_some_and(|st| {
        let image = st.doc.bounds();
        let on_image = |&[x, y, _]: &[f64; 3]| image.contains(x.floor() as i32, y.floor() as i32);
        let crosses = |pair: &[[f64; 3]]| matches!(pair, [a, b] if segment_crosses([a[0], a[1]], [b[0], b[1]], image));
        !stroke.points.iter().any(on_image) && !stroke.points.windows(2).any(crosses)
    })
}

/// Does the segment from `a` to `b` reach `rect`, whose right and bottom edges are outside it?
fn segment_crosses(a: [f64; 2], b: [f64; 2], rect: photocraft_geom::Rect) -> bool {
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for (a, b, lo, hi) in [(a[0], b[0], rect.x0, rect.x1), (a[1], b[1], rect.y0, rect.y1)] {
        let (d, lo, hi) = (b - a, f64::from(lo), f64::from(hi));
        if d != 0.0 {
            let (enter, leave) = if d > 0.0 { ((lo - a) / d, (hi - a) / d) } else { ((hi - a) / d, (lo - a) / d) };
            (from, to) = (from.max(enter), to.min(leave));
        }
    }
    // The middle of the part between the edges tells a touched corner and a segment along an edge apart.
    let mid = (from + to) / 2.0;
    let at = [a[0] + (b[0] - a[0]) * mid, a[1] + (b[1] - a[1]) * mid];
    from <= to && rect.contains(at[0].floor() as i32, at[1].floor() as i32)
}

/// Does a `tool` stroke change while the pointer is held still: a live stroke's airbrush or
/// smoothing catching up, or an Art History Brush press, which keeps starting new strokes while
/// held (`retouch_ui::art_history_points`, #12625)?
fn wants_time(app: &PhotocraftApp, tool: Tool) -> bool {
    stroke_wants_time(app) || tool == Tool::ArtHistoryBrush
}

/// Is a held pen's repeat point due at `now_ms` for a `tool` stroke, so the stroke's time keeps
/// advancing? Only a stroke that [`wants_time`] repeats. The last point's time is the pass's after
/// it repeats, so a second pass of a frame repeats nothing.
fn hold_due(app: &PhotocraftApp, tool: Tool, now_ms: f64) -> bool {
    app.stylus.last_point_ms().is_some_and(|t| now_ms - t >= HOLD_REPEAT_MS) && wants_time(app, tool)
}

fn repeat_held_point(app: &mut PhotocraftApp, stroke: &mut PaintStroke, now_ms: f64) {
    if hold_due(app, stroke.tool, now_ms) {
        let at = stroke.points.last().map_or(stroke.start, |p| [p[0], p[1]]);
        app.stylus.repeat_point(now_ms);
        stroke.points.push([at[0], at[1], f64::from(app.stylus.pressure())]);
    }
}

/// Pushes a point of `stroke` at `at` with the stylus's pressure and records its pose.
fn push_point(app: &mut PhotocraftApp, stroke: &mut PaintStroke, at: [f64; 2]) {
    stroke.points.push([at[0], at[1], f64::from(app.stylus.pressure())]);
    app.stylus.record_point();
}

/// The Brush's chosen Clear paints as Normal on the Background, and its Mode then reads Normal
/// (#11897): at the press of a Brush stroke on the Background's own pixels, Clear (chosen in the
/// options bar, not a held `~`) is turned off, so the stroke is sent as Normal. A Background whose
/// pixels are locked refuses the stroke, so Clear stays chosen there.
pub(crate) fn clear_off_on_background(app: &mut PhotocraftApp, tool: Tool) {
    let on_background = app.session.active().is_some_and(|st| {
        st.active_layer.is_some_and(|id| {
            st.doc.is_background(id) && {
                let locks = st.doc.effective_locks(id);
                !locks.pixels && !locks.all
            }
        })
    });
    if tool == Tool::Brush && app.ui.tool_options.brush_clear && !app.held_erase && on_background && paint_target(app) == json!("pixels") {
        app.ui.tool_options.brush_clear = false;
    }
    // #17738 keeps Behind stored on the measured RGB/8 Background while its click uses Normal.
    // Other Background modes/depths retain the previous click-time behavior.
    if tool == Tool::PaintBucket
        && app.ui.tool_options.bucket_behind
        && on_background
        && paint_target(app) == json!("pixels")
        && !crate::panels::options_bar::fill::bucket_background_normal(app)
    {
        app.ui.tool_options.bucket_behind = false;
    }
    // Outline Fill shares the Paint Bucket's Mode list, so its Behind turns off there the same way. New Layer paints a
    // new layer above the Background, not the Background itself, so its Behind stays.
    if tool == Tool::OutlineFill
        && app.ui.tool_options.outline_fill_behind
        && on_background
        && paint_target(app) == json!("pixels")
        && !app.ui.tool_options.outline_fill_makes_layer()
    {
        app.ui.tool_options.outline_fill_behind = false;
    }
}

/// Reports why a Mixer Brush press could not start: the two refusals every press would meet get
/// one alert, anything else the status bar.
fn mixer_press_failed(app: &mut PhotocraftApp, message: String) {
    use photocraft_engine::brush_cmds::mixer_live::{BITMAP_REFUSAL, INDEXED_REFUSAL};
    if message == INDEXED_REFUSAL || message == BITMAP_REFUSAL {
        // `alert` shows one alert even if more presses arrive while it is open.
        let _ = crate::dialogs::alerts::alert(app, message);
    } else {
        app.ui.status = message;
        app.ui.status_error = true;
    }
}

/// Runs `f` on the brush resize drag with the app, taking the resize out of the app for the call.
fn with_resize<R>(app: &mut PhotocraftApp, f: impl FnOnce(&mut crate::brush_resize::PaintResize, &mut PhotocraftApp) -> R) -> R {
    let mut resize = std::mem::take(&mut app.brush_resize);
    let out = f(&mut resize, app);
    app.brush_resize = resize;
    out
}

/// A press the paint tool takes: the resize chord, the HUD Color Picker, a Mixer Brush load (a click
/// that is done at once), or a stroke.
/// A Paint Bucket click (run on its release, #17744) or a Magic Eraser press: the fill or the erase runs at the clicked
/// pixel. Returns false for any other tool.
fn click_tool(app: &mut PhotocraftApp, tool: Tool, at: [f64; 2]) -> bool {
    match tool {
        Tool::PaintBucket => {
            // The press path returns before the stroke paths clear-off call, so the buckets
            // own clear-off on the Background (#12531) happens here, before the options are read.
            clear_off_on_background(app, Tool::PaintBucket);
            let o = app.ui.tool_options.clone();
            let contents = if o.bucket_fill_pattern { "pattern" } else { "foreground" };
            let mode = if crate::panels::options_bar::fill::bucket_background_normal(app) {
                "Normal"
            } else if o.bucket_clear {
                "clear"
            } else if o.bucket_behind {
                "behind"
            } else {
                o.bucket_blend_mode.label()
            };
            let params = json!({
                "x": at[0].floor(),
                "y": at[1].floor(),
                "tolerance": o.bucket_tolerance,
                "contiguous": o.bucket_contiguous,
                "antiAlias": o.bucket_anti_alias,
                "sampleAllLayers": o.sample_all.paint_bucket,
                "opacity": o.fill_opacity,
                "contents": contents,
                "mode": mode,
                "target": paint_target(app),
            });
            match app.run("paint.bucket", params) {
                // A Bitmap document answers with the reference's alert (#12536), once however many clicks arrive
                // while it is open; no status-bar error as well.
                Err(e) if e == photocraft_engine::paint_cmds::BITMAP_REFUSAL => {
                    let _ = crate::dialogs::alerts::alert(app, tl!(photocraft_engine::paint_cmds::BITMAP_REFUSAL));
                }
                Err(e) => {
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
                Ok(_) => {}
            }
            true
        }
        Tool::MagicEraser => crate::eraser_ui::click(app, tool, at[0], at[1]),
        _ => false,
    }
}

fn bucket_targets_pasteboard(app: &PhotocraftApp, at: [f64; 2], mods: Mods) -> bool {
    let plain_shift = mods.shift && !mods.alt && !mods.ctrl && !mods.cmd;
    let Some(st) = app.session.active() else { return false };
    let (w, h) = (f64::from(st.doc.size.width), f64::from(st.doc.size.height));
    let (x, y) = (at[0], at[1]);
    let outside = x.is_finite() && y.is_finite() && (x < 0.0 || y < 0.0 || x >= w || y >= h);
    plain_shift && outside && st.doc.selection.is_none()
}

/// Paint Bucket ⇧-click on the pasteboard sets the pasteboard colour to the foreground colour, as
/// in the reference application (#12534): the custom colour, and use it, as the pasteboard menu's
/// Select Custom Color… does. It is a preference, so no history state and no document change.
/// Only a plain ⇧ with no selection: other modifiers and an active selection were not measured and
/// keep today's fill. True when it handled the click.
pub(crate) fn bucket_pasteboard_click(app: &mut PhotocraftApp, at: [f64; 2], mods: Mods) -> bool {
    if !bucket_targets_pasteboard(app, at, mods) {
        return false;
    }
    let [r, g, b, _] = app.session.tools.foreground;
    let color = crate::color_picker_ui::hex([r, g, b]);
    // The active document's slot, as the pasteboard menu writes it (#16879).
    let slot = crate::prefs_ui::active_pasteboard_slot(app);
    if let Err(e) = app.run("prefs.set", json!({"values": {slot.color_key(): "custom", slot.custom_color_key(): color}})) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    true
}

fn begin(app: &mut PhotocraftApp, state: &mut PaintState, pointer: &ToolPointer, at: [f64; 2], cx: &mut ToolContext<'_>) -> ToolAction {
    let tool = app.ui.tool;
    let (mods, button) = (pointer.mods, pointer.button);
    app.stylus.record_pointer(pointer.time * 1000.0, Some(pointer.sample));
    if with_resize(app, |r, app| r.press(app, pointer, cx)) {
        return ToolAction::Claimed;
    }
    let secondary = if button == PointerButton::Secondary { secondary_takes(app, tool, mods) } else { SecondaryUse::None };
    // Shift+Alt+right: the HUD stays up until the button comes up.
    if secondary == SecondaryUse::Hud {
        let on_image = app
            .session
            .active()
            .is_some_and(|st| (0.0..f64::from(st.doc.size.width)).contains(&at[0]) && (0.0..f64::from(st.doc.size.height)).contains(&at[1]));
        if !on_image {
            // Spend the chord on the pasteboard without starting a gesture or opening a context menu.
            return ToolAction::Done;
        }
        crate::color_hud::open(app, [pointer.pos.x, pointer.pos.y], true);
        return ToolAction::Claimed;
    }
    // A Mixer Brush press that loads paint is a click, done at once: the host spends the press, so
    // its drags and its release reach no tool. `ctrl` is the Control key on macOS only, so the
    // Command stand-in's press (`cmd`) is excluded here too.
    if button == PointerButton::Primary && alt_loads_mixer(tool, mods) && !mods.cmd {
        let pen = app.stylus.sample().unwrap_or_default();
        let pressure = app.stylus.pressure();
        // Load Solid Colors Only loads the one colour under the hotspot (#11952).
        let (id, p) = if app.session.tools.brush.mixer.solid_colors_only {
            ("paint.mixerLoad", json!({"x": at[0], "y": at[1]}))
        } else {
            let target = super::strokes::mixer_alt_load_target(app);
            ("brush.mixer.sample", json!({"points": [[at[0], at[1], pressure, pen.tilt_x, pen.tilt_y, pen.rotation]], "target": target}))
        };
        if let Err(e) = app.run(id, p) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        return ToolAction::Done;
    }
    // The Paint Bucket fills on the release, at the press point (#17744): nothing changes while
    // the button is held, and the drag is ignored.
    if button == PointerButton::Primary && tool == Tool::PaintBucket {
        state.bucket = Some(at);
        return ToolAction::Claimed;
    }
    // The Magic Eraser acts on the press: no stroke, no drag.
    if button == PointerButton::Primary && click_tool(app, tool, at) {
        return ToolAction::Done;
    }
    // A background job on the document (a filter, say) refuses the stroke's commit: refuse the
    // press and say why, rather than drawing a live stroke the release then drops (#17591). Every
    // stroke command is a journaled document edit, so `paint.stroke` stands in for them all.
    // A Remove stroke that only adds to the pending brushed area edits nothing and stays allowed.
    let pending_only = tool == Tool::Remove && crate::retouch_ui::remove_stays_pending(&app.ui.tool_options, mods);
    if let Some(reason) = app.session.job_conflict_reason("paint.stroke").filter(|_| !pending_only) {
        app.ui.status = reason;
        app.ui.status_error = true;
        return ToolAction::Done;
    }
    sync_tool_brush(app);
    clear_off_on_background(app, tool);
    // Clear mode (`~` held, or chosen in the options bar) erases with the tool's own brush.
    let clear = clears(app, tool);
    // The engine resolves a stored Pencil Clear against the target. Held Clear is explicit erase.
    let erase = secondary == SecondaryUse::Erase || tool == Tool::Eraser || (clear && (tool != Tool::Pencil || app.held_erase));
    // A 1 px pencil line depends on the pixels, not where inside the pixel the click landed
    // (#4071). Snap both ends of the stroke to the aliased tip's grid.
    let raw = at;
    let at = guide_snapped(app, cx, tool, at);
    // ⇧-click connects to the last endpoint, including its pen pressure (#2827) and tilt (#28524), so the
    // renderer interpolates size and opacity across the segment. A "Choose an object" press is no stroke: it
    // takes no anchor, so a ⇧-click stays the click and never becomes a rectangle (#17620).
    let connects = crate::stroke_constraint::connects(tool) && !crate::adjustment_brush::choosing(app, tool);
    crate::eraser_ui::track_history_press(app, mods.alt);
    let previous = if mods.shift && connects { super::strokes::previous_stroke_end(app, tool) } else { None };
    // An Eraser that erases to history is a History Brush stroke from the press on, with the tip it keeps from here
    // (a refused one is left to `drag_tool` below).
    let aimed = crate::eraser_ui::planned_drag_tool(app, tool, mods.alt, previous.is_some()).unwrap_or(tool);
    let aimed_params = crate::retouch_ui::history_params_at_press(app, aimed, mods.alt);
    let (x, y) = aliased_point(app, aimed, aimed_params.as_ref(), at[0], at[1]);
    let (x, y) = snap_aliased_tip(app, aimed, aimed_params.as_ref(), x, y);
    // An erasing line after an Eraser tap starts from the pressure the tap ended with (#28526); Erase to History keeps
    // the tap's peak.
    let tap_end = app.stylus.stroke_end_tap_pressure.filter(|_| tool == Tool::Eraser && aimed != Tool::HistoryBrush);
    let from = previous.map(|p| {
        // The size may have changed since: an odd size's pixel centre is that pixel's corner for an even one.
        let (sx, sy) = aliased_point(app, aimed, aimed_params.as_ref(), p[0], p[1]);
        let (sx, sy) = snap_aliased_tip(app, aimed, aimed_params.as_ref(), sx, sy);
        [sx, sy, tap_end.unwrap_or(p[2])]
    });
    // A Background Eraser drag starts at its own press. Only a confirmed ⇧-click connects to the
    // previous stroke, so the live stroke never paints a tentative connecting segment.
    let from = if tool == Tool::BackgroundEraser {
        state.background_connection = from.map(|from| BackgroundConnection { press: pointer.pos, from, mouse: pointer.kind == PointerKind::Mouse });
        None
    } else {
        from
    };
    let mut points = vec![[x, y, f64::from(app.stylus.pressure())]];
    if let Some(p) = from {
        points.insert(0, p);
    }
    // ⌥ flips Dodge/Burn and Blur/Sharpen for this stroke.
    let tool = crate::retouch_ui::alt_flipped(tool, mods.alt);
    // Erase to History (or ⌥ for this stroke): the Eraser's brush stroke paints the History
    // panel's source back.
    let Some(tool) = crate::eraser_ui::drag_tool(app, tool, mods.alt, from.is_some()) else {
        return ToolAction::Done;
    };
    let mut stroke = PaintStroke::new(tool, from.map_or([x, y], |p| [p[0], p[1]]), points, mods, erase);
    stroke.clear = clear;
    // The press is the stroke's last point, also after a ⇧-click line's start.
    stroke.raw_last = raw;
    if from.is_none() {
        stroke.raw_start = raw;
    }
    stroke.line = from.is_some();
    stroke.view_angle = cx.space().map_or(0.0, |space| crate::brush_cursor::tip_view_angle(app, tool, space.view.rotation));
    stroke.pen = pointer.kind == PointerKind::Pen;
    stroke.button = button;
    stroke.build_up = app.session.tools.brush.build_up;
    stroke.automated = app.automation_input && !super::tools::person_press(app.ctx());
    // A stored Clear or Behind that the target refuses paints as Normal (#17552), so it chains
    // its Auto Erase choice like a Normal stroke. Held Clear is explicit erase.
    let refused = |behind| photocraft_engine::brush_cmds::refuses_stroke_mode(&app.session, &json!({"target": paint_target(app)}), behind);
    let paints_normal = || if clear { !app.held_erase && refused(false) } else { !app.session.tools.brush.behind || refused(true) };
    if tool == Tool::Pencil && app.ui.tool_options.pencil_auto_erase && pointer.kind == craft::behavior::PointerKind::Mouse && paints_normal() {
        stroke.pencil_auto_erase_chain = super::strokes::PencilAutoEraseChain::at_press(app, stroke.line);
    }
    stroke.history_params = crate::retouch_ui::history_params_at_press(app, tool, mods.alt);
    // Report a refused History Brush mode at the press, before a drag or its endpoint is recorded.
    // Keep other target refusals ahead of the mode check, as with the command.
    if let Some(params) = &stroke.history_params
        && let Err(error) = photocraft_engine::retouch_cmds::history_brush_mode(&app.session, params)
        && app.session.is_enabled_with("paint.historyBrush", &json!({"target": paint_target(app)}))
    {
        app.ui.status = error.to_string();
        app.ui.status_error = true;
        return ToolAction::Done;
    }

    app.trail = None;
    crate::selection_brush_preview::clear(app);
    app.stylus.begin_stroke();
    if from.is_some() {
        app.stylus.connect_line();
    }
    crate::panels::region_versions::stroke_begins(app);
    app.live_stroke = if strokes_live(tool) { begin_live_stroke(app, &stroke) } else { None };
    if tool == Tool::MixerBrush && app.live_stroke.is_none() {
        use photocraft_engine::brush_cmds::mixer_live::LiveMixer;
        let p = stroke_params(app, &stroke, &app.stylus.stroke_points(&stroke.points));
        // A tip too large to preview keeps the stroke: the release renders it. Otherwise the
        // first dab itself is invalid; do not queue an unexpected release edit.
        if !LiveMixer::defers_to_release(&app.session, &p).is_ok_and(|deferred| deferred) {
            if let Err(e) = LiveMixer::begin(&app.session, &p) {
                mixer_press_failed(app, e.to_string());
            }
            return ToolAction::Done;
        }
    } else if tool == Tool::MixerBrush {
        feed_live_stroke(app, &stroke);
    }
    state.stroke = Some(stroke);
    ToolAction::Claimed
}

/// The window library's name for `button`, if it has one.
fn egui_button(button: PointerButton) -> Option<egui::PointerButton> {
    match button {
        PointerButton::Primary => Some(egui::PointerButton::Primary),
        PointerButton::Secondary => Some(egui::PointerButton::Secondary),
        PointerButton::Middle => Some(egui::PointerButton::Middle),
        PointerButton::Extra1 => Some(egui::PointerButton::Extra1),
        PointerButton::Extra2 => Some(egui::PointerButton::Extra2),
        _ => None,
    }
}

impl CanvasTool for PaintTool<'_> {
    /// Keeps the brush tip cursor in step with the brush and repeats a held pen's point. A Mixer
    /// stroke whose document or revision moved on is dropped (its uncommitted paint belongs to the
    /// old picture).
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        let Self { scope, state, .. } = self;
        let now_ms = cx.time * 1000.0;
        scope.with_app(|app| {
            crate::brush_cursor::sync_tip(app, state.stroke.as_ref().map(|stroke| stroke.view_angle));
            with_resize(app, |r, app| r.each_pass(app, cx));
            // The readout request lasts one pass: a pass without pointer input repeats it.
            app.brush_resize.hud(app, cx);
            let Some(stroke) = state.stroke.as_mut() else { return };
            // Noted while the button is down: Enter can close the alert before the release.
            stroke.ended_edit &= app.framework.dialogs.open_dialogs().is_empty();
            crate::adjustment_brush::choose_readout(app, stroke.tool, &stroke.points, cx);
            let stale_mixer =
                stroke.tool == Tool::MixerBrush && app.live_stroke.is_some() && app.session.active_index().is_none_or(|idx| live_stroke(app, idx).is_none());
            if stale_mixer {
                drop_stroke(app, state);
                return;
            }
            // The Selection Brush's preview follows every pass, not only a move: a press that never
            // moves and a size or hardness key during the drag show before the release (#20340).
            if stroke.tool == Tool::SelectionBrush {
                crate::selection_brush_preview::feed(app, &stroke.points, stroke.modifiers.alt, stroke.line);
            }
            rebase_live_stroke(app, stroke);
            // A pass that moves the pointer brings the stroke's time itself. Its repeat would come before the moves, at
            // the old place: on a 60 Hz screen a pass comes more than the wait after the last move, so every moving pen
            // would be taken for a held one and its curve broken at each frame (#22398). Only the stroke's own moves
            // count: a hover after its button's release in the same pass does not reach it; a barrel button's click
            // during the stroke does not end it.
            let button = egui_button(stroke.button);
            let moves = app.ctx().input(|i| {
                i.events
                    .iter()
                    .take_while(|e| !matches!(e, egui::Event::PointerButton { pressed: false, button: b, .. } if button.is_none_or(|button| *b == button)))
                    .any(|e| matches!(e, egui::Event::PointerMoved(_)))
            });
            if stroke.tool != Tool::HistoryBrush && !moves {
                repeat_held_point(app, stroke, now_ms);
            }
        });
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let Self { scope, state, .. } = self;
        scope.with_app(|app| {
            let ended_edit = take_ended_edit(app.ctx());
            let at = if alt_samples(app.ui.tool, pointer.mods) { doc_point(cx, pointer.pos) } else { brush_doc_point(app, cx, pointer, app.ui.tool, false) };
            let Some(at) = at else { return ToolAction::Ignored };
            let action = begin(app, state, pointer, at, cx);
            if let Some(stroke) = state.stroke.as_mut() {
                stroke.ended_edit = ended_edit;
            }
            action
        })
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Self { scope, state, .. } = self;
        scope.with_app(|app| {
            if with_resize(app, |r, app| {
                let active = r.active();
                if active {
                    r.drag(app, pointer, cx);
                }
                active
            }) {
                return;
            }
            state.discard_background_connection_on_drag(pointer.pos, cx.slop);
            let Some(stroke) = state.stroke.as_mut() else { return };
            let Some((raw, at)) = stroke_doc_point(app, cx, pointer, stroke) else { return };
            let now_ms = pointer.time * 1000.0;
            app.stylus.record_pointer(now_ms, Some(pointer.sample));
            stroke.track(pointer.mods);
            // ⇧ constrains the stroke (stroke_constraint.rs). The Pencil's guides place its points but do not decide
            // the direction: that follows the pointer.
            let last = stroke.points.last().map_or(stroke.start, |p| [p[0], p[1]]);
            let zoom = app.point_zoom();
            let start = stroke.constraint_start();
            let ([x, y], raw_at) = if stroke.tool == Tool::Pencil {
                stroke.constrain_pencil(raw, at, pointer.mods.shift, zoom)
            } else {
                (crate::stroke_constraint::constrain(stroke.constraint_tool(), &mut stroke.constrain, start, last, at, pointer.mods.shift, zoom), at)
            };
            stroke.pointer_at = Some([x, y]);
            // A connected Selection Brush click keeps its two points while the pointer stays within the
            // click slop (in document px), so a wobble of a screen pixel at low zoom is still a click.
            let connected_click = stroke.tool == Tool::SelectionBrush && stroke.line && stroke.points.len() == 2;
            let moved = stroke.points.last().is_none_or(|p| {
                if connected_click {
                    let reach = (f64::from(cx.slop) / f64::from(zoom.max(0.01))).max(0.25);
                    let (dx, dy) = (p[0] - x, p[1] - y);
                    dx * dx + dy * dy > reach * reach
                } else {
                    (p[0] - x).abs() + (p[1] - y).abs() > 0.25
                }
            });
            if moved || (stroke.tool != Tool::HistoryBrush && hold_due(app, stroke.tool, now_ms)) {
                push_point(app, stroke, [x, y]);
            }
            // The pointer's position moves on whether or not a guide let a point through, so a ⇧ pressed
            // next measures the hand's movement from where it is now.
            stroke.raw_last = raw_at;
            // A "Choose an object" drag shows its rectangle and W/H instead of a trail (#17620).
            if crate::adjustment_brush::choosing(app, stroke.tool) {
                crate::adjustment_brush::choose_readout(app, stroke.tool, &stroke.points, cx);
                return;
            }
            // The canvas shows a live stroke itself; a stroke without one (a retouch tool that
            // paints on release, a live stroke that could not start) shows its footprint trail.
            if stroke.tool == Tool::SelectionBrush {
                // The selection it will commit, not a trail (#20340).
                crate::selection_brush_preview::feed(app, &stroke.points, stroke.modifiers.alt, stroke.line);
            } else if !(strokes_live(stroke.tool) && app.live_stroke.is_some()) {
                crate::stroke_trail::feed(app, stroke.tool, &stroke.points);
            }
        });
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Self { scope, state, .. } = self;
        scope.with_app(|app| {
            if with_resize(app, |r, app| {
                let active = r.active();
                if active {
                    r.release(app, pointer, cx);
                }
                active
            }) {
                return;
            }
            if let Some(at) = state.bucket.take() {
                click_tool(app, Tool::PaintBucket, at);
                return;
            }
            state.discard_background_connection_on_drag(pointer.pos, cx.slop);
            let background_connection = state.background_connection.take();
            let Some(mut stroke) = state.stroke.take() else {
                // The HUD Color Picker gesture: a control-channel one closes here.
                crate::color_hud::release(&mut app.ui);
                return;
            };
            let at = stroke_doc_point(app, cx, pointer, &stroke);
            app.stylus.record_pointer(pointer.time * 1000.0, Some(pointer.sample));
            stroke.track(pointer.mods);
            // A pen tap paints at its peak pressure; a mouse is unchanged.
            if background_connection.is_none() {
                tap_at_peak_pressure(app, &mut stroke);
            }
            if let Some((raw, at)) = at {
                let last = stroke.points.last().map_or(stroke.start, |p| [p[0], p[1]]);
                let zoom = app.point_zoom();
                let start = stroke.constraint_start();
                let [x, y] = if stroke.tool == Tool::Pencil {
                    stroke.constrain_pencil(raw, at, pointer.mods.shift, zoom).0
                } else {
                    crate::stroke_constraint::constrain(stroke.constraint_tool(), &mut stroke.constrain, start, last, at, pointer.mods.shift, zoom)
                };
                // The release point snaps like the press did, so a click that never moved adds no
                // second point: it paints its one dab.
                let (x, y) = snap_aliased_tip(app, stroke.tool, stroke.history_params.as_ref(), x, y);
                // The connected Selection Brush click already has an anchor and the press.
                // Keep that endpoint for a release within the click slop of the press (at least the small
                // movement the drag path ignores), so a wobble of a screen pixel at low zoom is still a click.
                let connected_click = stroke.tool == Tool::SelectionBrush && stroke.line && stroke.points.len() == 2;
                let click_reach = (f64::from(cx.slop) / f64::from(zoom.max(0.01))).max(0.25);
                let append_release = stroke.points.last().is_none_or(|p| {
                    if connected_click {
                        let (dx, dy) = (p[0] - x, p[1] - y);
                        dx * dx + dy * dy > click_reach * click_reach
                    } else {
                        p[0] != x || p[1] != y
                    }
                });
                if append_release {
                    let pressure = stroke.points.last().map_or(1.0, |p| p[2]);
                    stroke.points.push([x, y, pressure]);
                    app.stylus.record_point();
                } else if stroke.tool == Tool::HistoryBrush {
                    repeat_held_point(app, &mut stroke, pointer.time * 1000.0);
                }
            }
            if let Some(line) = background_connection {
                stroke.connect(line);
            }
            // Such a click beside the image only commits the value; the engine knows whether the stroke painted (#27170).
            if stroke.tool == Tool::ArtHistoryBrush && stroke.ended_edit && app.framework.dialogs.open_dialogs().is_empty() && stayed_beside_image(app, &stroke)
            {
                stroke.history_params = Some(json!({"pasteboardState": false}));
            }
            crate::panels::region_versions::finish_stroke(app, stroke);
            // Healing still being computed keeps its trail until it lands.
            if crate::jobs_ui::healing_job(app).is_none() {
                app.trail = None;
            }
            crate::selection_brush_preview::clear(app);
        });
    }

    fn cancel(&mut self, reason: CancelReason, _cx: &mut ToolContext<'_>) {
        let Self { scope, state, .. } = self;
        scope.with_app(|app| {
            // Escape ends a Selection Brush stroke where it is and keeps it: what was painted up to the
            // key is one step, and the rest of the drag paints nothing (#20341). Escape during a mouse Brush
            // stroke keeps it too, as if the button were released there (#17608): pen strokes and Airbrush
            // (Build-up) were not measured and keep the discard, as do Mixer Brush and the other cancel reasons.
            // An Art History Brush stroke is kept with a mouse and a pen (#31976), a mouse Blur stroke as the Brush's
            // (#33408), a mouse Clone Stamp stroke the same way (#33270); Blur has no Airbrush, so Build-up does not
            // count, and it does nothing in the Clone Stamp. Sharpen with Alt also runs as Blur: not measured.
            // A mouse Pencil stroke is kept the same way as a Brush one (#33021); the Pencil has no Airbrush.
            // A mouse Eraser stroke is kept the same way (#33097); its Pencil and Block modes have no Airbrush, so a
            // setting left from Brush mode does not count. Erase to History runs as the History Brush and is discarded.
            // A mouse Color Replacement stroke is kept as the Brush's (#33310); that tool has no Airbrush either.
            // A mouse Dodge stroke is kept as the Brush's (#33505); its Airbrush, and Burn turned to Dodge with Alt, were not
            // measured and keep the discard.
            // A mouse Healing Brush stroke is kept the same way (#33996); the tool has no Airbrush.
            // A mouse Background Eraser stroke is kept the same way (#33096); it has no Airbrush.
            // For the Brush and History Brush, Build-up is the stroke's, latched at the press: a mid-stroke tool switch replaces
            // the session brush.
            let mouse = app.stylus.feed.get().is_none();
            let airbrush = app.session.tools.brush.build_up;
            let keeps = |stroke: &PaintStroke| match stroke.tool {
                // A mouse History Brush stroke is kept (#33987). Not measured, so dropped: a pen, Airbrush and Erase to History.
                Tool::HistoryBrush => !stroke.pen && mouse && !stroke.erase && !stroke.build_up,
                Tool::ArtHistoryBrush => true,
                Tool::Brush => mouse && !stroke.pen && !stroke.build_up,
                Tool::Dodge => mouse && !stroke.pen && !airbrush && !stroke.modifiers.alt,
                Tool::Pencil => !stroke.pen && mouse,
                Tool::Eraser => {
                    let no_airbrush = crate::eraser_ui::pencil_mode(app, stroke.tool) || crate::eraser_ui::block_mode(app, stroke.tool);
                    mouse && !stroke.pen && (no_airbrush || !airbrush)
                }
                Tool::Blur => mouse && !stroke.pen && !stroke.modifiers.alt,
                Tool::CloneStamp | Tool::ColorReplacement | Tool::Healing | Tool::BackgroundEraser => mouse && !stroke.pen,
                _ => false,
            };
            match state.stroke.take() {
                Some(stroke) if reason == CancelReason::Escape && stroke.tool == Tool::SelectionBrush => {
                    state.background_connection = None;
                    super::strokes::finish(app, stroke);
                    app.trail = None;
                    crate::selection_brush_preview::clear(app);
                }
                // As `release` ends it. A Brush, Pencil, Eraser, Blur, Dodge, Clone Stamp, Color Replacement or Healing Brush
                // ⇧-click already holds its connecting point in the stroke's points, the Background Eraser's is still in
                // `background_connection`. The live stroke stays for `finish`, whose commit reads its seed or takes its pixels.
                Some(mut stroke) if reason == CancelReason::Escape && keeps(&stroke) => {
                    let background_connection = state.background_connection.take();
                    if background_connection.is_none() {
                        tap_at_peak_pressure(app, &mut stroke);
                    }
                    // The release adds the pointer's end point when the last move was too small for one.
                    if let Some([x, y]) = stroke.pointer_at {
                        let (x, y) = snap_aliased_tip(app, stroke.tool, stroke.history_params.as_ref(), x, y);
                        if stroke.points.last().is_none_or(|p| p[0] != x || p[1] != y) {
                            let pressure = stroke.points.last().map_or(1.0, |p| p[2]);
                            stroke.points.push([x, y, pressure]);
                            app.stylus.record_point();
                        }
                    }
                    if let Some(line) = background_connection {
                        stroke.connect(line);
                    }
                    crate::panels::region_versions::finish_stroke(app, stroke);
                    // Healing still being computed keeps its trail until it lands.
                    if crate::jobs_ui::healing_job(app).is_none() {
                        app.trail = None;
                    }
                }
                stroke => {
                    state.stroke = stroke;
                    drop_stroke(app, state);
                }
            }
            state.bucket = None;
            with_resize(app, |r, app| r.cancel(app, reason));
            // A cancelled right-press (Escape) ends the HUD whoever opened it; the held button's release is then no gesture.
            crate::color_hud::close(&mut app.ui);
        });
    }

    fn claims(&self) -> ToolClaims {
        if self.scope.with_app(|app| crate::retouch_ui::bar::pending(app, Tool::Remove).is_some()) {
            ToolClaims::NONE.keys(PENDING_KEYS)
        } else {
            ToolClaims::NONE
        }
    }

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        let stroking = self.state.stroke.is_some();
        self.scope.with_app(|app| {
            // The Selection Brush's and the Brush's plain Enter (#20341, #17611): ignored during a
            // stroke, else it puts the keyboard in the options bar's Opacity field with the value
            // selected.
            if matches!(app.ui.tool, Tool::SelectionBrush | Tool::Brush) && matches!(key, ToolKey::Submit) && cx.mods == Mods::NONE {
                if !stroking {
                    match app.ui.tool {
                        Tool::Brush => app.ui.focus_brush_opacity = true,
                        _ => app.ui.focus_selection_brush_opacity = true,
                    }
                    craft::ui::runtime::frame::request_repaint(app.ctx());
                }
                return true;
            }
            if crate::retouch_ui::bar::pending(app, Tool::Remove).is_none() {
                return false;
            }
            match key {
                ToolKey::Submit => crate::retouch_ui::remove_pending_commit(app),
                ToolKey::Cancel => crate::retouch_ui::remove_pending_cancel(app),
                ToolKey::Kept(chord) if *chord == PENDING_KEYS[0] => crate::retouch_ui::remove_pending_commit(app),
                ToolKey::Kept(chord) if *chord == PENDING_KEYS[1] => crate::retouch_ui::remove_pending_cancel(app),
                _ => false,
            }
        })
    }

    /// The feedback of a painting tool (the smoothing string, the clone overlay, the stroke trail)
    /// is a canvas control `brush_feedback::show` puts in the canvas body.
    fn paint(&self, _draw: &Draw<'_>, _cx: &ToolContext<'_>) {}

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        self.scope.with_app(|app| {
            let tool = app.ui.tool;
            if app.brush_resize.active() {
                // The Brush shows the plain system arrow beside the size preview (#25363); the other tools keep it hidden.
                return if tool == Tool::Brush { Cursor::System(CursorIcon::Default) } else { Cursor::Painted(PaintedCursor::Hidden) };
            }
            // ⌥ on the Mixer Brush loads paint: its sample target, or the crosshair for precise cursors.
            if alt_loads_mixer(tool, cx.mods) && !cx.mods.cmd {
                return if cx.precise() { Cursor::Painted(PaintedCursor::Crosshair) } else { sample_target() };
            }
            let sets_pasteboard = tool == Tool::PaintBucket
                && cx.mods.shift
                && cx.pointer.as_ref().and_then(|pointer| doc_point(cx, pointer.pos)).is_some_and(|at| bucket_targets_pasteboard(app, at, cx.mods));
            if !sets_pasteboard && paint_cursor_blocked(app) {
                // Another document's canvas (an Arrange tile) has its own document coordinates: the active document's size
                // says nothing about them, so it keeps the no-entry sign.
                let at =
                    (app.session.active_index() == Some(self.host.idx)).then(|| cx.pointer.as_ref().and_then(|pointer| doc_point(cx, pointer.pos))).flatten();
                return Cursor::System(blocked_paint_cursor(app, at));
            }
            // The Background Eraser can't work in Indexed Color: a no-entry sign, and a press does nothing (#11912).
            if crate::eraser_ui::background_eraser_blocked(app, tool) {
                return Cursor::System(CursorIcon::NotAllowed);
            }
            // The Paint Bucket and the Magic Eraser act on a click: their own pointers, no brush tip.
            if let Some(cursor) = click_tool_cursor(tool, cx.precise()) {
                return cursor;
            }
            let mut stroke = self.state.stroke.as_ref().map(|stroke| stroke.modifiers);
            // Quick Selection over the selection it would drag shows the marquees' move-selection cursor
            // (#28278), kept while a drag that began there stays inside. Outside, its release adds, as with ⇧.
            if tool == Tool::QuickSelection
                && let Some(at) = cx.pointer.as_ref().and_then(|pointer| doc_point(cx, pointer.pos))
            {
                let latched = app.ui.shell.latched;
                let held = Mods { alt: cx.mods.alt || latched.alt, shift: cx.mods.shift || latched.shift, ..cx.mods };
                let (start, mods) = self.state.stroke.as_ref().map_or((at, held), |stroke| (stroke.start, stroke.modifiers));
                let moves = |at| crate::retouch_ui::quick_selection_moves_outline(app, at, mods);
                if moves(start) {
                    if moves(at) {
                        return super::tools::selection::move_selection_cursor(CursorIcon::Move.into());
                    }
                    stroke = Some(Mods { shift: true, ..mods });
                }
            }
            // This tool owns the paint state while the canvas host runs.
            // The pass's events may have started or ended the stroke since `each_pass` held the tip for its angle, so the tip
            // is held again for the angle the pose below takes (a no-op while they agree).
            let held = self.state.stroke.as_ref().map(|stroke| stroke.view_angle);
            crate::brush_cursor::sync_tip(app, held);
            crate::brush_cursor::cursor(app, cx, stroke, held)
        })
    }

    /// The paint tool takes the primary button, the secondary one for the erase, resize and HUD
    /// gestures, and a Mixer Brush ⌥ load. The Command stand-in (Move) and the Alt stand-ins
    /// (the Eyedropper, the clone source) take their presses first: this tool refuses them.
    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        self.scope.with_app(|app| {
            let tool = app.ui.tool;
            match button {
                PointerButton::Primary => {
                    // Remove keeps Alt to subtract from the brushed area even with Command held.
                    if tool == Tool::Remove && mods.alt {
                        return true;
                    }
                    if crate::brush_resize::PaintResize::chord(tool, button, mods) || (alt_loads_mixer(tool, mods) && !mods.cmd) {
                        return true;
                    }
                    // Clone Stamp and Healing take ⌥ as the source stand-in (`retouch::source_tool`).
                    let source_alt = mods.alt && matches!(tool, Tool::CloneStamp | Tool::Healing);
                    !(mods.cmd || alt_samples(tool, mods) || source_alt)
                }
                PointerButton::Secondary => secondary_takes(app, tool, mods) != SecondaryUse::None,
                _ => false,
            }
        })
    }

    fn takes_every_move(&self) -> bool {
        true
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("painting is by pointer only; Edit > Fill and Edit > Stroke fill and outline a selection by command")
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "pencil_auto_erase_chain_tests.rs"]
mod pencil_auto_erase_chain_tests;

#[cfg(test)]
#[path = "pencil_snaps_to_guides_tests.rs"]
mod pencil_snaps_to_guides_tests;

#[cfg(test)]
#[path = "paint_bucket_release_tests.rs"]
mod paint_bucket_release_tests;

#[cfg(test)]
#[path = "paint_job_conflict_tests.rs"]
mod paint_job_conflict_tests;

#[cfg(test)]
#[path = "paint_click_pixel_centre_tests.rs"]
mod paint_click_pixel_centre_tests;

#[cfg(test)]
#[path = "paint_tool_shift_drag_no_connect_tests.rs"]
mod paint_tool_shift_drag_no_connect_tests;

#[cfg(test)]
#[path = "color_hud_pasteboard_tests.rs"]
mod color_hud_pasteboard_tests;

#[cfg(test)]
#[path = "../selection_brush_keys_tests.rs"]
mod selection_brush_keys_tests;

#[cfg(test)]
#[path = "art_history_escape_keeps_stroke_tests.rs"]
mod art_history_escape_keeps_stroke_tests;
#[cfg(test)]
#[path = "brush_escape_keeps_stroke_tests.rs"]
mod brush_escape_keeps_stroke_tests;
#[cfg(test)]
#[path = "brush_new_layer_pref_tests.rs"]
mod brush_new_layer_pref_tests;

#[cfg(test)]
#[path = "pencil_auto_erase_chain_end_tests.rs"]
mod pencil_auto_erase_chain_end_tests;

#[cfg(test)]
#[path = "brush_resize_drag_cursor_tests.rs"]
mod brush_resize_drag_cursor_tests;

#[cfg(test)]
#[path = "rotated_view_tip_angle_tests.rs"]
mod rotated_view_tip_angle_tests;
