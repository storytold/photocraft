//! #19546: the gradient fill task bar's stop circle and colour/opacity stop toggle, through the real canvas, the bar's
//! widgets and the gradient commands.

use craft::color_ui::ui::gradient::{StopRef, StopRow};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use photocraft_doc::{Fill, LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::gradient_ui::live_overlay::{keep_selection, selected_stop};
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// An 800 x 600 document with a red to blue Gradient Fill layer from (200, 300) to (600, 300), selected, at 100 % with
/// the Gradient tool.
fn harness() -> (AppHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    app.session.tools.background = [0.0, 0.0, 1.0, 1.0];
    let id = app.run("gradient.fill.create", json!({"from": [200.0, 300.0], "to": [600.0, 300.0]})).unwrap()["layer"].as_u64().unwrap();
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
    let id = LayerId(id);
    keep_selection(h.state(), id, None);
    h.run_steps(2);
    (h, id)
}

/// Selects `selection` on `layer` as a click on the canvas or in Properties does, and lets the next frames show it: the
/// shared selection is no app state, so a pointer move makes the frame run again.
fn select(h: &mut AppHarness, layer: LayerId, selection: Option<StopRef>) {
    keep_selection(h.state(), layer, selection);
    h.ctx.request_repaint();
    h.event(egui::Event::PointerMoved(egui::pos2(5.0, 5.0)));
    h.run_steps(3);
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn undo_label(h: &AppHarness) -> Option<String> {
    h.state().session.active().unwrap().history.undo_label().map(str::to_string)
}

/// The fill's colour stops and opacity stops, as the user edits them (a new fill keeps a smoothed ramp baked from them).
/// Colour stops (location, sRGB) and opacity stops (location, opacity).
type Stops = (Vec<(f32, [f32; 3])>, Vec<(f32, f32)>);

fn stops(h: &AppHarness, id: LayerId) -> Stops {
    let LayerContent::Fill(fill) = &h.state().session.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a fill layer") };
    match photocraft_engine::gradient_fill_cmds::source_view(fill) {
        Fill::Gradient { stops, opacity_stops, .. } => (stops.iter().map(|(t, c)| (t.to_owned(), c.to_rgb())).collect(), opacity_stops),
        other => panic!("not a gradient fill: {other:?}"),
    }
}

/// The opacity of the opacity stop at the gradient's end (opaque when the fill has none).
fn end_opacity(h: &AppHarness, id: LayerId) -> f32 {
    stops(h, id).1.last().map_or(1.0, |(_, a)| *a)
}

fn left(h: &AppHarness, label: &str) -> f32 {
    h.get_by_label(label).rect().min.x
}

fn press_and_release(h: &mut AppHarness, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
}

fn click_at(h: &mut AppHarness, label: &str) {
    let at = h.get_by_label(label).rect().center();
    press_and_release(h, at);
}

/// A pointer drag from `from` by `dy` points down, in a few moves.
fn drag_down(h: &mut AppHarness, from: egui::Pos2, dy: f32) {
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    for i in 1..=6 {
        h.event(egui::Event::PointerMoved(from + egui::vec2(0.0, dy * i as f32 / 6.0)));
        h.run_steps(1);
    }
    let to = from + egui::vec2(0.0, dy);
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(3);
}

fn slider_rect(h: &AppHarness) -> egui::Rect {
    h.get_all_by_role(Role::Slider).find(|n| n.accesskit_node().label().as_deref() == Some("Stop opacity")).expect("the stop opacity slider is open").rect()
}

#[test]
fn the_circle_shows_the_selected_colour_stop_and_hides_without_one() {
    let (mut h, id) = harness();
    assert!(h.query_by_label("Stop color").is_none(), "no stop selected: no circle");

    select(&mut h, id, Some(StopRef::Color(1)));
    let circle = h.get_by_label("Stop color");
    let value = circle.accesskit_node().value().unwrap_or_default().to_ascii_lowercase();
    assert!(value.contains("0000ff"), "the end stop's blue: {value:?}");
    let x = circle.rect().min.x;
    assert!(left(&h, "Gradient style") < x && x < left(&h, "Reverse"), "between the style and Reverse");

    // A midpoint is not a stop.
    select(&mut h, id, Some(StopRef::Midpoint(StopRow::Color, 0)));
    assert!(h.query_by_label("Stop color").is_none(), "a midpoint selected: no circle");
}

#[test]
fn the_circle_opens_the_color_picker_and_ok_changes_only_that_stop_in_one_named_step() {
    let (mut h, id) = harness();
    select(&mut h, id, Some(StopRef::Color(1)));
    let before = stops(&h, id);

    // Cancel changes nothing.
    click_at(&mut h, "Stop color");
    let dialog = crate::color_picker_ui::top(h.state()).expect("the circle opens the Color Picker");
    let history_before = history(&h);
    crate::dialogs::testing::cancel(h.state_mut(), dialog).unwrap();
    h.run_steps(3);
    assert_eq!((stops(&h, id), history(&h)), (before.clone(), history_before), "Cancel changes nothing");

    click_at(&mut h, "Stop color");
    let dialog = crate::color_picker_ui::top(h.state()).expect("the circle opens the Color Picker again");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "color", json!("#00ff00")).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), dialog).unwrap();
    h.run_steps(3);
    let after = stops(&h, id);
    assert_eq!(history(&h), history_before + 1, "one step");
    assert_eq!(undo_label(&h).as_deref(), Some("Change color stop color"));
    assert_eq!(after.0[0], before.0[0], "the other stop stays");
    assert_eq!(after.0[1], (before.0[1].0, [0.0, 1.0, 0.0]), "the selected stop is green");
}

