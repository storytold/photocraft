//! #31522: Path Blur's Strobe Strength and Strobe Flashes controls are greyed with their saved
//! values kept when no path is present (`paths: []`), and enabled when a path is present.

use egui::vec2;
use egui_kittest::Harness;
use photocraft_ui_egui::{
    PhotocraftApp,
    control::{ControlRequest, Reply, handle},
    dialogs, filter_dialog, i18n,
    theme::AppTheme,
};
use serde_json::{Map, Value, json};

const COMMAND: &str = "filter.blurGallery.pathBlur";

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    crate::longer_scratch_wait();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 24, "background": "black"})).unwrap();
    let h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 800.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let _language = i18n::language_scope(i18n::Lang::EN);
            dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, AppTheme::pro());
    h
}

fn open_smart(recorded: Value) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness();
    let map: Map<String, Value> = recorded.as_object().cloned().unwrap();
    filter_dialog::open_smart_edit(h.state_mut(), COMMAND, &map, json!({})).unwrap();
    h.run_steps(3);
    h
}

fn control_raw(h: &mut Harness<'_, Box<PhotocraftApp>>, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _rx) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("{method} did not finish") };
    h.run_steps(3);
    reply
}

fn find<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => map.get(key).or_else(|| map.values().find_map(|v| find(v, key))),
        Value::Array(items) => items.iter().find_map(|v| find(v, key)),
        _ => None,
    }
}

fn field(h: &mut Harness<'_, Box<PhotocraftApp>>, key: &str) -> Value {
    let inspected = control_raw(h, "ui.inspect", json!({}));
    assert_eq!(inspected["ok"], true, "ui.inspect: {inspected}");
    find(&inspected["result"], key).cloned().unwrap()
}

/// Whether the numeric row `key` accepts input: a disabled row refuses a new value.
fn takes_input(h: &mut Harness<'_, Box<PhotocraftApp>>, key: &str, candidate: f64) -> bool {
    let before = field(h, key);
    let reply = control_raw(h, "ui.dialog.set", json!({"dialog": "top", "field": key, "value": candidate}));
    let ok = reply["ok"] == true;
    if ok {
        let restore = control_raw(h, "ui.dialog.set", json!({"dialog": "top", "field": key, "value": before}));
        assert_eq!(restore["ok"], true, "restore {key}: {restore}");
    }
    ok
}

#[test]
fn empty_paths_greys_strobe_controls_and_preserves_saved_values() {
    let mut h = open_smart(json!({
        "paths": [],
        "strobeStrength": 50,
        "strobeFlashes": 6,
    }));
    assert!(!takes_input(&mut h, "strobeStrength", 80.0), "Strobe Strength is greyed with no path");
    assert!(!takes_input(&mut h, "strobeFlashes", 10.0), "Strobe Flashes is greyed with no path");
    assert_eq!(field(&mut h, "strobeStrength").as_f64(), Some(50.0), "saved Strobe Strength is kept");
    assert_eq!(field(&mut h, "strobeFlashes").as_f64(), Some(6.0), "saved Strobe Flashes is kept");
}

/// Both rows are whole numbers: a fraction entered in the dialog reads back rounded, as the engine renders it.
#[test]
fn strobe_controls_take_whole_numbers() {
    let mut h = harness();
    filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(3);
    for (key, entered, whole) in [("strobeStrength", 33.6, 34.0), ("strobeFlashes", 7.4, 7.0)] {
        let reply = control_raw(&mut h, "ui.dialog.set", json!({"dialog": "top", "field": key, "value": entered}));
        assert_eq!(reply["ok"], true, "set {key}: {reply}");
        assert_eq!(field(&mut h, key).as_f64(), Some(whole), "{key} entered as {entered}");
    }
}

#[test]
fn default_or_non_empty_paths_keep_strobe_controls_enabled() {
    let mut h = harness();
    filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(3);
    assert!(takes_input(&mut h, "strobeStrength", 80.0), "Strobe Strength is enabled on default path");
    assert!(takes_input(&mut h, "strobeFlashes", 10.0), "Strobe Flashes is enabled on default path");

    let mut h = open_smart(json!({
        "paths": [{"points": [[0.2, 0.5], [0.8, 0.5]], "speed": 50.0, "taper": 0.0}],
        "strobeStrength": 50,
        "strobeFlashes": 6,
    }));
    assert!(takes_input(&mut h, "strobeStrength", 80.0), "Strobe Strength is enabled with a path");
    assert!(takes_input(&mut h, "strobeFlashes", 10.0), "Strobe Flashes is enabled with a path");
}
