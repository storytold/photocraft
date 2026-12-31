//! #26568: the Shadows/Highlights dialog's Load… and Save… buttons, labelled and reached by keyboard: Load… reads an
//! .SHH file into the ten fields, Save… writes them as one, and a broken file leaves the fields as they were.

#![cfg(not(target_arch = "wasm32"))]

use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::SHADOWS_HIGHLIGHTS;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn open(files: Arc<ScriptedFiles>) -> (H, DialogId) {
    let services = crate::Services {
        files: Some(files),
        write: Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let id = super::open(&mut app, SHADOWS_HIGHLIGHTS).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 1000.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id)
}

fn fields(h: &H, id: DialogId) -> Value {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    serde_json::to_value(&fields).unwrap()
}

/// Tabs until the button labelled `label` has the focus, then presses it with Space.
fn press_by_keyboard(h: &mut H, label: &str) {
    for _ in 0..120 {
        if h.get_by_role_and_label(Role::Button, label).is_focused() {
            h.key_press(Key::Space);
            h.run_steps(3);
            return;
        }
        h.key_press(Key::Tab);
        h.run_steps(1);
    }
    panic!("Tab never reaches {label}");
}

/// Answers the pending picker with `path` and lets the app take the answer.
fn answer(h: &mut H, files: &ScriptedFiles, path: &std::path::Path) {
    files.answer(Picked::Paths(vec![path.to_path_buf()])).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
}

/// The measured sample (40/60/45, 25/35/70, Color +30, Midtone +10, clips 0.5 / 1.25) as the engine writes it.
fn sample_file() -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    let made = s
        .execute(
            "shadowsHighlights.presets.save",
            json!({"shadowAmount": 40, "shadowTone": 60, "shadowRadius": 45, "highlightAmount": 25, "highlightTone": 35, "highlightRadius": 70, "color": 30, "midtone": 10, "blackClip": 0.5, "whiteClip": 1.25}),
        )
        .unwrap();
    photocraft_engine::paint::tile::b64_decode(made["data"].as_str().unwrap()).unwrap()
}

#[test]
fn load_by_keyboard_sets_all_ten_fields_and_save_writes_them() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = open(files.clone());
    for label in ["Load…", "Save…"] {
        h.get_by_role_and_label(Role::Button, label);
    }
    let dir = tempfile::tempdir().unwrap();
    let preset = dir.path().join("sample.SHH");
    std::fs::write(&preset, sample_file()).unwrap();

    press_by_keyboard(&mut h, "Load…");
    let request = files.requests().pop().expect("Load… asks for a file");
    assert_eq!(request.kind, PickKind::Open);
    assert!(request.filters.iter().any(|f| f.extensions.iter().any(|e| e.eq_ignore_ascii_case("shh"))), "{:?}", request.filters);
    answer(&mut h, &files, &preset);
    let loaded = fields(&h, id);
    for (key, want) in [
        ("shadowAmount", 40.0),
        ("shadowTone", 60.0),
        ("shadowRadius", 45.0),
        ("highlightAmount", 25.0),
        ("highlightTone", 35.0),
        ("highlightRadius", 70.0),
        ("color", 30.0),
        ("midtone", 10.0),
        ("blackClip", 0.5),
        ("whiteClip", 1.25),
    ] {
        assert_eq!(loaded[key].as_f64(), Some(want), "{key}: {loaded}");
    }

    press_by_keyboard(&mut h, "Save…");
    let request = files.requests().pop().expect("Save… asks where to write");
    assert_eq!(request.kind, PickKind::Save);
    let types: Vec<&str> = request.filters.iter().flat_map(|f| f.extensions.iter().map(String::as_str)).collect();
    assert_eq!(types, ["shh"], "Save… offers the settings type alone, so the file can't be saved as a document: {:?}", request.filters);
    let saved = dir.path().join("saved.SHH");
    answer(&mut h, &files, &saved);
    assert_eq!(std::fs::read(&saved).unwrap(), sample_file(), "the loaded settings are written back byte for byte");
}

