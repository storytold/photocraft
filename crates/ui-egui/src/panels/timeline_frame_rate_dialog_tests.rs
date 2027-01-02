//! #32232: Set Timeline Frame Rate… in the Timeline panel menu opens the Timeline Frame Rate dialog.

use craft::ui::dialog::DialogId;
use craft::ui::menu::PanelRow;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use craft::ui::runtime::commands::CommandRef;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::panels::{registry, timeline_ui};

type App = Harness<'static, Box<PhotocraftApp>>;

fn open_dialog(initial_fps: f64) -> (App, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("timeline.create", json!({"duration": 150, "fps": initial_fps})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    let ctx = h.ctx.clone();
    assert!(timeline_ui::run_fired(h.state_mut(), &ctx, &CommandRef::new(timeline_ui::SET_FRAME_RATE)));
    h.run_steps(4);
    let id = h
        .state()
        .framework
        .dialogs
        .stack()
        .ids()
        .find(|id| h.state().framework.dialogs.get_by_id::<HostedParamDialog>(*id).is_some())
        .expect("Timeline Frame Rate dialog opens");
    (h, id)
}

fn fps_value(h: &App, id: DialogId) -> Option<f64> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id)?.fields().number("fps")
}

fn preset_value(h: &App, id: DialogId) -> Option<String> {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id)?.fields().text("__preset").map(str::to_owned)
}

fn alerts(h: &App) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().into_iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

fn history_entries(h: &App) -> Vec<String> {
    h.state().session.active().unwrap().history.entries().to_vec()
}

fn timeline_fps(h: &App) -> f32 {
    h.state().session.active().unwrap().doc.timeline.as_ref().unwrap().fps
}

#[test]
fn timeline_panel_menu_row_is_greyed_without_a_timeline_and_enabled_with_one() {
    let entry = registry::entry("timeline").expect("timeline panel registered");
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();

    let rows = (entry.rows)(&app);
    assert!(
        rows.iter().any(|row| matches!(row, PanelRow::Labelled(label, cmd) if label.as_str() == "Set Timeline Frame Rate…" && cmd.id == "timeline.setProps")),
        "Set Timeline Frame Rate… row present"
    );

    let state = |app: &PhotocraftApp| {
        (entry.states)(app, entry.id)
            .iter()
            .find(|(cmd, _)| cmd.id == "timeline.setProps")
            .map(|(_, state)| *state == craft::ui::runtime::commands::CommandState::new().enabled(true))
            .expect("row has a state")
    };
    assert!(!state(&app), "greyed without a timeline");
    let ctx = app.ctx().clone();
    assert!((entry.run)(&mut app, &ctx, &CommandRef::new("timeline.setProps")));
    assert!(!app.dialog_open(), "firing while disabled opens no dialog");

    app.run("timeline.create", json!({"duration": 60, "fps": 24.0})).unwrap();
    assert!(state(&app), "enabled once a timeline exists");
    assert!((entry.run)(&mut app, &ctx, &CommandRef::new("timeline.setProps")));
    assert!(app.dialog_open(), "firing opens the dialog");
}

#[test]
fn dialog_opens_with_current_rate_selected_and_presets_in_order() {
    let (mut h, id) = open_dialog(30.0);
    assert!(h.query_by_role_and_label(Role::Dialog, "Timeline Frame Rate").is_some(), "dialog title is Timeline Frame Rate");
    assert_eq!(fps_value(&h, id), Some(30.0));
    assert_eq!(preset_value(&h, id).as_deref(), Some("30"));

    // The field opens focused with the current rate selected: typing immediately replaces it.
    h.event(egui::Event::Text("24".into()));
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    assert_eq!(fps_value(&h, id), Some(24.0));
    assert_eq!(preset_value(&h, id).as_deref(), Some("24"));

    // Open the preset list and check the exact order of presets, separator, and Custom.
    h.get_by_role_and_label(Role::ComboBox, "Frame Rate").click();
    h.run_steps(2);
    let options: Vec<String> = h.query_all_by_role(Role::ListBoxOption).filter_map(|n| n.accesskit_node().label()).collect();
    assert_eq!(options, ["10", "12", "12.5", "15", "23.976", "24", "25", "29.97", "30", "50", "59.94", "60", "Custom"]);
    // Picking a preset updates the number field.
    h.get_by_role_and_label(Role::ListBoxOption, "29.97").click();
    h.run_steps(3);
    assert_eq!(fps_value(&h, id), Some(29.97));
    assert_eq!(preset_value(&h, id).as_deref(), Some("29.97"));

    // A non-preset rate opens with Custom selected.
    let (h_custom, id_custom) = open_dialog(18.0);
    assert_eq!(fps_value(&h_custom, id_custom), Some(18.0));
    assert_eq!(preset_value(&h_custom, id_custom).as_deref(), Some("custom"));

    // A fractional preset stored as f32 still matches its preset, not Custom.
    let (h_ntsc, id_ntsc) = open_dialog(23.976);
    assert_eq!(fps_value(&h_ntsc, id_ntsc), Some(23.976));
    assert_eq!(preset_value(&h_ntsc, id_ntsc).as_deref(), Some("23.976"));
}

