//! The live gradient overlay: `GradientOverlay` over the selected Gradient Fill layer while the Gradient tool is in
//! live mode. A drag of a handle, stop or midpoint proposes a fill for the picture of the same pass; its release (and
//! a click beside the line that adds a stop, or a key) runs one `gradient.fill.set`, which names its gesture for the History state.
//!
//! The selected stop is shared with the Properties ramp ([`shared_selection`]): a click on the canvas selects the same
//! stop there, and the other way round.
//!
//! With the gradient fill task bar's opacity stop toggle on (`gradient_opacity_stops`, #19546) the line shows and edits
//! the opacity stops instead ([`opacity_view`]): each is drawn as a grey disc, black for 100 % and white for 0 %, as the
//! bar's stop circle shows it, and a move, an added stop or a removed one edits the opacity stops.

use std::collections::HashMap;

use craft::behavior::kurbo::Point;
use craft::behavior::{CursorIcon, CursorPriority, EditEvent, GesturePhase, Mixed, PaintedCursor, PointerGlyph};
use craft::color_ui::gradient::{StopRows, StopRules};
use craft::color_ui::ui::gradient::{ColorStop, GradientStops, OpacityStop, StopRef, StopRow};
use craft::draw::ui::gradient::{GradientLine, GradientLineDraw, GradientOverlay, GradientStyle as OverlayStyle, LineGradient, LinePart};
use craft::theme::Srgba;
use craft::ui::canvas::canvas_space;
use craft::ui::contract::{Bind, Show as _};
use craft::ui::runtime::cursor;
use craft::ui::runtime::env::Env;
use egui::{Pos2, Rect, Ui};
use photocraft_doc::{DocId, Fill, GradientStyle, Layer, LayerContent, LayerId};
use photocraft_engine::gradient_fill_cmds as cmds;
use serde_json::{Value, json};

use super::{active_gradient, edit_canvas_stop_color, edited_fill, live_mode, stops};
use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::state::Tool;

#[derive(Clone, Copy, Debug)]
struct SharedSelection {
    stop: Option<StopRef>,
    color_count: usize,
    opacity_count: usize,
    position: Option<f32>,
    revision: u64,
}

#[derive(Clone, Default)]
struct SharedSelections(HashMap<(DocId, LayerId), SharedSelection>);

const SHARED_SELECTIONS_ID: &str = "photocraft.gradient.shared-selections";

fn shared_selections_id() -> egui::Id {
    egui::Id::unique(SHARED_SELECTIONS_ID)
}

/// Drops selection entries for closed documents or removed layers. The remaining state lives only as long as this app's
/// egui context.
pub(crate) fn prune_shared_selections(app: &PhotocraftApp) {
    let ctx = app.ctx().clone();
    let documents = app.session.documents();
    ctx.data_mut(|data| {
        let key = egui::util::id_type_map::RawKey::new::<SharedSelections>(shared_selections_id());
        if let Some(selections) = data.get_temp_raw_mut(key).and_then(|value| value.downcast_mut::<SharedSelections>()) {
            selections.0.retain(|(document, layer), _| documents.iter().any(|state| state.doc.id == *document && state.doc.layer(*layer).is_some()));
        }
    });
}

/// The stop selected for `layer` in `document` on the canvas and in Properties, if any.
#[cfg(test)]
pub(crate) fn shared_selection(ctx: &egui::Context, document: DocId, layer: LayerId) -> Option<StopRef> {
    ctx.data(|data| data.get_temp::<SharedSelections>(shared_selections_id()))
        .and_then(|selections| selections.0.get(&(document, layer)).and_then(|selection| selection.stop))
}

/// The stop selected for `layer` of the active document, if any.
#[cfg(test)]
pub(crate) fn selected_stop(app: &PhotocraftApp, layer: LayerId) -> Option<StopRef> {
    shared_selection(app.ctx(), app.session.active()?.doc.id, layer)
}

