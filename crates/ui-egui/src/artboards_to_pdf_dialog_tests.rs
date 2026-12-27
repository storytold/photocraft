//! #13655: destination/prefix reset, Run exports, and only successful options are remembered.
use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable},
};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "file.export.artboardsToPdf";
type H = Harness<'static, Box<PhotocraftApp>>;

fn app(files: Option<Arc<ScriptedFiles>>) -> Box<PhotocraftApp> {
    let files = files.map(|files| -> Arc<dyn craft::host::Files> { files });
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files, ..Default::default() });
    app.run("file.new", json!({"name": "Proof.v1.psd", "width": 32, "height": 24})).unwrap();
    app.run("layer.new.artboard", json!({"rect": [0, 0, 8, 6], "name": "First"})).unwrap();
    app.run("layer.new.artboard", json!({"rect": [12, 0, 4, 3], "name": "Second"})).unwrap();
    app.sync_views();
    app
}

fn harness(files: Option<Arc<ScriptedFiles>>) -> H {
    let mut app = app(files);
    app.use_en_us_number_region_in_raw_ui();
    let h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    let wanted = reply["dialog"].as_str().unwrap();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == wanted).unwrap();
    h.run_steps(4);
    id
}

fn params(h: &H, id: DialogId) -> Value {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
    crate::filter_dialog::command_params(COMMAND, dialog.fields())
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    h.run_steps(2);
}

fn cancel(h: &mut H, id: DialogId) {
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
}

#[test]
fn destination_browses_for_a_folder_and_destination_and_prefix_reset_on_open() {
    let temp = tempfile::tempdir().unwrap();
    let files = Arc::new(ScriptedFiles::answering([Picked::Paths(vec![temp.path().into()])]));
    let mut h = harness(Some(files.clone()));
    let id = open(&mut h);
    assert_eq!(params(&h, id)["dir"], "");
    assert_eq!(params(&h, id)["prefix"], "Proof.v1");
    assert!(h.query_all_by_label("Destination").next().is_some());
    assert!(h.query_all_by_label("File Name Prefix").next().is_some());
    assert!(params(&h, id).get("path").is_none(), "the form uses destination and prefix");
    h.get_by_role_and_label(Role::Button, "Run");
    h.get_by_role_and_label(Role::Button, "Cancel");
    h.get_by_label("Browse…").click();
    h.run_steps(4);
    assert_eq!(params(&h, id)["dir"], temp.path().to_string_lossy().as_ref());
    assert_eq!(files.requests().len(), 1);
    assert_eq!(files.requests()[0].kind, PickKind::Folder);
    set(&mut h, id, "prefix", json!("changed"));
    cancel(&mut h, id);
    let id = open(&mut h);
    assert_eq!(params(&h, id)["dir"], "");
    assert_eq!(params(&h, id)["prefix"], "Proof.v1");
    cancel(&mut h, id);
}

#[test]
fn enter_runs_the_default_button_and_writes_the_destination_and_prefix() {
    let temp = tempfile::tempdir().unwrap();
    let mut h = harness(None);
    let id = open(&mut h);
    set(&mut h, id, "dir", json!(temp.path().to_string_lossy()));
    set(&mut h, id, "prefix", json!("release"));
    h.ctx.memory_mut(|memory| {
        if let Some(focus) = memory.focused() {
            memory.surrender_focus(focus);
        }
    });
    h.key_press(egui::Key::Enter);
    h.run_steps(6);
    assert!(temp.path().join("release.pdf").exists(), "Run is the default: {}", h.state().ui.status);
    assert!(h.state().framework.dialogs.get_dyn(id).is_none());
}

#[test]
fn only_successful_eligible_options_are_remembered() {
    let temp = tempfile::tempdir().unwrap();
    let mut h = harness(None);
    let id = open(&mut h);
    let selected = params(&h, id)["artboards"].clone();
    assert!(selected.is_array());
    set(&mut h, id, "dir", json!(temp.path().to_string_lossy()));
    set(&mut h, id, "prefix", json!("batch-"));
    set(&mut h, id, "artboards", Value::Null);
    let kept = json!({"content": "artboard", "includeBackground": false, "quality": 3.0, "encoding": "jpeg", "mode": "perArtboard", "reversePageOrder": true});
    for (key, value) in kept.as_object().unwrap() {
        set(&mut h, id, key, value.clone());
    }
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.run_steps(6);
    for board in ["First", "Second"] {
        assert!(temp.path().join(format!("batch-{board}.pdf")).exists(), "{}", h.state().ui.status);
    }
    let id = open(&mut h);
    let reopened = params(&h, id);
    assert_eq!(reopened["dir"], "");
    assert_eq!(reopened["prefix"], "Proof.v1");
    assert_eq!(reopened["artboards"], selected, "the current selection, not the previous unchecked choice");
    for (key, value) in kept.as_object().unwrap() {
        assert_eq!(&reopened[key], value, "remembered {key}");
    }
    // A missing destination fails after changing options; it must not replace the successful values.
    set(&mut h, id, "quality", json!(9));
    let ctx = h.ctx.clone();
    let result = crate::dialogs::confirm(h.state_mut(), &ctx, id);
    h.run_steps(4);
    assert!(result.is_err() || h.state().ui.status_error, "missing destination is refused");
    if h.state().framework.dialogs.get_dyn(id).is_some() {
        cancel(&mut h, id);
    }
    let id = open(&mut h);
    assert_eq!(params(&h, id)["quality"], 3.0, "a failed run is not remembered");
    set(&mut h, id, "quality", json!(7));
    cancel(&mut h, id);
    let id = open(&mut h);
    assert_eq!(params(&h, id)["quality"], 3.0, "a cancelled change is not remembered");
    cancel(&mut h, id);
}

