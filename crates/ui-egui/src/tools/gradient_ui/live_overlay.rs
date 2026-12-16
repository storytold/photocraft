//! The live gradient overlay: `GradientOverlay` over the selected Gradient Fill layer while the Gradient tool is in
//! live mode. A drag of a handle, stop or midpoint proposes a fill for the picture of the same pass; its release (and
//! a click that adds a stop, or a key) runs one `gradient.fill.set`, which names its gesture for the History state.
//!
//! The selected stop is shared with the Properties ramp ([`shared_selection`]): a click on the canvas selects the same
//! stop there, and the other way round.

use std::collections::HashMap;

use craft::behavior::kurbo::Point;
use craft::behavior::{EditEvent, Mixed};
use craft::color_ui::gradient::{StopRows, StopRules};
use craft::color_ui::ui::gradient::{GradientStops, StopRef, StopRow};
use craft::draw::ui::gradient::{GradientLine, GradientOverlay, GradientStyle as OverlayStyle, LineGradient, LinePart};
use craft::ui::contract::{Bind, Show as _};
use egui::{Rect, Ui};
use photocraft_doc::{DocId, Fill, GradientStyle, Layer, LayerContent, LayerId};
use photocraft_engine::gradient_fill_cmds as cmds;
use serde_json::{Value, json};

use super::{active_gradient, edit_canvas_stop_color, edited_fill, live_mode, stops};
use crate::PhotocraftApp;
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
pub(super) fn shared_selection(ctx: &egui::Context, document: DocId, layer: LayerId) -> Option<StopRef> {
    ctx.data(|data| data.get_temp::<SharedSelections>(shared_selections_id()))
        .and_then(|selections| selections.0.get(&(document, layer)).and_then(|selection| selection.stop))
}

/// The shared stop for `layer` as long as it is still one of `stops`: undo, redo or another edit of the fill can
/// remove the stop the index named, and the editors would then show or edit nothing, or a stop that took its place.
pub(super) fn held_selection(ctx: &egui::Context, document: DocId, layer: LayerId, stops: &GradientStops, revision: u64) -> Option<StopRef> {
    let colours = stops.color.len();
    // An empty opacity row is drawn as its two end stops.
    let opacities = stops.opacity.len().max(2);
    ctx.data_mut(|data| {
        let selections = data.get_temp_mut_or_default::<SharedSelections>(shared_selections_id());
        let selection = selections.0.get_mut(&(document, layer))?;
        if selection.color_count != colours || selection.opacity_count != stops.opacity.len() {
            *selection = empty_selection(stops, revision);
            return None;
        }
        let valid = selection.stop.filter(|sel| match *sel {
            StopRef::Color(i) => i < colours,
            StopRef::Opacity(i) => i < opacities,
            StopRef::Midpoint(row, i) => i + 1 < if row == StopRow::Opacity { opacities } else { colours },
            _ => true,
        });
        let Some(stop) = valid else {
            *selection = empty_selection(stops, revision);
            return None;
        };
        let position = marker_position(stop, stops);
        // A non-structural edit such as recolouring keeps the marker's location, so its shared selection survives.
        // If history changes the selected marker's location or row counts, the same index may now name another stop.
        if selection.revision != revision && selection.position != position {
            *selection = empty_selection(stops, revision);
            return None;
        }
        selection.revision = revision;
        selection.position = position;
        Some(stop)
    })
}

/// Keeps `selection` as the stop shared for `document`/`layer` (or none), bound to the exact stop counts and revision
/// that produced it.
pub(super) fn set_shared_selection(ctx: &egui::Context, document: DocId, layer: LayerId, selection: Option<StopRef>, stops: &GradientStops, revision: u64) {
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

fn point(p: [f32; 2]) -> Point {
    Point::new(f64::from(p[0]), f64::from(p[1]))
}

/// `gradient.fill.set` params for `value` on `layer`: the line in document pixels and the stops, and the gesture
/// `gesture` names, when the edit is one of the reference's.
fn set_params(layer: LayerId, value: &LineGradient, gesture: Option<cmds::Gesture>) -> Value {
    let at = |p: Point| [p.x as f32, p.y as f32];
    let mut p = stops::fill_params(&value.stops);
    p["layer"] = json!(layer.0);
    p["from"] = json!(at(value.line.start));
    p["to"] = json!(at(value.line.end));
    if let Some(gesture) = gesture {
        p["gesture"] = json!(gesture.param());
    }
    p
}

/// The gesture an ended edit of the gradient was made by, as the reference names its History state (#17495): read
/// from what changed between the value the edit began with and the one it ended with. `picked` is the part the keys
/// act on: a drag of a midpoint is that gesture even where it leaves the gradient as it was. A `Set` is a key, or a
/// click on the line that adds a stop (`clicked`: the pass has a pointer press or release). Only that click and Delete
/// or Backspace on a stop were measured, so any other `Set` (Insert and Cmd/Ctrl+Enter add a stop, the arrows move a
/// part) is `None`, as is an edit that is none of the gestures; its state keeps the name it had.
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
    picked.is_some_and(|part| matches!(part, LinePart::Midpoint(_))).then_some(cmds::Gesture::ChangeColorSpread)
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
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut Ui, at: Rect) -> Option<(LayerId, Fill)> {
    if !live_mode(app) {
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
    let Fill::Gradient { style, reverse, .. } = &fill else { return None };
    let value = LineGradient::new(GradientLine::new(point(start), point(end)), stops::of_fill(&fill));
    let sampler = stops::sampler(app.session.tools.foreground, app.session.tools.background);
    let state = app.session.active()?;
    let (document, revision) = (state.doc.id, state.revision);
    let mut selection = held_selection(ui.ctx(), document, layer.id, &value.stops, revision);
    let mut overlay = GradientOverlay::new("Gradient", Bind::given(value.clone()))
        .style(style_of(*style))
        .midpoints(true)
        .rules(StopRules::new(StopRows::Split))
        .sampler(&sampler)
        .shared_selection(Bind::bound(&mut selection));
    if *reverse {
        overlay = overlay.reverse();
    }
    let clicked = ui.input(|i| i.pointer.any_pressed() || i.pointer.any_released());
    let out = overlay.show_at(ui, at);
    selection = out.selected;
    let events = &out.edit.events;
    if let Some(EditEvent::Commit { before, after, .. } | EditEvent::Set { before, after, .. }) = events.ended()
        && before.same().is_some_and(|before| removed_stop(&before.stops, &after.stops))
    {
        selection = None;
    }
    set_shared_selection(ui.ctx(), document, layer.id, selection, &value.stops, revision);
    if let Some(requested) = &out.color_requested {
        edit_canvas_stop_color(app, layer.id, requested.index);
    }
    match events.ended() {
        Some(event @ (EditEvent::Commit { after, .. } | EditEvent::Set { after, .. })) => {
            if let Err(error) = app.run(cmds::SET, set_params(layer.id, after, gesture(event, out.picked, clicked))) {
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
                (None, Some(Mixed::Same(shown))) if **shown != value => shown,
                _ => return None,
            };
            let fill = edited_fill(app, &layer, canvas, cmds::SET, &set_params(layer.id, proposed, None))?;
            Some((layer.id, fill))
        }
    }
}

#[cfg(test)]
#[path = "canvas_shared_selection_tests.rs"]
mod canvas_shared_selection_tests;
