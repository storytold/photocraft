//! #13666: Batch's Errors choice controls its picker/policy and completed runs report log failures.
use std::sync::Arc;
use std::time::{Duration, Instant};

use craft::automation::actions::{Action, ActionStep};
use craft::automation::ui::actions::ActionSelection;
use craft::host::{FileFilter, PickKind, Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const BATCH: &str = "file.automate.batch";
const BATCH_ERRORS_MESSAGE: &str = "Batch completed with errors. See the error log for details.";
type H = Harness<'static, Box<PhotocraftApp>>;

fn app(files: Option<Arc<ScriptedFiles>>) -> Box<PhotocraftApp> {
    let files = files.map(|files| -> Arc<dyn craft::host::Files> { files });
    batch_app(crate::Services { files, ..Default::default() })
}

fn batch_app(services: crate::Services) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 2, "height": 1})).unwrap();
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    app
}

fn harness(files: Option<Arc<ScriptedFiles>>) -> H {
    harness_for_app(app(files))
}

fn harness_for_app(app: Box<PhotocraftApp>) -> H {
    let h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

fn open(h: &mut H) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, BATCH, json!({})).unwrap();
    let wanted = reply["dialog"].as_str().unwrap();
    let id = h.state().framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == wanted).unwrap();
    h.run_steps(4);
    id
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    h.run_steps(2);
}

fn params(h: &H, id: DialogId) -> Value {
    crate::filter_dialog::command_params(BATCH, h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields())
}

fn alerts(app: &PhotocraftApp) -> Vec<Value> {
    app.framework.dialogs.open_dialogs().into_iter().filter(|d| d.key.as_deref() == Some("alert")).filter_map(|d| d.fields).collect()
}

fn source(notes: bool) -> (tempfile::TempDir, String, String) {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("in");
    std::fs::create_dir(&input).unwrap();
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 2, "height": 1})).unwrap();
    s.execute("file.saveACopy", json!({"path": input.join("a.png").to_string_lossy()})).unwrap();
    if notes {
        std::fs::write(input.join("notes.txt"), b"not an image").unwrap();
    }
    let output = temp.path().join("out").to_string_lossy().into_owned();
    (temp, input.to_string_lossy().into_owned(), output)
}

fn log_text(path: &std::path::Path) -> String {
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(bytes.get(..2), Some(&[0xfe, 0xff][..]));
    let (words, remainder) = bytes[2..].as_chunks::<2>();
    assert!(remainder.is_empty());
    String::from_utf16(&words.iter().map(|word| u16::from_be_bytes(*word)).collect::<Vec<_>>()).unwrap()
}

fn path_is_elided(h: &H, path: &str) -> bool {
    fn find(shape: &egui::Shape, path: &str) -> bool {
        match shape {
            egui::Shape::Text(shape) => {
                let shown = shape.galley.text();
                // Middle elision paints a new shortened galley; its original text stays in the access/tooltip record.
                shown.split_once('…').is_some_and(|(head, tail)| {
                    !head.is_empty() && !tail.is_empty() && path.starts_with(head) && path.ends_with(tail) && shown.len() < path.len()
                })
            }
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| find(shape, path)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().any(|shape| find(&shape.shape, path)),
            _ => false,
        }
    }
    h.output().shapes.iter().any(|shape| find(&shape.shape, path))
}

#[test]
fn errors_open_on_stop_and_logging_enables_the_txt_picker_and_preserves_the_chosen_path_until_stop_is_sent() {
    let files = Arc::new(ScriptedFiles::held());
    let mut h = harness(Some(files.clone()));
    let id = open(&mut h);
    assert_eq!(params(&h, id)["stopOnError"], true);
    assert_eq!(params(&h, id)["includeNonImages"], false);
    assert!(params(&h, id).get("errorLog").is_none());
    assert!(h.get_by_role_and_label(Role::Button, "Save As…").accesskit_node().is_disabled());
    h.query_all_by_role(Role::ComboBox).find(|n| n.value().as_deref() == Some("Stop for Errors")).unwrap().click();
    h.run_steps(3);
    let choices = ["Stop for Errors", "Log Errors to File"].map(|label| h.get_by_label(label).rect());
    assert!(choices[0].top() < choices[1].top());
    h.get_by_label("Log Errors to File").click();
    h.run_steps(3);
    assert!(!h.get_by_role_and_label(Role::Button, "Save As…").accesskit_node().is_disabled());
    h.get_by_role_and_label(Role::Button, "Save As…").click();
    h.run_steps(3);
    let request = files.requests().pop().unwrap();
    assert_eq!(request.kind, PickKind::Save);
    assert_eq!(request.file_name.as_deref(), Some("Untitled.txt"));
    assert_eq!(request.filters, [FileFilter::new("Log (*.TXT)", &["txt"])]);
    assert!(request.directory.is_none(), "an empty path keeps the current picker start-folder policy");
    let chosen = std::path::PathBuf::from("very-long-folder".repeat(12)).join("batch-errors.txt");
    files.answer(Picked::Paths(vec![chosen.clone()])).unwrap();
    h.run_steps(4);
    let sent = params(&h, id);
    assert_eq!(sent["errorLog"], chosen.to_string_lossy().as_ref());
    assert!(path_is_elided(&h, chosen.to_string_lossy().as_ref()), "the displayed long path is elided without changing the chosen path");
    assert_eq!(sent["stopOnError"], false);
    assert_eq!(sent["includeNonImages"], true);
    set(&mut h, id, super::BATCH_ERRORS, json!("stop"));
    assert!(h.get_by_role_and_label(Role::Button, "Save As…").accesskit_node().is_disabled());
    assert!(params(&h, id).get("errorLog").is_none(), "a stale path cannot write a log under Stop");
    set(&mut h, id, super::BATCH_ERRORS, json!("log"));
    assert_eq!(params(&h, id)["errorLog"], chosen.to_string_lossy().as_ref(), "switching modes does not discard the chosen path");
}

