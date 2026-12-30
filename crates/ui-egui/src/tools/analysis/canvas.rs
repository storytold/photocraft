//! The Ruler, Color Sampler, Count and Note tools on the canvas tool host, and what they paint over the document.
//!
//! The Ruler and the Color Sampler are the framework's tools (`RulerPass`, `ColorSamplerPass`); Count and Note are app
//! tools over the document's markers and notes. A tool reports its work as events; [`drain`] turns them into engine
//! commands after the host ran, once each, so a second pass in a frame (which gets no new pointer input) edits nothing.

use craft::behavior::kurbo::Point;
use craft::behavior::{CancelReason, CountMark, Cursor, CursorBadge, CursorIcon, EditEvent, Input, Metrics, PaintedCursor, PointerButton};
use craft::color_ui::ui::{ColorSamplerMarks, ColorSamplerPass, ColorSamplerTool, ColorSamplers, SamplerEvent};
use craft::draw::ui::{RulerLine, RulerPass, RulerTool};
use craft::keymap::Mods;
use craft::ui::canvas::{CanvasTool, NoTool, ToolAction, ToolClaims, ToolContext, ToolHostResponse, ToolKey, ToolPath, ToolPointer, canvas_space};
use craft::ui::contract::{Access, Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role, Show as _};
use craft::ui::fonts::FontRef;
use craft::ui::primitives::{DocRun, DocText, Draw, PaintShape, StrokeWidth};
use craft::ui::runtime::env::Label;
use craft::ui::style::{ComponentStyle, DataColor, StyleColor, StyleCx};
use egui::{Color32, Pos2, Rect, Response, Vec2, vec2};
use serde_json::json;

use super::{create_note, show_note_options, status_on_err};
use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::canvas::tools::{FamilyTool, ToolScope};
use crate::state::Tool;

/// The family's state between passes, kept in `CanvasTools::analysis`.
pub(crate) struct AnalysisTools {
    ruler: RulerTool,
    /// The live Ruler line while a drag is in progress (`RulerTool` does not store it between passes).
    ruler_draft: Option<Option<RulerLine>>,
    scale: ScaleRuler,
    sampler: ColorSamplerTool,
    /// The existing point a Color Sampler press landed on.
    sampler_press: Option<usize>,
    /// The Color Sampler tool's events of its finished gestures, before [`drain`] runs them.
    sampler_events: Vec<SamplerEvent>,
    /// The document's points as the framework's collection, which the sampler pass borrows. It is rebuilt from the
    /// document at every pass (`tool`); it is storage for that borrow, not state.
    samplers: ColorSamplers,
    /// Where a Color Sampler drag began, for its Shift axis lock (#11730).
    shift: SamplerShift,
    count: CountTool,
    note: NoteTool,
}

impl Default for AnalysisTools {
    fn default() -> Self {
        Self {
            ruler: RulerTool::new(),
            ruler_draft: None,
            scale: ScaleRuler::default(),
            sampler: ColorSamplerTool::new(),
            sampler_press: None,
            sampler_events: Vec::new(),
            samplers: ColorSamplers::new(),
            shift: SamplerShift::default(),
            count: CountTool::default(),
            note: NoteTool::default(),
        }
    }
}

/// The scale form's temporary line and the draft value as they stood before a drag. Neither touches the document.
#[derive(Default)]
struct ScaleRuler {
    tool: RulerTool,
    line: Option<RulerLine>,
    before: Option<(Option<RulerLine>, f64)>,
}

impl ScaleRuler {
    fn restore_drag(&mut self, app: &mut PhotocraftApp) {
        if let Some((line, length)) = self.before.take() {
            self.line = line;
            super::dialogs::set_pixel_length(app, length);
        }
    }

    fn set_line(&mut self, app: &mut PhotocraftApp, line: Option<RulerLine>) {
        self.line = line;
        if let Some(line) = line {
            let length = line.start.distance(line.end);
            if length.is_finite() && length > 0.0 {
                super::dialogs::set_pixel_length(app, length.round().clamp(1.0, super::dialogs::MAX_PIXEL_LENGTH));
            }
        }
    }

    fn drain(&mut self, app: &mut PhotocraftApp) {
        if !super::dialogs::measuring(app) {
            if self.before.is_some() {
                self.restore_drag(app);
                self.tool = RulerTool::new();
            }
            return;
        }
        for event in self.tool.take_events() {
            match event {
                EditEvent::Begin { .. } => {
                    self.before = super::dialogs::pixel_length(app).map(|length| (self.line, length));
                }
                EditEvent::Update { value, .. } => self.set_line(app, value),
                EditEvent::Commit { after, .. } => {
                    if self.before.is_some_and(|(line, _)| after == line && self.line != after) {
                        // A click or short release kept the preceding line. Keep the draft length too.
                        self.restore_drag(app);
                    } else {
                        self.set_line(app, after);
                        self.before = None;
                    }
                }
                EditEvent::Set { after, .. } => self.set_line(app, after),
                EditEvent::Cancel { .. } => self.restore_drag(app),
                _ => {}
            }
        }
    }
}

/// Whether this exact canvas may run the temporary scale ruler and paint its line.
pub(crate) fn scale_ruler_on(app: &PhotocraftApp, host: CanvasHost) -> bool {
    app.session.active_index() == Some(host.idx) && host.is_primary(app) && super::dialogs::measuring(app)
}

pub(super) fn clear_scale_ruler(app: &mut PhotocraftApp) {
    app.canvas_tools.analysis.scale = ScaleRuler::default();
}