/// The shared stop for `layer` as long as it is still one of `stops`: undo, redo or another edit of the fill can
/// remove the stop the index named, and the editors would then show or edit nothing, or a stop that took its place.
pub(super) fn held_selection(ctx: &egui::Context, document: DocId, layer: LayerId, stops: &GradientStops, revision: u64) -> Option<StopRef> {
    ctx.data_mut(|data| {
        let selections = data.get_temp_mut_or_default::<SharedSelections>(shared_selections_id());
        let selection = selections.0.get_mut(&(document, layer))?;
        let Some(stop) = still_held(selection, stops, revision) else {
            *selection = empty_selection(stops, revision);
            return None;
        };
        selection.revision = revision;
        selection.position = marker_position(stop, stops);
        Some(stop)
    })
}

/// [`held_selection`] without dropping a selection that no longer holds: for readers that look at the committed fill
/// while an editor may be previewing another (the task bar, an Alt press on the image).
pub(crate) fn peek_selection(ctx: &egui::Context, document: DocId, layer: LayerId, stops: &GradientStops, revision: u64) -> Option<StopRef> {
    ctx.data(|data| data.get_temp::<SharedSelections>(shared_selections_id()))
        .and_then(|selections| selections.0.get(&(document, layer)).and_then(|selection| still_held(selection, stops, revision)))
}

/// The stop `selection` names while it is still one of `stops` at `revision`.
fn still_held(selection: &SharedSelection, stops: &GradientStops, revision: u64) -> Option<StopRef> {
    let colours = stops.color.len();
    // An empty opacity row is drawn as its two end stops.
    let opacities = stops.opacity.len().max(2);
    if selection.color_count != colours || selection.opacity_count != stops.opacity.len() {
        return None;
    }
    let stop = selection.stop.filter(|sel| match *sel {
        StopRef::Color(i) => i < colours,
        StopRef::Opacity(i) => i < opacities,
        StopRef::Midpoint(row, i) => i + 1 < if row == StopRow::Opacity { opacities } else { colours },
        _ => true,
    })?;
    // A non-structural edit such as recolouring keeps the marker's location, so its shared selection survives.
    // If history changes the selected marker's location or row counts, the same index may now name another stop.
    (selection.revision == revision || selection.position == marker_position(stop, stops)).then_some(stop)
}

/// The stop shared for `layer` of the active document, read against the stops it holds now without dropping it.
pub(crate) fn current_selection(app: &PhotocraftApp, layer: LayerId) -> Option<StopRef> {
    let st = app.session.active()?;
    let fill = st.doc.layer(layer).and_then(fill_of)?;
    peek_selection(app.ctx(), st.doc.id, layer, &stops::of_fill(fill), st.revision)
}

/// Keeps `selection` as the stop shared for `layer` of the active document, made on the stops it holds now: what an
/// editor that shares the selection leaves after its own edit of the fill (a task bar change, a commit).
pub(crate) fn keep_selection(app: &PhotocraftApp, layer: LayerId, selection: Option<StopRef>) {
    let Some(st) = app.session.active() else { return };
    if let Some(fill) = st.doc.layer(layer).and_then(fill_of) {
        set_shared_selection(app.ctx(), st.doc.id, layer, selection, &stops::of_fill(fill), st.revision);
    }
}

/// Selects the last colour stop of the fill layer a drag on the canvas just made, the one at 100 % in most gradients, as
/// the reference application does (#27169). With Reverse on (not measured) it is the same stop, drawn towards the start of
/// the line. With the opacity stops shown (not measured) nothing is selected.
pub(super) fn select_end_stop(app: &PhotocraftApp, layer: LayerId) {
    if app.ui.gradient_opacity_stops {
        return;
    }
    let last = app.session.active().and_then(|state| state.doc.layer(layer)).and_then(fill_of).and_then(|fill| stops::of_fill(fill).color.len().checked_sub(1));
    if let Some(last) = last {
        keep_selection(app, layer, Some(StopRef::Color(last)));
    }
}