#[test]
fn malformed_automation_values_are_refused_without_replacing_valid_policy_or_path() {
    let mut h = harness(None);
    let id = open(&mut h);
    let before = params(&h, id);
    let ctx = h.ctx.clone();
    for (key, value) in [(super::BATCH_ERRORS, json!("unknown")), (super::BATCH_ERRORS, json!(true)), ("errorLog", json!([]))] {
        assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).is_err());
        assert_eq!(params(&h, id), before);
    }
}

#[test]
fn picker_actions_recheck_the_live_logging_choice_and_ignore_closed_dialogs() {
    let files = Arc::new(ScriptedFiles::new());
    let mut h = harness(Some(files.clone()));
    let id = open(&mut h);
    let ctx = h.ctx.clone();
    super::batch_error_action(h.state_mut(), &ctx, id, super::BATCH_LOG_PICK);
    assert!(files.requests().is_empty(), "a queued action cannot bypass Stop's disabled button");
    set(&mut h, id, super::BATCH_ERRORS, json!("log"));
    super::batch_error_action(h.state_mut(), &ctx, id, "unrelated");
    assert!(files.requests().is_empty());
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    super::batch_error_action(h.state_mut(), &ctx, id, super::BATCH_LOG_PICK);
    assert!(files.requests().is_empty(), "closing the form retires its picker action");
}

#[test]
fn form_translation_overrides_stale_engine_flags_without_changing_script_params() {
    for (choice, stop, include) in [("stop", true, false), ("log", false, true)] {
        let mut fields = craft::ui::patterns::form_dialogs::DialogFields::new();
        fields.set(super::BATCH_ERRORS, choice);
        fields.set("stopOnError", !stop);
        fields.set("includeNonImages", !include);
        fields.set("errorLog", "selected.txt");
        let sent = crate::filter_dialog::command_params(BATCH, &fields);
        assert_eq!(sent["stopOnError"], stop);
        assert_eq!(sent["includeNonImages"], include);
        assert_eq!(sent.get("errorLog"), (choice == "log").then_some(&json!("selected.txt")));
        assert!(sent.get(super::BATCH_ERRORS).is_none());
    }
}

#[test]
fn logged_dialog_run_tries_non_images_and_ends_with_a_dismissible_summary() {
    let (temp, input, output) = source(true);
    let log = temp.path().join("errors.txt");
    let mut h = harness(None);
    let id = open(&mut h);
    for (key, value) in [("input", json!(input)), ("output", json!(output)), (super::BATCH_ERRORS, json!("log")), ("errorLog", json!(log.to_string_lossy()))] {
        set(&mut h, id, key, value);
    }
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(std::path::Path::new(&output).join("a.png").exists());
    assert!(log_text(&log).contains("notes.txt"));
    assert_eq!(alerts(h.state()).len(), 1, "restoring the completion status reuses the existing alert");
    assert_eq!(alerts(h.state())[0]["message"], BATCH_ERRORS_MESSAGE);
    assert_eq!(h.state().ui.status, BATCH_ERRORS_MESSAGE);
    let alert = h.get_by_role(Role::AlertDialog);
    assert!(alert.query_by_role_and_label(Role::Label, "Error").is_some(), "the error icon has a named notice");
    assert!(
        crate::notices::shown(h.state(), &h.ctx).iter().any(|(_, lines, _)| lines.iter().any(|line| line.contains("notes.txt"))),
        "per-file details remain in their notice"
    );
    assert_eq!(h.query_all_by_role_and_label(Role::Button, "OK").count(), 1);
    assert_eq!(h.query_all_by_role_and_label(Role::Button, "Cancel").count(), 0, "the completion alert has no Cancel answer");
    assert!(h.state().ui.status_error);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(3);
    assert!(alerts(h.state()).is_empty());
    let id = open(&mut h);
    assert_eq!(params(&h, id)["output"], json!(output), "a completed mixed run still wrote output");
}

#[test]
fn stop_skips_non_images_and_never_writes_the_stale_log_path() {
    let (temp, input, output) = source(true);
    let log = temp.path().join("stale.txt");
    let mut h = harness(None);
    let id = open(&mut h);
    for (key, value) in [("input", json!(input)), ("output", json!(output)), ("errorLog", json!(log.to_string_lossy()))] {
        set(&mut h, id, key, value);
    }
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(std::path::Path::new(&output).join("a.png").exists());
    assert!(!log.exists());
    assert!(alerts(h.state()).is_empty());
}

#[test]
fn inline_scripts_get_the_summary_but_successful_logs_stay_quiet_and_script_defaults_are_unchanged() {
    for notes in [true, false] {
        let (temp, input, output) = source(notes);
        let log = temp.path().join("errors.txt");
        let mut app = app(None);
        let result =
            app.run(BATCH, json!({"input": input, "output": output, "action": "Invert", "errorLog": log.to_string_lossy(), "includeNonImages": true})).unwrap();
        assert_eq!(result["errors"].as_array().unwrap().len(), usize::from(notes));
        assert_eq!(alerts(&app).len(), usize::from(notes));
        if notes {
            assert_eq!(alerts(&app)[0]["message"], BATCH_ERRORS_MESSAGE);
            assert_eq!(app.ui.status, BATCH_ERRORS_MESSAGE);
        } else {
            assert_ne!(app.ui.status, BATCH_ERRORS_MESSAGE, "successful scripts stay quiet");
        }
    }
    let (_temp, input, output) = source(true);
    let mut app = app(None);
    let result = app.run(BATCH, json!({"input": input, "output": output, "action": "Invert"})).unwrap();
    assert!(result["errors"].as_array().unwrap().is_empty(), "scripts still skip non-images unless explicitly included");
    assert!(alerts(&app).is_empty());
}

