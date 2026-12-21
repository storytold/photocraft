use crate::dialogs::adjust_dialog;
use crate::{PhotocraftApp, Services};
use craft::host::{PickKind, Picked, ScriptedFiles};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use photocraft_engine::adjust_cmds::RANGES;
use photocraft_engine::paint::tile::{b64_decode, b64_encode};
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};
use std::sync::Arc;

fn settings() -> Value {
    let mut settings = json!({"method": "absolute"});
    for (i, key) in RANGES.into_iter().enumerate() {
        let n = i as f64 + 1.0;
        settings[key] = json!([-n, n, n - 101.0, 101.0 - n]);
    }
    settings
}

#[test]
fn file_and_preferences_keep_every_signed_row_and_the_method() {
    let mut session = Session::new();
    let params = json!({"name": "Ink", "settings": settings(), "record": false});
    let preview = session.execute("selectiveColor.presets.save", params).unwrap();
    assert!(session.presets().selective_color_presets.is_empty());
    let loaded = session.execute("selectiveColor.presets.load", json!({"data": preview["data"]})).unwrap();
    assert_eq!(loaded["settings"], settings());
    let mut restored = Session::new();
    restored.load_presets_json(session.presets().to_json(&session));
    let list = restored.execute("selectiveColor.presets.list", json!({})).unwrap();
    assert_eq!(list["presets"], json!([loaded]));
}

#[test]
fn a_full_list_still_allows_export_without_recording() {
    let mut session = Session::new();
    let saved: Vec<_> = (0..1000).map(|i| json!({"name": format!("Ink {i}"), "settings": settings()})).collect();
    session.load_presets_json(json!({"selective_color_presets": saved}));
    assert_eq!(session.presets().selective_color_presets.len(), 1000);
    let before = session.presets().revision();
    let mut params = json!({"name": "Export", "settings": settings(), "record": false});
    let export = session.execute("selectiveColor.presets.save", params.clone()).unwrap();
    let load = json!({"data": export["data"]});
    let loaded = Session::new().execute("selectiveColor.presets.load", load.clone()).unwrap();
    assert_eq!(loaded, json!({"name": "Export", "settings": settings()}));
    params["record"] = json!(true);
    assert!(session.execute("selectiveColor.presets.save", params).is_err());
    assert!(session.execute("selectiveColor.presets.load", load).is_err());
    assert_eq!(session.presets().revision(), before);
}

#[test]
fn null_record_keeps_its_default_but_unknown_keys_never_change_the_list() {
    let mut session = Session::new();
    let save = json!({"name": "Ink", "settings": settings(), "record": null});
    let saved = session.execute("selectiveColor.presets.save", save.clone()).unwrap();
    assert_eq!(session.presets().selective_color_presets.len(), 1);
    let load = json!({"data": saved["data"]});
    session.execute("selectiveColor.presets.load", load.clone()).unwrap();
    let before = session.presets().selective_color_presets.clone();
    for (action, params) in [("save", save), ("load", load), ("delete", json!({"name": "Ink"}))] {
        for (key, value) in [("recrod", json!(false)), ("path", Value::Null), ("path", json!("Ink.pcsc"))] {
            let mut invalid = params.clone();
            invalid[key] = value;
            let error = session.execute(&format!("selectiveColor.presets.{action}"), invalid).unwrap_err().to_string();
            assert!(error.contains(&format!("unknown parameter `{key}`")), "{error}");
            assert_eq!(session.presets().selective_color_presets, before);
        }
    }
}