/// Keeps `selection` as the stop shared for `document`/`layer` (or none), bound to the exact stop counts and revision
/// that produced it.
pub(crate) fn set_shared_selection(ctx: &egui::Context, document: DocId, layer: LayerId, selection: Option<StopRef>, stops: &GradientStops, revision: u64) {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<SharedSelections>(shared_selections_id()).0.insert(
            (document, layer),
            SharedSelection {
                stop: selection,
                color_count: stops.color.len(),
                opacity_count: stops.opacity.len(),
                position: selection.and_then(|stop| marker_position(stop, stops)),
                revision,
            },
        );
    });
}

fn marker_position(stop: StopRef, stops: &GradientStops) -> Option<f32> {
    match stop {
        StopRef::Color(i) => stops.color.get(i).map(|stop| stop.location),
        StopRef::Opacity(i) => stops.opacity_stops().get(i).map(|stop| stop.location),
        StopRef::Midpoint(StopRow::Color, i) => {
            let stops = &stops.color;
            let left = stops.get(i)?;
            let right = stops.get(i + 1)?;
            Some(left.location + (right.location - left.location) * left.midpoint)
        }
        StopRef::Midpoint(StopRow::Opacity, i) => {
            let stops = stops.opacity_stops();
            let left = stops.get(i)?;
            let right = stops.get(i + 1)?;
            Some(left.location + (right.location - left.location) * left.midpoint)
        }
        _ => None,
    }
}

fn empty_selection(stops: &GradientStops, revision: u64) -> SharedSelection {
    SharedSelection { stop: None, color_count: stops.color.len(), opacity_count: stops.opacity.len(), position: None, revision }
}

/// Removing a marker can leave its old index in range but make it name a different stop.
pub(super) fn removed_stop(before: &GradientStops, after: &GradientStops) -> bool {
    after.color.len() < before.color.len() || after.opacity.len() < before.opacity.len()
}

/// A selected colour stop of the live gradient that an Alt press on the image samples into (#17501): the stop the
/// canvas and the Properties ramp share ([`held_selection`]), with the fill it belongs to, so a release after the
/// layer, the document or the ramp changed edits nothing.
#[derive(Clone)]
pub(super) struct SampleTarget {
    pub document: u64,
    pub layer: LayerId,
    /// Invalidates a gesture even when layer selection returns to the same layer before release.
    pub layer_changes: u64,
    pub fill: Fill,
    pub index: usize,
}

/// The selected colour stop of the live canvas, validated against the current document and fill. The opacity stops'
/// line (#19546) shows no colour stop to sample into: Alt keeps the foreground Eyedropper there (not measured).
pub(super) fn sample_target(app: &PhotocraftApp) -> Option<SampleTarget> {
    if !live_mode(app) || app.dialog_open() || app.ui.transform.is_some() || app.ui.gradient_opacity_stops {
        return None;
    }
    let (layer, ..) = active_gradient(app)?;
    let fill = fill_of(&layer)?;
    let StopRef::Color(index) = current_selection(app, layer.id)? else { return None };
    let document = app.session.active()?.doc.id;
    Some(SampleTarget { document: document.0, layer: layer.id, layer_changes: app.session.active_layer_changes(), fill: fill.clone(), index })
}

/// The overlay's style for a document fill style: Radial and Angle share the circle the overlay draws.
fn style_of(style: GradientStyle) -> OverlayStyle {
    match style {
        GradientStyle::Linear | GradientStyle::ShapeBurst => OverlayStyle::Linear,
        GradientStyle::Radial => OverlayStyle::Radial,
        GradientStyle::Angle => OverlayStyle::Angle,
        GradientStyle::Reflected => OverlayStyle::Reflected,
        GradientStyle::Diamond => OverlayStyle::Diamond,
    }
}