#[test]
fn an_error_log_write_failure_is_not_reported_as_an_all_good_run() {
    let (temp, input, output) = source(false);
    let mut app = app(None);
    let result = app.run(BATCH, json!({"input": input, "output": output, "action": "Invert", "errorLog": temp.path().to_string_lossy()})).unwrap();
    assert!(result["errors"].as_array().unwrap().is_empty());
    assert!(result["errorLogError"].is_string());
    assert!(app.ui.status_error);
    assert_eq!(alerts(&app)[0]["message"], "Batch finished, but the error log could not be saved.");

    // Both the log write and an input fail through the form: retain each notice once and keep
    // the log-write status instead of replaying completion after the per-file detail notice.
    let (temp, input, output) = source(true);
    let mut h = harness(None);
    let id = open(&mut h);
    for (key, value) in
        [("input", json!(input)), ("output", json!(output)), (super::BATCH_ERRORS, json!("log")), ("errorLog", json!(temp.path().to_string_lossy()))]
    {
        set(&mut h, id, key, value);
    }
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert_eq!(alerts(h.state()).len(), 1);
    assert_eq!(alerts(h.state())[0]["message"], "Batch finished, but the error log could not be saved.");
    let notices = crate::notices::shown(h.state(), &h.ctx);
    let log_errors: Vec<_> = notices.iter().filter(|(_, lines, tone)| lines.is_empty() && *tone == craft::theme::variant::Tone::Bad).collect();
    assert_eq!(log_errors.len(), 1, "the log-write error is posted once: {notices:?}");
    assert_eq!(h.state().ui.status, log_errors[0].0);
    assert!(notices.iter().any(|(_, lines, _)| lines.iter().any(|line| line.contains("notes.txt"))), "the per-file failure notice is retained");
    assert!(h.state().ui.status_error);
}

#[test]
fn a_background_logged_run_reports_the_summary_when_it_finishes() {
    let (temp, input, output) = source(true);
    let mut app = app(None);
    app.background_jobs = true;
    let started = app.run(BATCH, json!({"input": input, "output": output, "action": "Invert", "includeNonImages": true, "errorLog": temp.path().join("errors.txt").to_string_lossy()})).unwrap();
    assert_eq!(started["pending"], true);
    assert!(alerts(&app).is_empty());
    let ctx = app.ctx().clone();
    let deadline = Instant::now() + Duration::from_secs(10);
    while alerts(&app).is_empty() && Instant::now() < deadline {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(alerts(&app)[0]["message"], BATCH_ERRORS_MESSAGE);
    assert_eq!(app.ui.status, BATCH_ERRORS_MESSAGE);
    assert!(app.ui.status_error);
}

/// The actual recorded-editor seed, shared by playback step dialogs and Record Again.
fn recorded_editor(h: &mut H, values: &Value) -> DialogId {
    let id = crate::actions::open_recorded_editor(h.state_mut(), BATCH, values).unwrap();
    h.run_steps(4);
    id
}

#[test]
fn recorded_batch_logging_fields_survive_unchanged_editor_confirmation() {
    let mut h = harness(None);
    let ctx = h.ctx.clone();
    for policy in [
        json!({"stopOnError":false,"includeNonImages":false,"errorLog":"recorded.txt"}),
        json!({"stopOnError":true,"includeNonImages":true,"errorLog":"recorded.txt"}),
        json!({"stopOnError":false,"includeNonImages":true,"errorLog":"recorded.txt"}),
        json!({"stopOnError":true,"includeNonImages":false}),
        json!({}),
        json!({"stopOnError":null,"includeNonImages":null,"errorLog":null}),
        json!({"stopOnError":true}),
        json!({"errorLog":""}),
    ] {
        let mut values = policy.clone();
        values["action"] = json!("Invert");
        let id = recorded_editor(&mut h, &values);
        let expected = if policy["stopOnError"] == true { "stop" } else { "log" };
        assert_eq!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text(super::BATCH_ERRORS), Some(expected));
        let sent = params(&h, id);
        for key in ["stopOnError", "includeNonImages", "errorLog"] {
            assert_eq!(sent.get(key), policy.get(key), "unchanged {key}: {policy}");
        }
        assert!(sent.get(super::BATCH_RECORDED_ERRORS).is_none());
        crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
        let fresh = open(&mut h);
        assert_eq!(params(&h, fresh)["stopOnError"], true, "fresh interactive default stays Stop");
        assert_eq!(params(&h, fresh)["includeNonImages"], false);
        assert!(params(&h, fresh).get("errorLog").is_none());
        crate::dialogs::cancel(h.state_mut(), &ctx, fresh).unwrap();
    }
}

#[test]
fn changing_recorded_errors_selects_the_interactive_policy_and_path_edits_keep_other_flags() {
    let mut h = harness(None);
    let id = recorded_editor(&mut h, &json!({"action":"Invert","stopOnError":false,"includeNonImages":false,"errorLog":"old.txt"}));
    set(&mut h, id, "errorLog", json!("new.txt"));
    let sent = params(&h, id);
    assert_eq!(sent["stopOnError"], false);
    assert_eq!(sent["includeNonImages"], false);
    assert_eq!(sent["errorLog"], "new.txt");
    set(&mut h, id, super::BATCH_ERRORS, json!("stop"));
    let sent = params(&h, id);
    assert_eq!(sent["stopOnError"], true);
    assert_eq!(sent["includeNonImages"], false);
    assert!(sent.get("errorLog").is_none());
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    let id = recorded_editor(&mut h, &json!({"action":"Invert","stopOnError":true,"includeNonImages":false,"errorLog":"old.txt"}));
    set(&mut h, id, super::BATCH_ERRORS, json!("log"));
    let sent = params(&h, id);
    assert_eq!(sent["stopOnError"], false);
    assert_eq!(sent["includeNonImages"], true);
    assert_eq!(sent["errorLog"], "old.txt");
}

