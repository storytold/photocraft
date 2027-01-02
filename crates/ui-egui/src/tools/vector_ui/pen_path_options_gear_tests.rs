//! #25230: the Pen's gear opens the Path Options popover (Thickness, Color, Rubber Band); the
//! Curvature Pen has the same gear.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

fn bar(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = tool;
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 400.0)).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

#[test]
fn the_pen_gear_opens_path_options() {
    let mut h = bar(Tool::Pen);
    assert!(h.query_by_label("Rubber Band").is_none(), "closed before the click");
    h.get_by_label("Path Options").click();
    h.run_steps(3);
    assert!(h.query_by_label("Rubber Band").is_some(), "the popover shows Rubber Band");
    assert!(h.query_by_label("Thickness").is_some(), "the popover shows Thickness");
}

#[test]
fn a_second_click_on_the_gear_closes_path_options() {
    let mut h = bar(Tool::Pen);
    h.get_by_label("Path Options").click();
    h.run_steps(3);
    assert!(h.query_by_label("Rubber Band").is_some(), "open after the first click");
    h.query_all_by_label("Path Options").next().unwrap().click();
    h.run_steps(3);
    assert!(h.query_by_label("Rubber Band").is_none(), "closed after the second click");
}

/// #13233: with the path colour at Default, the gear's swatch shows the colour its picker opens on.
#[test]
fn the_default_path_colour_swatch_shows_the_pickers_opening_colour() {
    let mut h = bar(Tool::Pen);
    h.get_by_label("Path Options").click();
    h.run_steps(3);
    let swatch = h.get_by_role_and_label(Role::ColorWell, "Color");
    let shown = swatch.accesskit_node().value().expect("the swatch has a value");
    swatch.click();
    h.run_steps(3);
    let report = crate::canvas::testing::control(h.state_mut(), "ui.inspect", json!({}));
    let picker = report["result"]["dialogs"].as_array().and_then(|dialogs| dialogs.last()).expect("the picker opens");
    assert_eq!(picker["fields"]["color"], json!(shown));
}

/// #33411: the Curvature Pen's gear edits the Pen's Rubber Band, and Reset Tool on it turns that off.
#[test]
fn the_curvature_pen_gear_sets_the_shared_rubber_band() {
    let mut h = bar(Tool::CurvaturePen);
    h.get_by_label("Path Options").click();
    h.run_steps(3);
    h.get_by_label("Rubber Band").click();
    h.run_steps(3);
    let app = h.state_mut();
    assert!(app.ui.tool_options.path_options.rubber_band, "the checkbox sets the setting both pens read");
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "tool.reset", json!({})).unwrap();
    assert!(!app.ui.tool_options.path_options.rubber_band, "off after Reset Tool");
}
