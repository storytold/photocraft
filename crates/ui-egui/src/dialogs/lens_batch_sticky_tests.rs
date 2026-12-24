//! Session-only settings belong to the menu dialog's last successful OK, never to its sources or destination.

use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use craft::ui::runtime::memory::{SaveKey, saved_value};
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::{Value, json};

use crate::{PhotocraftApp, Services};

const COMMAND: &str = crate::dialogs::lens_batch_ui::COMMAND;
const XML: &str = r#"<CameraProfiles><PerspectiveModel FocalLengthX="1" FocalLengthY="1" RadialDistortParam1="0"/></CameraProfiles>"#;
type H = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

fn harness(app: Box<PhotocraftApp>) -> H {
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 1000.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::dialogs::run(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn opened() -> (H, DialogId) {
    let mut h = harness(PhotocraftApp::new(photocraft_engine::Session::new(), Services::default()));
    let id = reopen(&mut h);
    (h, id)
}

fn reopen(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    let name = reply["dialog"].as_str().unwrap();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == name).unwrap();
    h.run_steps(4);
    id
}

fn value(h: &H, id: DialogId, key: &str) -> Value {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
    fields.get(key).map(|v| serde_json::to_value(v).unwrap()).unwrap_or(Value::Null)
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
}

fn source() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 12, "height": 8, "background": "white"})).unwrap();
    let bytes = photocraft_io::export(&session.active().unwrap().doc, "a.png", &Default::default()).unwrap().bytes;
    std::fs::write(dir.path().join("a.png"), bytes).unwrap();
    dir
}

fn inputs(h: &mut H, id: DialogId, dir: &std::path::Path, out: &std::path::Path) {
    // This assertion is about settings, independent of whether Source Files is main's folder row or its list.
    let input = if value(h, id, "input").is_array() { json!([dir.join("a.png")]) } else { json!(dir) };
    set(h, id, "input", input);
    set(h, id, "output", json!(out));
}

fn changed(h: &mut H, id: DialogId) {
    for (key, value) in [
        ("format", json!("tiff")),
        ("correctDistortion", json!(false)),
        ("correctCA", json!(true)),
        ("correctVignette", json!(true)),
        ("autoScale", json!(false)),
        ("edge", json!("white")),
    ] {
        set(h, id, key, value);
    }
}

fn assert_changed(h: &H, id: DialogId) {
    for (key, expected) in [
        ("format", json!("tiff")),
        ("correctDistortion", json!(false)),
        ("correctCA", json!(true)),
        ("correctVignette", json!(true)),
        ("autoScale", json!(false)),
        ("edge", json!("white")),
    ] {
        assert_eq!(value(h, id, key), expected, "{key}");
    }
    assert_eq!(h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "File Type").accesskit_node().value().as_deref(), Some("TIFF"));
    assert_eq!(h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Edge").accesskit_node().value().as_deref(), Some("White Color"));
}

#[test]
fn normal_ok_reopens_with_settings_but_without_previous_inputs_or_destination() {
    let (mut h, id) = opened();
    let initial = ["input", "output"].map(|key| (key, value(&h, id, key)));
    let dir = source();
    let out = dir.path().join("chosen-output");
    inputs(&mut h, id, dir.path(), &out);
    changed(&mut h, id);
    h.run_steps(3);
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
    assert!(out.join("a.tiff").exists(), "the actual menu OK ran the batch");
    let next = reopen(&mut h);
    assert_changed(&h, next);
    for (key, expected) in initial {
        assert_eq!(value(&h, next, key), expected, "{key} opens with main's default, not the previous run");
    }
    let key = SaveKey::named(crate::dialogs::params::memory_scope(COMMAND));
    assert!(saved_value::<Option<DialogFields>>(&h.ctx, &key).is_none(), "no persistent form memory is written");
}

#[test]
fn cancel_leaves_the_last_successful_ok_unchanged() {
    let (mut h, id) = opened();
    let dir = source();
    inputs(&mut h, id, dir.path(), &dir.path().join("out"));
    changed(&mut h, id);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    let next = reopen(&mut h);
    set(&mut h, next, "format", json!("jpg"));
    set(&mut h, next, "edge", json!("black"));
    set(&mut h, next, "correctCA", json!(false));
    h.run_steps(3);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.state().framework.dialogs.is_empty());
    let next = reopen(&mut h);
    assert_changed(&h, next);
}