#[test]
fn record_again_of_a_logging_batch_keeps_all_three_stored_fields_without_an_errors_edit() {
    use craft::automation::ui::actions::ActionsPanelCommands;
    use craft::ui::runtime::commands::CommandRef;
    let (temp, input, output) = source(true);
    let log = temp.path().join("recorded-errors.txt");
    let stored = json!({"input":input,"output":output,"action":"Invert","format":"png","stopOnError":false,"includeNonImages":true,"errorLog":log});
    let mut h = harness(None);
    h.state_mut().background_jobs = false;
    h.state_mut().session.actions_mut().list.push(Action::new("Batch owner", vec![ActionStep::new(BATCH, stored.clone())])).unwrap();
    h.state_mut().ui.actions.panel.selected = Some(ActionSelection::Step(1, 0));
    let ctx = h.ctx.clone();
    assert!(crate::actions::menu::run_fired(h.state_mut(), &ctx, &CommandRef::from(ActionsPanelCommands::RecordAgain)));
    h.run_steps(4);
    let id = h.state().framework.dialogs.stack().top().expect("the real Record Again editor");
    assert_eq!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text(super::BATCH_ERRORS), Some("log"));
    assert!(!h.get_by_role_and_label(Role::Button, "Save As\u{2026}").accesskit_node().is_disabled());
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let recorded = &h.state().session.actions().list.action(1).unwrap().steps[0].params;
    for key in ["stopOnError", "includeNonImages", "errorLog"] {
        assert_eq!(recorded.get(key), stored.get(key), "stored {key}");
    }
    assert!(std::path::Path::new(&output).join("a.png").exists());
    assert!(log.exists());
    assert!(log_text(&log).contains("notes.txt"));
}

#[test]
fn a_recorded_batch_keeps_the_settings_its_form_has_no_row_for() {
    let mut h = harness(None);
    let stored = json!({
        "action": "Invert", "input": "in", "destination": "saveAndClose", "overrideOpen": true, "suppressWarnings": false,
        "suppressOpenOptions": true, "flatOutput": true, "overrideSaveAs": false,
        "namingComponents": [{"component": "serial1"}, {"text": "-x"}], "stopOnError": true, "includeNonImages": true,
    });
    let id = recorded_editor(&mut h, &stored);
    let sent = params(&h, id);
    for key in ["destination", "overrideOpen", "suppressWarnings", "suppressOpenOptions", "flatOutput", "overrideSaveAs", "namingComponents"] {
        assert_eq!(sent.get(key), stored.get(key), "recorded {key}");
    }
    assert!(sent.get("output").is_none(), "Save and Close takes no output folder");
}

#[test]
fn a_recorded_batch_opens_when_no_action_is_selected() {
    let mut h = harness(None);
    h.state_mut().session.actions_mut().list = Default::default();
    h.state_mut().ui.actions.panel.selected = None;
    let id = recorded_editor(&mut h, &json!({"action": "Gone", "input": "in", "output": "out", "overrideOpen": true}));
    let sent = params(&h, id);
    assert_eq!(sent["action"], "Gone");
    assert_eq!(sent["overrideOpen"], true);
}

#[test]
fn record_again_keeps_an_unloaded_set_instead_of_running_an_ungrouped_namesake() {
    use craft::automation::ui::actions::ActionsPanelCommands;
    use craft::ui::runtime::commands::CommandRef;
    let (_temp, input, output) = source(false);
    let stored = json!({"input":input,"output":output,"action":"Invert","set":"Unloaded","format":"png","stopOnError":true});
    let mut h = harness(None);
    h.state_mut().background_jobs = false;
    h.state_mut().session.actions_mut().list.push(Action::new("Batch owner", vec![ActionStep::new(BATCH, stored.clone())])).unwrap();
    h.state_mut().ui.actions.panel.selected = Some(ActionSelection::Step(1, 0));
    let ctx = h.ctx.clone();
    assert!(crate::actions::menu::run_fired(h.state_mut(), &ctx, &CommandRef::from(ActionsPanelCommands::RecordAgain)));
    h.run_steps(4);
    let id = h.state().framework.dialogs.stack().top().expect("the actual Record Again editor");
    assert_eq!(params(&h, id)["set"], stored["set"], "the absent Set row must carry its recorded value");
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.status_error);
    assert!(h.state().ui.status.contains("no action named `Invert` in set `Unloaded`"), "{}", h.state().ui.status);
    assert_eq!(h.state().session.actions().list.action(1).unwrap().steps[0].params, stored);
    assert!(!std::path::Path::new(&output).join("a.png").exists(), "the ungrouped Invert must not run");
}

#[test]
fn a_present_set_row_owns_recorded_values_and_its_edited_confirmation() {
    let (_temp, input, output) = source(false);
    let mut h = harness(None);
    for (name, action) in [("Loaded", "Loaded Invert"), ("Other", "Other Invert")] {
        let mut grouped = Action::new(action, vec![ActionStep::new("image.adjustments.invert", json!({}))]);
        grouped.set = Some(name.into());
        h.state_mut().session.actions_mut().list.push(grouped).unwrap();
    }
    h.state_mut().background_jobs = false;
    let id = recorded_editor(&mut h, &json!({"input":input,"output":output,"action":"Loaded Invert","set":"Loaded","format":"png","stopOnError":true}));
    assert_eq!(params(&h, id)["set"], "Loaded");
    // The visible dropdown still validates its own choices rather than becoming a raw carried field.
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "set", json!("Unloaded")).is_err());
    set(&mut h, id, "set", json!("Other"));
    set(&mut h, id, "action", json!("Other Invert"));
    assert_eq!(params(&h, id)["set"], "Other");
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(std::path::Path::new(&output).join("a.png").exists());
}

