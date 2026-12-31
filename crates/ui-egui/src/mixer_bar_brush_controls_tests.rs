//! #11948: the Mixer Brush bar has Airbrush, Smoothing with its options gear and the Angle after Flow, and Pressure
//! for Size after Sample All Layers, as measured on the reference application. They edit the Mixer Brush's own brush:
//! the Brush tool keeps its own values. Smoothing holds 0 to 100 % and the Angle whole degrees from -180 to 180, each
//! with the measured alerts.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::BrushSettings;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// Picks `tool` as a click on the toolbar does, with the brush swap that comes with it.
fn pick(app: &mut PhotocraftApp, tool: Tool) {
    crate::tool_memory::select(app, tool);
    crate::paint_mouse::sync_tool_brush(app);
}

/// The options bar of the Mixer Brush after Reset Tool, with the dialog host that draws its alerts.
fn bar() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    pick(&mut app, Tool::MixerBrush);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, crate::tools::tool_reset::RESET, json!({})).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2600.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The bar's number field named `name`.
fn field<'a>(h: &'a H, name: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == name))
        .unwrap_or_else(|| panic!("the {name} field"))
}

/// The bar's button named `name` (a toggle or the gear).
fn button<'a>(h: &'a H, name: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label(name)
        .find(|n| matches!(n.accesskit_node().role(), Role::Button | Role::CheckBox | Role::Switch))
        .unwrap_or_else(|| panic!("the {name} button"))
}

