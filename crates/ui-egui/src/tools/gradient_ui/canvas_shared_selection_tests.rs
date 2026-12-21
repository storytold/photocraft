//! #17503: a colour stop selected on the canvas is the selected stop in Properties, and the other way round.
//! Adding, deleting and undo keep both on the same stop or both on none.

use craft::color_ui::ui::gradient::StopRef;
use egui::accesskit::Role;
use egui::{Modifiers, Pos2, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::{DocId, LayerId};
use photocraft_engine::gradient_fill_cmds as cmds;
use serde_json::json;

use super::{held_selection, prune_shared_selections, set_shared_selection, shared_selection};
use crate::PhotocraftApp;
use crate::canvas::testing::{click, frame, move_to, press, release};
use crate::state::Tool;

/// A 200×120 document with a Gradient Fill layer from (20, 60) to (180, 60).
fn make_fill_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.ui.tool = Tool::Gradient;
    let m = Modifiers::NONE;
    press(&mut app, [20.0, 60.0], m);
    move_to(&mut app, [100.0, 60.0], m);
    move_to(&mut app, [180.0, 60.0], m);
    release(&mut app, [180.0, 60.0], m);
    app
}

fn fill_layer(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.expect("a gradient fill layer")
}

fn document(app: &PhotocraftApp) -> DocId {
    app.session.active().unwrap().doc.id
}

fn revision(app: &PhotocraftApp) -> u64 {
    app.session.active().unwrap().revision
}

fn selected(app: &PhotocraftApp, layer: LayerId) -> Option<StopRef> {
    super::shared_selection(app.ctx(), document(app), layer)
}

fn current_stops(app: &PhotocraftApp, layer: LayerId) -> craft::color_ui::ui::gradient::GradientStops {
    let fill = super::fill_of(app.session.active().unwrap().doc.layer(layer).unwrap()).unwrap();
    super::stops::of_fill(fill)
}

/// The Properties / Gradient Editor panel over the fill layer.
fn props(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_size(vec2(1000.0, 900.0))
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::gradient_ui::editor::show(app, ui), app);
    h.run_steps(4);
    h
}

fn marker(h: &Harness<Box<PhotocraftApp>>, text: &str) -> egui::Rect {
    h.get_all_by_role(Role::GraphicsObject)
        .find(|n| {
            let n = n.accesskit_node();
            n.label().is_some_and(|l| l.contains(text)) || n.value().is_some_and(|v| v.contains(text))
        })
        .unwrap_or_else(|| panic!("no marker named {text:?}"))
        .rect()
}

fn click_at(h: &mut Harness<Box<PhotocraftApp>>, pos: Pos2) {
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
}

fn drag_at(h: &mut Harness<Box<PhotocraftApp>>, from: Pos2, to: Pos2, modifiers: Modifiers, mut during: impl FnMut(&Harness<Box<PhotocraftApp>>)) {
    super::super::properties_panel::set_test_gesture_phase("hover");
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    super::super::properties_panel::set_test_gesture_phase("press");
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers });
    h.run_steps(1);
    super::super::properties_panel::set_test_gesture_phase("midpoint-held");
    h.event(egui::Event::PointerMoved(from + (to - from) * 0.5));
    h.run_steps(1);
    during(h);
    super::super::properties_panel::set_test_gesture_phase("target-held");
    h.event(egui::Event::PointerMoved(to));
    h.run_steps(1);
    during(h);
    super::super::properties_panel::set_test_gesture_phase("release");
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers });
    h.run_steps(1);
    super::super::properties_panel::set_test_gesture_phase("release-settle");
    h.run_steps(2);
}

fn location_value(h: &Harness<Box<PhotocraftApp>>) -> String {
    h.get_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref() == Some("Location"))
        .expect("Properties shows Location for the selected stop")
        .accesskit_node()
        .value()
        .unwrap_or_default()
        .to_string()
}

fn has_location(h: &Harness<Box<PhotocraftApp>>) -> bool {
    h.get_all_by_role(Role::SpinButton).any(|n| n.accesskit_node().label().as_deref() == Some("Location"))
}