#[test]
fn the_toggle_switches_to_opacity_stops_without_a_step_and_stays_on_across_tools_and_layers() {
    let (mut h, id) = harness();
    select(&mut h, id, Some(StopRef::Color(1)));
    let before = history(&h);
    click_at(&mut h, "Opacity stops");
    assert!(h.state().ui.gradient_opacity_stops, "the toggle is on");
    assert_eq!(history(&h), before, "no history step");
    assert_eq!(selected_stop(h.state(), id), Some(StopRef::Opacity(1)), "the end stop stays selected, as an opacity stop");
    assert!(h.query_by_label("Stop color").is_none());
    let value = h.get_by_label("Stop opacity").accesskit_node().value().unwrap_or_default().to_ascii_lowercase();
    assert!(value.contains("000000"), "an opaque stop shows black: {value:?}");

    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(3);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": id.0})).unwrap();
    h.state_mut().ui.tool = Tool::Gradient;
    h.run_steps(3);
    assert!(h.state().ui.gradient_opacity_stops, "on across tools and layers");

    click_at(&mut h, "Opacity stops");
    assert!(!h.state().ui.gradient_opacity_stops, "a second click turns it off");
    assert_eq!(selected_stop(h.state(), id), Some(StopRef::Color(1)), "back to the colour stop there");
}

#[test]
fn with_opacity_stops_on_a_click_on_the_canvas_line_adds_an_opacity_stop() {
    let (mut h, id) = harness();
    h.state_mut().ui.gradient_opacity_stops = true;
    h.run_steps(2);
    let view = crate::canvas::testing::view(h.state()).unwrap();
    // A third of the way along: half-way is a midpoint diamond's place in colour mode. 15 points beside the line, in
    // the band where a click adds a stop (#17497).
    let at = view.to_screen(craft::behavior::kurbo::Point::new(200.0 + 400.0 / 3.0, 300.0)) - egui::vec2(0.0, 15.0);
    press_and_release(&mut h, at);
    let (colors, opacities) = stops(&h, id);
    assert_eq!((colors.len(), opacities.len()), (2, 3), "an opacity stop is added, no colour stop: {colors:?} {opacities:?}");
    assert!((opacities[1].1 - 1.0).abs() < 1e-3, "it takes the opacity there, opaque between opaque ends: {opacities:?}");
    assert_eq!(selected_stop(h.state(), id), Some(StopRef::Opacity(1)), "the new opacity stop is selected");
    assert!(h.query_by_label("Stop opacity").is_some(), "the circle shows it");
}

#[test]
fn the_opacity_slider_sets_the_stop_in_one_named_step_per_drag_in_255ths_and_clamps_at_zero() {
    let (mut h, id) = harness();
    h.state_mut().ui.gradient_opacity_stops = true;
    select(&mut h, id, Some(StopRef::Opacity(1)));
    click_at(&mut h, "Stop opacity");
    let track = slider_rect(&h);
    let before = history(&h);
    drag_down(&mut h, egui::pos2(track.center().x, track.min.y + 2.0), track.height() / 2.0);
    let half = end_opacity(&h, id);
    assert!(half > 0.1 && half < 0.9, "a drag half way down lowers the end stop's opacity: {half}");
    assert!(((half * 255.0) - (half * 255.0).round()).abs() < 1e-3, "in 1/255 steps: {half}");
    assert_eq!(history(&h), before + 1, "one step for the drag");
    assert_eq!(undo_label(&h).as_deref(), Some("Change opacity stop opacity"));
    assert_eq!(stops(&h, id).1.first().map(|s| s.1), Some(1.0), "the start stop stays opaque");

    let track = slider_rect(&h);
    drag_down(&mut h, track.center(), track.height() * 3.0);
    assert_eq!(end_opacity(&h, id), 0.0, "past the bottom clamps to 0");
    assert_eq!(history(&h), before + 2, "one step for the second drag");

    // The keys step it, and Escape closes the slider and keeps the value.
    h.get_all_by_role(Role::Slider).find(|n| n.accesskit_node().label().as_deref() == Some("Stop opacity")).unwrap().focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    assert!((end_opacity(&h, id) - 1.0 / 255.0).abs() < 1e-4, "Up raises it one step: {}", end_opacity(&h, id));
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_all_by_role(Role::Slider).all(|n| n.accesskit_node().label().as_deref() != Some("Stop opacity")), "Escape closes the slider");
    assert!((end_opacity(&h, id) - 1.0 / 255.0).abs() < 1e-4, "and keeps the value");
}