/// The document's Color Sampler points as the framework's collection, with the document's size in pixels. The one
/// place the document's list becomes `ColorSamplers`.
pub(super) fn samplers_of(app: &PhotocraftApp) -> Option<(ColorSamplers, [u32; 2])> {
    let st = app.session.active()?;
    let size = [st.doc.size.width, st.doc.size.height];
    let mut samplers = ColorSamplers::new();
    for p in &st.color_samplers {
        let _ = samplers.add(*p, size);
    }
    Some((samplers, size))
}

/// The Color Sampler tool over the active document's points, for another tool that carries them too: the Eyedropper's
/// Ctrl press on a point (#11749). Its moves come out of [`drain`] as the Color Sampler tool's do.
pub(crate) fn sampler_pass<'a>(scope: &ToolScope<'_>, state: &'a mut AnalysisTools) -> Option<ColorSamplerPass<'a>> {
    let (built, size) = scope.with_app(|app| samplers_of(app))?;
    let AnalysisTools { sampler, samplers, .. } = state;
    *samplers = built;
    Some(sampler.pass(samplers, size))
}

fn ruler_line(app: &PhotocraftApp) -> Option<RulerLine> {
    let r = app.session.active()?.doc.measurement.ruler?;
    let line = RulerLine::new(Point::new(r.start[0], r.start[1]), Point::new(r.end[0], r.end[1]));
    Some(match r.protractor {
        Some(q) => line.with_protractor(Point::new(q[0], q[1])),
        None => line,
    })
}

/// The active document's Ruler line, or the live draft while a Ruler drag is in progress.
pub(crate) fn live_ruler(app: &PhotocraftApp) -> Option<photocraft_doc::Ruler> {
    if app.ui.tool == Tool::Ruler
        && let Some(draft) = app.canvas_tools.analysis.ruler_draft
    {
        return draft.map(|l| photocraft_doc::Ruler { start: [l.start.x, l.start.y], end: [l.end.x, l.end.y], protractor: l.protractor.map(|p| [p.x, p.y]) });
    }
    app.session.active()?.doc.measurement.ruler
}

/// The tool of `Tool::{Ruler, ColorSampler, Count, Note}` for one pass.
pub(crate) fn tool<'a>(scope: &'a ToolScope<'a>, state: &'a mut AnalysisTools, host: CanvasHost) -> FamilyTool<'a> {
    let tool = scope.with_app(|app| app.ui.tool);
    let AnalysisTools { ruler, ruler_draft, scale, sampler, samplers, sampler_press, sampler_events, shift, count, note } = state;
    match tool {
        Tool::Ruler if scope.with_app(|app| scale_ruler_on(app, host)) => Box::new(scale.tool.pass(scale.line)),
        Tool::Ruler => {
            let line = ruler_draft.unwrap_or_else(|| scope.with_app(|app| ruler_line(app)));
            Box::new(CommandMoves(ruler.pass(line)))
        }
        // PLAN: with no document the old tool said "No document open" in the status line on a press; the host runs no
        // tool pass without a document, so the message has no caller here.
        Tool::ColorSampler => match scope.with_app(|app| samplers_of(app)) {
            Some((built, size)) => {
                *samplers = built;
                let samplers: &'a ColorSamplers = samplers;
                Box::new(SamplerTool { inner: sampler.pass(samplers, size), samplers, shift, pressed: sampler_press, events: sampler_events })
            }
            None => Box::new(NoTool),
        },
        Tool::Count => Box::new(CountPass { scope, state: count }),
        _ => {
            // `claims(&self)` has no app: the delete claim is read once here, for the pass.
            let deletable = scope.with_app(|app| super::note_alerts::deletable(app));
            Box::new(NotePass { scope, state: note, deletable })
        }
    }
}

/// A Color Sampler drag's start, for the Shift axis lock (#11730).
#[derive(Default)]
pub(crate) struct SamplerShift {
    /// Where the press of the running drag was, in document units.
    press: Option<[f64; 2]>,
    /// The point whose row or column the Shift drag keeps: the dragged sampler's own stored position, or for a new
    /// point the press.
    anchor: [f64; 2],
}

/// Where a Color Sampler drag at `p` puts its point. With Shift the drag keeps to its dominant axis, the larger of
/// its horizontal and vertical distance from `press`: the point keeps the `anchor`'s row or column. Equal distances
/// stay free, as without Shift.
fn shift_target(press: [f64; 2], anchor: [f64; 2], p: [f64; 2]) -> [f64; 2] {
    let (dx, dy) = ((p[0] - press[0]).abs(), (p[1] - press[1]).abs());
    if dx > dy {
        [p[0], anchor[1]]
    } else if dy > dx {
        [anchor[0], p[1]]
    } else {
        p
    }
}

/// The framework's Color Sampler pass with the reference application's modifiers.
///
/// ⌘ (Ctrl off the Mac, #11731): a plain ⌘ press on a point carries the point as a plain press does, and off a point
/// the press, the hover and the cursor are the temporary Move tool's (the layer moves). ⌘ with Alt or Shift is not
/// measured and stays the Move tool's, as the Eyedropper's ⌘ press does (#11749).
///
/// Shift (#11730): a drag with Shift reaches the pass at the point held to a horizontal or vertical line, for an
/// existing point and for a new one. Whether the drag ends on or off the document is decided by that constrained
/// point, the one the marker shows: a sideways Shift drag whose pointer drifts past the edge keeps the point on
/// its row inside the document, and a Shift drag whose constrained point is off the document removes the point
/// and places none, as without Shift (#23965).
///
/// A click on a point, or a drag that ends on the point's own pixel, is a Drag Color Sampler step too (#11728): the
/// framework's pass reports no event for it, so this one does.
struct SamplerTool<'a> {
    inner: ColorSamplerPass<'a>,
    samplers: &'a ColorSamplers,
    shift: &'a mut SamplerShift,
    pressed: &'a mut Option<usize>,
    events: &'a mut Vec<SamplerEvent>,
}