/// The grey an opacity stop of `opacity` (0..=1) shows as: black for opaque, white for clear.
pub(crate) fn opacity_grey(opacity: f32) -> Srgba {
    let grey = 1.0 - opacity.clamp(0.0, 1.0);
    Srgba::rgb(grey, grey, grey)
}

/// `value` as the line shows it while opacity stops are edited: its opacity stops (the two opaque ends an opaque
/// gradient stands for) as the colour stops, each in its [`opacity_grey`]. Untagged: the sampler reads tags 1 and 2 as
/// the foreground and background colours, which would give a stop added on the line their opacity.
fn opacity_view(value: &LineGradient) -> LineGradient {
    let color = value.stops.opacity_stops().iter().map(|s| ColorStop::new(s.location, opacity_grey(s.opacity))).collect();
    let mut view = LineGradient::new(value.line, GradientStops::new(color));
    view.aspect_ratio = value.aspect_ratio;
    view
}

/// The gradient an edit of [`opacity_view`] stands for: `value`'s colour stops, the line and opacity stops of `shown`.
fn from_opacity_view(value: &LineGradient, shown: &LineGradient) -> LineGradient {
    let opacity = shown.stops.color.iter().map(|s| OpacityStop::new(s.location, 1.0 - s.color.r.clamp(0.0, 1.0))).collect();
    let mut edited = LineGradient::new(shown.line, GradientStops::with_opacity(value.stops.color.clone(), opacity));
    edited.aspect_ratio = shown.aspect_ratio;
    edited
}

/// The shared selection as [`opacity_view`] names it: an opacity stop is its colour stop there, any other none.
fn to_view_selection(selection: Option<StopRef>) -> Option<StopRef> {
    match selection? {
        StopRef::Opacity(i) => Some(StopRef::Color(i)),
        _ => None,
    }
}

/// A selection made in [`opacity_view`] as the shared selection names it.
fn from_view_selection(selection: Option<StopRef>) -> Option<StopRef> {
    match selection? {
        StopRef::Color(i) => Some(StopRef::Opacity(i)),
        _ => None,
    }
}

fn point(p: [f32; 2]) -> Point {
    Point::new(f64::from(p[0]), f64::from(p[1]))
}

/// `gradient.fill.set` params for `value` on `layer`: the line in document pixels, the stops and the elliptical ratio
/// (#18676), and the gesture `gesture` names, when the edit is one of the reference's.
fn set_params(layer: LayerId, value: &LineGradient, gesture: Option<cmds::Gesture>) -> Value {
    let at = |p: Point| [p.x as f32, p.y as f32];
    let mut p = stops::fill_params(&value.stops);
    p["layer"] = json!(layer.0);
    p["from"] = json!(at(value.line.start));
    p["to"] = json!(at(value.line.end));
    p["aspectRatio"] = json!(value.aspect_ratio);
    if let Some(gesture) = gesture {
        p["gesture"] = json!(gesture.param());
    }
    p
}