#[test]
fn a_failed_run_does_not_replace_the_last_successful_settings() {
    let (mut h, id) = opened();
    let dir = source();
    inputs(&mut h, id, dir.path(), &dir.path().join("out"));
    changed(&mut h, id);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    let next = reopen(&mut h);
    inputs(&mut h, next, dir.path(), dir.path());
    set(&mut h, next, "format", json!("png"));
    set(&mut h, next, "output", json!(""));
    crate::dialogs::testing::confirm(h.state_mut(), next).unwrap();
    assert!(h.state().ui.status_error, "the engine refused the empty destination");
    let next = reopen(&mut h);
    assert_changed(&h, next);
}

fn file_errors_keep_the_last_successful_settings(partial: bool) {
    let (mut h, id) = opened();
    let first = source();
    inputs(&mut h, id, first.path(), &first.path().join("first"));
    changed(&mut h, id);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    assert!(first.path().join("first/a.tiff").exists());
    let kept = h.state().ui.lens_batch_kept.clone();

    let bad = tempfile::tempdir().unwrap();
    std::fs::write(bad.path().join("a.png"), b"not an image").unwrap();
    if partial {
        std::fs::copy(first.path().join("a.png"), bad.path().join("b.png")).unwrap();
    }
    let id = reopen(&mut h);
    inputs(&mut h, id, bad.path(), &bad.path().join("out"));
    if value(&h, id, "input").is_array() && partial {
        set(&mut h, id, "input", json!([bad.path().join("a.png"), bad.path().join("b.png")]));
    }
    set(&mut h, id, "format", json!("png"));
    set(&mut h, id, "edge", json!("black"));
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    assert!(h.state().ui.status_error, "the actual file failure remains reported");
    assert!(h.state().ui.status.contains("a.png"), "the failed source remains in the error message");
    assert!(!bad.path().join("out/a.png").exists());
    assert_eq!(bad.path().join("out/b.png").exists(), partial, "successful outputs are preserved");
    assert_eq!(h.state().ui.lens_batch_kept, kept);
    let id = reopen(&mut h);
    assert_changed(&h, id);

    // A later fully successful confirmation must still replace the retained settings.
    inputs(&mut h, id, first.path(), &first.path().join("reset"));
    set(&mut h, id, "format", json!("png"));
    set(&mut h, id, "edge", json!("black"));
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    assert!(first.path().join("reset/a.png").exists());
    let id = reopen(&mut h);
    assert_eq!(value(&h, id, "format"), json!("png"));
    assert_eq!(value(&h, id, "edge"), json!("black"));
}

#[test]
fn all_invalid_input_files_do_not_replace_successful_menu_settings() {
    file_errors_keep_the_last_successful_settings(false);
}

#[test]
fn partially_successful_batches_keep_outputs_and_previous_menu_settings() {
    file_errors_keep_the_last_successful_settings(true);
}

fn profile_round_trip(contents: bool) {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = harness(PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() }));
    let dir = source();
    let path = dir.path().join("synthetic.lcp");
    std::fs::write(&path, XML).unwrap();
    let id = reopen(&mut h);
    inputs(&mut h, id, dir.path(), &dir.path().join("first"));
    set(&mut h, id, "matchBestProfile", json!(false));
    h.run_steps(3);
    h.get_by_label("Choose…").click();
    h.run_steps(3);
    let picked = if contents { Picked::Contents(vec![("synthetic.lcp".into(), XML.as_bytes().to_vec())]) } else { Picked::Paths(vec![path.clone()]) };
    files.answer(picked).unwrap();
    h.state_mut().poll_file_dialog();
    h.run_steps(4);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    assert!(dir.path().join("first/a.psd").exists());
    if contents {
        std::fs::remove_file(&path).unwrap();
    }
    let next = reopen(&mut h);
    assert_eq!(value(&h, next, "matchBestProfile"), json!(false));
    assert_eq!(value(&h, next, "profilePath"), if contents { json!("synthetic.lcp") } else { json!(path) });
    assert!(h.query_by_label("synthetic.lcp").is_some(), "the chosen profile label is shown again");
    if contents {
        assert_eq!(value(&h, next, "profileXml"), json!(XML));
    }
    inputs(&mut h, next, dir.path(), &dir.path().join("second"));
    crate::dialogs::testing::confirm(h.state_mut(), next).unwrap();
    assert!(dir.path().join("second/a.psd").exists(), "the remembered profile is usable on the next run");
}