impl SamplerTool<'_> {
    /// Whether `mods` is the plain ⌘ that carries a point it lands on.
    fn command(mods: Mods) -> bool {
        mods == Mods::CMD
    }

    /// The point under the pointer of `cx`, within the tool's reach.
    fn point_under(&self, cx: &ToolContext<'_>) -> Option<usize> {
        let pointer = cx.pointer.as_ref()?;
        self.inner.hit(cx, pointer.pos)
    }

    /// `pointer` moved to the constrained point when Shift is held and a drag is running. The constraint
    /// applies off the document too: the release decides on or off by the constrained point, so what the
    /// marker showed during the drag is what lands (#23965).
    fn constrained(&self, pointer: &ToolPointer, cx: &ToolContext<'_>) -> ToolPointer {
        let (Some(press), true) = (self.shift.press, pointer.mods.shift) else { return *pointer };
        let (Some(space), Some(raw)) = (cx.space(), doc_at(cx, pointer.pos)) else { return *pointer };
        let to = shift_target(press, self.shift.anchor, raw);
        let mut moved = *pointer;
        // An equal-distance diagonal stays free, where the pointer is. A row or column goes to the centre of the pixel
        // it falls in: the stored point is a pixel's top-left corner (a whole number), which the screen round trip can
        // bring out just under itself, into the pixel before.
        if to != raw {
            let [x, y] = pixel_centre(to);
            moved.pos = space.view.to_screen(Point::new(x, y));
        }
        moved
    }
}

impl CanvasTool for SamplerTool<'_> {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        *self.pressed = None;
        let hit_index = self.inner.hit(cx, pointer.pos);
        // Off a point a ⌘ press is the Move stand-in's.
        if Self::command(pointer.mods) && hit_index.is_none() {
            self.shift.press = None;
            return ToolAction::Ignored;
        }
        let at = doc_at(cx, pointer.pos);
        let hit = hit_index.and_then(|i| self.samplers.points().get(i).copied());
        let action = self.inner.press(pointer, cx);
        self.shift.press = at.filter(|_| action == ToolAction::Claimed);
        self.shift.anchor = hit.or(at).unwrap_or_default();
        *self.pressed = hit_index.filter(|_| action == ToolAction::Claimed);
        action
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let pointer = self.constrained(pointer, cx);
        self.inner.drag(&pointer, cx);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let pointer = self.constrained(pointer, cx);
        self.shift.press = None;
        self.events.extend(self.inner.take_events());
        self.inner.release(&pointer, cx);
        let mut landed = self.inner.take_events();
        if let Some(index) = self.pressed.take()
            && landed.is_empty()
            && let Some(&point) = self.samplers.points().get(index)
        {
            landed.push(SamplerEvent::moved(index, point));
        }
        self.events.extend(landed);
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.shift.press = None;
        *self.pressed = None;
        self.inner.cancel(reason, cx);
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        self.inner.paint(draw, cx);
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        self.inner.cursor(cx)
    }

    /// ⌘ is the Move stand-in's but for a plain ⌘ press, which carries a point it lands on and hands any other to the
    /// stand-in (`Ignored`).
    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        button == PointerButton::Primary && (!mods.cmd || Self::command(mods))
    }

    /// Off a point a plain ⌘ press is the Move stand-in's, so hover and cursor are too.
    fn lends(&self, cx: &ToolContext<'_>) -> bool {
        Self::command(cx.mods) && self.point_under(cx).is_none()
    }

    fn autoscrolls(&self) -> bool {
        self.inner.autoscrolls()
    }

    fn command_form(&self) -> ToolPath {
        self.inner.command_form()
    }
}

/// The active document's Color Sampler points as the canvas shows them: a point a drag carries is on the pixel under
/// the pointer, before the release places it. Off the document a carried point stays where the document has it.
pub(crate) fn live_samplers(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    let Some(st) = app.session.active() else { return Vec::new() };
    let mut points = st.color_samplers.clone();
    let Some(carried) = app.canvas_tools.analysis.sampler.carried() else { return points };
    let [x, y] = pixel_centre(carried.at);
    if (0.0..f64::from(st.doc.size.width)).contains(&x) && (0.0..f64::from(st.doc.size.height)).contains(&y) {
        match carried.index {
            Some(index) => {
                if let Some(point) = points.get_mut(index) {
                    *point = [x, y];
                }
            }
            None => points.push([x, y]),
        }
    }
    points
}

/// The point the Color Sampler tool is carrying, as the marks draw it.
#[cfg(test)]
pub(super) fn carried_sampler(app: &PhotocraftApp) -> Option<[f64; 2]> {
    app.canvas_tools.analysis.sampler.carried().map(|c| c.at)
}

/// Whether the Ruler, Count or Note tool takes a press of `button` with `mods`: the primary button, except with ⌘
/// (Ctrl off the Mac) held, which is the Move stand-in's as with the painting tools and the Eyedropper (#12038). The
/// host then lends the press to the stand-in, so the drag moves the layer and the tool stays selected.
fn takes_without_command(button: PointerButton, mods: Mods) -> bool {
    button == PointerButton::Primary && !mods.cmd
}

/// The framework's Ruler pass with ⌘ left to the Move stand-in ([`takes_without_command`]); every other call is the
/// Ruler's own.
struct CommandMoves<'a>(RulerPass<'a>);

