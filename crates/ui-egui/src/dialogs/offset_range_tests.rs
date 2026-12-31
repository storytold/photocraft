//! #31294: Offset's Horizontal and Vertical fields accept at most twice the document's canvas size in each direction,
//! round typed fractions with the same range alert, alert and restore on an emptied field, revert letters silently,
//! clamp remembered values for smaller canvases, and title their alerts "Offset", while the `filter.other.offset`
//! command keeps accepting values past those limits.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services};

const COMMAND: &str = "filter.other.offset";

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness(width: u32, height: u32) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": width, "height": height})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(2);
    h
}

fn open_offset(h: &mut H, smart_filter: bool) -> DialogId {
    let id = if smart_filter {
        crate::filter_dialog::open_smart_edit(h.state_mut(), COMMAND, &Map::new(), Value::Null).unwrap()
    } else {
        crate::filter_dialog::open(h.state_mut(), COMMAND).unwrap()
    };
    h.run_steps(4);
    id
}

fn messages(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

fn type_and_tab(h: &mut H, label: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

fn dismiss_alert(h: &mut H) {
    h.key_press(Key::Enter);
    h.run_steps(4);
}

#[test]
fn limits_follow_twice_canvas_size_and_alert_titled_offset() {
    for smart_filter in [false, true] {
        let mut h = harness(40, 20);
        let id = open_offset(&mut h, smart_filter);

        type_and_tab(&mut h, "Horizontal", "99999");
        assert_eq!(messages(&h), ["An integer between -80 and 80 is required. Closest value inserted."], "smart filter: {smart_filter}");
        h.get_by_role_and_label(Role::AlertDialog, "Offset");
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Horizontal").accesskit_node().numeric_value(), Some(80.0), "smart filter: {smart_filter}");
        dismiss_alert(&mut h);
        assert!(messages(&h).is_empty(), "Enter closes the alert");

        type_and_tab(&mut h, "Vertical", "-99999");
        assert_eq!(messages(&h), ["An integer between -40 and 40 is required. Closest value inserted."], "smart filter: {smart_filter}");
        h.get_by_role_and_label(Role::AlertDialog, "Offset");
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Vertical").accesskit_node().numeric_value(), Some(-40.0), "smart filter: {smart_filter}");
        let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Offset stays open").fields();
        assert_eq!(fields.int("horizontal"), Some(80));
        assert_eq!(fields.int("vertical"), Some(-40));
    }

    // 1000 x 7 px document -> limits are -2000..=2000 and -14..=14.
    let mut h = harness(1000, 7);
    let _id = open_offset(&mut h, false);

    type_and_tab(&mut h, "Horizontal", "99999");
    let msgs = messages(&h);
    assert_eq!(msgs.len(), 1, "one alert for Horizontal on 1000x7: {msgs:?}");
    assert!(msgs[0].contains("2,000") || msgs[0].contains("2000"), "names 2000 limit: {msgs:?}");
    h.get_by_role_and_label(Role::AlertDialog, "Offset");
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Horizontal").accesskit_node().numeric_value(), Some(2000.0));
    dismiss_alert(&mut h);

    type_and_tab(&mut h, "Vertical", "-99999");
    assert_eq!(messages(&h), ["An integer between -14 and 14 is required. Closest value inserted."]);
    h.get_by_role_and_label(Role::AlertDialog, "Offset");
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Vertical").accesskit_node().numeric_value(), Some(-14.0));
}

#[test]
fn typed_fraction_rounds_with_same_offset_range_alert() {
    let mut h = harness(40, 20);
    let id = open_offset(&mut h, false);

    type_and_tab(&mut h, "Horizontal", "5.6");
    assert_eq!(messages(&h), ["An integer between -80 and 80 is required. Closest value inserted."]);
    h.get_by_role_and_label(Role::AlertDialog, "Offset");
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Horizontal").accesskit_node().numeric_value(), Some(6.0));
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Offset stays open").fields();
    assert_eq!(fields.int("horizontal"), Some(6));
}

#[test]
fn emptied_field_alerts_and_restores_previous_value() {
    let mut h = harness(40, 20);
    let steps = h.state().session.active().unwrap().history.entries().len();
    let id = open_offset(&mut h, false);

    // Put a non-zero value in Horizontal first so we verify it restores the previous value, not 0.
    type_and_tab(&mut h, "Horizontal", "12");
    assert!(messages(&h).is_empty(), "12 is in range");
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Horizontal").accesskit_node().numeric_value(), Some(12.0));

    // Empty and Tab away.
    h.get_by_role_and_label(Role::SpinButton, "Horizontal").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);

    assert_eq!(messages(&h), ["Invalid numeric entry. An integer between -80 and 80 is required. Previous value inserted."]);
    h.get_by_role_and_label(Role::AlertDialog, "Offset");
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Horizontal").accesskit_node().numeric_value(), Some(12.0));
    dismiss_alert(&mut h);
    assert!(messages(&h).is_empty());

    // Empty and click OK: alert opens, Offset stays open, previous value is back, nothing applied.
    h.get_by_role_and_label(Role::SpinButton, "Horizontal").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);

    assert_eq!(messages(&h), ["Invalid numeric entry. An integer between -80 and 80 is required. Previous value inserted."]);
    h.get_by_role_and_label(Role::AlertDialog, "Offset");
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Offset stays open").fields();
    assert_eq!(fields.int("horizontal"), Some(12));
    assert_eq!(h.state().session.active().unwrap().history.entries().len(), steps, "nothing was applied");
}