/// The gesture an ended edit of the gradient was made by, as the reference names its History state (#17495): read
/// from what changed between the value the edit began with and the one it ended with. `picked` is the part the keys
/// act on: a drag of a midpoint is that gesture even where it leaves the gradient as it was. A `Set` is a key, or a
/// click beside the line that adds a stop (`clicked`: the pass has a pointer press or release). Only that click and Delete
/// or Backspace on a stop were measured, so any other `Set` (Insert and Cmd/Ctrl+Enter add a stop, the arrows move a
/// picked midpoint) is `None`, as is an edit that is none of the gestures; its state keeps the name it had. An arrow's
/// turn is named by the caller.
fn gesture(event: &EditEvent<LineGradient>, picked: Option<LinePart>, clicked: bool) -> Option<cmds::Gesture> {
    let (before, after, dragged) = match event {
        EditEvent::Commit { before, after, .. } => (before.same()?, after, true),
        EditEvent::Set { before, after, .. } => (before.same()?, after, false),
        _ => return None,
    };
    let (more, fewer) = (after.stops.color.len() > before.stops.color.len(), after.stops.color.len() < before.stops.color.len());
    if !dragged && more && !clicked {
        return None;
    }
    if more {
        return Some(cmds::Gesture::NewColorStop);
    }
    // A stop dragged off the line is removed by its drag: still a move.
    if fewer {
        return Some(if dragged { cmds::Gesture::MoveColorStop } else { cmds::Gesture::DeleteColorStop });
    }
    if !dragged {
        return None;
    }
    // The ratio handle's drag records its state even where it leaves the ratio as it was (an outward drag, #18676).
    if after.aspect_ratio != before.aspect_ratio || picked == Some(LinePart::AspectRatio) {
        return Some(cmds::Gesture::ChangeEllipticalRatio);
    }
    let (start, end) = (after.line.start != before.line.start, after.line.end != before.line.end);
    match (start, end) {
        (true, true) => return Some(cmds::Gesture::MoveGradient),
        (true, false) | (false, true) => return Some(cmds::Gesture::MoveEndpoint),
        (false, false) => {}
    }
    let mut pairs = after.stops.color.iter().zip(&before.stops.color);
    if pairs.clone().any(|(a, b)| a.location != b.location) {
        return Some(cmds::Gesture::MoveColorStop);
    }
    if pairs.any(|(a, b)| a.midpoint != b.midpoint) {
        return Some(cmds::Gesture::ChangeColorSpread);
    }
    // A drag that leaves the gradient as it was is still its part's gesture: a midpoint's, or a colour stop's dragged
    // off the line short of its tear-off and dropped where it was (#17498).
    match picked? {
        LinePart::Midpoint(_) => Some(cmds::Gesture::ChangeColorSpread),
        LinePart::Stop(_) => Some(cmds::Gesture::MoveColorStop),
        _ => None,
    }
}

/// How far, in screen points, a dragged colour stop goes off the line, or past an end, before it is torn off: the
/// reference application keeps it at 99 px and removes it at 100 px at 100 % zoom (#17498). Other zooms were not
/// measured and keep today's screen distance.
const TEAR_OFF: f32 = 100.0;

/// How far, in screen points, the overlay draws an Angle gradient's end handle beyond its circle (#18677): a drag of
/// that handle puts the end this much short of the pointer, on its ray.
const ANGLE_END_OFFSET: f32 = 50.0;

/// The centre of the document pixel `p` is in. A point on a pixel's top or left edge counts as in it, against the
/// float error of the screen mapping.
fn pixel_centre(p: Point) -> Point {
    Point::new((p.x + 1e-3).floor() + 0.5, (p.y + 1e-3).floor() + 0.5)
}

/// An Angle fill's handle drag puts the handle by the centre of the pixel the pointer is in, as the creating drag's
/// points snap (`gradient.fill.new`, #13061), so the live fill's seam stays on the painted one's row. The start goes
/// on that centre; the end goes 50 px short of it on its ray, where the overlay puts it (#18677), so the measured
/// angle and radius hold. A handle the overlay put elsewhere than the pointer (Shift's 45 degrees, the canvas snap),
/// an arrow's turn and a move of the whole line keep the overlay's place.
fn angle_handle_on_pixel_centre(ui: &Ui, before: &GradientLine, edited: &mut LineGradient) {
    let Some(space) = canvas_space(&Env::of(ui).view()) else { return };
    let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) else { return };
    let view = &space.view;
    let close = |a: Point, b: Point| a.distance(b) < 1e-3;
    let line = &mut edited.line;
    let (start, end) = (!close(line.start, before.start), !close(line.end, before.end));
    if start && !end && close(line.start, view.to_doc(pointer)) {
        line.start = pixel_centre(line.start);
    } else if end && !start {
        let centre = view.to_screen(line.start);
        let short = |p: Pos2| {
            let ray = p - centre;
            centre + ray.normalized() * (ray.length() - ANGLE_END_OFFSET).max(0.0)
        };
        if close(view.to_doc(short(pointer)), line.end) {
            line.end = view.to_doc(short(view.to_screen(pixel_centre(view.to_doc(pointer)))));
        }
    }
}