impl CanvasTool for CommandMoves<'_> {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.0.each_pass(cx);
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.0.press(pointer, cx)
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.0.drag(pointer, cx);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.0.release(pointer, cx);
    }

    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.0.hover(pointer, cx);
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.0.cancel(reason, cx);
    }

    fn claims(&self) -> ToolClaims {
        self.0.claims()
    }

    fn regions(&self) -> Vec<craft::ui::canvas::ToolRegion> {
        self.0.regions()
    }

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        self.0.key(key, cx)
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        self.0.paint(draw, cx);
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        self.0.cursor(cx)
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        takes_without_command(button, mods) && self.0.takes(button, mods)
    }

    fn autoscrolls(&self) -> bool {
        self.0.autoscrolls()
    }

    fn autoscrolls_on_hover(&self) -> bool {
        self.0.autoscrolls_on_hover()
    }

    fn view_only(&self) -> bool {
        self.0.view_only()
    }

    fn takes_every_move(&self) -> bool {
        self.0.takes_every_move()
    }

    fn access(&self, cx: &ToolContext<'_>) -> Option<craft::ui::canvas::ToolAccess> {
        self.0.access(cx)
    }

    fn command_form(&self) -> ToolPath {
        self.0.command_form()
    }
}

/// Turns the events the tools reported into engine commands, in order.
pub(crate) fn drain(app: &mut PhotocraftApp, state: &mut AnalysisTools, _response: &ToolHostResponse) {
    if app.ui.tool != Tool::Ruler {
        state.ruler_draft = None;
    }
    state.scale.drain(app);
    for event in state.ruler.take_events() {
        match event {
            // `RulerTool` does not store the running line between passes; keep the drag's proposal
            // here so subsequent frames can drag and paint it, and commit to the document once.
            EditEvent::Update { value, .. } => state.ruler_draft = Some(value),
            EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => {
                state.ruler_draft = None;
                set_ruler(app, after);
            }
            // Escape or a tool/document switch: the draft is never saved to the document during a drag, so
            // dropping it is all a cancel needs.
            EditEvent::Cancel { .. } => state.ruler_draft = None,
            _ => {}
        }
    }
    // The Eyedropper carries points through the framework's own pass (`sampler_pass`), whose events stay in the tool.
    let mut sampler_events = std::mem::take(&mut state.sampler_events);
    sampler_events.extend(state.sampler.take_events());
    for event in sampler_events {
        let result = match event {
            SamplerEvent::Add { at, .. } => {
                if app.session.active().is_some_and(|st| st.color_samplers.len() >= photocraft_engine::sampler_cmds::MAX_SAMPLERS) {
                    open_max_samplers_alert(app);
                    continue;
                }
                let r = app.run("view.colorSamplers.add", json!({"x": at[0], "y": at[1]}));
                if r.is_ok() {
                    reveal_samplers(app);
                    reveal_info_panel(app);
                }
                r
            }
            SamplerEvent::Move { index, to, .. } => app.run("view.colorSamplers.move", json!({"index": index, "x": to[0], "y": to[1]})),
            SamplerEvent::Remove { index, .. } => app.run("view.colorSamplers.delete", json!({"index": index})),
            _ => continue,
        };
        status_on_err(app, result);
    }
    if let Some(_toast) = state.sampler.take_error() {
        open_max_samplers_alert(app);
    }
    for event in std::mem::take(&mut state.count.events) {
        match event {
            CountEvent::Add { at } => {
                // A marker that stays invisible looks like the click did nothing, so adding one brings View > Show >
                // Count back. It is view state, not a history step.
                let result = app.run("count.add", json!({"x": at[0], "y": at[1]}));
                app.ui.view.show.count |= result.is_ok();
                status_on_err(app, result);
            }
            CountEvent::Move { group, index, to } => {
                let result = app.run("count.move", json!({"group": group, "index": index, "to": to}));
                status_on_err(app, result);
            }
            CountEvent::Remove { group, index } => {
                let result = app.run("count.remove", json!({"group": group, "index": index}));
                status_on_err(app, result);
            }
        }
    }
    for event in std::mem::take(&mut state.note.events) {
        match event {
            NoteEvent::Create { at } => {
                let result = create_note(app, at[0], at[1]);
                status_on_err(app, result);
            }
            NoteEvent::Select { index } => {
                super::select_note(app, Some(index));
                app.ui.analysis.restored_note = None;
                let _ = crate::panel_docking::show_panel(app, "notes", Some(true));
                show_note_options(app, index);
            }
            NoteEvent::Deselect { index } => {
                if super::selected_note(app) == Some(index) {
                    super::select_note(app, None);
                    app.ui.analysis.restore_note_defaults();
                }
            }
            NoteEvent::Move { index, to } => {
                let result = app.run("notes.set", json!({"index": index, "x": to[0], "y": to[1]}));
                status_on_err(app, result);
            }
            NoteEvent::AskDelete { index } => super::note_alerts::ask_delete_note(app, index),
        }
    }
}

/// The alert when the 11th Color Sampler is clicked (#11743).
#[cfg(test)]
pub const MAX_SAMPLERS_ALERT: &str = "Could not create a new sampler because the maximum number of samplers is 10.";

/// Open the alert dialog when the Color Sampler limit is reached (#11743); the Eyedropper's ⇧-click opens it too
/// (#11748).
pub(crate) fn open_max_samplers_alert(app: &mut PhotocraftApp) {
    app.ui.status.clear();
    app.ui.status_error = false;
    let message = crate::i18n::fmt(
        tl!("Could not create a new sampler because the maximum number of samplers is {max}."),
        &[("max", &photocraft_engine::sampler_cmds::MAX_SAMPLERS.to_string())],
    );
    let _ = crate::dialogs::alerts::alert(app, message);
}

