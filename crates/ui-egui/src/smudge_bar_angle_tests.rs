//! Smudge Angle (#12960): the existing brush angle field, after Strength, edits only Smudge.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;
use crate::state::Tool;

const ANGLE_RANGE_MESSAGE: &str = "An integer between -180 ° and 180 ° is required. Closest value inserted.";

fn bar(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = tool;
    app.use_en_us_number_region();
    let mut h = Harness::builder().with_size(vec2(1600.0, 400.0)).build_app(
        |ui, app| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn field<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>) -> Option<egui_kittest::Node<'a>> {
    number_field(h, "Angle")
}

fn number_field<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>, label: &str) -> Option<egui_kittest::Node<'a>> {
    h.query_all_by_role(egui::accesskit::Role::SpinButton).find(|node| node.accesskit_node().label().is_some_and(|name| name.trim_end_matches(':') == label))
}

fn type_angle(h: &mut Harness<'static, Box<PhotocraftApp>>, text: &str) {
    field(h).expect("Smudge Angle").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn alerts(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

#[test]
fn edits_are_whole_degrees_in_range_and_share_the_brush_settings_value() {
    let mut h = bar(Tool::Smudge);
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": 60.0}})).unwrap();
    h.run_steps(2);
    assert!(field(&h).unwrap().accesskit_node().value().unwrap().starts_with("60"));
    type_angle(&mut h, "45.5");
    assert_eq!(h.state_mut().run("brush.get", json!({})).unwrap()["angle"], json!(45.0));
    type_angle(&mut h, "200");
    assert_eq!(h.state().session.tools.brush.angle, 180.0);
    assert_eq!(alerts(&h), [ANGLE_RANGE_MESSAGE]);
}

#[test]
fn smudge_keeps_its_own_angle_across_tool_switches_and_reset_tool_restores_zero() {
    let mut h = bar(Tool::Smudge);
    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(3);
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": -20.0}})).unwrap();
    h.run_steps(2);
    h.state_mut().ui.tool = Tool::Smudge;
    h.run_steps(3);
    assert_eq!(h.state().session.tools.brush.angle, 0.0, "Smudge starts with its own tip");
    type_angle(&mut h, "30");
    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(3);
    assert_eq!(h.state().session.tools.brush.angle, -20.0);
    h.state_mut().ui.tool = Tool::Smudge;
    h.run_steps(3);
    assert_eq!(h.state().session.tools.brush.angle, 30.0);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "tool.reset", json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(h.state().session.tools.brush.angle, 0.0);
}