#[test]
fn letters_revert_to_previous_value_without_alert() {
    let mut h = harness(40, 20);
    let id = open_offset(&mut h, false);

    type_and_tab(&mut h, "Horizontal", "12");
    assert!(messages(&h).is_empty());

    type_and_tab(&mut h, "Horizontal", "abc");
    assert!(messages(&h).is_empty(), "letters raise no alert");
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Horizontal").accesskit_node().numeric_value(), Some(12.0));
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Offset stays open").fields();
    assert_eq!(fields.int("horizontal"), Some(12));
}

#[test]
fn remembered_values_past_smaller_canvas_open_clamped() {
    let mut h = harness(1000, 1000);
    let _id = open_offset(&mut h, false);

    type_and_tab(&mut h, "Horizontal", "500");
    type_and_tab(&mut h, "Vertical", "-300");
    assert!(messages(&h).is_empty());
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(5);

    // Open a smaller 40 x 20 document; remembered 500 and -300 must open clamped to 80 and -40.
    h.state_mut().run("file.new", json!({"width": 40, "height": 20})).unwrap();
    let id = open_offset(&mut h, false);
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Offset opens").fields();
    assert_eq!(fields.int("horizontal"), Some(80));
    assert_eq!(fields.int("vertical"), Some(-40));
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Horizontal").accesskit_node().numeric_value(), Some(80.0));
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Vertical").accesskit_node().numeric_value(), Some(-40.0));
}

#[test]
fn offset_command_still_accepts_values_past_dialog_limits() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    for shift in [30_000, -30_000, 99_999] {
        app.run(COMMAND, json!({"horizontal": shift, "vertical": -shift, "undefinedAreas": "wrap"})).unwrap_or_else(|e| panic!("shift {shift} failed: {e}"));
    }
}

#[test]
fn other_dialogs_keep_their_limits_and_alert_titles() {
    let mut h = harness(40, 20);
    crate::filter_dialog::open(h.state_mut(), "filter.pixelate.mosaic").unwrap();
    h.run_steps(4);

    type_and_tab(&mut h, "Cell Size", "99999");
    assert_eq!(messages(&h).len(), 1);
    h.get_by_role_and_label(Role::AlertDialog, "PhotoCraft");
    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Cell Size").accesskit_node().numeric_value(), Some(200.0));
}