#[test]
fn a_bad_file_or_path_request_never_changes_the_list() {
    let mut session = Session::new();
    let saved = session.execute("selectiveColor.presets.save", json!({"name": "Ink", "settings": settings()})).unwrap();
    let bytes = b64_decode(saved["data"].as_str().unwrap()).unwrap();
    let mut malformed: Value = serde_json::from_slice(&bytes).unwrap();
    malformed["preset"]["settings"]["blacks"] = json!([3, 4, 5]);
    let before = session.presets().selective_color_presets.clone();
    for data in [b64_encode(&bytes[..bytes.len() / 2]), b64_encode(&serde_json::to_vec(&malformed).unwrap()), b64_encode(b"{}")] {
        assert!(session.execute("selectiveColor.presets.load", json!({"data": data})).is_err());
    }
    assert!(session.execute("selectiveColor.presets.load", json!({"path": "Ink.pcsc"})).is_err());
    assert!(session.execute("selectiveColor.presets.save", json!({"path": "Ink.pcsc", "name": "Ink", "settings": settings()})).is_err());
    assert_eq!(session.presets().selective_color_presets, before);
}

type Dialog = Harness<'static, Box<PhotocraftApp>>;

fn dialog(files: Arc<ScriptedFiles>) -> Dialog {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let app = PhotocraftApp::new(s, Services { files: Some(files), ..Default::default() });
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = adjust_dialog::open(h.state_mut(), "image.adjustments.selectiveColor").unwrap();
    h.run_steps(4);
    current(&h, "Default");
    assert!(adjust_dialog::apply_params(h.state_mut(), id, &settings()));
    h.run_steps(2);
    current(&h, "Custom");
    h
}

#[track_caller]
fn current(h: &Dialog, name: &str) {
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Preset").accesskit_node().value().as_deref(), Some(name));
}

fn pick(h: &mut Dialog, name: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Preset").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, name).click();
    h.run_steps(4);
    current(h, name);
}

fn choose(h: &mut Dialog, label: &str) {
    h.get_by_label("Preset options").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::MenuItem, label).click();
    h.run_steps(3);
}

#[test]
fn the_picker_rejects_a_truncated_file_then_restores_all_ranges() {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = dialog(files.clone());
    let mut original = adjust_dialog::open_params(h.state()).unwrap();
    let mut fractional = settings();
    fractional["neutrals"][2] = json!(-12.3456789);
    original["neutrals"] = fractional["neutrals"].clone();
    let params = json!({"name": "Ink", "settings": fractional, "record": false});
    let preview = h.state_mut().session.execute("selectiveColor.presets.save", params).unwrap();
    let bytes = b64_decode(preview["data"].as_str().unwrap()).unwrap();
    pick(&mut h, "Default");
    let neutral = adjust_dialog::open_params(h.state()).unwrap();
    assert_ne!(neutral, original);

    for (data, valid) in [(bytes[..bytes.len() / 2].to_vec(), false), (bytes, true)] {
        choose(&mut h, "Load Preset…");
        let request = files.requests().pop().unwrap();
        assert_eq!(request.kind, PickKind::Open);
        files.answer(Picked::Contents(vec![("Ink.pcsc".into(), data)])).unwrap();
        h.state_mut().poll_file_dialog();
        h.run_steps(4);
        if valid {
            current(&h, "Ink");
            assert_eq!(adjust_dialog::open_params(h.state()).unwrap(), original);
            pick(&mut h, "Default");
            pick(&mut h, "Ink");
            assert_eq!(adjust_dialog::open_params(h.state()).unwrap(), original);
        } else {
            assert!(h.state().ui.status_error);
            current(&h, "Default");
            assert_eq!(adjust_dialog::open_params(h.state()).unwrap(), neutral);
            assert!(h.state().session.presets().selective_color_presets.is_empty());
        }
    }
}