/// Types `text` into the number field named `name` and commits it with Enter.
fn type_into(h: &mut H, name: &str, text: &str) {
    field(h, name).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

/// The messages of the open alerts.
fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// `number` with the system's decimal mark, which the fields read.
fn local(number: &str) -> String {
    let mark = craft::i18n::Region::system().decimal.filter(|c| *c == ',').unwrap_or('.');
    number.replace('.', &mark.to_string())
}

fn brush(h: &H) -> &BrushSettings {
    &h.state().session.tools.brush
}

#[test]
fn the_four_controls_follow_flow_and_pressure_for_size_closes_the_bar_with_the_measured_defaults_and_tooltips() {
    let h = bar();
    let x = |node: egui_kittest::Node<'_>| node.rect().left();
    let order = [
        ("Flow", x(field(&h, "Flow"))),
        ("Build-up", x(button(&h, "Build-up"))),
        ("Smoothing", x(field(&h, "Smoothing"))),
        ("Smoothing options", x(button(&h, "Smoothing options"))),
        ("Angle", x(field(&h, "Angle"))),
        ("Sample All Layers", x(h.get_by_role_and_label(Role::CheckBox, "Sample All Layers"))),
        ("Pressure controls size", x(button(&h, "Pressure controls size"))),
    ];
    for pair in order.windows(2) {
        assert!(pair[0].1 < pair[1].1, "{} comes before {}: {order:?}", pair[0].0, pair[1].0);
    }

    // After Reset Tool: Airbrush and Pressure for Size off, Smoothing 10 %, Angle 0°.
    let b = brush(&h);
    assert!(!b.build_up && !b.pressure_size, "Airbrush and Pressure for Size start off");
    assert_eq!(field(&h, "Smoothing").accesskit_node().numeric_value(), Some(10.0), "Smoothing starts at 10 %");
    assert_eq!(field(&h, "Angle").accesskit_node().numeric_value(), Some(0.0), "the Angle starts at 0°");

    let tips = [
        (button(&h, "Build-up"), "Enable airbrush-style build-up effects"),
        (field(&h, "Smoothing"), "Set smoothing for stroke\nUse higher values to reduce the shakiness of brush strokes"),
        (button(&h, "Smoothing options"), "Set additional smoothing options"),
        (field(&h, "Angle"), "Set the brush angle"),
        (button(&h, "Pressure controls size"), "Always use Pressure for Size. When off, Brush Preset controls pressure"),
    ];
    for (node, tip) in tips {
        assert_eq!(node.accesskit_node().description().as_deref(), Some(tip));
    }
}

#[test]
fn smoothing_and_the_angle_keep_their_measured_ranges_with_the_alerts() {
    // (field, typed, kept, an alert, the "Invalid numeric entry" alert)
    let rows: [(&str, String, f32, bool, bool); 7] = [
        ("Smoothing", "150".into(), 1.0, true, false),
        ("Smoothing", "-3".into(), 0.0, true, false),
        ("Smoothing", "0".into(), 0.0, false, false),
        ("Angle", "400".into(), 180.0, true, false),
        ("Angle", "-200".into(), -180.0, true, false),
        ("Angle", local("45.5"), 45.0, true, true),
        ("Angle", "abc".into(), 12.0, true, true),
    ];
    for (name, typed, kept, alert, invalid) in rows {
        let mut h = bar();
        h.state_mut().run("tools.setBrush", json!({"brush": {"angle": 12.0}})).unwrap();
        h.run_steps(2);
        type_into(&mut h, name, &typed);
        let what = format!("Mixer Brush {name} {typed:?}");
        let value = if name == "Angle" { brush(&h).angle } else { brush(&h).smoothing.amount };
        assert!((value - kept).abs() < 1e-6, "{what}: keeps {kept}, got {value}");
        let shown = alerts(&h);
        assert_eq!(shown.len(), usize::from(alert), "{what}: {shown:?}");
        if let Some(message) = shown.first() {
            assert_eq!(message.starts_with("Invalid numeric entry"), invalid, "{what}: {message}");
        }
    }
}

#[test]
fn the_controls_edit_the_mixer_brushs_own_brush_and_the_angle_is_the_brush_settings_angle() {
    let mut h = bar();
    let brush_tool = {
        let app = h.state_mut();
        pick(app, Tool::Brush);
        let kept = (*app.session.tools.brush).clone();
        pick(app, Tool::MixerBrush);
        kept
    };
    h.run_steps(2);
    button(&h, "Build-up").click();
    h.run_steps(2);
    button(&h, "Pressure controls size").click();
    h.run_steps(2);
    type_into(&mut h, "Smoothing", "30");
    type_into(&mut h, "Angle", "45");
    let mixer = brush(&h).clone();
    assert!(mixer.build_up && mixer.pressure_size, "the toggles are on");
    assert!((mixer.smoothing.amount - 0.3).abs() < 1e-6 && mixer.angle == 45.0, "Smoothing {} Angle {}", mixer.smoothing.amount, mixer.angle);

    pick(h.state_mut(), Tool::Brush);
    h.run_steps(2);
    let b = brush(&h);
    assert_eq!(
        (b.build_up, b.pressure_size, b.smoothing.amount, b.angle),
        (brush_tool.build_up, brush_tool.pressure_size, brush_tool.smoothing.amount, brush_tool.angle),
        "the Brush keeps its own values"
    );
    pick(h.state_mut(), Tool::MixerBrush);
    h.run_steps(2);
    let b = brush(&h);
    assert_eq!((b.build_up, b.pressure_size, b.smoothing.amount, b.angle), (true, true, mixer.smoothing.amount, 45.0), "the Mixer Brush's come back");
    assert_eq!(field(&h, "Angle").accesskit_node().numeric_value(), Some(45.0));

    // The Brush Settings panel edits the active tool's brush through `tools.setBrush`.
    h.state_mut().run("tools.setBrush", json!({"brush": {"angle": 60.0}})).unwrap();
    h.run_steps(2);
    assert_eq!(field(&h, "Angle").accesskit_node().numeric_value(), Some(60.0), "the field shows the panel's angle");
}

#[test]
fn the_gear_opens_the_four_smoothing_options() {
    let mut h = bar();
    button(&h, "Smoothing options").click();
    h.run_steps(4);
    for option in ["Pulled String Mode", "Stroke Catch-up", "Catch-up on Stroke End", "Adjust for Zoom"] {
        assert!(h.query_by_role_and_label(Role::CheckBox, option).is_some(), "the popup shows {option}");
    }
}
