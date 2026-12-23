//! #25230: the Pen's gear opens the Path Options popover (Thickness, Color, Rubber Band).

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

fn bar() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = Tool::Pen;
    let mut h = Harness::builder().with_size(vec2(2400.0, 400.0)).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

#[test]
fn the_pen_gear_opens_path_options() {
    let mut h = bar();
    assert!(h.query_by_label("Rubber Band").is_none(), "closed before the click");
    h.get_by_label("Path Options").click();
    h.run_steps(3);
    assert!(h.query_by_label("Rubber Band").is_some(), "the popover shows Rubber Band");
    assert!(h.query_by_label("Thickness").is_some(), "the popover shows Thickness");
}

#[test]
fn a_second_click_on_the_gear_closes_path_options() {
    let mut h = bar();
    h.get_by_label("Path Options").click();
    h.run_steps(3);
    assert!(h.query_by_label("Rubber Band").is_some(), "open after the first click");
    h.query_all_by_label("Path Options").next().unwrap().click();
    h.run_steps(3);
    assert!(h.query_by_label("Rubber Band").is_none(), "closed after the second click");
}