/// Shows the active document's sampler marks and Info rows after a click placed a sampler: a new point with no marker
/// or Info row looks like the click did nothing. View › Extras and what else it hides stay off (#33281).
pub(crate) fn reveal_samplers(app: &mut PhotocraftApp) {
    app.ui.analysis.hide_color_samplers = false;
    if !app.ui.view.extras
        && let Some(st) = app.session.active()
    {
        app.ui.analysis.samplers_over_extras.insert(st.opening);
    }
}

/// Whether the canvas draws the active document's sampler marks: the Info panel's Color Samplers is on, and View ›
/// Extras is too unless a sampler was placed after Extras went off.
pub(crate) fn sampler_marks_visible(app: &PhotocraftApp) -> bool {
    let analysis = &app.ui.analysis;
    let over_extras = || app.session.active().is_some_and(|st| analysis.samplers_over_extras.contains(&st.opening));
    !analysis.hide_color_samplers && (app.ui.view.extras || over_extras())
}

/// Open the closed Info panel when a Color Sampler point is placed (#11745).
pub(crate) fn reveal_info_panel(app: &mut PhotocraftApp) {
    if !crate::panel_docking::is_checked(app, "info") {
        let _ = crate::panel_docking::show_panel(app, "info", Some(true));
    }
}

/// Stores the Ruler line in the document: `None` clears it.
fn set_ruler(app: &mut PhotocraftApp, line: Option<RulerLine>) {
    let params = match line {
        Some(l) => json!({"start": [l.start.x, l.start.y], "end": [l.end.x, l.end.y], "protractor": l.protractor.map(|p| [p.x, p.y])}),
        None => json!({"clear": true}),
    };
    let result = app.run("image.analysis.rulerTool", params);
    status_on_err(app, result);
}

