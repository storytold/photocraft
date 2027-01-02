//! #12107 / #23765: with the Healing Brush, the options-bar brush chip and a canvas right-click open the compact tip
//! editor (Size, Hardness, Spacing, the angle/roundness widget, Angle, Roundness and the "Size:" pen control) with no
//! preset list, no search field, no gear and no "Tolerance:" select. "Size:" defaults to Pen Pressure with the tablet
//! warning triangle, and Roundness accepts 0–100 %. Other tools keep their own defaults and 1–100 % Roundness range.

use crate::app::framework::BuildApp as _;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::bg_eraser_popup::{OFF, PEN_PRESSURE, PRESSURE_WARNING, size_control};
use crate::state::Tool;

const HEALING_ROUNDNESS_ALERT: &str = "An integer between 0% and 100% is required. Closest value inserted.";
const OTHER_ROUNDNESS_ALERT: &str = "An integer between 1% and 100% is required. Closest value inserted.";

/// Where the picker opens: from the options bar's chip, or on the canvas.
#[derive(Clone, Copy, Debug)]
enum Opened {
    Field,
    Canvas,
}

/// An app with `tool` picked, showing the bar's picker field and the canvas, with the picker opened `how`.
fn opened(tool: Tool, how: Opened) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.sync_views();
    let mut h = Harness::builder().with_size(vec2(1200.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| crate::brush_picker::show_field(ui, app, true));
                crate::canvas::testing::document_area(app, ui);
            });
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    open(&mut h, how);
    h
}

fn open(h: &mut Harness<'static, Box<PhotocraftApp>>, how: Opened) {
    match how {
        Opened::Field => h.get_all_by_role(Role::ComboBox).next().expect("the closed brush field").click(),
        Opened::Canvas => {
            let c = h.state().last_canvas_rect.center();
            crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
        }
    }
    h.run_steps(4);
}

fn shows(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> bool {
    h.query_all_by_label(label).any(|n| !n.accesskit_node().is_hidden())
}

fn number(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> Option<f64> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label)).and_then(|n| n.accesskit_node().numeric_value())
}

fn type_into(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str, text: &str) {
    let field = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().as_deref() == Some(label));
    field.unwrap_or_else(|| panic!("the {label} field")).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

fn alert_messages(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

#[test]
fn size_starts_on_pen_pressure_with_its_warning_and_reset_tool_brings_both_back() {
    let mut h = opened(Tool::Healing, Opened::Canvas);
    assert_eq!(size_control(&h.state().session.tools.brush), PEN_PRESSURE, "\"Size:\" defaults to Pen Pressure");
    assert!(!h.state().session.tools.brush.pressure_size, "the options-bar pressure override stays off");
    assert!(shows(&h, PRESSURE_WARNING), "the tablet warning shows");

    h.get_by_label("Size:").click();
    h.run_steps(3);
    h.get_by_label("Off").click();
    h.run_steps(3);
    assert_eq!(size_control(&h.state().session.tools.brush), OFF, "switching to Off");
    assert!(!shows(&h, PRESSURE_WARNING), "no warning while Off");

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, crate::tools::tool_reset::RESET, json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(size_control(&h.state().session.tools.brush), PEN_PRESSURE, "Reset Tool restores Pen Pressure");
    assert!(shows(&h, PRESSURE_WARNING), "Reset Tool restores the warning");
}

#[test]
fn roundness_accepts_zero_and_alerts_above_hundred() {
    let mut h = opened(Tool::Healing, Opened::Field);
    type_into(&mut h, "Roundness", "0");
    assert_eq!(h.state().session.tools.brush.roundness, 0.0, "Roundness stores 0");
    assert_eq!(number(&h, "Roundness"), Some(0.0), "Roundness displays 0");
    assert!(alert_messages(&h).is_empty(), "typing 0 opens no alert");

    type_into(&mut h, "Roundness", "150");
    assert_eq!(h.state().session.tools.brush.roundness, 1.0, "150 clamps to 100 %");
    assert_eq!(number(&h, "Roundness"), Some(100.0), "Roundness displays 100");
    assert_eq!(alert_messages(&h), vec![HEALING_ROUNDNESS_ALERT.to_string()], "exact 0%–100% alert");
}

#[test]
fn quick_selection_keeps_size_off_and_its_one_percent_roundness_floor() {
    let mut qs = opened(Tool::QuickSelection, Opened::Field);
    assert_eq!(size_control(&qs.state().session.tools.brush), OFF, "Quick Selection keeps Size: Off");
    assert!(!shows(&qs, PRESSURE_WARNING), "Quick Selection shows no warning by default");
    type_into(&mut qs, "Roundness", "0");
    assert!((qs.state().session.tools.brush.roundness - 0.01).abs() < 1e-4, "Quick Selection keeps 1 % floor");
    assert_eq!(alert_messages(&qs), vec![OTHER_ROUNDNESS_ALERT.to_string()], "Quick Selection keeps 1%–100% alert");
}
