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
    let original = adjust_dialog::open_params(h.state()).unwrap();
    let params = json!({"name": "Ink", "settings": settings(), "record": false});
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
        } else {
            assert!(h.state().ui.status_error);
            current(&h, "Default");
            assert_eq!(adjust_dialog::open_params(h.state()).unwrap(), neutral);
            assert!(h.state().session.presets().selective_color_presets.is_empty());
        }
    }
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
        h.get_by_role_and_label(Role::Button, answer).click();
        h.run_steps(4);
        assert_eq!(h.state().session.presets().selective_color_presets.len(), remaining);
        assert_eq!(adjust_dialog::open_params(h.state()).unwrap(), before);
        current(&h, if remaining == 0 { "Custom" } else { "Ink" });
    }
}
