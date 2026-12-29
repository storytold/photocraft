//! #28045: a Clip value typed outside 0.00 to 9.99 in Auto Color Correction Options takes the closest value and shows
//! the alert "A number between 0.00 and 9.99 is required. Closest value inserted."; a value in range rounds to two
//! decimals without one. The Enter that commits a value past the range answers the alert: the dialog stays open.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::dialogs::auto_color_options::AutoOptionsDialog;
use crate::{PhotocraftApp, adjust_dialog, dialogs};

type H = Harness<'static, Box<PhotocraftApp>>;

const ALERT: &str = "A number between 0.00 and 9.99 is required. Closest value inserted.";
const SHADOWS: &str = "Clip shadows";
const HIGHLIGHTS: &str = "Clip highlights";

/// The Levels dialog over a small RGB document, with Auto Color Correction Options open over it on Enhance
/// Monochromatic Contrast, whose Clip fields are enabled.
fn options_dialog() -> H {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let mut app = PhotocraftApp::new(session, Default::default());
    app.use_en_us_number_region_in_raw_ui();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    adjust_dialog::open(h.state_mut(), "image.adjustments.levels").unwrap();
    h.run_steps(5);
    h.get_by_role_and_label(Role::Button, "Options…").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::RadioButton, "Enhance Monochromatic Contrast").click();
    h.run_steps(4);
    assert!(options_open(&h), "Options… opened the dialog");
    h
}

fn options_open(h: &H) -> bool {
    h.state().framework.dialogs.is_open::<AutoOptionsDialog>()
}

/// Types `text` into the field named `label` and commits it with `key` (Enter or Tab).
fn type_into(h: &mut H, label: &str, text: &str, key: egui::Key) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.to_owned()));
    h.run_steps(1);
    h.key_press(key);
    h.run_steps(4);
}

/// The messages of the open framework alerts.
fn alerts(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

/// The dialog's two clips, in percent.
fn clips(h: &H) -> (f64, f64) {
    let fields = h.state().framework.dialogs.get::<AutoOptionsDialog>().and_then(craft::ui::dialog::StackDialog::json_fields).expect("the options dialog");
    (fields["clipShadows"].as_f64().unwrap(), fields["clipHighlights"].as_f64().unwrap())
}

#[test]
fn a_clip_past_the_range_takes_the_closest_value_and_alerts() {
    for (label, typed, want) in [(SHADOWS, "20", 9.99), (SHADOWS, "-1", 0.0), (HIGHLIGHTS, "20", 9.99), (HIGHLIGHTS, "10", 9.99)] {
        let mut h = options_dialog();
        type_into(&mut h, label, typed, egui::Key::Enter);
        assert_eq!(alerts(&h), vec![ALERT.to_string()], "{label} {typed}: one alert");
        let (shadows, highlights) = clips(&h);
        assert_eq!(if label == SHADOWS { shadows } else { highlights }, want, "{label} {typed}");
        assert!(options_open(&h), "{label} {typed}: the options dialog stays open");
    }
}

/// Tab commits the value and leaves the dialog open (Enter in range is OK, as in every dialog).
#[test]
fn a_clip_in_range_rounds_to_two_decimals_without_an_alert() {
    let mut h = options_dialog();
    type_into(&mut h, SHADOWS, "5.678", egui::Key::Tab);
    assert!(alerts(&h).is_empty(), "no alert: {:?}", alerts(&h));
    assert_eq!(clips(&h).0, 5.68);
    let field = h.get_by_role_and_label(Role::SpinButton, SHADOWS).accesskit_node().value().unwrap_or_default().to_string();
    assert!(field.contains("5.68"), "the field shows 5.68: {field}");
}

/// Sends `method` through the control channel and runs the passes the window host injects its input in.
fn control(h: &mut H, method: &str, params: serde_json::Value) {
    let ctx = h.ctx.clone();
    let (req, _rx) = crate::control::ControlRequest::new(method, params);
    let _ = crate::control::handle(h.state_mut(), &ctx, &req);
    h.run_steps(12);
}

/// Synthetic keys arrive one pass at a time, as an automation client or a real keyboard sends them: the Enter that
/// commits a value past the range still answers the alert, not OK.
#[test]
fn a_clip_past_the_range_typed_through_the_control_channel_keeps_the_dialog_open() {
    let mut h = options_dialog();
    control(&mut h, "ui.click", json!({"label": SHADOWS}));
    control(&mut h, "ui.key", json!({"key": "A", "command": true}));
    control(&mut h, "ui.type", json!({"text": "20"}));
    control(&mut h, "ui.key", json!({"key": "Enter"}));
    assert_eq!(alerts(&h), vec![ALERT.to_string()], "one alert");
    assert!(options_open(&h), "the options dialog stays open under the alert");
    assert_eq!(clips(&h).0, 9.99);
}

/// The whole app, driven only through the control channel as an automation client drives it: Levels from the menu,
/// Options…, a Clip value past the range typed and committed with Enter. The app's own Enter handling must not take
/// the key as OK of the options dialog either.
#[test]
fn in_the_whole_app_the_alert_shows_over_the_options_dialog() {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    let mut app = PhotocraftApp::new(session, Default::default());
    app.use_en_us_number_region_in_raw_ui();
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    control(&mut h, "ui.menu.invoke", json!({"id": "image.adjustments.levels"}));
    control(&mut h, "ui.click", json!({"label": "Options…"}));
    control(&mut h, "ui.click", json!({"label": "Enhance Monochromatic Contrast"}));
    assert!(options_open(&h), "Options… opened the dialog");
    control(&mut h, "ui.click", json!({"label": SHADOWS}));
    control(&mut h, "ui.key", json!({"key": "A", "command": true}));
    control(&mut h, "ui.type", json!({"text": "20"}));
    control(&mut h, "ui.key", json!({"key": "Enter"}));
    h.run_steps(48);
    assert_eq!(alerts(&h), vec![ALERT.to_string()], "one alert");
    assert!(options_open(&h), "the options dialog stays open under the alert");
    assert_eq!(clips(&h).0, 9.99);
    assert!(h.query_by_label("Save as defaults").is_some(), "the options dialog is still shown under the alert");
    // The alert's OK, focused, answers it; the options dialog is back.
    control(&mut h, "ui.key", json!({"key": "Space"}));
    h.run_steps(24);
    assert!(alerts(&h).is_empty(), "the alert closed: {:?}", alerts(&h));
    assert!(options_open(&h), "the options dialog is still open after the alert");
}
