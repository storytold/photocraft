//! #17503: a colour stop selected on the canvas is the selected stop in Properties, and the other way round.
//! Adding, deleting and undo keep both on the same stop or both on none.

use craft::color_ui::ui::gradient::StopRef;
use egui::accesskit::Role;
use egui::{Modifiers, Pos2, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::LayerId;
use photocraft_engine::gradient_fill_cmds as cmds;
use serde_json::json;

use super::{bind_document, held_selection, set_shared_selection, shared_selection};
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

fn location_value(h: &Harness<Box<PhotocraftApp>>) -> String {
    h.get_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref() == Some("Location"))
        .expect("Properties shows Location for the selected stop")
        .accesskit_node()
        .value()
        .unwrap_or_default()
        .to_string()
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn selecting_a_canvas_stop_selects_it_in_properties() {
    let mut app = make_fill_app();
    let layer = fill_layer(&app);
    set_shared_selection(layer, None);

    // End/start handles outrank the colour stops at the same points, so select via a middle stop, added by a click
    // beside the line (#17497).
    let beside = crate::gradient_ui::testing::above(&mut app, [20.0 + 160.0 / 3.0, 60.0], 15.0);
    click(&mut app, beside, Modifiers::NONE);
    assert_eq!(shared_selection(layer), Some(StopRef::Color(1)), "the canvas selects the new middle stop");

    let h = props(app);
    assert_eq!(shared_selection(layer), Some(StopRef::Color(1)), "Properties keeps the canvas selection");
    let value = location_value(&h);
    assert!(value.contains("33") || value.contains("34") || value.contains("32") || value.contains("35"), "Properties shows the middle stop: {value}");
}

#[test]
fn selecting_a_properties_stop_selects_it_on_the_canvas() {
    let app = make_fill_app();
    let layer = fill_layer(&app);
    set_shared_selection(layer, Some(StopRef::Color(0)));
    let mut h = props(app);

    // Prefer the colour-stop label: a bare "100%" can match an opacity stop first under Split rows.
    let at = marker(&h, "Color stop 2 of 2").center();
    click_at(&mut h, at);
    assert_eq!(shared_selection(layer), Some(StopRef::Color(1)), "Properties selects the end colour stop");

    frame(h.state_mut());
    assert_eq!(shared_selection(layer), Some(StopRef::Color(1)), "the canvas keeps the Properties selection");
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
    assert_eq!(shared_selection(layer), Some(StopRef::Color(1)), "the canvas selects the new middle stop");

    let h = props(app);
    assert_eq!(shared_selection(layer), Some(StopRef::Color(1)), "Properties follows the new stop");
    let value = location_value(&h);
    assert!(value.contains("33") || value.contains("34") || value.contains("32") || value.contains("35"), "Location is the middle stop: {value}");
}

#[test]
fn deleting_and_undo_keep_both_on_the_same_stop_or_none() {
    let mut app = make_fill_app();
    let layer = fill_layer(&app);
    let before = past(&app);

    // A click beside the line adds the stop (#17497); a click on the stop, on the line, selects it again.
    let on_line = [20.0 + 160.0 / 3.0, 60.0];
    let beside = crate::gradient_ui::testing::above(&mut app, on_line, 15.0);
    click(&mut app, beside, Modifiers::NONE);
    assert_eq!(shared_selection(layer), Some(StopRef::Color(1)));

    for _ in 0..60 {
        frame(&mut app);
    }
    click(&mut app, on_line, Modifiers::NONE);
    crate::canvas::testing::key(&mut app, egui::Key::Delete, Modifiers::NONE);

    let stops = app.run(cmds::GET, json!({})).unwrap();
    assert_eq!(stops["stops"].as_array().unwrap().len(), 2, "the middle stop is gone");
    let after_delete = shared_selection(layer);
    assert!(
        after_delete.is_none() || matches!(after_delete, Some(StopRef::Color(0) | StopRef::Color(1))),
        "both sides share one stop or none after delete: {after_delete:?}"
    );

    app.run("edit.undo", json!({})).unwrap();
    frame(&mut app);
    let stops = app.run(cmds::GET, json!({})).unwrap();
    assert_eq!(stops["stops"].as_array().unwrap().len(), 3, "undo restores the middle stop");
    let after_undo = shared_selection(layer);
    let h = props(app);
    assert_eq!(shared_selection(layer), after_undo, "Properties stays in step with the canvas after undo");
    assert!(past(h.state()) >= before);
}

/// While a drag in Properties previews a fill with other stops, the canvas reads the shared selection against that
/// preview, not the committed fill; once the preview ends it reads the committed fill again.
#[test]
fn the_canvas_resolves_the_selection_against_the_properties_preview() {
    let mut app = make_fill_app();
    let layer = fill_layer(&app);
    let stops = app.run(cmds::GET, json!({})).unwrap();
    assert_eq!(stops["stops"].as_array().unwrap().len(), 2, "the committed fill has two colour stops");

    let preview = json!({
        "stops": [[0.0, [0.0, 0.0, 0.0, 1.0]], [0.5, [1.0, 0.0, 0.0, 1.0]], [1.0, [1.0, 1.0, 1.0, 1.0]]],
        "transparency": [[0.0, 100.0], [1.0, 100.0]],
        "midpoints": [0.5, 0.5],
    });
    app.gradient.panel = Some((layer, preview));
    // The slot belongs to this document before a stop is put in it: a first pass over another binding drops it.
    bind_document(app.session.active().map(|st| st.doc.id));
    set_shared_selection(layer, Some(StopRef::Color(2)));
    frame(&mut app);
    assert_eq!(shared_selection(layer), Some(StopRef::Color(2)), "the third stop of the preview stays selected on the canvas");

    app.gradient.panel = None;
    frame(&mut app);
    assert_eq!(shared_selection(layer), None, "without the preview the committed fill has no third stop");
}

/// Two open documents can hold the same layer id: a stop selected in one is not selected in the other.
#[test]
fn a_selection_does_not_cross_to_another_document_with_the_same_layer_id() {
    let layer = LayerId(7);
    bind_document(Some(photocraft_doc::DocId(1)));
    set_shared_selection(layer, Some(StopRef::Color(1)));
    assert_eq!(shared_selection(layer), Some(StopRef::Color(1)));
    bind_document(Some(photocraft_doc::DocId(2)));
    assert_eq!(shared_selection(layer), None, "the other document starts with no stop selected");
}

/// A stop that is gone (undo of an added stop, another edit of the fill) is not held: neither editor then
/// highlights or edits a stop that is not there, or the one that took its index.
#[test]
fn a_selection_past_the_stops_the_fill_now_has_is_dropped() {
    use craft::color_ui::ui::gradient::{ColorStop, GradientStops};
    use craft::theme::Srgba;
    let layer = LayerId(8);
    let colour = |n: usize| GradientStops::new((0..n).map(|i| ColorStop::new(i as f32 / n as f32, Srgba::new(0.0, 0.0, 0.0, 1.0))).collect());
    bind_document(Some(photocraft_doc::DocId(3)));
    set_shared_selection(layer, Some(StopRef::Color(2)));
    assert_eq!(held_selection(layer, &colour(3)), Some(StopRef::Color(2)), "still a stop of the fill");
    assert_eq!(held_selection(layer, &colour(2)), None, "the third stop is gone");
    set_shared_selection(layer, Some(StopRef::Midpoint(craft::color_ui::ui::gradient::StopRow::Color, 1)));
    assert_eq!(held_selection(layer, &colour(2)), None, "the midpoint after the last stop is gone with it");
    bind_document(None);
}
