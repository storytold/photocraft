//! #28399: the Rectangle's Radius and the Line's Weight show a typed pixel length to three decimals and keep it whole;
//! the stroke width, W and H beside them show two.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of `tool` over a live line 120.3456 px long and 4.3456 px thick, with a stroke width of 2.3456 px.
fn bar(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("shape.create", json!({"kind": "line", "from": [50, 300], "to": [170.3456, 300], "weight": 4.3456})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    app.ui.tool_options.stroke_width = 2.3456;
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 300.0)).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

/// Types `text` over the field labelled `label` and commits it with Enter.
fn type_into(h: &mut H, label: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label)).unwrap_or_else(|| panic!("the {label} field")).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

/// The text the field labelled `label` shows, without its unit.
fn shown(h: &H, label: &str) -> String {
    let field = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label));
    let text = field.unwrap_or_else(|| panic!("the {label} field")).accesskit_node().value().unwrap_or_default();
    text.trim_end_matches("px").trim_end().to_owned()
}

#[test]
fn the_rectangle_radius_shows_three_decimals_and_keeps_the_typed_value() {
    let mut h = bar(Tool::Rectangle);
    type_into(&mut h, "Radius", "2.3456");
    assert_eq!(shown(&h, "Radius"), "2.346");
    assert_eq!(h.state().ui.tool_options.corner_radius, 2.3456);
}

#[test]
fn the_line_weight_shows_three_decimals_and_keeps_the_typed_value() {
    let mut h = bar(Tool::Line);
    type_into(&mut h, "Weight", "2.3456");
    assert_eq!(shown(&h, "Weight"), "2.346");
    assert_eq!(h.state().ui.tool_options.line_weight, 2.3456);
}

#[test]
fn the_stroke_width_and_the_line_size_still_show_two_decimals() {
    let h = bar(Tool::Line);
    assert_eq!((shown(&h, "W:"), shown(&h, "H:")), ("120.35".to_owned(), "4.35".to_owned()));
    let shows_two = |text: String| text.split_once('.').is_some_and(|(_, decimals)| decimals.len() <= 2);
    assert!(shows_two(shown(&h, "Stroke width")), "{}", shown(&h, "Stroke width"));
}