fn has_delete_stop(h: &Harness<Box<PhotocraftApp>>) -> bool {
    h.get_all_by_role(Role::Button).any(|n| n.accesskit_node().label().as_deref() == Some("Delete stop"))
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn selecting_a_canvas_stop_selects_it_in_properties() {
    let mut app = make_fill_app();
    let layer = fill_layer(&app);
    let document = document(&app);
    set_shared_selection(app.ctx(), document, layer, None, &current_stops(&app, layer), revision(&app));

    // End/start handles outrank the colour stops at the same points, so select via a middle stop, added by a click
    // beside the line (#17497).
    let beside = crate::gradient_ui::testing::above(&mut app, [20.0 + 160.0 / 3.0, 60.0], 15.0);
    click(&mut app, beside, Modifiers::NONE);
    assert_eq!(selected(&app, layer), Some(StopRef::Color(1)), "the canvas selects the new middle stop");

    let h = props(app);
    assert_eq!(selected(h.state(), layer), Some(StopRef::Color(1)), "Properties keeps the canvas selection");
    let value = location_value(&h);
    assert!(value.contains("33") || value.contains("34") || value.contains("32") || value.contains("35"), "Properties shows the middle stop: {value}");
}

#[test]
fn selecting_a_properties_stop_selects_it_on_the_canvas() {
    let app = make_fill_app();
    let layer = fill_layer(&app);
    let document = document(&app);
    set_shared_selection(app.ctx(), document, layer, Some(StopRef::Color(0)), &current_stops(&app, layer), revision(&app));
    let mut h = props(app);

    // Prefer the colour-stop label: a bare "100%" can match an opacity stop first under Split rows.
    let at = marker(&h, "Color stop 2 of 2").center();
    click_at(&mut h, at);
    assert_eq!(selected(h.state(), layer), Some(StopRef::Color(1)), "Properties selects the end colour stop");

    frame(h.state_mut());
    assert_eq!(selected(h.state(), layer), Some(StopRef::Color(1)), "the canvas keeps the Properties selection");
}

#[test]
fn adding_a_stop_on_the_canvas_keeps_both_on_the_new_stop() {
    let mut app = make_fill_app();
    let layer = fill_layer(&app);

    // A click beside the line adds a stop (#17497).
    let beside = crate::gradient_ui::testing::above(&mut app, [20.0 + 160.0 / 3.0, 60.0], 15.0);
    click(&mut app, beside, Modifiers::NONE);

    let stops = app.run(cmds::GET, json!({})).unwrap();
    assert_eq!(stops["stops"].as_array().unwrap().len(), 3, "a stop was added");
    assert_eq!(selected(&app, layer), Some(StopRef::Color(1)), "the canvas selects the new middle stop");

    let h = props(app);
    assert_eq!(selected(h.state(), layer), Some(StopRef::Color(1)), "Properties follows the new stop");
    let value = location_value(&h);
    assert!(value.contains("33") || value.contains("34") || value.contains("32") || value.contains("35"), "Location is the middle stop: {value}");
}

#[test]
fn moving_a_selected_stop_keeps_the_shared_selection() {
    let mut app = make_fill_app();
    let layer = fill_layer(&app);
    let original = [20.0 + 160.0 / 3.0, 60.0];
    // A click beside the line adds the stop (#17497); the drag below starts on it, on the line.
    let beside = crate::gradient_ui::testing::above(&mut app, original, 15.0);
    click(&mut app, beside, Modifiers::NONE);
    assert_eq!(selected(&app, layer), Some(StopRef::Color(1)));
    for _ in 0..60 {
        frame(&mut app);
    }
    press(&mut app, original, Modifiers::NONE);
    move_to(&mut app, [20.0 + 160.0 * 0.4, 60.0], Modifiers::NONE);
    release(&mut app, [20.0 + 160.0 * 0.4, 60.0], Modifiers::NONE);
    assert_eq!(selected(&app, layer), Some(StopRef::Color(1)), "a valid non-structural move keeps the same selected stop");
    app.run(cmds::STOP, json!({"layer": layer.0, "action": "color", "index": 1, "color": "#ff0000"})).unwrap();
    frame(&mut app);
    assert_eq!(selected(&app, layer), Some(StopRef::Color(1)), "recoloring keeps the same selected stop");
    let h = props(app);
    assert!(has_location(&h), "Properties still shows the moved stop's fields");
}

#[test]
fn deleting_a_selected_canvas_stop_clears_both_surfaces_and_undo_stays_clear() {
    let mut app = make_fill_app();
    let layer = fill_layer(&app);
    let before = past(&app);

    // A click beside the line adds the stop (#17497); a click on the stop, on the line, selects it again.
    let on_line = [20.0 + 160.0 / 3.0, 60.0];
    let beside = crate::gradient_ui::testing::above(&mut app, on_line, 15.0);
    click(&mut app, beside, Modifiers::NONE);
    assert_eq!(selected(&app, layer), Some(StopRef::Color(1)));

    for _ in 0..60 {
        frame(&mut app);
    }
    click(&mut app, on_line, Modifiers::NONE);
    crate::canvas::testing::key(&mut app, egui::Key::Delete, Modifiers::NONE);

    let stops = app.run(cmds::GET, json!({})).unwrap();
    assert_eq!(stops["stops"].as_array().unwrap().len(), 2, "the middle stop is gone");
    assert_eq!(selected(&app, layer), None, "deleting the selected stop clears the shared selection");
    let mut h = props(app);
    assert!(!has_location(&h), "Properties has no selected stop after the canvas deletes it");
    assert!(!has_delete_stop(&h), "Properties exposes no deletion control after the canvas deletes the selection");

    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
    let stops = h.state_mut().run(cmds::GET, json!({})).unwrap();
    assert_eq!(stops["stops"].as_array().unwrap().len(), 3, "undo restores the middle stop");
    assert_eq!(selected(h.state(), layer), None, "undo does not revive the deleted stop's old index");
    assert!(!has_location(&h), "Properties has no selected stop after undo");
    assert!(!has_delete_stop(&h), "Properties exposes no deletion control after undo restores the stop");
    assert!(past(h.state()) >= before);
}

#[test]
fn deleting_a_selected_properties_stop_clears_both_surfaces_and_undo_stays_clear() {
    let mut app = make_fill_app();
    // A click beside the line adds a middle stop (#17497).
    let beside = crate::gradient_ui::testing::above(&mut app, [20.0 + 160.0 / 3.0, 60.0], 15.0);
    click(&mut app, beside, Modifiers::NONE);
    let layer = fill_layer(&app);
    let mut h = props(app);
    let middle = marker(&h, "Color stop 2 of 3");
    click_at(&mut h, middle.center());
    assert_eq!(selected(h.state(), layer), Some(StopRef::Color(1)));
    assert!(has_location(&h), "Properties shows the selected stop's Location");
    assert!(has_delete_stop(&h), "Properties exposes Delete stop for the selected marker");

    h.get_by_label("Delete stop").click();
    h.run_steps(3);
    let stops = h.state_mut().run(cmds::GET, json!({})).unwrap();
    assert_eq!(stops["stops"].as_array().unwrap().len(), 2, "the middle stop is deleted from the gradient");
    assert_eq!(selected(h.state(), layer), None, "Properties deletion clears the canvas and Properties selection");
    assert!(!has_location(&h), "no stop fields remain selected after deletion");
    assert!(!has_delete_stop(&h), "Properties no longer exposes Delete stop for a selection");

    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
    assert_eq!(selected(h.state(), layer), None, "Properties undo does not revive an old index");
    assert!(!has_location(&h), "Properties remains unselected after undo");
    assert!(!has_delete_stop(&h), "undo leaves the restored stop unselected");
}

#[test]
fn alt_dragging_a_properties_stop_keeps_the_preview_copy_selected() {
    let app = make_fill_app();
    let layer = fill_layer(&app);
    let mut h = props(app);
    let from_rect = marker(&h, "Color stop 1 of 2");
    let from = from_rect.center();
    let to = from + vec2(80.0, 0.0);
    let mut frames = Vec::new();
    super::super::properties_panel::set_test_gesture_scenario("alt-copy");
    super::super::properties_panel::clear_test_gesture_trace();

    drag_at(&mut h, from, to, Modifiers::ALT, |h| {
        frames.push((h.state().gradient.panel.clone(), selected(h.state(), layer), has_location(h)));
    });
    let event_trace = super::super::properties_panel::take_test_gesture_trace();
    assert_eq!(frames.len(), 2, "both held-pointer frames were observed");
    assert_eq!(
        frames[1].1,
        Some(StopRef::Color(1)),
        "Alt-drag selects its new preview stop from mounted marker {from_rect:?}, press {from:?}, target {to:?}; first frame: {:?}; editor trace: {event_trace:#?}",
        frames[0],
    );
    assert_eq!(
        frames[1].0.as_ref().map(|(_, _, p)| p["stops"].as_array().map(Vec::len)),
        Some(Some(3)),
        "Properties retains the copied-stop preview on the next frame; first frame: {:?}; editor trace: {event_trace:#?}",
        frames[0],
    );
    assert!(frames[1].2, "Properties keeps showing fields for the selected preview stop");
}

#[test]
fn tearing_off_a_properties_stop_clears_the_preview_selection() {
    let mut app = make_fill_app();
    let layer = fill_layer(&app);
    // A click beside the line adds a middle stop (#17497).
    let beside = crate::gradient_ui::testing::above(&mut app, [20.0 + 160.0 / 3.0, 60.0], 15.0);
    click(&mut app, beside, Modifiers::NONE);
    assert_eq!(current_stops(&app, layer).color.len(), 3, "the fixture has a removable middle stop");
    let mut h = props(app);
    let from_rect = marker(&h, "Color stop 2 of 3");
    let from = from_rect.center();
    let to = from + vec2(0.0, 120.0);
    let mut frames = Vec::new();
    super::super::properties_panel::set_test_gesture_scenario("tear-off");
    super::super::properties_panel::clear_test_gesture_trace();

    drag_at(&mut h, from, to, Modifiers::NONE, |h| {
        frames.push((h.state().gradient.panel.clone(), selected(h.state(), layer), has_location(h)));
    });
    let event_trace = super::super::properties_panel::take_test_gesture_trace();
    assert_eq!(frames.len(), 2, "both held-pointer frames were observed");
    assert_eq!(
        frames[1].1, None,
        "tear-off clears its preview selection from mounted marker {from_rect:?}, press {from:?}, target {to:?}; first frame: {:?}; editor trace: {event_trace:#?}",
        frames[0],
    );
    assert_eq!(
        frames[1].0.as_ref().map(|(_, _, p)| p["stops"].as_array().map(Vec::len)),
        Some(Some(2)),
        "Properties retains the tear-off preview on the next frame; first frame: {:?}; editor trace: {event_trace:#?}",
        frames[0],
    );
    assert!(!frames[1].2, "Properties shows no fields for the removed stop");
}

/// While a drag in Properties previews a fill with other stops, the canvas reads the shared selection against that
/// preview, not the committed fill; once the preview ends it reads the committed fill again.
#[test]
fn the_canvas_resolves_the_selection_against_the_properties_preview() {
    let mut app = make_fill_app();
    let layer = fill_layer(&app);
    let document = document(&app);
    let stops = app.run(cmds::GET, json!({})).unwrap();
    assert_eq!(stops["stops"].as_array().unwrap().len(), 2, "the committed fill has two colour stops");

    let preview = json!({
        "stops": [[0.0, [0.0, 0.0, 0.0, 1.0]], [0.5, [1.0, 0.0, 0.0, 1.0]], [1.0, [1.0, 1.0, 1.0, 1.0]]],
        "transparency": [[0.0, 100.0], [1.0, 100.0]],
        "midpoints": [0.5, 0.5],
    });
    app.gradient.panel = Some((document, layer, preview.clone()));
    // Resolve the same panel parameters through the production command path. Building a color-only
    // GradientStops fixture here omits the preview's opacity row, so held_selection correctly
    // treats it as a different structure and clears the selection before the canvas can read it.
    let layer_value = app.session.active().unwrap().doc.layer(layer).unwrap();
    let preview_fill = super::super::edited_fill(&app, layer_value, app.session.active().unwrap().doc.bounds(), cmds::SET, &preview)
        .expect("the Properties preview is a valid gradient fill");
    let preview_stops = super::super::stops::of_fill(&preview_fill);
    assert_eq!(preview_stops.color.len(), 3, "the Properties preview adds its third color stop");
    set_shared_selection(app.ctx(), document, layer, Some(StopRef::Color(2)), &preview_stops, revision(&app));
    frame(&mut app);
    assert_eq!(selected(&app, layer), Some(StopRef::Color(2)), "the third stop of the preview stays selected on the canvas");

    app.gradient.panel = None;
    frame(&mut app);
    assert_eq!(selected(&app, layer), None, "without the preview the committed fill has no third stop");
}

/// Two open documents can hold the same layer id: a stop selected in one is not selected in the other.
#[test]
fn a_selection_does_not_cross_to_another_document_with_the_same_layer_id() {
    let ctx = egui::Context::default();
    let layer = LayerId(7);
    let stops = craft::color_ui::ui::gradient::GradientStops::new(
        (0..3).map(|i| craft::color_ui::ui::gradient::ColorStop::new(i as f32 / 2.0, craft::theme::Srgba::new(0.0, 0.0, 0.0, 1.0))).collect(),
    );
    let doc_a = DocId(1);
    let doc_b = DocId(2);
    set_shared_selection(&ctx, doc_a, layer, Some(StopRef::Color(1)), &stops, 1);
    assert_eq!(shared_selection(&ctx, doc_a, layer), Some(StopRef::Color(1)));
    assert_eq!(shared_selection(&ctx, doc_b, layer), None, "the other document starts with no stop selected");
    set_shared_selection(&ctx, doc_b, layer, Some(StopRef::Color(2)), &stops, 4);
    assert_eq!(shared_selection(&ctx, doc_a, layer), Some(StopRef::Color(1)), "selecting in the other document leaves A unchanged");
    assert_eq!(shared_selection(&ctx, doc_b, layer), Some(StopRef::Color(2)));
    let other_layer = LayerId(8);
    set_shared_selection(&ctx, doc_a, other_layer, Some(StopRef::Color(0)), &stops, 1);
    assert_eq!(shared_selection(&ctx, doc_a, layer), Some(StopRef::Color(1)), "selection is also independent per layer");
}

#[test]
fn shared_selection_state_drops_closed_documents_and_removed_layers() {
    let app = make_fill_app();
    let document = document(&app);
    let layer = fill_layer(&app);
    let stops = current_stops(&app, layer);
    let revision = revision(&app);
    let ctx = app.ctx();
    let removed_layer = LayerId(u64::MAX);
    let closed_document = DocId(u64::MAX);
    set_shared_selection(ctx, document, layer, Some(StopRef::Color(0)), &stops, revision);
    set_shared_selection(ctx, document, removed_layer, Some(StopRef::Color(1)), &stops, revision);
    set_shared_selection(ctx, closed_document, layer, Some(StopRef::Color(1)), &stops, revision);

    prune_shared_selections(&app);
    assert_eq!(shared_selection(ctx, document, layer), Some(StopRef::Color(0)), "the open layer keeps its selection");
    assert_eq!(shared_selection(ctx, document, removed_layer), None, "a removed layer releases its selection entry");
    assert_eq!(shared_selection(ctx, closed_document, layer), None, "a closed document releases its selection entry");
}

/// A stop that is gone (undo of an added stop, another edit of the fill) is not held: neither editor then
/// highlights or edits a stop that is not there, or the one that took its index.
#[test]
fn a_selection_past_the_stops_the_fill_now_has_is_dropped() {
    use craft::color_ui::ui::gradient::{ColorStop, GradientStops};
    use craft::theme::Srgba;
    let layer = LayerId(8);
    let document = DocId(3);
    let ctx = egui::Context::default();
    let colour = |n: usize| GradientStops::new((0..n).map(|i| ColorStop::new(i as f32 / n as f32, Srgba::new(0.0, 0.0, 0.0, 1.0))).collect());
    set_shared_selection(&ctx, document, layer, Some(StopRef::Color(2)), &colour(3), 1);
    assert_eq!(held_selection(&ctx, document, layer, &colour(3), 1), Some(StopRef::Color(2)), "still a stop of the fill");
    assert_eq!(held_selection(&ctx, document, layer, &colour(2), 1), None, "a structural change clears even a still-valid old index");
    assert_eq!(shared_selection(&ctx, document, layer), None);
    set_shared_selection(&ctx, document, layer, Some(StopRef::Midpoint(craft::color_ui::ui::gradient::StopRow::Color, 1)), &colour(3), 2);
    assert_eq!(held_selection(&ctx, document, layer, &colour(2), 2), None, "the midpoint after the last stop is gone with it");
}

#[test]
fn a_history_revision_that_moves_the_selected_index_clears_it() {
    use craft::color_ui::ui::gradient::{ColorStop, GradientStops};
    use craft::theme::Srgba;
    let document = DocId(4);
    let layer = LayerId(9);
    let ctx = egui::Context::default();
    let stops_at = |middle: f32| GradientStops::new([0.0, middle, 1.0].into_iter().map(|at| ColorStop::new(at, Srgba::new(at, 0.0, 0.0, 1.0))).collect());
    let before = stops_at(0.5);
    set_shared_selection(&ctx, document, layer, Some(StopRef::Color(1)), &before, 10);
    assert_eq!(held_selection(&ctx, document, layer, &before, 10), Some(StopRef::Color(1)));

    let after_history = stops_at(0.25);
    assert_eq!(
        held_selection(&ctx, document, layer, &after_history, 11),
        None,
        "a same-count history change that moves the selected marker cannot reuse its old index",
    );
}