#[test]
fn record_again_represents_an_unloaded_set_alongside_loaded_sets_until_intentionally_changed() {
    use craft::automation::ui::actions::ActionsPanelCommands;
    use craft::ui::runtime::commands::CommandRef;
    let (_temp, input, output) = source(false);
    let stored = json!({"input":input,"output":output,"action":"Invert","set":"Unloaded","format":"png","stopOnError":true});
    let mut h = harness(None);
    h.state_mut().background_jobs = false;
    let mut grouped = Action::new("Grouped Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))]);
    grouped.set = Some("Loaded".into());
    h.state_mut().session.actions_mut().list.push(grouped).unwrap();
    h.state_mut().session.actions_mut().list.push(Action::new("Batch owner", vec![ActionStep::new(BATCH, stored.clone())])).unwrap();
    h.state_mut().ui.actions.panel.selected = Some(ActionSelection::Step(2, 0));
    let ctx = h.ctx.clone();
    let record_again = |h: &mut H| {
        assert!(crate::actions::menu::run_fired(h.state_mut(), &ctx, &CommandRef::from(ActionsPanelCommands::RecordAgain)));
        h.run_steps(4);
        h.state().framework.dialogs.stack().top().expect("the actual Record Again editor")
    };
    let id = record_again(&mut h);
    assert_eq!(params(&h, id)["set"], stored["set"], "the present row must retain the unloaded original set");
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "set", json!("Injected")).is_err());
    assert_eq!(params(&h, id)["set"], stored["set"]);
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let step = &h.state().session.actions().list.action(2).unwrap().steps[0].params;
    assert!(h.state().ui.status_error);
    assert!(h.state().ui.status.contains("no action named `Invert` in set `Unloaded`"), "{}", h.state().ui.status);
    assert_eq!(step, &stored);
    assert!(!std::path::Path::new(&output).join("a.png").exists());

    let id = record_again(&mut h);
    set(&mut h, id, "set", json!("Loaded"));
    set(&mut h, id, "action", json!("Grouped Invert"));
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(!h.state().ui.status_error, "the chosen action runs: {}", h.state().ui.status);
    let step = &h.state().session.actions().list.action(2).unwrap().steps[0].params;
    assert_eq!((&step["set"], &step["action"]), (&json!("Loaded"), &json!("Grouped Invert")));
    assert!(std::path::Path::new(&output).join("a.png").exists());
}

/// Record Again on `stored`, owned by a "Batch owner" action, confirmed without any edit.
fn record_again_unedited(stored: &Value) -> H {
    use craft::automation::ui::actions::ActionsPanelCommands;
    use craft::ui::runtime::commands::CommandRef;
    let mut h = harness(None);
    h.state_mut().background_jobs = false;
    h.state_mut().session.actions_mut().list.push(Action::new("Batch owner", vec![ActionStep::new(BATCH, stored.clone())])).unwrap();
    h.state_mut().ui.actions.panel.selected = Some(ActionSelection::Step(1, 0));
    let ctx = h.ctx.clone();
    assert!(crate::actions::menu::run_fired(h.state_mut(), &ctx, &CommandRef::from(ActionsPanelCommands::RecordAgain)));
    h.run_steps(4);
    let id = h.state().framework.dialogs.stack().top().expect("the actual Record Again editor");
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    h
}

/// #20048: Record Again selects the owner step, whose action is in a set. A recorded step with no
/// set names an ungrouped action, so the unedited editor sends no set and that action runs.
#[test]
fn record_again_of_a_step_without_a_set_sends_none_when_the_owner_is_in_a_set() {
    use craft::automation::ui::actions::ActionsPanelCommands;
    use craft::ui::runtime::commands::CommandRef;
    let (_temp, input, output) = source(false);
    let stored = json!({"input":input,"output":output,"action":"Invert","format":"png","stopOnError":true});
    let mut h = harness(None);
    h.state_mut().background_jobs = false;
    let mut owner = Action::new("Batch owner", vec![ActionStep::new(BATCH, stored.clone())]);
    owner.set = Some("Loaded".into());
    h.state_mut().session.actions_mut().list.push(owner).unwrap();
    h.state_mut().ui.actions.panel.selected = Some(ActionSelection::Step(1, 0));
    let ctx = h.ctx.clone();
    assert!(crate::actions::menu::run_fired(h.state_mut(), &ctx, &CommandRef::from(ActionsPanelCommands::RecordAgain)));
    h.run_steps(4);
    let id = h.state().framework.dialogs.stack().top().expect("the actual Record Again editor");
    assert!(params(&h, id).get("set").is_none(), "the owner's set must not be sent: {}", params(&h, id));
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    let step = &h.state().session.actions().list.action(1).unwrap().steps[0].params;
    assert!(step.get("set").is_none(), "the re-recorded step stays outside any set: {step}");
    assert_eq!(step["action"], "Invert");
    assert!(std::path::Path::new(&output).join("a.png").exists(), "the ungrouped Invert runs");

    // A playback step dialog seeds the same editor; a recorded null set is no set either.
    let mut nulled = stored.clone();
    nulled["set"] = Value::Null;
    let id = recorded_editor(&mut h, &nulled);
    assert!(params(&h, id).get("set").is_none(), "{}", params(&h, id));
}

#[test]
fn record_again_keeps_an_action_index_input_list_and_file_type_its_rows_cannot_hold() {
    let (_temp, input, output) = source(false);
    let list = std::path::Path::new(&input).join("a.png").to_string_lossy().into_owned();
    // Action 0 is Invert; the rows offer neither an index, a list of files nor EXR.
    let stored = json!({"input":[list],"output":output,"action":0,"format":"exr","stopOnError":true});
    let h = record_again_unedited(&stored);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    // The re-recorded step also takes the form's other rows; these three must be as they were recorded.
    let step = &h.state().session.actions().list.action(1).unwrap().steps[0].params;
    for key in ["input", "format"] {
        assert_eq!(step.get(key), stored.get(key), "stored {key}");
    }
    // The Action row now reads a recorded index as that action: index 0 is Invert, still the same action.
    assert_eq!(step.get("action"), Some(&json!("Invert")), "stored action");
    let out = std::path::Path::new(&output);
    assert!(out.join("a.exr").exists(), "the recorded file type is written");
    assert!(!out.join("a.png").exists());
}