/// The overlay's Shift-drag line (#17500): shown as a new Gradient Fill layer's drag while it runs, made one on its
/// commit, nothing on its cancel. A line the overlay stopped reporting (the overlay went away mid-drag) ends with the
/// pointer's button.
fn new_line(app: &mut PhotocraftApp, ui: &Ui, draw: Option<&GradientLineDraw>) {
    let point = |p: Point| [p.x as f32, p.y as f32];
    let Some(draw) = draw else {
        if app.canvas_tools.gradient.previews_new_line() && !ui.input(|i| i.pointer.any_down()) {
            app.canvas_tools.gradient.end_new_line();
        }
        return;
    };
    let (from, to) = (point(draw.line.start), point(draw.line.end));
    match draw.phase {
        GesturePhase::Begin | GesturePhase::Update => app.canvas_tools.gradient.preview_new_line(from, to),
        GesturePhase::Commit => {
            app.canvas_tools.gradient.end_new_line();
            super::tool::draw_new_line(app, from, to);
        }
        // Cancel, and any phase a later overlay adds: no layer.
        _ => app.canvas_tools.gradient.end_new_line(),
    }
}

fn fill_of(layer: &Layer) -> Option<&Fill> {
    match &layer.content {
        LayerContent::Fill(f @ Fill::Gradient { .. }) => Some(f),
        _ => None,
    }
}

