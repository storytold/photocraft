//! #17864: a value typed into the Character panel's size, leading, tracking, scale or baseline shift field outside
//! its range shows the closest-value alert once and the closest limit is applied in one history step; size and leading
//! shown in points go down to 0.01 pt, in px or mm they keep 0.1 pt. The expected limits are the reference
//! application's measured ones from the issue.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_doc::text::CharStyle;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const CLOSEST: &str = "Closest value inserted";

/// One selected type layer at 24 pt with 36 pt leading, its type shown in `type_units` ("points", "pixels", "mm").
fn one_layer(type_units: &str) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "resolution": 72})).unwrap();
    app.run("prefs.set", json!({"path": "unitsAndRulers.typeUnits", "value": type_units})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let made = app.run("type.create", json!({"text": "Range", "font": "Inter", "size": 24, "x": 40, "y": 80})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    app.run("type.setStyle", json!({"layer": id.0, "leading": 36})).unwrap();
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    (app, id)
}

/// The Character panel with the dialog host that draws its alerts.
fn harness(app: Box<PhotocraftApp>) -> H {
    // Wait for the font scan: while it runs the panels repaint every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(760.0, 1200.0)).with_max_steps(16).build_app(
        move |ui, app: &mut PhotocraftApp| {
            ui.set_width(340.0);
            super::character_panel(app, ui, false);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn style(h: &H, id: LayerId) -> CharStyle {
    super::super::text_layer(&h.state().session.active().unwrap().doc, id).unwrap().char_runs()[0].style.clone()
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

/// The messages of the open alerts.
fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

/// What `ui.inspect` reports, as an agent reads it.
fn inspect(h: &mut H) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.inspect", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect answers at once") };
    reply["result"].clone()
}

/// Selects the text of the number field named `name`, types `text` and commits it with Enter.
fn type_into(h: &mut H, name: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.trim_end_matches(':') == name))
        .unwrap_or_else(|| panic!("the {name} field"))
        .click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// The value a field edits, in the unit the field shows in points (scales in percent).
fn read(field: &str, s: &CharStyle) -> f32 {
    match field {
        "Font size" => s.size_pt,
        "Leading" => s.leading_pt.unwrap_or(f32::NAN),
        "Tracking" => s.tracking,
        "Vertical scale" => s.vertical_scale * 100.0,
        "Horizontal scale" => s.horizontal_scale * 100.0,
        "Baseline shift" => s.baseline_shift_pt,
        _ => panic!("no such field {field}"),
    }
}

/// Whether `got` is `want`, to a part in ten thousand (f32 values that went through JSON).
fn near(got: f32, want: f32) -> bool {
    (got - want).abs() <= want.abs().max(1.0) * 1e-4
}

#[test]
fn typed_values_outside_a_range_insert_the_closest_limit_with_one_alert_and_one_history_step() {
    // (field, typed, the value the reference keeps)
    let cases = [
        ("Font size", "2000", 1296.0),
        ("Font size", "0", 0.01),
        ("Font size", "-5", 0.01),
        ("Leading", "0", 0.01),
        ("Leading", "6000", 5000.0),
        ("Tracking", "-2000", -1000.0),
        ("Tracking", "20000", 10000.0),
        ("Vertical scale", "5000", 1000.0),
        ("Horizontal scale", "5000", 1000.0),
        ("Baseline shift", "9000", 1296.0),
        ("Baseline shift", "-9000", -1296.0),
    ];
    for (field, typed, kept) in cases {
        let what = format!("{field} {typed}");
        let (app, id) = one_layer("points");
        let mut h = harness(app);
        let steps = history(&h);
        type_into(&mut h, field, typed);
        let got = read(field, &style(&h, id));
        assert!(near(got, kept), "{what}: the closest limit {kept} is applied, got {got}");
        assert_eq!(history(&h), steps + 1, "{what}: the clamped change is one history step");
        let shown = alerts(&h);
        assert_eq!(shown.len(), 1, "{what}: one alert, got {shown:?}");
        assert!(shown[0].contains(CLOSEST), "{what}: {shown:?}");
        let dialogs = inspect(&mut h)["dialogs"].to_string();
        assert!(dialogs.contains(CLOSEST), "{what}: ui.inspect lists the alert: {dialogs}");
        h.get_by_label("OK").click();
        h.run_steps(4);
        assert!(alerts(&h).is_empty(), "{what}: OK closes the alert");
        assert!(near(read(field, &style(&h, id)), kept), "{what}: the value stays after OK");
        assert_eq!(history(&h), steps + 1, "{what}: closing the alert adds no history step");
    }
}

/// The size alert names the 0.01 pt minimum with the UI locale's decimal separator, and Enter closes it.
#[test]
fn the_size_alert_names_the_hundredth_point_minimum_and_enter_closes_it() {
    let (app, _) = one_layer("points");
    let mut h = harness(app);
    type_into(&mut h, "Font size", "0");
    let format = crate::i18n::framework_i18n().format();
    let minimum = format.number_ungrouped(0.01, 2);
    let shown = alerts(&h);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].contains(&minimum), "the alert names the {minimum} pt minimum: {shown:?}");
    for _ in 0..4 {
        if alerts(&h).is_empty() {
            break;
        }
        h.key_press(Key::Enter);
        h.run_steps(4);
    }
    assert!(alerts(&h).is_empty(), "Enter closes the alert: {:?}", alerts(&h));
}

#[test]
fn values_in_range_set_without_an_alert() {
    let cases = [
        ("Font size", "0.01", 0.01),
        ("Font size", "64", 64.0),
        ("Leading", "0.01", 0.01),
        ("Tracking", "50", 50.0),
        ("Vertical scale", "150", 150.0),
        ("Baseline shift", "12", 12.0),
    ];
    for (field, typed, set) in cases {
        let what = format!("{field} {typed}");
        let (app, id) = one_layer("points");
        let mut h = harness(app);
        let steps = history(&h);
        type_into(&mut h, field, typed);
        let got = read(field, &style(&h, id));
        assert!(near(got, set), "{what}: set as typed, got {got}");
        assert_eq!(history(&h), steps + 1, "{what}: one history step");
        assert!(alerts(&h).is_empty(), "{what}: no alert: {:?}", alerts(&h));
    }
}

/// Fields shown in px or mm keep today's 0.1 pt minimum (the reference was not measured there); the clamp still alerts.
#[test]
fn size_and_leading_in_pixels_or_millimetres_keep_the_tenth_point_minimum() {
    for units in ["pixels", "mm"] {
        for field in ["Font size", "Leading"] {
            let what = format!("{units} {field}");
            let (app, id) = one_layer(units);
            let mut h = harness(app);
            type_into(&mut h, field, "0");
            let got = read(field, &style(&h, id));
            // The unit's own display may round the kept minimum up a little; it never goes below 0.1 pt.
            assert!((0.1 - 1e-4..0.2).contains(&got), "{what}: 0.1 pt stays the minimum, got {got}");
            assert_eq!(alerts(&h).len(), 1, "{what}: the clamp alerts: {:?}", alerts(&h));
        }
    }
}