#[test]
fn record_again_keeps_an_unloaded_action_instead_of_the_selected_one() {
    let (_temp, input, output) = source(false);
    let stored = json!({"input":input,"output":output,"action":"Gone","format":"png","stopOnError":true});
    let h = record_again_unedited(&stored);
    assert!(h.state().ui.status_error);
    assert!(h.state().ui.status.contains("Gone"), "{}", h.state().ui.status);
    assert_eq!(h.state().session.actions().list.action(1).unwrap().steps[0].params, stored);
    assert!(!std::path::Path::new(&output).join("a.png").exists(), "no other action runs in its place");
}

#[test]
fn an_edited_row_sends_its_own_value_also_when_changed_back_to_its_opening_one() {
    let mut h = harness(None);
    let id = recorded_editor(&mut h, &json!({"input":["a.png"],"output":"out","action":"Invert","format":"exr"}));
    assert_eq!(params(&h, id)["format"], "exr");
    set(&mut h, id, "format", json!("png"));
    assert_eq!(params(&h, id)["format"], "png");
    set(&mut h, id, "format", json!("same"));
    assert_eq!(params(&h, id)["format"], "same", "the user's final Same as Source stands");
    assert_eq!(params(&h, id)["input"], json!(["a.png"]), "an unchanged row still keeps its recorded value");
    set(&mut h, id, "input", json!("elsewhere"));
    assert_eq!(params(&h, id)["input"], "elsewhere");
}

