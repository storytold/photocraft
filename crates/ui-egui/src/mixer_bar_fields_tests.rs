//! #11951: the Mixer Brush bar's Wet, Load, Mix and Flow, measured on the reference application. Load and Flow hold
//! 1 to 100 %, Wet and Mix 0 to 100 %; a typed value past the range keeps the closest one with the "Closest value
//! inserted" alert, 0 in Wet or Mix is taken without one. Mix is greyed out and empty while Wet is 0. The five controls
//! carry the measured tooltips, and `tools.setBrush` keeps the Mixer Brush's Load and Flow at 1 % or more.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Mixer Brush's options bar at Wet, Load, Mix and Flow 50 %, with the dialog host that draws its alerts.
fn bar() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    crate::tool_memory::select(&mut app, Tool::MixerBrush);
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"mixer": {"wet": 0.5, "load": 0.5, "mix": 0.5, "flow": 0.5}}})).unwrap();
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

/// The whole number after "between " in an alert's message: its range's low end.
fn low_end(message: &str) -> Option<&str> {
    let rest = message.split_once("between ")?.1;
    Some(&rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())])
}

type Read = fn(&PhotocraftApp) -> f32;

fn wet(app: &PhotocraftApp) -> f32 {
    app.session.tools.brush.mixer.wet
}

fn load(app: &PhotocraftApp) -> f32 {
    app.session.tools.brush.mixer.load
}

fn mix(app: &PhotocraftApp) -> f32 {
    app.session.tools.brush.mixer.mix
}

fn flow(app: &PhotocraftApp) -> f32 {
    app.session.tools.brush.mixer.flow
}

#[test]
fn a_typed_value_past_the_range_keeps_the_closest_with_the_measured_alert() {
    // (field, typed, kept, the alert's low end; `None` for no alert)
    let rows: [(&str, &str, f32, Option<&str>, Read); 10] = [
        ("Load", "0", 0.01, Some("1"), load),
        ("Flow", "0", 0.01, Some("1"), flow),
        ("Load", "150", 1.0, Some("1"), load),
        ("Flow", "150", 1.0, Some("1"), flow),
        ("Wet", "150", 1.0, Some("0"), wet),
        ("Mix", "150", 1.0, Some("0"), mix),
        ("Wet", "-5", 0.0, Some("0"), wet),
        ("Mix", "-1", 0.0, Some("0"), mix),
        ("Wet", "0", 0.0, None, wet),
        ("Mix", "0", 0.0, None, mix),
    ];
    for (name, typed, kept, low, read) in rows {
        let mut h = bar();
        type_into(&mut h, name, typed);
        let what = format!("Mixer Brush {name} {typed}");
        assert!((read(h.state()) - kept).abs() < 1e-6, "{what}: keeps {kept}, got {}", read(h.state()));
        let shown = alerts(&h);
        match low {
            Some(low) => {
                assert_eq!(shown.len(), 1, "{what}: one alert, got {shown:?}");
                assert!(shown[0].contains("Closest value inserted"), "{what}: {shown:?}");
                assert_eq!(low_end(&shown[0]), Some(low), "{what}: the alert names {low} % as the low end: {shown:?}");
            }
            None => assert!(shown.is_empty(), "{what}: no alert, got {shown:?}"),
        }
    }
}

#[test]
fn set_brush_keeps_the_mixer_load_and_flow_at_one_percent() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("tools.setBrush", json!({"brush": {"mixer": {"load": 0.0, "flow": 0.0, "wet": 0.0, "mix": 0.0}}})).unwrap();
    let m = &app.session.tools.brush.mixer;
    assert_eq!((m.load, m.flow), (0.01, 0.01), "Load and Flow 0 store 1 %");
    assert_eq!((m.wet, m.mix), (0.0, 0.0), "Wet and Mix keep 0");
    app.run("tools.setBrush", json!({"mixer": {"load": 0.0}})).unwrap();
    assert_eq!(app.session.tools.brush.mixer.load, 0.01, "the top-level form too");
    app.run("tools.setBrush", json!({"mixer": {"flow": 0.4}})).unwrap();
    assert_eq!(app.session.tools.brush.mixer.flow, 0.4, "a value in range is stored as given");
}

#[test]
fn mix_is_greyed_out_and_empty_while_wet_is_zero_and_comes_back_with_its_value() {
    let mut h = bar();
    type_into(&mut h, "Wet", "0");
    let node = field(&h, "Mix");
    assert!(node.accesskit_node().is_disabled(), "Mix is greyed out while Wet is 0");
    assert_eq!(node.accesskit_node().numeric_value(), None, "and shows no value");
    assert_eq!(mix(h.state()), 0.5, "the stored Mix stays");
    type_into(&mut h, "Wet", "40");
    let node = field(&h, "Mix");
    assert!(!node.accesskit_node().is_disabled(), "Mix takes input again once Wet is above 0");
    assert_eq!(node.accesskit_node().numeric_value(), Some(50.0), "with its stored value");
}

#[test]
fn the_five_controls_carry_the_measured_tooltips() {
    let h = bar();
    let tips = [
        ("Wet", "Set the amount of paint picked up from the Canvas"),
        ("Load", "Set the amount of paint on the brush"),
        ("Mix", "Set the color mixing ratio for stroke"),
        ("Flow", "Set flow rate for stroke"),
    ];
    for (name, tip) in tips {
        assert_eq!(field(&h, name).accesskit_node().description().as_deref(), Some(tip), "{name}");
    }
    let sample_all = h.get_by_role_and_label(Role::CheckBox, "Sample All Layers");
    assert_eq!(sample_all.accesskit_node().description().as_deref(), Some("Pick up wet paint from all layers"));
}
