//! #27169: a drag that draws a new Gradient Fill layer leaves its end (100 %) colour stop selected, on the canvas, in
//! Properties and in the task bar, so its colour can be changed at once. The selection is no edit of its own.

use craft::color_ui::ui::gradient::StopRef;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_doc::{Fill, LayerContent, LayerId};
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::gradient_ui::live_overlay::{keep_selection, selected_stop};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// An 800 x 600 white document at 100 % with the Gradient tool, red foreground and blue background.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    app.session.tools.background = [0.0, 0.0, 1.0, 1.0];
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = Tool::Gradient;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [400.0, 300.0];
    v.clear_pending();
    h.run_steps(4);
    h
}

fn screen(h: &H, at: [f64; 2]) -> egui::Pos2 {
    crate::canvas::testing::to_screen(h.state(), at)
}

/// Drags the pointer from `from` to `to`, both in document pixels, through a few moves.
fn drag(h: &mut H, from: [f64; 2], to: [f64; 2]) {
    let (from, to) = (screen(h, from), screen(h, to));
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for i in 1..=5 {
        h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 5.0)));
        h.run_steps(1);
    }
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(4);
}

fn click(h: &mut H, at: [f64; 2]) {
    let at = screen(h, at);
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

fn fills(h: &H) -> Vec<LayerId> {
    let doc = &h.state().session.active().unwrap().doc;
    doc.layers.iter().filter(|layer| matches!(layer.content, LayerContent::Fill(Fill::Gradient { .. }))).map(|layer| layer.id).collect()
}

fn drawn(h: &H) -> LayerId {
    let fills = fills(h);
    assert_eq!(fills.len(), 1, "the drag made one Gradient Fill layer");
    fills[0]
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The colour the task bar's stop circle names, if the bar shows the circle.
fn circle(h: &H) -> Option<String> {
    h.query_by_label("Stop color").map(|node| node.accesskit_node().value().unwrap_or_default().to_ascii_lowercase())
}

#[test]
fn a_new_gradient_has_its_end_colour_stop_selected() {
    let mut h = harness();
    drag(&mut h, [100.0, 200.0], [500.0, 200.0]);
    assert_eq!(selected_stop(h.state(), drawn(&h)), Some(StopRef::Color(1)));
}

#[test]
fn the_task_bar_shows_the_end_stop_colour_right_after_the_drag() {
    let mut h = harness();
    drag(&mut h, [100.0, 200.0], [500.0, 200.0]);
    let colour = circle(&h).expect("the bar shows the stop circle");
    assert!(colour.contains("0000ff"), "the end stop's blue: {colour:?}");
}

#[test]
fn a_gradient_with_more_stops_has_the_last_one_selected() {
    let mut h = harness();
    let long = h.state().session.presets().gradients.iter().flat_map(|group| &group.items).find(|preset| preset.stops.len() > 2).cloned();
    let long = long.expect("a gradient of three or more stops");
    let last = long.stops.len() - 1;
    h.state_mut().run("gradient.presets.select", json!({"preset": long.name, "applyToLayer": false})).unwrap();
    drag(&mut h, [100.0, 200.0], [500.0, 200.0]);
    assert_eq!(selected_stop(h.state(), drawn(&h)), Some(StopRef::Color(last)));
}

#[test]
fn selecting_the_end_stop_adds_no_history_state() {
    let mut h = harness();
    let before = history(&h);
    drag(&mut h, [100.0, 200.0], [500.0, 200.0]);
    assert_eq!(selected_stop(h.state(), drawn(&h)), Some(StopRef::Color(1)));
    assert_eq!(history(&h), before + 1, "the new layer is the one step");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(3);
    assert!(fills(&h).is_empty(), "one undo takes the gradient away");
}

#[test]
fn a_click_on_the_start_stop_selects_that_stop_instead() {
    let mut h = harness();
    drag(&mut h, [100.0, 200.0], [500.0, 200.0]);
    let layer = drawn(&h);
    click(&mut h, [100.0, 200.0]);
    assert_eq!(selected_stop(h.state(), layer), Some(StopRef::Color(0)));
    let colour = circle(&h).expect("the bar shows the stop circle");
    assert!(colour.contains("ff0000"), "the start stop's red: {colour:?}");
}

#[test]
fn drawing_over_an_existing_gradient_layer_keeps_its_selection_as_it_was() {
    let mut h = harness();
    drag(&mut h, [100.0, 200.0], [500.0, 200.0]);
    let layer = drawn(&h);
    keep_selection(h.state(), layer, None);
    drag(&mut h, [150.0, 450.0], [600.0, 500.0]);
    assert_eq!(fills(&h), [layer], "the drag redrew the layer");
    assert_eq!(selected_stop(h.state(), layer), None);
}

#[test]
fn a_classic_gradient_selects_nothing() {
    let mut h = harness();
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().ui.tool_options.gradient_classic = true;
    h.run_steps(2);
    let active = h.state().session.active().unwrap().active_layer.unwrap();
    drag(&mut h, [100.0, 200.0], [500.0, 200.0]);
    assert!(fills(&h).is_empty());
    assert_eq!(selected_stop(h.state(), active), None);
}