/// Shows the overlay over the selected Gradient Fill layer and returns the fill a running gesture proposes this pass,
/// for the picture of the same pass. `None` when the overlay is not shown, nothing is being edited, or the pass
/// committed (the document then holds the value). `at` is the canvas body rect, as the canvas's other controls take
/// it. A pass applies only its own events, so a second pass in one frame,
/// which carries none of the first pass's input, runs no command twice.
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut Ui, at: Rect, host: CanvasHost) -> Option<(LayerId, Fill)> {
    // Enter opens this picker at the pointer (#17545); draw it on every canvas pass while it is open.
    if host.is_primary(app) {
        super::enter_picker::show(app, ui);
    }
    if !live_mode(app) || !host.is_primary(app) || app.session.active_index() != Some(host.idx) {
        return None;
    }
    // ⌘ is the Move tool (`hold_keys::cmd_moves`): the overlay steps aside while it is held.
    if craft::ui::runtime::pointer::mods(ui.ctx()).cmd && crate::canvas::tools::takes_command_stand_in(Tool::Gradient) {
        return None;
    }
    let (layer, frame, canvas) = active_gradient(app)?;
    let committed = fill_of(&layer)?.clone();
    let document = app.session.active()?.doc.id;
    // A drag in Properties previews its fill (`app.gradient.panel`) and can reorder the stops: the overlay shows that
    // preview too, so the selection both share names the same stop in both. The committed fill once it ends.
    let fill = app
        .gradient
        .panel_in_document(document)
        .filter(|(id, _)| *id == layer.id)
        .and_then(|(_, params)| edited_fill(app, &layer, canvas, cmds::SET, params))
        .unwrap_or(committed);
    let (start, end) = photocraft_compose::gradient_fill::fill_handles(&fill, frame)?;
    let Fill::Gradient { style, reverse, aspect_ratio, .. } = &fill else { return None };
    let mut value = LineGradient::new(GradientLine::new(point(start), point(end)), stops::of_fill(&fill));
    value.aspect_ratio = *aspect_ratio;
    let sampler = stops::sampler(app.session.tools.foreground, app.session.tools.background);
    let state = app.session.active()?;
    let (document, revision) = (state.doc.id, state.revision);
    let held = held_selection(ui.ctx(), document, layer.id, &value.stops, revision);
    // The opacity stops' line (#19546): its edits and selection are mapped back to the opacity stops below.
    let opacity = app.ui.gradient_opacity_stops;
    let (shown, shown_selection) = if opacity { (opacity_view(&value), to_view_selection(held)) } else { (value.clone(), held) };
    let mut selection = shown_selection;
    // The document keeps no midpoints between opacity stops, so their line shows none.
    let mut overlay = GradientOverlay::new("Gradient", Bind::given(shown.clone()))
        .style(style_of(*style))
        .midpoints(!opacity)
        .rules(StopRules::new(StopRows::Split))
        .sampler(&sampler)
        .shared_selection(Bind::bound(&mut selection));
    if *reverse {
        overlay = overlay.reverse();
    }
    // A click beside the line adds a stop in the foreground colour (#17497); the opacity line's added stop keeps the
    // opacity there.
    if !opacity {
        let fg = app.session.tools.foreground;
        overlay = overlay.added_color(Srgba::rgb(fg[0], fg[1], fg[2]));
    }
    // A colour stop dragged 100 px off the line, or past an end, is removed (#17498); a Shift-drag from a handle, the
    // line or a stop draws a new Gradient Fill layer instead of editing this one (#17500).
    overlay = overlay.tear_off_distance(TEAR_OFF).shift_draws_line();
    // Left and Right turn the gradient about its start, 1 degree (15 with Shift), and Up and Down do nothing (#18678).
    overlay = overlay.arrows_turn();
    // Radial and Diamond show the elliptical ratio handle on their outline, and Diamond's outline is that circle or
    // ellipse (#18676); the overlay keeps the other styles as they are.
    overlay = overlay.elliptical();
    let clicked = ui.input(|i| i.pointer.any_pressed() || i.pointer.any_released());
    let out = overlay.show_at(ui, at);
    new_line(app, ui, out.line_draw.as_ref());
    if !ui.input(|i| i.pointer.any_down()) {
        // A Radial gradient's centre moves the whole gradient, as the line does (#17502): it shows the line's cursor.
        let moves = |part| part == LinePart::Line || (part == LinePart::Start && *style == GradientStyle::Radial);
        let hover = match out.hovered {
            Some(part) if moves(part) => Some(PaintedCursor::pointer_tool(PointerGlyph::Arrow, crate::icons::tool_icon(Tool::Move)).into()),
            Some(LinePart::Start | LinePart::End | LinePart::Stop(_) | LinePart::Midpoint(_) | LinePart::AspectRatio) => Some(CursorIcon::Default.into()),
            _ => None,
        };
        if let Some(hover) = hover {
            // Replace the resolved part's hover cursor with PhotoCraft's. The arena still owns hit testing.
            cursor::request(ui.ctx(), hover, CursorPriority::Part);
        }
    }
    // Delete or Backspace with the stop at an end selected deletes the layer, as one Delete Layer state (#17499). The
    // opacity line's ends were not measured: they keep today's behaviour. Lock All keeps the layer, quietly (#30489).
    let kept = || photocraft_engine::commands::delete_refusal(&app.session, &json!({"layer": layer.id.0})).is_err();
    if out.delete_requested && !opacity && !kept() {
        if let Err(error) = app.run("layer.delete", json!({"layer": layer.id.0})) {
            app.ui.status = error;
            app.ui.status_error = true;
        }
        set_shared_selection(ui.ctx(), document, layer.id, None, &value.stops, revision);
        return None;
    }
    selection = out.selected;
    let events = &out.edit.events;
    // Removing a stop can leave the old index in range but naming another stop. The opacity line's view has a stop
    // for each opacity stop, so a removal there shows the same way.
    if let Some(EditEvent::Commit { before, after, .. } | EditEvent::Set { before, after, .. }) = events.ended()
        && before.same().is_some_and(|before| removed_stop(&before.stops, &after.stops))
    {
        selection = None;
    }
    // A selection the opacity line did not change keeps the shared one, also a colour stop it cannot show.
    let selection = match (opacity, selection == shown_selection) {
        (true, true) => held,
        (true, false) => from_view_selection(selection),
        (false, _) => selection,
    };
    set_shared_selection(ui.ctx(), document, layer.id, selection, &value.stops, revision);
    if sample_target(app).is_some() {
        crate::canvas::cursor_policy::gradient_stop_hover_cursor(ui, canvas);
    }
    // The opacity line's stops have no colour to pick.
    if let Some(requested) = out.color_requested.as_ref().filter(|_| !opacity) {
        edit_canvas_stop_color(app, layer.id, requested.index);
    }
    let angle = *style == GradientStyle::Angle;
    let unview = |edited: &LineGradient| {
        let mut edited = if opacity { from_opacity_view(&value, edited) } else { edited.clone() };
        if angle && !out.turned {
            angle_handle_on_pixel_centre(ui, &value.line, &mut edited);
        }
        edited
    };
    match events.ended() {
        Some(event @ (EditEvent::Commit { after, .. } | EditEvent::Set { after, .. })) => {
            // An arrow's turn is Change gradient angle (#18678). The other gestures name colour stops: an edit of the
            // opacity stops records Edit Gradient Fill (not measured).
            let gesture = match (out.turned, opacity) {
                (true, _) => Some(cmds::Gesture::ChangeGradientAngle),
                (false, true) => None,
                (false, false) => gesture(event, out.picked, clicked),
            };
            if let Err(error) = app.run(cmds::SET, set_params(layer.id, &unview(after), gesture)) {
                app.ui.status = error;
                app.ui.status_error = true;
            } else if let Some(state) = app.session.active()
                && let Some(current) = state.doc.layer(layer.id).and_then(fill_of)
            {
                set_shared_selection(ui.ctx(), state.doc.id, layer.id, selection, &stops::of_fill(current), state.revision);
            }
            None
        }
        Some(_) => None,
        None => {
            // A pass whose pointer did not move (an idle repaint, a second pass in a frame) carries no event, but the
            // running drag still shows its value: the picture shows it too, or it flips back to the document (#21258).
            let proposed = match (events.value(), &out.edit.shown) {
                (Some(proposed), _) => proposed,
                (None, Some(Mixed::Same(running))) if **running != shown => running,
                _ => return None,
            };
            let fill = edited_fill(app, &layer, canvas, cmds::SET, &set_params(layer.id, &unview(proposed), None))?;
            Some((layer.id, fill))
        }
    }
}