/// Types `text` into the Quality row's number field and commits it with Tab.
fn type_quality(h: &mut H, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Quality").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_role_and_label(Role::SpinButton, "Quality").type_text(text);
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(3);
    // A value past an end opens the form's range alert; close it so the next value reaches the field.
    let alerts: Vec<DialogId> = h.state().framework.dialogs.open_dialogs().into_iter().filter(|d| d.key.as_deref() == Some("alert")).map(|d| d.id).collect();
    for alert in alerts {
        cancel(h, alert);
    }
}

fn quality(h: &H, id: DialogId) -> f64 {
    params(h, id)["quality"].as_f64().unwrap()
}

/// #21338: Quality is a slider beside a number field that keeps a fractional value; a typed value past an end
/// lands on that end, and a non-number leaves the value as it was.
#[test]
fn quality_is_a_slider_with_a_field_that_keeps_fractions() {
    let mut h = harness(None);
    let id = open(&mut h);
    assert!(h.query_all_by_role(Role::Slider).any(|node| node.accesskit_node().label().as_deref() == Some("Quality")), "Quality has a slider beside its field");
    type_quality(&mut h, "7.6");
    let kept = quality(&h, id);
    assert!(kept > 7.0 && kept < 8.0 && kept.fract() != 0.0, "a fractional quality is kept: {kept}");
    type_quality(&mut h, "abc");
    assert_eq!(quality(&h, id), kept, "a non-number keeps the previous value");
    type_quality(&mut h, "99");
    assert_eq!(quality(&h, id), 12.0, "past the top lands on the top");
    type_quality(&mut h, "-5");
    assert_eq!(quality(&h, id), 0.0, "below the bottom lands on the bottom");
    cancel(&mut h, id);
}

#[test]
fn the_command_accepts_dir_and_prefix_and_keeps_legacy_path_precedence() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = app(None);
    let out = app.run(COMMAND, json!({"dir": temp.path().to_string_lossy(), "prefix": "new", "encoding": "zip"})).unwrap();
    assert_eq!(out["pages"], 2);
    assert!(temp.path().join("new.pdf").exists());
    let legacy = temp.path().join("legacy.pdf");
    let out = app
        .run(
            COMMAND,
            json!({"path": legacy.to_string_lossy(), "dir": temp.path().join("ignored").to_string_lossy(), "prefix": "ignored",
                "encoding": "zip", "quality": 0, "reversePageOrder": true}),
        )
        .unwrap();
    assert_eq!(out["path"], legacy.to_string_lossy().as_ref());
    assert!(!temp.path().join("ignored").exists());
    let bytes = std::fs::read(&legacy).unwrap();
    let pdf = String::from_utf8_lossy(&bytes);
    assert!(pdf.contains("/FlateDecode"));
    assert!(!pdf.contains("/DCTDecode"), "ZIP retains precedence over JPEG quality");
}

#[test]
fn absent_empty_or_invalid_destination_is_an_actionable_error() {
    let mut app = app(None);
    for value in [json!({}), json!({"dir": ""}), json!({"dir": "  "}), json!({"dir": null}), json!({"dir": 1})] {
        let error = app.run(COMMAND, value).unwrap_err().to_string();
        assert!(error.contains("destination folder"), "{error}");
    }
    assert!(app.run(COMMAND, json!({"path": "", "dir": ".", "prefix": "unused"})).is_err(), "an explicit empty legacy path still refuses");
}

/// #13653: the normal menu opens checked, and only a successful export remembers the choice.
#[test]
fn include_icc_profile_defaults_on_and_remembers_only_successful_runs() {
    let temp = tempfile::tempdir().unwrap();
    let mut h = harness(None);
    let id = open(&mut h);
    assert_eq!(params(&h, id)["includeIcc"], true);
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Include ICC Profile").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    set(&mut h, id, "dir", json!(temp.path().to_string_lossy()));
    set(&mut h, id, "prefix", json!("icc-off"));
    h.get_by_role_and_label(Role::CheckBox, "Include ICC Profile").click();
    h.run_steps(2);
    assert_eq!(params(&h, id)["includeIcc"], false);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.run_steps(6);
    let pdf = std::fs::read(temp.path().join("icc-off.pdf")).unwrap();
    assert!(!String::from_utf8_lossy(&pdf).contains("/ICCBased"));
    assert!(h.state().framework.dialogs.get_dyn(id).is_none());

    let id = open(&mut h);
    assert_eq!(params(&h, id)["includeIcc"], false, "successful off choice is remembered");
    set(&mut h, id, "includeIcc", json!(true));
    let blocked = temp.path().join("not-a-folder");
    std::fs::write(&blocked, b"blocked").unwrap();
    set(&mut h, id, "dir", json!(blocked.to_string_lossy()));
    let ctx = h.ctx.clone();
    let result = crate::dialogs::confirm(h.state_mut(), &ctx, id);
    h.run_steps(4);
    assert!(result.is_err() || h.state().ui.status_error, "blocked destination must fail");
    if h.state().framework.dialogs.get_dyn(id).is_some() {
        cancel(&mut h, id);
    }
    let id = open(&mut h);
    assert_eq!(params(&h, id)["includeIcc"], false, "a failed run cannot replace the remembered choice");
    set(&mut h, id, "includeIcc", json!(true));
    cancel(&mut h, id);
    let id = open(&mut h);
    assert_eq!(params(&h, id)["includeIcc"], false, "cancel does not remember");
    cancel(&mut h, id);
}