#[test]
fn interactive_batch_remembers_folder_only_after_worker_completion() {
    let (temp, input, _) = source(false);
    let previous = temp.path().join("last-result");
    let future = temp.path().join("worker-result");
    let mut h = harness(None);
    let ctx = h.ctx.clone();
    h.state_mut().background_jobs = false;
    let id = open(&mut h);
    set(&mut h, id, "input", json!(input));
    set(&mut h, id, "output", json!(previous));
    crate::dialogs::confirm(h.state_mut(), &ctx, id).expect("confirm synchronous Batch");
    h.run_steps(4);
    assert!(previous.join("a.png").is_file(), "the baseline wrote its output");

    h.state_mut().background_jobs = true;
    let id = open(&mut h);
    assert_eq!(params(&h, id)["output"], json!(previous));
    set(&mut h, id, "input", json!(input));
    set(&mut h, id, "output", json!(future));
    let chosen = params(&h, id);
    assert_eq!(chosen["input"], json!(input));
    assert_eq!(chosen["output"], json!(future));
    assert_eq!(chosen["action"], "Invert");
    assert!(h.state().background_jobs);
    crate::dialogs::confirm(h.state_mut(), &ctx, id).expect("confirm background Batch");
    h.run_steps(4);
    let job = h.state().jobs.last_started.unwrap_or_else(|| {
        panic!(
            "no background job; status {:?}, visible dialogs {:?}, future output {}",
            h.state().ui.status,
            h.state().framework.dialogs.open_dialogs().into_iter().map(|d| (d.key, d.fields)).collect::<Vec<_>>(),
            future.join("a.png").is_file()
        )
    });
    let id = open(&mut h);
    assert_eq!(params(&h, id)["output"], json!(previous), "pending Batch must retain the previous successful folder");
    crate::dialogs::cancel(h.state_mut(), &ctx, id).expect("close probe form");
    let start = Instant::now();
    while h.state().session.job(job).is_some() {
        assert!(start.elapsed() < Duration::from_secs(30), "Batch job did not finish");
        crate::jobs_ui::tick(h.state_mut(), &ctx);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(future.join("a.png").is_file(), "the worker wrote the output");
    let id = open(&mut h);
    assert_eq!(params(&h, id)["output"], json!(future), "successful worker updates the folder");
}

#[test]
fn logged_batch_with_no_successful_input_keeps_the_previous_output_folder() {
    let (temp, input, _) = source(false);
    let previous = temp.path().join("last-successful");
    let attempted = temp.path().join("all-failed");
    let unreadable = temp.path().join("unreadable");
    std::fs::create_dir(&unreadable).unwrap();
    std::fs::write(unreadable.join("unreadable.png"), b"not a PNG").unwrap();
    let log = temp.path().join("all-failed.txt");
    let mut h = harness(None);
    let ctx = h.ctx.clone();
    h.state_mut().background_jobs = false;

    let id = open(&mut h);
    set(&mut h, id, "input", json!(input));
    set(&mut h, id, "output", json!(previous));
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(previous.join("a.png").is_file(), "the first Batch wrote its output");

    let id = open(&mut h);
    assert_eq!(params(&h, id)["output"], json!(previous));
    set(&mut h, id, "input", json!(unreadable));
    set(&mut h, id, "output", json!(attempted));
    set(&mut h, id, super::BATCH_ERRORS, json!("log"));
    set(&mut h, id, "errorLog", json!(log));
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(log_text(&log).contains("unreadable.png"), "the only input was logged as a failure");
    assert!(!attempted.join("unreadable.png").exists());
    assert_eq!(alerts(h.state())[0]["message"], BATCH_ERRORS_MESSAGE);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(3);

    let id = open(&mut h);
    assert_eq!(params(&h, id)["output"], json!(previous), "logging every failed input does not make the folder successful");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn successful_interactive_batch_output_folder_survives_a_settings_store_restart() {
    use craft::settings::{Location, OpenOptions, SettingsStore};

    let (temp, input, output) = source(false);
    let config = temp.path().join("settings");
    let reopen = || {
        let options = OpenOptions::new(Location::Dir(config.clone())).debounce(Duration::ZERO);
        let mut app = batch_app(crate::Services { settings: Some(SettingsStore::open_with(options)), ..Default::default() });
        let ctx = app.ctx().clone();
        // The desktop raw-input hook supplies the runtime host and synchronizes its saved sections.
        app.framework_before_input(&ctx);
        harness_for_app(app)
    };

    let mut first = reopen();
    first.state_mut().background_jobs = false;
    let ctx = first.ctx.clone();
    let id = open(&mut first);
    assert_ne!(params(&first, id)["output"], json!(output), "the new folder is not the default");
    set(&mut first, id, "input", json!(input));
    set(&mut first, id, "output", json!(output));
    crate::dialogs::confirm(first.state_mut(), &ctx, id).unwrap();
    first.run_steps(4);
    assert!(std::path::Path::new(&output).join("a.png").is_file(), "the Batch wrote its output");
    let id = open(&mut first);
    assert_eq!(params(&first, id)["output"], json!(output), "the correct folder reached the running dialog");
    crate::dialogs::cancel(first.state_mut(), &ctx, id).unwrap();
    first.state_mut().framework_before_input(&ctx);
    crate::tool_memory::save_on_exit(first.state_mut()).unwrap();
    drop(first);

    let mut next = reopen();
    let id = open(&mut next);
    assert_eq!(params(&next, id)["output"], json!(output), "a fresh app reads the last successful folder from settings");
}

#[test]
fn recorded_editor_shows_kept_format_and_picking_same_as_source_drops_it() {
    let (_temp, input, output) = source(false);
    let stored = json!({"input": input, "output": output, "action": "Invert", "format": "exr", "stopOnError": true});
    let mut h = harness(None);
    h.state_mut().background_jobs = false;
    let id = recorded_editor(&mut h, &stored);
    assert!(
        h.query_all_by_role(Role::ComboBox).any(|n| n.value().as_deref() == Some("EXR (Recorded)")),
        "File Type must visibly show the kept recorded format instead of Same as Source"
    );
    assert!(
        !h.query_all_by_role(Role::ComboBox).any(|n| n.value().as_deref() == Some("Same as Source")),
        "File Type must not show Same as Source while EXR is kept"
    );
    assert_eq!(params(&h, id)["format"], "exr");

    // Picking Same as Source directly in the UI must drop the kept EXR value.
    h.query_all_by_role(Role::ComboBox).find(|n| n.value().as_deref() == Some("EXR (Recorded)")).unwrap().click();
    h.run_steps(3);
    h.get_by_label("Same as Source").click();
    h.run_steps(3);
    assert!(h.query_all_by_role(Role::ComboBox).any(|n| n.value().as_deref() == Some("Same as Source")), "File Type now shows Same as Source");
    assert_eq!(params(&h, id)["format"], "same", "picking Same as Source directly drops the kept EXR value");

    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    let out = std::path::Path::new(&output);
    assert!(out.join("a.png").exists(), "Same as Source wrote PNG");
    assert!(!out.join("a.exr").exists(), "EXR must not run after switching to Same as Source");

    // Automation setting `same` directly without picking a third option first also drops the kept value.
    let id = recorded_editor(&mut h, &stored);
    assert_eq!(params(&h, id)["format"], "exr");
    set(&mut h, id, "format", json!("same"));
    assert_eq!(params(&h, id)["format"], "same");
}

#[test]
fn recorded_editor_shows_kept_action_index_and_switching_to_loaded_action_replaces_it() {
    let (_temp, input, output) = source(false);
    let stored = json!({"input": input, "output": output, "action": 99, "format": "png", "stopOnError": true});

    // Confirming unchanged keeps the out-of-range action index rather than silently running Invert.
    let confirmed = record_again_unedited(&stored);
    assert!(confirmed.state().ui.status_error, "out-of-range action 99 must fail instead of running Invert");
    assert_eq!(confirmed.state().session.actions().list.action(1).unwrap().steps[0].params["action"], json!(99));
    assert!(!std::path::Path::new(&output).join("a.png").exists(), "Invert must not run in place of action 99");

    // In the editor UI, Action visibly shows the kept index and switching to Invert replaces it.
    let mut h = harness(None);
    let id = recorded_editor(&mut h, &stored);
    assert!(h.query_all_by_role(Role::ComboBox).any(|n| n.value().as_deref() == Some("99 (Recorded)")), "Action must visibly show the kept out-of-range index");
    assert_eq!(params(&h, id)["action"], json!(99));
    h.query_all_by_role(Role::ComboBox).find(|n| n.value().as_deref() == Some("99 (Recorded)")).unwrap().click();
    h.run_steps(3);
    h.get_by_label("Invert").click();
    h.run_steps(3);
    assert!(h.query_all_by_role(Role::ComboBox).any(|n| n.value().as_deref() == Some("Invert")), "Action now shows Invert");
    assert_eq!(params(&h, id)["action"], json!("Invert"));
}

#[test]
fn recorded_editor_shows_kept_disabled_source_and_input_list_and_picking_folder_drops_source() {
    let (_temp, _input, output) = source(false);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    let mut h = harness_for_app(app);

    // With no document open, Opened Files is disabled; the recorded source is still shown as kept.
    let id = recorded_editor(&mut h, &json!({"source": "open", "output": output, "action": "Invert", "format": "png"}));
    assert!(
        h.query_all_by_role(Role::ComboBox).any(|n| n.value().as_deref() == Some("Opened Files (Recorded)")),
        "Source must visibly show the kept disabled source instead of Folder"
    );
    assert_eq!(params(&h, id)["source"], json!("open"));

    // Explicitly picking Folder drops the kept source.
    h.query_all_by_role(Role::ComboBox).find(|n| n.value().as_deref() == Some("Opened Files (Recorded)")).unwrap().click();
    h.run_steps(3);
    h.get_by_label("Folder").click();
    h.run_steps(3);
    assert!(h.query_all_by_role(Role::ComboBox).any(|n| n.value().as_deref() == Some("Folder")), "Source now shows Folder");
    assert_eq!(params(&h, id)["source"], json!("folder"));
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();

    // A recorded file list under `input` is shown under Choose… until replaced.
    let id = recorded_editor(&mut h, &json!({"input": ["a.png", "b.png"], "output": output, "action": "Invert", "format": "png"}));
    assert!(h.query_by_label("2 files (Recorded)").is_some(), "recorded input list must be visible under Choose…");
    assert_eq!(params(&h, id)["input"], json!(["a.png", "b.png"]));
}

#[test]
fn recorded_editor_reset_preserves_kept_source_and_set_and_source_switch_drops_kept_input() {
    let (_temp, _input, output) = source(false);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    let mut h = harness_for_app(app);

    // Kept disabled source ("open" with 0 docs) and kept non-string set (42).
    let stored = json!({"source": "open", "set": 42, "output": output, "action": "Invert", "format": "png"});
    let id = recorded_editor(&mut h, &stored);
    assert_eq!(params(&h, id)["source"], json!("open"));
    assert_eq!(params(&h, id)["set"], json!(42));

    // Change both rows away from their kept sentinels, then Alt+Reset the dialog.
    set(&mut h, id, "source", json!("folder"));
    set(&mut h, id, "set", json!(""));
    assert_eq!(params(&h, id)["source"], json!("folder"));
    assert!(params(&h, id).get("set").is_none());

    h.get_by_label("Cancel").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(5);

    let after_reset = params(&h, id);
    assert_eq!(after_reset["source"], json!("open"), "Reset must restore kept source, not leak sentinel: {after_reset}");
    assert_eq!(after_reset["set"], json!(42), "Reset must restore kept set, not leak sentinel: {after_reset}");
    assert!(
        after_reset.as_object().unwrap().values().all(|value| value.as_str() != Some(super::BATCH_KEPT_CHOICE)),
        "internal sentinel must never appear in command params: {after_reset}"
    );
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();

    // Switching Source away from Folder drops a kept input list so it is not sent with Opened Files.
    let mut h_with_doc = harness(None);
    let id = recorded_editor(&mut h_with_doc, &json!({"input": ["a.png", "b.png"], "output": output, "action": "Invert", "format": "png"}));
    assert_eq!(params(&h_with_doc, id)["input"], json!(["a.png", "b.png"]));
    set(&mut h_with_doc, id, "source", json!("open"));
    assert_eq!(params(&h_with_doc, id)["source"], json!("open"));
    assert!(params(&h_with_doc, id).get("input").is_none(), "switching Source to Opened Files must drop kept input list");
}

#[test]
fn remembered_interactive_source_and_set_do_not_replace_kept_recorded_entries() {
    let (_temp, input, output) = source(false);
    let mut app = batch_app(crate::Services::default());
    let mut grouped = Action::new("Grouped Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))]);
    grouped.set = Some("Loaded".into());
    app.session.actions_mut().list.push(grouped).unwrap();
    let mut h = harness_for_app(app);
    h.state_mut().background_jobs = false;

    // Run an interactive Batch OK first so form memory records `source: "folder"` and `set: "Loaded"`.
    let id = open(&mut h);
    for (key, value) in [("set", json!("Loaded")), ("source", json!("folder")), ("input", json!(input)), ("output", json!(output))] {
        set(&mut h, id, key, value);
    }
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);

    // Close the document so Opened Files is disabled, then open a recorded step with kept source, set, and action.
    h.state_mut().run("file.close", json!({"save": "discard"})).unwrap();
    let stored = json!({"source": "open", "set": 42, "action": 99, "output": output, "format": "png"});
    let id = recorded_editor(&mut h, &stored);
    assert!(
        h.query_all_by_role(Role::ComboBox).any(|n| n.value().as_deref() == Some("Opened Files (Recorded)")),
        "remembered Source must not replace the kept '(Recorded)' entry"
    );
    assert!(
        h.query_all_by_role(Role::ComboBox).any(|n| n.value().as_deref() == Some("42 (Recorded)")),
        "remembered Set must not replace the kept '(Recorded)' entry"
    );
    assert!(
        h.query_all_by_role(Role::ComboBox).any(|n| n.value().as_deref() == Some("99 (Recorded)")),
        "remembered Set must not hide the kept action '(Recorded)' entry"
    );
    let sent = params(&h, id);
    assert_eq!(sent["source"], json!("open"));
    assert_eq!(sent["set"], json!(42));
    assert_eq!(sent["action"], json!(99));
}

#[test]
fn recorded_editor_preserves_kept_input_under_kept_source_until_source_changes_and_keeps_matching_naming() {
    let (_temp, _input, output) = source(false);
    let mut h = harness(None);

    // `import` is disabled, so Source opens on BATCH_KEPT_CHOICE; the recorded `input` list must survive draw
    // until the user explicitly switches Source away.
    let stored = json!({
        "source": "import",
        "input": ["a.png"],
        "output": output,
        "action": "Invert",
        "format": "png",
        "naming": super::BATCH_KEPT_CHOICE,
    });
    let id = recorded_editor(&mut h, &stored);
    let sent = params(&h, id);
    assert_eq!(sent["source"], json!("import"));
    assert_eq!(sent["input"], json!(["a.png"]), "kept input must survive while Source stays on its kept entry");
    assert_eq!(sent["naming"], json!(super::BATCH_KEPT_CHOICE), "free-text File Naming matching the sentinel must not be stripped");

    // Switching Source to another choice drops the kept input.
    set(&mut h, id, "source", json!("open"));
    let after_switch = params(&h, id);
    assert_eq!(after_switch["source"], json!("open"));
    assert!(after_switch.get("input").is_none(), "switching Source must drop the kept input");
}