#[cfg(test)]
#[path = "canvas_testing.rs"]
mod canvas_testing;

#[cfg(test)]
#[path = "canvas_shared_selection_tests.rs"]
mod canvas_shared_selection_tests;

#[cfg(test)]
#[path = "canvas_tear_off_tests.rs"]
mod canvas_tear_off_tests;

#[cfg(test)]
#[path = "canvas_end_stop_tests.rs"]
mod canvas_end_stop_tests;

#[cfg(test)]
#[path = "canvas_shift_drag_tests.rs"]
mod canvas_shift_drag_tests;

#[cfg(test)]
#[path = "canvas_alt_stop_color_tests.rs"]
mod canvas_alt_stop_color_tests;

#[cfg(test)]
#[path = "canvas_radial_handles_tests.rs"]
mod canvas_radial_handles_tests;

#[cfg(test)]
#[path = "canvas_angle_layout_tests.rs"]
mod canvas_angle_layout_tests;

#[cfg(test)]
#[path = "canvas_arrow_rotate_tests.rs"]
mod canvas_arrow_rotate_tests;

#[cfg(test)]
#[path = "canvas_elliptical_ratio_tests.rs"]
mod canvas_elliptical_ratio_tests;

#[cfg(test)]
#[path = "canvas_control_sizes_tests.rs"]
mod canvas_control_sizes_tests;
