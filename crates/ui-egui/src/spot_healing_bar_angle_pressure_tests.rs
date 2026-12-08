//! #12565: the Spot Healing Brush's options bar has an Angle field and a Pressure for Size toggle on its own brush.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;
use crate::theme::AppTheme;

const PRESSURE: &str = "Always use pressure for size";
const ANGLE_ALERT: &str = "An integer between -180 ° and 180 ° is required. Closest value inserted.";

type H = Harness<'static, Box<PhotocraftApp>>;

fn bar(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = tool;
    let mut h = Harness::builder().with_size(vec2(1800.0, 300.0)).build_app(
        |ui, app| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, AppTheme::pro_medium());
    h.run_steps(4);
    h
}

fn select(h: &mut H, tool: Tool) {
    h.state_mut().ui.tool = tool;
    h.run_steps(3);
}

fn type_angle(h: &mut H, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Angle").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

fn brush_pair(h: &H) -> (f32, bool) {
    let brush = &h.state().session.tools.brush;
    (brush.angle, brush.pressure_size)
}

#[test]
fn spot_healing_bar_ends_with_angle_and_pressure_for_size_after_its_other_controls() {
    let h = bar(Tool::SpotHealing);
    let sample = h.get_by_role_and_label(Role::CheckBox, "Sample All Layers").rect();
    let angle = h.get_by_role_and_label(Role::SpinButton, "Angle").rect();
    let pressure = h.get_by_role_and_label(Role::Button, PRESSURE).rect();
    assert!(sample.right() <= angle.left() && angle.right() <= pressure.left());
    assert_eq!(brush_pair(&h), (0.0, false));
}

#[test]
fn spot_healing_controls_edit_its_own_brush_and_leave_the_brush_tools_alone() {
    let mut h = bar(Tool::Brush);
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": -20.0, "pressureSize": false}})).unwrap();
    select(&mut h, Tool::SpotHealing);
    assert_eq!(brush_pair(&h), (-20.0, false), "a tool's first use starts from the brush that was in hand");
    let past_len = h.state().session.active().unwrap().history.past_len();
    type_angle(&mut h, "40");
    h.get_by_role_and_label(Role::Button, PRESSURE).click();
    h.run_steps(2);
    assert_eq!(brush_pair(&h), (40.0, true));
    assert_eq!(h.state().session.active().unwrap().history.past_len(), past_len, "no History state");
    let got = h.state_mut().run("brush.get", json!({})).unwrap();
    assert_eq!((got["angle"].clone(), got["pressureSize"].clone()), (json!(40.0), json!(true)), "Brush Settings reads the bar's brush");

    select(&mut h, Tool::Brush);
    assert_eq!(brush_pair(&h), (-20.0, false), "the Brush keeps its own angle and toggle");
    select(&mut h, Tool::SpotHealing);
    assert_eq!(brush_pair(&h), (40.0, true), "the Spot Healing Brush keeps its own");
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Angle").accesskit_node().numeric_value(), Some(40.0));
}

#[test]
fn spot_healing_angle_clamps_a_typed_limit_with_one_alert() {
    let mut h = bar(Tool::SpotHealing);
    type_angle(&mut h, "400");
    assert_eq!(brush_pair(&h).0, 180.0);
    let alerts: Vec<String> =
        h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect();
    assert_eq!(alerts, vec![ANGLE_ALERT.to_string()]);
}