#[test]
fn typing_zero_shows_range_alert_clamps_to_one_and_switches_preset_to_custom() {
    let (mut h, id) = open_dialog(30.0);
    h.event(egui::Event::Text("0".into()));
    h.key_press(egui::Key::Tab);
    h.run_steps(4);

    let shown = alerts(&h);
    assert_eq!(shown, ["A number between 1 and 5,000 is required. Closest value inserted."]);
    assert_eq!(fps_value(&h, id), Some(1.0), "clamped to 1");
    assert_eq!(preset_value(&h, id).as_deref(), Some("custom"), "preset list switches to Custom");
}

#[test]
fn ok_applies_boundary_rates_in_one_history_step_and_cancel_changes_nothing() {
    // Cancel leaves the timeline and history untouched.
    let (mut h, _) = open_dialog(30.0);
    let before = history_entries(&h);
    h.event(egui::Event::Text("24".into()));
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!h.state().dialog_open());
    assert_eq!(timeline_fps(&h), 30.0);
    assert_eq!(history_entries(&h), before);

    // OK accepts 1 and 5000, each adding one "Set Timeline Frame Rate" history state.
    for target in [1.0_f64, 5000.0_f64] {
        let (mut h, _) = open_dialog(30.0);
        let before_len = history_entries(&h).len();
        h.event(egui::Event::Text(format!("{target}")));
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert!(!h.state().dialog_open(), "OK closes dialog for {target}");
        assert_eq!(timeline_fps(&h), target as f32, "rate applied for {target}");
        let entries = history_entries(&h);
        assert_eq!(&entries[before_len..], ["Set Timeline Frame Rate"]);
    }
}

/// A stored rate the field shows rounded (30000/1001 fps) is not rewritten by an OK that edits nothing.
#[test]
fn ok_without_editing_keeps_a_rate_with_more_than_three_decimals() {
    let (mut h, _) = open_dialog(30000.0 / 1001.0);
    let (before, rate) = (history_entries(&h), timeline_fps(&h));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(!h.state().dialog_open(), "OK closes the dialog");
    assert_eq!(timeline_fps(&h), rate, "the stored rate is unchanged");
    assert_eq!(history_entries(&h), before, "no history step");
}

/// Leaving the opening value and picking the preset that shows it again applies that preset's rate.
#[test]
fn picking_a_preset_over_a_longer_stored_rate_applies_the_preset() {
    let (mut h, id) = open_dialog(30000.0 / 1001.0);
    for preset in ["24", "29.97"] {
        h.get_by_role_and_label(Role::ComboBox, "Frame Rate").click();
        h.run_steps(2);
        h.get_by_role_and_label(Role::ListBoxOption, preset).click();
        h.run_steps(3);
    }
    assert_eq!(fps_value(&h, id), Some(29.97));
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(!h.state().dialog_open(), "OK closes the dialog");
    assert_eq!(timeline_fps(&h), 29.97_f32);
}

/// An automation write of the preset does what picking it does: OK applies that preset's rate.
#[test]
fn automation_sets_the_preset_and_ok_applies_its_rate() {
    let (mut h, id) = open_dialog(30.0);
    let ctx = h.ctx.clone();
    let dialogs = &mut h.state_mut().framework.dialogs;
    assert!(dialogs.set_json_field(&ctx, id, "__preset", json!("bogus")).is_err());
    assert!(dialogs.set_json_field(&ctx, id, "__preset", json!(24)).is_err());
    assert!(dialogs.set_json_field(&ctx, id, "__preset", json!("custom")).is_ok());
    assert_eq!(fps_value(&h, id), Some(30.0), "Custom leaves the rate");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "__preset", json!("24")).unwrap();
    h.run_steps(2);
    assert_eq!(fps_value(&h, id), Some(24.0));
    assert_eq!(preset_value(&h, id).as_deref(), Some("24"));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(timeline_fps(&h), 24.0);
}

/// OK answering in the pass that typed the rate sees the new `fps` beside the old stored rate: it sends what was typed.
#[test]
fn a_rate_typed_in_the_pass_that_answers_ok_is_not_replaced_by_the_stored_one() {
    let stored = f64::from(29.97003_f32);
    let params = |fps: f64| {
        let mut map = json!({"fps": fps, "__fpsSeen": 29.97, "__fpsStored": stored}).as_object().unwrap().clone();
        crate::menus::view_cmds::dialogs::timeline_frame_rate_params("timeline.setProps", &mut map);
        map["fps"].as_f64().unwrap()
    };
    assert_eq!(params(24.0), 24.0, "a rate edited since derive last ran is sent as typed");
    assert_eq!(params(29.97), stored, "an unchanged field sends the stored rate");
}