#[test]
fn a_chosen_profile_file_and_match_best_profile_are_kept() {
    profile_round_trip(false);
}

#[test]
fn a_contents_picker_profile_keeps_its_bytes_as_well_as_its_label() {
    profile_round_trip(true);
}

#[test]
fn a_restart_opens_with_the_first_session_defaults() {
    let (mut h, id) = opened();
    assert_eq!(value(&h, id, "format"), json!("psd"));
    assert_eq!(value(&h, id, "matchBestProfile"), json!(true));
    let dir = source();
    inputs(&mut h, id, dir.path(), &dir.path().join("out"));
    changed(&mut h, id);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    let serialized = serde_json::to_value(&h.state().ui).unwrap();
    assert!(serialized.get("lens_batch_kept").is_none());
    let ui: crate::state::UiState = serde_json::from_value(serialized).unwrap();
    let mut fresh = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    fresh.ui = ui;
    let mut fresh = harness(fresh);
    let id = reopen(&mut fresh);
    for (key, expected) in
        [("format", json!("psd")), ("matchBestProfile", json!(true)), ("profilePath", json!("")), ("correctCA", json!(false)), ("edge", json!("transparency"))]
    {
        assert_eq!(value(&fresh, id, key), expected, "{key} starts over in a new session");
    }
}

#[test]
fn a_non_menu_generic_form_does_not_read_or_replace_the_menu_settings() {
    let (mut h, id) = opened();
    let dir = source();
    inputs(&mut h, id, dir.path(), &dir.path().join("out"));
    changed(&mut h, id);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    let kept = h.state().ui.lens_batch_kept.clone();
    // The generic parser cannot edit the registry's folder|[files] / folder notation. Its supported spec form
    // carries complex recorded inputs as fixed values and draws the registry's actual File Type choice.
    let command = photocraft_engine::commands::find(COMMAND).unwrap();
    let format = command.params.split_once("\"format\":").unwrap().1.split(',').next().unwrap();
    let spec = format!("{{\"format\":{format}}}");
    let fixed = json!({"input": [dir.path().join("a.png")], "output": dir.path().join("generic"), "matchBestProfile": true}).as_object().unwrap().clone();
    let id = crate::filter_dialog::open_with_spec(h.state_mut(), COMMAND, command.label, &spec, fixed);
    h.run_steps(4);
    // A real menu invocation must keep the generic opening and its fixed input/output owner.
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(4);
    assert_ne!(value(&h, id, "format"), json!("tiff"));
    set(&mut h, id, "format", json!("png"));
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    assert!(dir.path().join("generic/a.png").exists(), "the generic editor also ran successfully");
    assert_eq!(h.state().ui.lens_batch_kept, kept);
    let id = reopen(&mut h);
    assert_changed(&h, id);
}

#[test]
fn repeated_menu_open_keeps_its_successful_ok_for_the_third_opening() {
    let (mut h, _) = opened();
    // Open the actual menu again before any confirmation; a replacement's queued Cancel
    // must not erase the active form's capture when the result pump next runs.
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    let name = reply["dialog"].as_str().unwrap();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == name).unwrap();
    h.run_steps(4);
    let dir = source();
    let output = dir.path().join("reentrant-output");
    inputs(&mut h, id, dir.path(), &output);
    changed(&mut h, id);
    h.run_steps(3);
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
    assert!(output.join("a.tiff").exists(), "the second real menu request still runs its actual batch");
    let third = reopen(&mut h);
    assert_changed(&h, third);
}