#[test]
fn editing_back_to_zero_is_custom_until_the_dialog_is_reset() {
    let mut h = dialog(Arc::new(ScriptedFiles::held()));
    let id = adjust_dialog::open_value(h.state()).unwrap().id;
    assert!(adjust_dialog::apply_params(h.state_mut(), id, &json!({"method": "relative"})));
    h.run_steps(3);
    current(&h, "Custom");

    // Alt changes the dialog's Cancel button to Reset.
    use egui::{Event, Modifiers, PointerButton};
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    let pos = h.get_by_label("Reset").rect().center();
    h.event(Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
    current(&h, "Default");
    h.get_by_role_and_label(Role::RadioButton, "Absolute").click();
    h.run_steps(3);
    current(&h, "Custom");
}

#[test]
fn a_download_registers_settings_without_claiming_the_file_was_saved() {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = dialog(files.clone());
    h.state_mut().services.write_unconfirmed = true;
    h.state_mut().services.write = Some(Box::new(|_, _| Ok(())));
    choose(&mut h, "Save Preset…");
    files.answer(Picked::Paths(vec!["Ink.pcsc".into()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    current(&h, "Ink");
    assert_eq!(h.state().session.presets().selective_color_presets[0].settings, settings());
    assert!(!h.state().ui.status_error);
    assert!(h.state().ui.status.contains("Download requested"));
}

#[test]
fn delete_confirmation_cannot_remove_an_identical_replacement() {
    let mut h = dialog(Arc::new(ScriptedFiles::held()));
    let params = json!({"name": "Ink", "settings": settings()});
    h.state_mut().session.execute("selectiveColor.presets.save", params.clone()).unwrap();
    h.run_steps(3);
    pick(&mut h, "Ink");
    choose(&mut h, "Delete Current Preset");
    let session = &mut h.state_mut().session;
    session.execute("selectiveColor.presets.delete", json!({"name": "Ink"})).unwrap();
    session.execute("selectiveColor.presets.save", params).unwrap();
    let replacement = session.presets().selective_color_presets.clone();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Yes").click();
    h.run_steps(4);
    assert!(h.state().ui.status_error);
    assert!(h.state().ui.status.contains("The presets changed"));
    assert_eq!(h.state().session.presets().selective_color_presets, replacement);
    current(&h, "Ink");
}

#[test]
fn a_failed_write_is_not_listed_and_delete_requires_yes_and_keeps_the_edits() {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = dialog(files.clone());
    let before = adjust_dialog::open_params(h.state()).unwrap();
    h.state_mut().services.write = Some(Box::new(|_, _| Err("write failed".into())));
    choose(&mut h, "Save Preset…");
    let request = files.requests().pop().unwrap();
    assert_eq!(request.kind, PickKind::Save);
    assert_eq!(request.file_name.as_deref(), Some("Untitled.pcsc"));
    files.answer(Picked::Paths(vec!["Ink.pcsc".into()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    assert!(h.state().ui.status_error);
    assert!(h.state().session.presets().selective_color_presets.is_empty());
    current(&h, "Custom");

    h.state_mut().services.write = Some(Box::new(|_, _| Ok(())));
    choose(&mut h, "Save Preset…");
    files.answer(Picked::Paths(vec!["Ink.pcsc".into()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    assert_eq!(h.state().session.presets().selective_color_presets[0].name, "Ink");
    current(&h, "Ink");
    h.get_by_role_and_label(Role::RadioButton, "Relative").click();
    h.run_steps(3);
    current(&h, "Custom");
    pick(&mut h, "Ink");
    pick(&mut h, "Default");
    let neutral = adjust_dialog::open_params(h.state()).unwrap();
    assert_eq!(neutral["method"], "absolute");
    for key in RANGES {
        assert_eq!(neutral[key], json!([0.0, 0.0, 0.0, 0.0]));
    }
    pick(&mut h, "Ink");
    assert_eq!(adjust_dialog::open_params(h.state()).unwrap(), before);
    for (answer, remaining) in [("No", 1), ("Yes", 0)] {
        choose(&mut h, "Delete Current Preset");
        if answer == "No" {
            let old = adjust_dialog::open_value(h.state()).unwrap().target.layer;
            h.state_mut().session.execute("layer.new.layer", json!({})).unwrap();
            h.run_steps(3);
            assert_ne!(adjust_dialog::open_value(h.state()).unwrap().target.layer, old);
        }
        h.get_by_role_and_label(Role::Button, answer).click();
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Button, "Yes").is_none());
        assert_eq!(h.state().session.presets().selective_color_presets.len(), remaining);
        assert_eq!(adjust_dialog::open_params(h.state()).unwrap(), before);
        current(&h, if remaining == 0 { "Custom" } else { "Ink" });
    }
}
