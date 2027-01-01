//! #31294: Offset's Horizontal and Vertical fields accept at most twice the document's canvas size in each direction,
//! round typed fractions with the same range alert, alert and restore on an emptied field, revert letters silently,
//! clamp remembered menu values for smaller canvases, and title their alerts "Offset". Recorded action steps and
//! smart filters keep their shifts until edited, and the `filter.other.offset` command accepts shifts past the limits.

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
fn offset_alerts_follow_the_normalized_filter_id() {
    let mut h = harness(40, 20);
    let spec = photocraft_engine::commands::find(COMMAND).unwrap();
    // Use the spec opener to exercise a hosted filter-layer key without registering another command.
    let key = format!("{}{}", photocraft_engine::filter_layer::NEW_PREFIX, COMMAND.strip_prefix("filter.").unwrap());
    crate::filter_dialog::open_with_spec(h.state_mut(), &key, spec.label, spec.params, Map::new());
    h.run_steps(4);

    type_and_tab(&mut h, "Horizontal", "99999");
    assert_eq!(messages(&h), ["An integer between -80 and 80 is required. Closest value inserted."]);
    h.get_by_role_and_label(Role::AlertDialog, "Offset");
    dismiss_alert(&mut h);

    h.get_by_role_and_label(Role::SpinButton, "Vertical").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);

    assert_eq!(messages(&h), ["Invalid numeric entry. An integer between -40 and 40 is required. Previous value inserted."]);
    h.get_by_role_and_label(Role::AlertDialog, "Offset");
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
fn recorded_editor_confirms_the_steps_shifts_on_a_smaller_canvas() {
    let mut h = harness(40, 20);
    let ctx = h.ctx.clone();
    let menu = open_offset(&mut h, false);
    for (field, value) in [("horizontal", 12), ("vertical", 7)] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, menu, field, json!(value)).unwrap();
    }
    crate::dialogs::confirm(h.state_mut(), &ctx, menu).unwrap();

    for (step, horizontal, vertical) in
        [(json!({"horizontal": 501, "vertical": -303, "undefinedAreas": "wrap"}), 501_i32, -303_i32), (json!({"horizontal": 80}), 80, 0), (Value::Null, 0, 0)]
    {
        let start = h.state().session.journal.len();
        let id = crate::panels::actions::open_recorded_editor(h.state_mut(), COMMAND, &step).unwrap();
        h.run_steps(4);
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Horizontal").accesskit_node().numeric_value(), Some(f64::from(horizontal.clamp(-80, 80))));
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Vertical").accesskit_node().numeric_value(), Some(f64::from(vertical.clamp(-40, 40))));
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        let (_, sent) = h.state().session.journal[start..].iter().find(|(cmd, _)| cmd == COMMAND).expect("command journaled");
        assert_eq!((sent["horizontal"].as_i64(), sent["vertical"].as_i64()), (Some(i64::from(horizontal)), Some(i64::from(vertical))));
    }
}

#[test]
fn smart_offset_keeps_the_opening_shifts_until_that_axis_is_edited() {
    let mut h = harness(40, 20);
    let ctx = h.ctx.clone();
    h.state_mut().run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let recorded = json!({"horizontal": 1010, "vertical": -47, "undefinedAreas": "wrap"});
    h.state_mut().run(COMMAND, recorded.clone()).unwrap();
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    let stored_horizontal = |h: &H| crate::smart_filter_dialog::tests::smart(h.state(), layer).smart_filters[0].params["horizontal"].as_i64();

    for edit in [false, true] {
        let target = crate::smart_filter_dialog::target(h.state(), layer, 0).unwrap();
        let id = crate::filter_dialog::open_smart_edit(h.state_mut(), COMMAND, recorded.as_object().unwrap(), target).unwrap();
        h.run_steps(4);
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Horizontal").accesskit_node().numeric_value(), Some(80.0));
        assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Vertical").accesskit_node().numeric_value(), Some(-40.0));
        if edit {
            h.state_mut().framework.dialogs.set_json_field(&ctx, id, "horizontal", json!(3)).unwrap();
            h.run_steps(2);
            h.get_by_label("Cancel").click_modifiers(Modifiers::ALT);
            h.run_steps(4);
            let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
            assert_eq!(fields.int("horizontal"), Some(1010), "Reset restores the stored shift");
            type_and_tab(&mut h, "Horizontal", "80");
        } else {
            assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "horizontal", json!(81)).is_err());
            type_and_tab(&mut h, "Horizontal", "abc");
            assert!(messages(&h).is_empty());
            h.get_by_role_and_label(Role::SpinButton, "Vertical").click();
            h.run_steps(2);
            h.key_press_modifiers(Modifiers::COMMAND, Key::A);
            h.key_press(Key::Backspace);
            h.run_steps(1);
            h.key_press(Key::Tab);
            h.run_steps(4);
            h.get_by_role_and_label(Role::AlertDialog, "Offset");
            dismiss_alert(&mut h);
        }
        assert!(messages(&h).is_empty());
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
        assert_eq!(stored_horizontal(&h), Some(if edit { 80 } else { 1010 }));
        assert_eq!(crate::smart_filter_dialog::tests::smart(h.state(), layer).smart_filters[0].params["vertical"], recorded["vertical"]);
    }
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