/// The document point under screen point `pos`.
fn doc_at(cx: &ToolContext<'_>, pos: Pos2) -> Option<[f64; 2]> {
    let p = cx.space()?.view.to_doc(pos);
    (p.x.is_finite() && p.y.is_finite()).then_some([p.x, p.y])
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The centre of the document pixel that holds `at`, where the Count tool puts a marker (#11761).
fn pixel_centre(at: [f64; 2]) -> [f64; 2] {
    [at[0].floor() + 0.5, at[1].floor() + 0.5]
}

/// The ruler line, the sampler marks, the count markers and the note cards over the document, in the canvas body over
/// `rect`. The marks show with every tool; the line with its handles only with the Ruler. View › Extras off hides the
/// line (View › Show has no Ruler entry, #11987) and the sampler marks
/// ([`sampler_marks_visible`]), whose points and Info readouts stay (#11741). The sampler marks are drawn only on
/// canvases that show the active document.
pub(crate) fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui, rect: Rect, host: CanvasHost) {
    let scale = scale_ruler_on(app, host);
    let view = &app.ui.view;
    let (show_count, show_notes, extras) = (view.shows(view.show.count), view.shows(view.show.notes), view.extras);
    let line =
        if app.ui.tool == Tool::Ruler { app.canvas_tools.analysis.ruler_draft.unwrap_or_else(|| ruler_line(app)) } else { ruler_line(app) }.filter(|_| extras);
    // The marks are the active document's: a canvas showing another document draws none.
    let samplers =
        if app.session.active_index() == Some(host.idx) && sampler_marks_visible(app) { samplers_of(app).map(|(samplers, _)| samplers) } else { None };
    let groups: Vec<CountGroupMarks> = if show_count {
        app.session.active().map_or_else(Vec::new, |d| {
            d.doc
                .measurement
                .count_groups
                .iter()
                .filter(|g| g.visible)
                .map(|g| CountGroupMarks {
                    color: color32(g.color.to_rgb()),
                    radius: 1.0 + g.marker_size as f32,
                    label_size: g.label_size as f32,
                    points: g.points.clone(),
                })
                .collect()
        })
    } else {
        Vec::new()
    };
    let cards: Vec<NoteCard> = if show_notes {
        app.session.active().map_or_else(Vec::new, |d| d.doc.notes.iter().map(|n| NoteCard { at: n.position, color: color32(n.color.to_rgb()) }).collect())
    } else {
        Vec::new()
    };
    let selected = super::selected_note(app);
    let tools = &mut app.canvas_tools.analysis;
    if scale {
        let scale = &mut tools.scale;
        scale.tool.pass(scale.line.filter(|_| extras)).show_line(ui, rect);
    } else if app.ui.tool == Tool::Ruler {
        tools.ruler.pass(line).show_line(ui, rect);
    } else if let Some(line) = line {
        // The line and its arm stay drawn under every tool (#11987); only the Ruler tool has handles on them.
        craft::draw::ui::show_ruler(ui, rect, line);
    }
    if let Some(samplers) = &samplers {
        let mut marks = ColorSamplerMarks::new(tl!("Color samplers"), samplers);
        if let Some(carried) = tools.sampler.carried() {
            marks = marks.carried(carried);
        }
        marks.show_at(ui, rect);
    }
    if show_count {
        CountMarks::new(tl!("Count markers"), groups).show_at(ui, rect);
    }
    if show_notes {
        let mut note_cards = NoteCards::new(tl!("Notes"), cards);
        if let Some(selected) = selected {
            note_cards = note_cards.selected(selected);
        }
        note_cards.show_at(ui, rect);
    }
}

fn color32(c: [f32; 3]) -> Color32 {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
    Color32::from_rgb(byte(c[0]), byte(c[1]), byte(c[2]))
}

// ------------------------------------------------------------------ Count

/// What the Count tool asks of the document.
#[derive(Clone, Copy, Debug, PartialEq)]
enum CountEvent {
    Add { at: [f64; 2] },
    Move { group: usize, index: usize, to: [f64; 2] },
    Remove { group: usize, index: usize },
}

/// What a held press of the Count tool does at its release.
#[derive(Clone, Copy, Debug, PartialEq)]
enum CountHeld {
    /// Adds a marker on the release pixel (#33359).
    Add,
    /// Moves the marker, which was at `from` at the press, to the release pixel.
    Move { group: usize, index: usize, from: [f64; 2] },
}

/// The Count tool's state: what the held press does and the events not yet drained.
#[derive(Debug, Default)]
pub(crate) struct CountTool {
    held: Option<CountHeld>,
    events: Vec<CountEvent>,
}

/// The visible marker nearest `at` within `tol` document units: (group, index). The press and the cursor both ask, so
/// the cursor never says "move" where a press adds a marker (#11773).
pub(super) fn count_marker_at(app: &PhotocraftApp, at: [f64; 2], tol: f64) -> Option<(usize, usize)> {
    let d = &app.session.active()?.doc;
    let mut best: Option<(f64, usize, usize)> = None;
    for (gi, g) in d.measurement.count_groups.iter().enumerate().filter(|(_, g)| g.visible) {
        for (pi, q) in g.points.iter().enumerate() {
            let dd = dist(*q, at);
            if dd <= tol && best.is_none_or(|b| dd < b.0) {
                best = Some((dd, gi, pi));
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

/// The Count tool for one pass.
struct CountPass<'a> {
    scope: &'a ToolScope<'a>,
    state: &'a mut CountTool,
}

impl CountPass<'_> {
    /// The marker under screen point `pos`, within the pointer's reach.
    fn hit(scope: &ToolScope<'_>, cx: &ToolContext<'_>, pos: Pos2) -> Option<(usize, usize)> {
        let space = cx.space()?;
        let at = doc_at(cx, pos)?;
        scope.with_app(|app| count_marker_at(app, at, space.view.doc_len(cx.reach())))
    }
}

impl CanvasTool for CountPass<'_> {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        if doc_at(cx, pointer.pos).is_none() {
            return ToolAction::Ignored;
        }
        match Self::hit(self.scope, cx, pointer.pos) {
            Some((group, index)) if pointer.mods.alt => {
                self.state.events.push(CountEvent::Remove { group, index });
                ToolAction::Done
            }
            Some((group, index)) => {
                let marker =
                    self.scope.with_app(|app| app.session.active().and_then(|st| st.doc.measurement.count_groups.get(group)?.points.get(index).copied()));
                let Some(marker) = marker else { return ToolAction::Ignored };
                self.state.held = Some(CountHeld::Move { group, index, from: marker });
                ToolAction::Claimed
            }
            None if pointer.mods.alt => ToolAction::Done,
            None => {
                self.state.held = Some(CountHeld::Add);
                ToolAction::Claimed
            }
        }
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let (Some(held), Some(to)) = (self.state.held.take(), doc_at(cx, pointer.pos).map(pixel_centre)) else { return };
        match held {
            CountHeld::Add => self.state.events.push(CountEvent::Add { at: to }),
            // A plain click on a marker re-centres it on the clicked pixel too; a marker already there moves nothing.
            CountHeld::Move { group, index, from } if to != from => self.state.events.push(CountEvent::Move { group, index, to }),
            CountHeld::Move { .. } => {}
        }
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {
        self.state.held = None;
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        // A held add stays one, whatever marker or modifier it meets on the way, while the host runs its gesture. A press
        // left behind by a tool switch (no release or cancel reaches this pass) no longer shows the badge.
        if self.state.held == Some(CountHeld::Add) && cx.gesture_id().is_some() {
            return PaintedCursor::badged(CursorIcon::Default, CursorBadge::Count(CountMark::Add)).into();
        }
        let hit = cx.pointer.as_ref().and_then(|p| Self::hit(self.scope, cx, p.pos));
        match (hit, cx.mods.alt) {
            (Some(_), true) => PaintedCursor::badged(CursorIcon::Default, CursorBadge::Count(CountMark::Delete)).into(),
            (Some(_), false) => PaintedCursor::badged(CursorIcon::Default, CursorBadge::Count(CountMark::Move)).into(),
            (None, false) => PaintedCursor::badged(CursorIcon::Default, CursorBadge::Count(CountMark::Add)).into(),
            (None, true) => Cursor::System(CursorIcon::Default),
        }
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        takes_without_command(button, mods)
    }

    fn autoscrolls(&self) -> bool {
        false
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the count.add command")
    }
}

// ------------------------------------------------------------------ Note

/// What the Note tool asks of the document.
#[derive(Clone, Copy, Debug, PartialEq)]
enum NoteEvent {
    Deselect { index: usize },
    Create { at: [f64; 2] },
    Select { index: usize },
    Move { index: usize, to: [f64; 2] },
    AskDelete { index: usize },
}

/// The Note tool's state: the note a drag holds and the events not yet drained.
#[derive(Debug, Default)]
pub(crate) struct NoteTool {
    /// The pressed note, grab offset and whether a click can deselect it.
    moving: Option<(usize, [f64; 2], bool)>,
    /// Where the held press went down, on screen.
    origin: egui::Pos2,
    /// The held press went past the click distance at some sample. The host calls `drag` for moves inside that distance
    /// too, so the distance is checked here, whatever the duration.
    dragged: bool,
    events: Vec<NoteEvent>,
}

/// The Note tool for one pass.
struct NotePass<'a> {
    scope: &'a ToolScope<'a>,
    state: &'a mut NoteTool,
    /// The note a Delete would ask about, read once for the pass.
    deletable: Option<usize>,
}