#[test]
fn a_broken_file_leaves_the_fields_and_reports_why() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = open(files.clone());
    let before = fields(&h, id);
    let dir = tempfile::tempdir().unwrap();
    let broken = dir.path().join("broken.SHH");
    std::fs::write(&broken, [0u8; 20]).unwrap();
    let ctx = h.ctx.clone();
    super::shadows_highlights_presets(h.state_mut(), &ctx, id, "load");
    answer(&mut h, &files, &broken);
    assert_eq!(fields(&h, id), before, "the fields keep their values");
    assert!(h.state().ui.status_error && h.state().ui.status.contains("broken.SHH"), "the refusal names the file: {:?}", h.state().ui.status);
}

/// A picker can answer after its dialog was cancelled and the command opened again, under the same dialog id.
#[test]
fn a_load_answer_for_a_cancelled_dialog_leaves_the_reopened_one_alone() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = open(files.clone());
    let dir = tempfile::tempdir().unwrap();
    let preset = dir.path().join("sample.SHH");
    std::fs::write(&preset, sample_file()).unwrap();
    let ctx = h.ctx.clone();
    super::shadows_highlights_presets(h.state_mut(), &ctx, id, "load");
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    let reopened = super::open(h.state_mut(), SHADOWS_HIGHLIGHTS).unwrap();
    h.run_steps(3);
    assert_eq!(reopened, id, "the command's dialog id repeats, so the id alone can't tell the two opens apart");
    let before = fields(&h, id);
    answer(&mut h, &files, &preset);
    assert_eq!(fields(&h, id), before, "the reopened dialog keeps its fields");
}

/// A file too large to be a settings file is refused by its size, named, before its contents are loaded.
#[test]
fn an_oversized_file_is_refused_by_name_and_leaves_the_fields() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = open(files.clone());
    let before = fields(&h, id);
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.SHH");
    std::fs::write(&big, vec![0u8; 1 << 16]).unwrap();
    let ctx = h.ctx.clone();
    super::shadows_highlights_presets(h.state_mut(), &ctx, id, "load");
    answer(&mut h, &files, &big);
    assert_eq!(fields(&h, id), before, "the fields keep their values");
    assert!(h.state().ui.status_error && h.state().ui.status.contains("big.SHH"), "the refusal names the file: {:?}", h.state().ui.status);
}

/// #26563: Load… replaces a smart filter's scripted values, also where the file holds the value a row already shows.
#[test]
fn save_keeps_scripted_values_and_load_replaces_them() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, first) = open(files.clone());
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, first);
    let recorded = json!({"color": -300, "midtone": 300, "blackClip": 70, "whiteClip": -3});
    let id = super::open_smart_edit(h.state_mut(), SHADOWS_HIGHLIGHTS, recorded.as_object().unwrap(), Value::Null).unwrap();
    h.run_steps(4);

    // The file holds what the rows show for those values.
    let shown = json!({"color": -100, "midtone": 100, "blackClip": 50, "whiteClip": 0});
    let made = photocraft_engine::Session::new().execute("shadowsHighlights.presets.save", shown.clone()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let preset = dir.path().join("shown.SHH");
    let before = fields(&h, id);
    super::shadows_highlights_presets(h.state_mut(), &ctx, id, "save");
    answer(&mut h, &files, &preset);
    assert_eq!(std::fs::read(&preset).unwrap(), photocraft_engine::paint::tile::b64_decode(made["data"].as_str().unwrap()).unwrap());
    assert_eq!(fields(&h, id), before);

    super::shadows_highlights_presets(h.state_mut(), &ctx, id, "load");
    answer(&mut h, &files, &preset);

    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog");
    let sent = super::command_params(SHADOWS_HIGHLIGHTS, dialog.fields());
    for key in ["color", "midtone", "blackClip", "whiteClip"] {
        assert_eq!(sent[key].as_f64(), shown[key].as_f64(), "{key}: {sent}");
    }
}
