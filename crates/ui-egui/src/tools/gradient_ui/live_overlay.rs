//! The live gradient overlay: `GradientOverlay` over the selected Gradient Fill layer while the Gradient tool is in
//! live mode. A drag of a handle, stop or midpoint proposes a fill for the picture of the same pass; its release (and
//! a click that adds a stop, or a key) runs one `gradient.fill.set`, which names its gesture for the History state.

use craft::behavior::kurbo::Point;
use craft::behavior::{EditEvent, Mixed};
use craft::color_ui::gradient::{StopRows, StopRules};
use craft::color_ui::ui::gradient::StopRef;
use craft::draw::ui::gradient::{GradientLine, GradientOverlay, GradientStyle as OverlayStyle, LineGradient, LinePart};
use craft::ui::contract::{Bind, Show as _};
use egui::{Rect, Ui};
use photocraft_doc::{Fill, GradientStyle, Layer, LayerContent, LayerId};
use photocraft_engine::gradient_fill_cmds as cmds;
use serde_json::{Value, json};

use super::{active_gradient, edit_canvas_stop_color, edited_fill, live_mode, stops};
use crate::PhotocraftApp;
use crate::canvas::document_display::CanvasHost;
use crate::state::Tool;

/// Canvas selection belongs to one exact fill, not an index carried into another layer or an externally edited ramp.
#[derive(Clone)]
struct Selection {
    fill: Fill,
    stop: Option<StopRef>,
}

#[derive(Clone)]
pub(super) struct SampleTarget {
    pub document: u64,
    pub layer: LayerId,
    /// Invalidates a gesture even when layer selection returns to the same layer before release.
    pub layer_changes: u64,
    pub fill: Fill,
    pub index: usize,
}

fn selection_key(document: u64, layer: LayerId) -> egui::Id {
    egui::Id::unique(("pc-gradient-canvas-stop", document, layer.0))
}

/// A selected colour stop in the live canvas, validated against the current document and fill.
pub(super) fn sample_target(app: &PhotocraftApp) -> Option<SampleTarget> {
    if !live_mode(app) || app.dialog_open() || app.ui.transform.is_some() {
        return None;
    }
    let document = app.session.active()?.doc.id.0;
    let (layer, ..) = active_gradient(app)?;
    let fill = fill_of(&layer)?;
    let selected = app.ctx().data(|data| data.get_temp::<Selection>(selection_key(document, layer.id)))?;
    if selected.fill != *fill {
        return None;
    }
    let StopRef::Color(index) = selected.stop? else { return None };
    stops::of_fill(fill).color.get(index)?;
    Some(SampleTarget { document, layer: layer.id, layer_changes: app.session.active_layer_changes(), fill: fill.clone(), index })
}

/// Keep the selected stop after this gesture's own colour command, without accepting unrelated fill changes.
pub(super) fn sampled(app: &PhotocraftApp, target: &SampleTarget) {
    let Some(state) = app.session.active().filter(|state| state.doc.id.0 == target.document) else { return };
    let Some(fill) = state.doc.layer(target.layer).and_then(fill_of) else { return };
    app.ctx().data_mut(|data| {
        data.insert_temp(selection_key(target.document, target.layer), Selection { fill: fill.clone(), stop: Some(StopRef::Color(target.index)) })
    });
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
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut Ui, at: Rect, host: CanvasHost) -> Option<(LayerId, Fill)> {
    if !live_mode(app) || !host.is_primary(app) || app.session.active_index() != Some(host.idx) {
        return None;
    }
    // ⌘ is the Move tool (`hold_keys::cmd_moves`): the overlay steps aside while it is held.
    if craft::ui::runtime::pointer::mods(ui.ctx()).cmd && crate::canvas::tools::takes_command_stand_in(Tool::Gradient) {
        return None;
    }
    let (layer, frame, canvas) = active_gradient(app)?;
    let fill = fill_of(&layer)?.clone();
    let document = app.session.active()?.doc.id.0;
    let key = selection_key(document, layer.id);
    let mut selected = ui.ctx().data(|data| data.get_temp::<Selection>(key)).filter(|selection| selection.fill == fill).and_then(|selection| selection.stop);
    let (start, end) = photocraft_compose::gradient_fill::fill_handles(&fill, frame)?;
    let Fill::Gradient { style, reverse, .. } = &fill else { return None };
    let value = LineGradient::new(GradientLine::new(point(start), point(end)), stops::of_fill(&fill));
    let sampler = stops::sampler(app.session.tools.foreground, app.session.tools.background);
    let mut overlay = GradientOverlay::new("Gradient", Bind::given(value.clone()))
        .style(style_of(*style))
        .midpoints(true)
        .rules(StopRules::new(StopRows::Split))
        .sampler(&sampler)
        .shared_selection(Bind::bound(&mut selected));
    if *reverse {
        overlay = overlay.reverse();
    }
    let clicked = ui.input(|i| i.pointer.any_pressed() || i.pointer.any_released());
    let out = overlay.show_at(ui, at);
    // Shared selection survives a sampling pass, whose press the tool's region keeps from the overlay.
    let current = app.session.active().and_then(|state| state.doc.layer(layer.id)).and_then(fill_of).cloned().unwrap_or_else(|| fill.clone());
    ui.ctx().data_mut(|data| data.insert_temp(key, Selection { fill: current, stop: out.selected }));
    if sample_target(app).is_some() {
        crate::canvas::cursor_policy::gradient_stop_hover_cursor(ui, canvas);
    }
    if let Some(requested) = &out.color_requested {
        edit_canvas_stop_color(app, layer.id, requested.index);
    }
    let events = &out.edit.events;
    match events.ended() {
        Some(event @ (EditEvent::Commit { after, .. } | EditEvent::Set { after, .. })) => {
            if let Err(error) = app.run(cmds::SET, set_params(layer.id, after, gesture(event, out.picked, clicked))) {
                app.ui.status = error;
                app.ui.status_error = true;
            } else if let Some(current) = app.session.active().and_then(|state| state.doc.layer(layer.id)).and_then(fill_of) {
                ui.ctx().data_mut(|data| data.insert_temp(key, Selection { fill: current.clone(), stop: out.selected }));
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
#[path = "canvas_alt_stop_color_tests.rs"]
mod canvas_alt_stop_color_tests;