impl CanvasTool for NotePass<'_> {
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        let (Some(at), Some(space)) = (doc_at(cx, pointer.pos), cx.space()) else { return ToolAction::Ignored };
        // The hit test runs in screen space, on the icon as `NoteCards` draws it: flipped, rotated or stretched views
        // keep it a screen square at the note's screen position (#11794).
        let view = &space.view;
        let hit = self.scope.with_app(|app| {
            let notes = &app.session.active()?.doc.notes;
            let i = note_at(notes.iter().map(|n| view.to_screen(Point::new(n.position[0], n.position[1]))), pointer.pos)?;
            let toggle = pointer.mods == Mods::NONE && super::selected_note(app) == Some(i) && crate::panel_docking::is_front(app, "notes");
            Some((i, [at[0] - notes[i].position[0], at[1] - notes[i].position[1]], toggle))
        });
        match hit {
            Some((index, offset, toggle)) => {
                if !toggle {
                    self.state.events.push(NoteEvent::Select { index });
                }
                self.state.moving = Some((index, offset, toggle));
                self.state.origin = pointer.pos;
                self.state.dragged = false;
                ToolAction::Claimed
            }
            None => {
                self.state.events.push(NoteEvent::Create { at });
                ToolAction::Done
            }
        }
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if pointer.pos.distance(self.state.origin) > cx.slop {
            self.state.dragged = true;
        }
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        let Some((index, offset, toggle)) = self.state.moving.take() else { return };
        let dragged = std::mem::take(&mut self.state.dragged);
        let Some(at) = doc_at(cx, pointer.pos) else { return };
        let to = [(at[0] - offset[0]).round(), (at[1] - offset[1]).round()];
        // A press and release on one spot moves nothing.
        let from = self.scope.with_app(|app| app.session.active().and_then(|d| d.doc.notes.get(index)).map(|n| n.position));
        if from.is_some_and(|from| dist(from, to) >= 1.0) {
            self.state.events.push(NoteEvent::Move { index, to });
        } else if toggle && from.is_some() && pointer.mods == Mods::NONE && !dragged {
            // A drag that returns to its starting point is a release here, but never a click; a press held still
            // for any length of time is one.
            self.state.events.push(NoteEvent::Deselect { index });
        }
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {
        self.state.moving = None;
        self.state.dragged = false;
    }

    fn claims(&self) -> ToolClaims {
        if self.deletable.is_some() { ToolClaims::NONE.deletes() } else { ToolClaims::NONE }
    }

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        match (key, self.deletable) {
            (ToolKey::Delete { .. }, Some(index)) => {
                self.state.events.push(NoteEvent::AskDelete { index });
                true
            }
            _ => false,
        }
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    /// The note sheet (#11794); the plain crosshair with Precise Other Cursors or Caps Lock (not measured).
    fn cursor(&self, cx: &ToolContext<'_>) -> Cursor {
        if cx.precise() { Cursor::Painted(PaintedCursor::Crosshair) } else { Cursor::Painted(PaintedCursor::strokes(note_sheet_strokes())) }
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        takes_without_command(button, mods)
    }

    fn autoscrolls(&self) -> bool {
        false
    }

    /// While a press may still deselect as a click, every move counts: a drag past the click distance and back within
    /// one pass must not read as a click.
    fn takes_every_move(&self) -> bool {
        self.state.moving.is_some_and(|(_, _, toggle)| toggle)
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the notes.add command")
    }
}

/// The side of a note's icon in screen points (#11794): the reference draws it about 20 × 20 at every zoom, its top
/// left on the note's position.
pub(crate) const NOTE_ICON: f32 = 20.0;

/// The icon of a note whose position shows at `top_left` on screen.
pub(crate) fn note_icon_rect(top_left: Pos2) -> Rect {
    Rect::from_min_size(top_left, Vec2::splat(NOTE_ICON))
}

/// The topmost note whose icon, its top left at the note's screen position (`icons`, in note order), holds the screen
/// point `at`, edges included, so a press anywhere on the drawn icon picks it (#11794).
pub(crate) fn note_at(icons: impl Iterator<Item = Pos2>, at: Pos2) -> Option<usize> {
    icons.enumerate().filter(|(_, p)| note_icon_rect(*p).contains(at)).map(|(i, _)| i).last()
}

/// The Note tool's pointer (#11794): a note sheet with its top-right corner folded and three text lines, in points
/// right of and below the hotspot on its top-left corner, where a click puts the new note's icon. Our own drawing.
pub(crate) fn note_sheet_strokes() -> Vec<Vec<Pos2>> {
    let (w, h, fold) = (12.0, 15.0, 4.0);
    let p = Pos2::new;
    let mut strokes = vec![vec![p(0.0, 0.0), p(w - fold, 0.0), p(w, fold), p(w, h), p(0.0, h)], vec![p(w - fold, 0.0), p(w - fold, fold), p(w, fold)]];
    strokes.extend([6.5, 9.5, 12.5].map(|y| vec![p(2.5, y), p(w - 2.5, y)]));
    strokes
}

// ------------------------------------------------------------------ paint

/// The width a marker's number is laid out in, wide enough for any count at the largest Label Size.
const NUMBER_ROOM: f32 = 1000.0;

/// One visible count group's marks.
struct CountGroupMarks {
    color: Color32,
    radius: f32,
    /// The numbers' font size in screen points: the group's Label Size.
    label_size: f32,
    points: Vec<[f64; 2]>,
}

/// The note cards' style: the ink and halo of their lines and pencil.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub(crate) struct OverlayStyle {
    #[style(metrics)]
    metrics: Metrics,
    ink: StyleColor,
    halo: StyleColor,
}

fn overlay_style(cx: &StyleCx<'_>) -> OverlayStyle {
    let tokens = cx.tokens;
    OverlayStyle { metrics: Metrics::new(), ink: cx.color(tokens.color.overlay.stroke), halo: cx.color(tokens.color.overlay.halo) }
}

/// The count markers' style: empty, since a marker paints only in its group's colour.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub(crate) struct CountMarksStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// The count markers of the visible groups, numbered in each group, the numbers in the group's colour at its Label Size. Paint only.
#[derive(craft::ui::contract::Component, craft::ui::contract::Props)]
#[component(canvas_control)]
pub(crate) struct CountMarks {
    #[common]
    common: Common,
    groups: Vec<CountGroupMarks>,
}

impl CountMarks {
    fn new(label: impl Into<Label>, groups: Vec<CountGroupMarks>) -> Self {
        CountMarks { common: Common::new(), groups }.label(label)
    }
}

impl Component for CountMarks {
    const ROLE: Role = Role::GRAPHICS_OBJECT;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = CountMarksStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: CountMarksStyleKey) -> CountMarksStyle {
        CountMarksStyle { metrics: Metrics::new() }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let draw = ui.draw();
        for group in &self.groups {
            for (i, p) in group.points.iter().enumerate() {
                let at = space.view.to_screen(Point::new(p[0], p[1]));
                draw.data_fill(&PaintShape::Circle(at, group.radius), DataColor::new(group.color));
                let number = (i + 1).to_string();
                let anchor = at + vec2(2.0 + group.radius, -1.0);
                // In the group's colour like its dot, with nothing drawn behind it (#33322).
                let runs = [DocRun::new(number.as_str(), FontRef::proportional(), group.label_size, DataColor::new(group.color))];
                let text = DocText::new(&runs);
                let height = cx.layout_doc(&text).size().y;
                draw.doc(Rect::from_min_size(anchor - vec2(0.0, height), vec2(NUMBER_ROOM, height)), &text);
            }
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// One note's icon.
struct NoteCard {
    at: [f64; 2],
    color: Color32,
}

/// The note icons, the one the Notes panel shows with text lines and a pencil. Paint only.
#[derive(craft::ui::contract::Component, craft::ui::contract::Props)]
#[component(canvas_control)]
pub(crate) struct NoteCards {
    #[common]
    common: Common,
    cards: Vec<NoteCard>,
    /// The note shown in the Notes panel.
    #[prop]
    selected: Option<usize>,
}

impl NoteCards {
    fn new(label: impl Into<Label>, cards: Vec<NoteCard>) -> Self {
        NoteCards { common: Common::new(), cards, selected: None }.label(label)
    }
}

impl Component for NoteCards {
    const ROLE: Role = Role::GRAPHICS_OBJECT;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = OverlayStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, _: NoteCardsStyleKey) -> OverlayStyle {
        overlay_style(cx)
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let draw = ui.draw();
        let style = &cx.style;
        // A sheet in the note colour with a drop shadow and its bottom-right corner folded over (#11794). The open
        // note's icon also shows text lines and a pencil, as the reference's does. Our own drawing; the shadow's offset
        // and the pencil's exact shape were not measured.
        let fold = 6.0;
        let sheet =
            |r: Rect| vec![r.left_top(), r.right_top(), Pos2::new(r.right(), r.bottom() - fold), Pos2::new(r.right() - fold, r.bottom()), r.left_bottom()];
        for (i, card) in self.cards.iter().enumerate() {
            let r = note_icon_rect(space.view.to_screen(Point::new(card.at[0], card.at[1])));
            draw.data_fill(&PaintShape::Polygon(sheet(r.translate(vec2(1.0, 2.0)))), DataColor::new(Color32::from_black_alpha(70)));
            draw.data_fill(&PaintShape::Polygon(sheet(r)), DataColor::new(card.color));
            draw.stroke(&PaintShape::Polygon(sheet(r)), StrokeWidth::Hairline, style.halo);
            let shade = |c: u8| (u16::from(c) * 3 / 4) as u8;
            let flap = vec![Pos2::new(r.right() - fold, r.bottom()), Pos2::new(r.right() - fold, r.bottom() - fold), Pos2::new(r.right(), r.bottom() - fold)];
            draw.data_fill(
                &PaintShape::Polygon(flap.clone()),
                DataColor::new(Color32::from_rgb(shade(card.color.r()), shade(card.color.g()), shade(card.color.b()))),
            );
            draw.stroke(&PaintShape::Polygon(flap), StrokeWidth::Hairline, style.halo);
            if self.selected == Some(i) {
                for (k, len) in [9.0, 7.0, 5.0].into_iter().enumerate() {
                    let y = r.top() + 6.0 + 3.5 * k as f32;
                    draw.stroke(&PaintShape::Path(vec![Pos2::new(r.left() + 4.0, y), Pos2::new(r.left() + 4.0 + len, y)]), StrokeWidth::Hairline, style.halo);
                }
                // The pencil: its point inside the sheet, its end past the top-right corner.
                let d = std::f32::consts::FRAC_1_SQRT_2;
                let (along, side) = (vec2(d, -d), vec2(d, d) * 2.0);
                let tip = r.left_top() + vec2(9.0, 14.0);
                let (wood, end) = (tip + along * 4.5, tip + along * 20.0);
                let pencil = PaintShape::Polygon(vec![tip, wood - side, end - side, end + side, wood + side]);
                draw.fill(&pencil, style.halo);
                draw.stroke(&pencil, StrokeWidth::Hairline, style.ink);
            }
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.role(Role::None);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[cfg(test)]
#[path = "note_icon_cursor_tests.rs"]
mod note_icon_cursor_tests;

#[cfg(test)]
#[path = "../note_click_deselect_tests.rs"]
mod note_click_deselect_tests;
#[cfg(test)]
#[path = "scale_ruler_while_open_tests.rs"]
mod scale_ruler_while_open_tests;
