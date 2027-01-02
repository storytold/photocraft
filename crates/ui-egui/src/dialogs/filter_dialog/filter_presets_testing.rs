//! What the Preset menu's tests share (#30308 Flame, #31602 Picture Frame, #32284 Tree, #32025 Smart Sharpen): one
//! function per "Done when" line, run by each filter's test file with its own command and values. The functions whose
//! entries or Delete Preset… differ between the two menu styles are for the render filters' style; Smart Sharpen's
//! test file has its own for those.

#![cfg(not(target_arch = "wasm32"))]

use std::sync::Arc;

use craft::host::{PickKind, Picked, ScriptedFiles};
use craft::ui::dialog::{DialogId, HostedAlert, StackDialog as _};
use craft::ui::patterns::form_dialogs::{HostedParamDialog, Param};
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_engine::actions_cmds::ActionsExt as _;
use serde_json::{Map, Value, json};

use super::{APPLIED, Ask, BASE, CUSTOM, DEFAULT, EXT, KEY, MAX_FILE, MAX_PRESETS, Saved, Style, USER, saved, style};
use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};
use crate::dialogs::alerts;

pub(crate) type H = Harness<'static, Box<PhotocraftApp>>;

/// One filter's dialog and the values its tests use.
pub(crate) struct Case {
    pub(crate) command: &'static str,
    /// Another filter with the menu: its preset file is a foreign one here.
    pub(crate) other: &'static str,
    /// Three fields and a value for each that is not its default, as `ui.dialog.set` takes them.
    pub(crate) edits: [(&'static str, Value); 3],
    /// A second value for the first of `edits`, different from both its default and the first one.
    pub(crate) again: Value,
    /// A field and a value past its range.
    pub(crate) too_large: (&'static str, Value),
}

pub(crate) struct Open {
    pub(crate) h: H,
    pub(crate) files: Arc<ScriptedFiles>,
    pub(crate) id: DialogId,
    pub(crate) dir: tempfile::TempDir,
}

/// The filter's dialog on a new document, in an app whose pickers are answered by the test and whose saves go to disk.
pub(crate) fn open(case: &Case) -> Open {
    let files = Arc::new(ScriptedFiles::held());
    let services = crate::Services {
        files: Some(files.clone()),
        write: Some(Box::new(|path, bytes| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 96, "height": 96})).unwrap();
    let id = crate::dialogs::filter_dialog::open(&mut app, case.command).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 1400.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    Open { h, files, id, dir: tempfile::tempdir().unwrap() }
}

fn rows(h: &mut H, case: &Case) -> Vec<Param> {
    let spec = photocraft_engine::commands::find(case.command).unwrap();
    crate::dialogs::filter_dialog::params(h.state_mut(), case.command, spec.params)
}

/// The dialog's values as JSON, the menu's own keys included.
pub(crate) fn fields(h: &H, id: DialogId) -> Map<String, Value> {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    match serde_json::to_value(&fields).unwrap() {
        Value::Object(map) => map,
        other => panic!("fields are a map: {other}"),
    }
}

/// The dialog's values without the menu's own keys.
pub(crate) fn settings(h: &H, id: DialogId) -> Map<String, Value> {
    fields(h, id).into_iter().filter(|(key, _)| !key.starts_with("__")).collect()
}

/// The entry the menu shows.
pub(crate) fn menu(h: &H, id: DialogId) -> String {
    fields(h, id).get(KEY).and_then(Value::as_str).unwrap_or_default().to_owned()
}

pub(crate) fn control(h: &mut H, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("{method} should reply immediately") };
    h.run_steps(3);
    reply
}

/// `ui.dialog.set`, as a script sends it.
pub(crate) fn set(h: &mut H, id: DialogId, field: &str, value: Value) {
    let reply = control(h, "ui.dialog.set", json!({"dialog": id.value().to_string(), "field": field, "value": value}));
    assert_eq!(reply["ok"], true, "{field} = {value}: {reply}");
}

/// Answers the pending picker with `path` and lets the app take the answer.
pub(crate) fn answer(o: &mut Open, path: &std::path::Path) {
    o.files.answer(Picked::Paths(vec![path.to_path_buf()])).unwrap();
    o.h.state_mut().poll_file_dialog();
    o.h.run_steps(3);
}

/// Picks Save Preset… and answers its picker with `<name>.pcpreset` in the test's folder.
pub(crate) fn save_as(o: &mut Open, name: &str) -> std::path::PathBuf {
    set(&mut o.h, o.id, KEY, json!("save"));
    let request = o.files.requests().pop().expect("Save Preset… asks where to write");
    assert_eq!(request.kind, PickKind::Save);
    let types: Vec<&str> = request.filters.iter().flat_map(|f| f.extensions.iter().map(String::as_str)).collect();
    assert_eq!(types, [EXT], "the preset type alone: {:?}", request.filters);
    let path = o.dir.path().join(format!("{name}.{EXT}"));
    answer(o, &path);
    path
}

/// Picks Load Preset… and answers its picker with `path`.
pub(crate) fn load(o: &mut Open, path: &std::path::Path) {
    set(&mut o.h, o.id, KEY, json!("load"));
    let request = o.files.requests().pop().expect("Load Preset… asks for a file");
    assert_eq!(request.kind, PickKind::Open);
    assert!(request.filters.iter().any(|f| f.extensions.iter().any(|e| e == EXT)), "{:?}", request.filters);
    answer(o, path);
}

pub(crate) fn names(h: &H, case: &Case) -> Vec<String> {
    saved(&h.ctx, case.command).into_iter().map(|preset| preset.name).collect()
}

/// The open question of the menu, if one is open.
pub(crate) fn question(h: &H) -> Option<DialogId> {
    alerts::prompt_tagged::<Ask>(h.state())
}

pub(crate) fn answer_question(h: &mut H, yes: bool) {
    let id = question(h).expect("a question is open");
    let ctx = h.ctx.clone();
    if yes {
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap()
    } else {
        crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap()
    }
    h.run_steps(3);
    assert!(question(h).is_none(), "the question closed");
}

/// The open alert's message, closing the alert; `None` when there is none.
pub(crate) fn take_alert(h: &mut H) -> Option<String> {
    let (id, message) = {
        let alert = h.state().framework.dialogs.get::<HostedAlert>()?;
        (alert.id(), alert.json_fields().and_then(|f| f.get("message").and_then(Value::as_str).map(str::to_owned)).unwrap_or_default())
    };
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    Some(message)
}

pub(crate) fn near(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| near(x, y)),
        _ => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() < 0.003,
            _ => a == b,
        },
    }
}

pub(crate) fn assert_same_settings(got: &Map<String, Value>, want: &Map<String, Value>, why: &str) {
    assert_eq!(got.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>(), "{why}");
    for (key, want) in want {
        assert!(near(&got[key], want), "{why}: {key} is {} for {want}", got[key]);
    }
}

/// The labels of the open menu's entries, top to bottom.
pub(crate) fn entry_labels(h: &H) -> Vec<String> {
    let mut options: Vec<_> = h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
    options.sort_by(|a, b| a.0.total_cmp(&b.0));
    options.into_iter().map(|(_, label)| label).collect()
}

pub(crate) fn open_menu(h: &mut H) {
    h.get_by_role_and_label(Role::ComboBox, "Preset").click();
    h.run_steps(4);
}

pub(crate) fn close_menu(h: &mut H) {
    h.key_press(Key::Escape);
    h.run_steps(4);
}

/// Done when 1: the Preset dropdown is the first row, with the measured entries in the measured order.
pub(crate) fn the_preset_menu_is_the_first_row_with_the_measured_entries(case: &Case) {
    let mut o = open(case);
    let rows = rows(&mut o.h, case);
    assert_eq!(rows[0].key, KEY, "the menu is the first row");
    assert_eq!(rows.iter().filter(|row| row.key == KEY).count(), 1);
    let combo = o.h.get_by_role_and_label(Role::ComboBox, "Preset");
    assert_eq!(combo.accesskit_node().value().as_deref(), Some("Custom"), "Custom when the dialog opens");
    let top = combo.rect().top();
    let others = o.h.query_all_by_role(Role::ComboBox).chain(o.h.query_all_by_role(Role::Slider)).chain(o.h.query_all_by_role(Role::CheckBox));
    let below = others.filter(|n| n.accesskit_node().label().as_deref() != Some("Preset")).map(|n| n.rect().top()).fold(f32::INFINITY, f32::min);
    assert!(below.is_finite() && top < below, "the menu stands above every other control: {top} < {below}");
    open_menu(&mut o.h);
    assert_eq!(entry_labels(&o.h), ["Custom", "Default", "Load Preset…", "Save Preset…", "Delete Preset…", "Custom"]);
    close_menu(&mut o.h);
    // The first entry repeats the current one.
    set(&mut o.h, o.id, KEY, json!(DEFAULT));
    open_menu(&mut o.h);
    assert_eq!(entry_labels(&o.h), ["Default", "Default", "Load Preset…", "Save Preset…", "Delete Preset…", "Custom"]);
}

/// Done when 2: Default restores every field, and any later change of a field shows Custom.
pub(crate) fn default_restores_every_field_and_an_edit_shows_custom(case: &Case) {
    let mut o = open(case);
    let opened = settings(&o.h, o.id);
    // The defaults as the command's parameter text gives them, read from the rows built from it.
    let defaults: Map<String, Value> = rows(&mut o.h, case)
        .iter()
        .filter(|row| !row.key.starts_with("__"))
        .filter_map(|row| Some((row.key.clone(), serde_json::to_value(row.kind.default_value()?).unwrap())))
        .collect();
    for (key, value) in &case.edits {
        assert!(!near(&defaults[*key], value), "{key}: the test's value is not the default");
        set(&mut o.h, o.id, key, value.clone());
    }
    // Only the render filters have the layer choice.
    let layer = opened.contains_key("newLayer");
    if layer {
        set(&mut o.h, o.id, "newLayer", json!(true));
    }
    assert_eq!(menu(&o.h, o.id), CUSTOM);
    set(&mut o.h, o.id, KEY, json!(DEFAULT));
    let now = settings(&o.h, o.id);
    for (key, value) in &now {
        match key.as_str() {
            "newLayer" => assert_eq!(value, &json!(true), "the layer choice belongs to the document"),
            "path" => assert_eq!(Some(value), opened.get("path"), "the path belongs to the document"),
            key => assert!(near(value, &defaults[key]), "{key} is {value}, its default is {}", defaults[key]),
        }
    }
    assert_eq!(menu(&o.h, o.id), DEFAULT, "the menu shows Default");
    o.h.run_steps(4);
    assert_eq!(menu(&o.h, o.id), DEFAULT, "and keeps showing it");
    assert_eq!(o.h.get_by_role_and_label(Role::ComboBox, "Preset").accesskit_node().value().as_deref(), Some("Default"));
    // The document's own rows are no part of a preset: changing one is no edit of it.
    if layer {
        set(&mut o.h, o.id, "newLayer", json!(false));
        assert_eq!(menu(&o.h, o.id), DEFAULT);
    }
    let (key, value) = &case.edits[1];
    set(&mut o.h, o.id, key, value.clone());
    assert_eq!(menu(&o.h, o.id), CUSTOM, "a changed field shows Custom");
    assert!(near(&settings(&o.h, o.id)[*key], value), "and keeps its value");

    // OK remembers the edited values. A script that picks Default right after opening, before the dialog drew once,
    // still gets the defaults, not the remembered values.
    let reply = control(&mut o.h, "ui.dialog.confirm", json!({"dialog": o.id.value().to_string()}));
    assert_eq!(reply["ok"], true, "{reply}");
    let id = crate::dialogs::filter_dialog::open(o.h.state_mut(), case.command).unwrap();
    let reply = control(&mut o.h, "ui.dialog.set", json!({"dialog": id.value().to_string(), "field": KEY, "value": DEFAULT}));
    assert_eq!(reply["ok"], true, "{reply}");
    o.h.run_steps(3);
    assert_eq!(menu(&o.h, id), DEFAULT);
    assert!(near(&settings(&o.h, id)[*key], &defaults[*key]), "{key} is {}", settings(&o.h, id)[*key]);
    // Reopened and drawn, the dialog shows the remembered value under Custom.
    let ctx = o.h.ctx.clone();
    crate::dialogs::cancel(o.h.state_mut(), &ctx, id).unwrap();
    o.h.run_steps(3);
    let id = crate::dialogs::filter_dialog::open(o.h.state_mut(), case.command).unwrap();
    o.h.run_steps(3);
    assert_eq!(menu(&o.h, id), CUSTOM);
    assert!(near(&settings(&o.h, id)[*key], value), "{key} is {}", settings(&o.h, id)[*key]);
}

/// Done when 3: a saved preset is listed, and picking or loading it gives back the same values. The menu's own
/// keys reach neither the command nor a recorded step.
pub(crate) fn a_saved_preset_is_listed_and_gives_back_its_values(case: &Case) {
    let mut o = open(case);
    for (key, value) in &case.edits {
        set(&mut o.h, o.id, key, value.clone());
    }
    let kept = settings(&o.h, o.id);
    let path = save_as(&mut o, "Warm");
    assert!(question(&o.h).is_none() && take_alert(&mut o.h).is_none());
    assert_eq!(names(&o.h, case), ["Warm"], "the saved preset is listed");
    assert_eq!(menu(&o.h, o.id), format!("{USER}Warm"), "and is the current one");
    open_menu(&mut o.h);
    let entries: &[&str] = match style(case.command) {
        Style::Render => &["Warm", "Default", "Warm", "Load Preset…", "Save Preset…", "Delete Preset…", "Custom"],
        Style::Chooser => &["Default", "Warm", "Load Preset…", "Save Preset…", "Delete Preset…", "Custom"],
    };
    assert_eq!(entry_labels(&o.h), entries);
    close_menu(&mut o.h);
    let file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        (&file["photocraft"], &file["version"], &file["command"], &file["name"]),
        (&json!("filterPreset"), &json!(1), &json!(case.command), &json!("Warm"))
    );
    let held = file["values"].as_object().unwrap();
    assert!(held.keys().all(|key| !key.starts_with("__") && key != "path" && key != "newLayer"), "the settings alone: {file}");
    assert_eq!(held.contains_key("seed"), kept.contains_key("seed"), "a filter's seed is part of its preset: {file}");
    if case.command == photocraft_engine::render_cmds::PICTURE_FRAME {
        assert!(held.contains_key("frame"), "the frame design is part of a preset: {file}");
    }
    // The host keeps saved interface state in its settings file as TOML (craft-settings `Remembered::store`): the list
    // must come back from that form unchanged, or a restart would show it empty and the next save overwrite it.
    let list = saved(&o.h.ctx, case.command);
    let stored = toml::Value::try_from(&list).expect("the list has a TOML form");
    let back: Vec<Saved> = stored.try_into().expect("and reads back from it");
    assert_eq!(back, list, "the list survives the settings file");

    set(&mut o.h, o.id, KEY, json!(DEFAULT));
    assert!(!near(&settings(&o.h, o.id)[case.edits[0].0], &case.edits[0].1));
    set(&mut o.h, o.id, KEY, json!(format!("{USER}Warm")));
    assert_same_settings(&settings(&o.h, o.id), &kept, "picking the preset gives back its values");
    assert_eq!(menu(&o.h, o.id), format!("{USER}Warm"));
    set(&mut o.h, o.id, case.edits[0].0, case.again.clone());
    assert_eq!(menu(&o.h, o.id), CUSTOM, "an edit of a preset's value shows Custom");

    // OK while recording: the step and the command get the settings, not the menu's keys.
    set(&mut o.h, o.id, KEY, json!(format!("{USER}Warm")));
    let params = crate::dialogs::filter_dialog::command_params(
        case.command,
        &o.h.state().framework.dialogs.get_by_id::<HostedParamDialog>(o.id).unwrap().fields().clone(),
    );
    assert!(params.as_object().unwrap().keys().all(|key| !key.starts_with("__")), "{params}");
    o.h.state_mut().run("actions.record", json!({})).unwrap();
    let reply = control(&mut o.h, "ui.dialog.confirm", json!({"dialog": o.id.value().to_string()}));
    assert_eq!(reply["ok"], true, "{reply}");
    o.h.state_mut().run("actions.stop", json!({})).unwrap();
    let step = o.h.state().session.actions().list.actions()[0].steps.last().cloned().expect("a recorded step");
    assert_eq!(step.command, case.command);
    assert!(step.params.as_object().unwrap().keys().all(|key| !key.starts_with("__")), "{}", step.params);
    assert!(near(&step.params[case.edits[0].0], &case.edits[0].1), "{}", step.params);

    // The list outlives the dialog: the next open offers the preset, with Custom shown.
    let id = crate::dialogs::filter_dialog::open(o.h.state_mut(), case.command).unwrap();
    o.h.run_steps(4);
    assert_eq!(menu(&o.h, id), CUSTOM, "the menu's entry is not remembered");
    assert!(!fields(&o.h, id).contains_key(APPLIED) || fields(&o.h, id)[APPLIED] == CUSTOM);
    assert_eq!(names(&o.h, case), ["Warm"]);

    // Load Preset… in another app: the file alone gives back the values and lists the preset.
    let mut fresh = open(case);
    assert!(names(&fresh.h, case).is_empty());
    load(&mut fresh, &path);
    assert_eq!(take_alert(&mut fresh.h), None);
    let mut want = kept.clone();
    for document_key in ["path", "newLayer"] {
        if let Some(value) = settings(&fresh.h, fresh.id).get(document_key) {
            want.insert(document_key.to_owned(), value.clone());
        }
    }
    assert_same_settings(&settings(&fresh.h, fresh.id), &want, "loading the file gives back its values");
    assert_eq!(names(&fresh.h, case), ["Warm"]);
    assert_eq!(menu(&fresh.h, fresh.id), format!("{USER}Warm"));
}

/// Whether the open menu's Delete Preset… takes a pick.
pub(crate) fn delete_enabled(h: &mut H) -> bool {
    open_menu(h);
    let enabled = !h.get_by_role_and_label(Role::ListBoxOption, "Delete Preset…").accesskit_node().is_disabled();
    close_menu(h);
    enabled
}

/// Done when 4: Delete Preset… is greyed for Custom and Default. With a saved preset current it asks, then removes
/// the preset from the list and keeps the values.
pub(crate) fn delete_is_greyed_for_custom_and_default(case: &Case) {
    let mut o = open(case);
    assert_eq!(menu(&o.h, o.id), CUSTOM);
    assert!(!delete_enabled(&mut o.h), "greyed for Custom");
    set(&mut o.h, o.id, KEY, json!(DEFAULT));
    assert!(!delete_enabled(&mut o.h), "greyed for Default");
    // A script that sets the greyed entry deletes nothing and asks nothing.
    set(&mut o.h, o.id, KEY, json!("delete"));
    assert!(question(&o.h).is_none());
    assert_eq!(menu(&o.h, o.id), DEFAULT);

    let (key, value) = &case.edits[0];
    set(&mut o.h, o.id, key, value.clone());
    save_as(&mut o, "Mine");
    let kept = settings(&o.h, o.id);
    assert!(delete_enabled(&mut o.h), "a saved preset can be deleted");
    set(&mut o.h, o.id, KEY, json!("delete"));
    assert!(question(&o.h).is_some(), "Delete Preset… asks first");
    answer_question(&mut o.h, false);
    assert_eq!((names(&o.h, case), menu(&o.h, o.id)), (vec!["Mine".to_owned()], format!("{USER}Mine")), "Cancel keeps the preset");
    set(&mut o.h, o.id, KEY, json!("delete"));
    answer_question(&mut o.h, true);
    assert!(names(&o.h, case).is_empty(), "the preset left the list");
    assert_eq!(menu(&o.h, o.id), CUSTOM);
    assert_same_settings(&settings(&o.h, o.id), &kept, "the values stay");
    assert!(o.dir.path().join(format!("Mine.{EXT}")).exists(), "the file stays");
    assert!(!delete_enabled(&mut o.h));
}

/// Done when 5: saving under a name that exists asks before it replaces the preset; Default and Custom are no names.
pub(crate) fn saving_under_a_taken_name_asks_before_replacing(case: &Case) {
    let mut o = open(case);
    let (key, value) = &case.edits[0];
    set(&mut o.h, o.id, key, value.clone());
    let path = save_as(&mut o, "Mine");
    let first = std::fs::read(&path).unwrap();
    let held = saved(&o.h.ctx, case.command);

    set(&mut o.h, o.id, key, case.again.clone());
    let listing = |o: &Open| {
        let mut files: Vec<_> = std::fs::read_dir(o.dir.path()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        files.sort();
        files
    };
    let files_before = listing(&o);
    save_as(&mut o, "mine");
    assert!(question(&o.h).is_some(), "a taken name is asked about, whatever its case");
    answer_question(&mut o.h, false);
    assert_eq!(saved(&o.h.ctx, case.command), held, "Cancel keeps the saved preset");
    assert_eq!((listing(&o), std::fs::read(&path).unwrap()), (files_before, first.clone()), "and writes no file");
    assert_eq!(menu(&o.h, o.id), CUSTOM);

    save_as(&mut o, "Mine");
    assert_eq!(std::fs::read(&path).unwrap(), first, "nothing is written before the answer");
    answer_question(&mut o.h, true);
    let now = saved(&o.h.ctx, case.command);
    assert_eq!(now.len(), 1, "replaced, not added: {now:?}");
    assert_ne!(now, held, "Replace stores the new values");
    assert_ne!(std::fs::read(&path).unwrap(), first, "and writes the file");
    assert_eq!(menu(&o.h, o.id), format!("{USER}Mine"));

    for taken in ["Default", "custom"] {
        save_as(&mut o, taken);
        let message = take_alert(&mut o.h).expect("the name is refused with a message");
        assert!(message.contains(taken), "{message}");
        assert!(!o.dir.path().join(format!("{taken}.{EXT}")).exists(), "no file is written under {taken}");
        assert_eq!(saved(&o.h.ctx, case.command), now);
    }

    // A loaded file whose name is taken with other values asks too, and Cancel changes nothing.
    std::fs::write(o.dir.path().join("first.pcpreset"), &first).unwrap();
    let before = fields(&o.h, o.id);
    let first_path = o.dir.path().join("first.pcpreset");
    load(&mut o, &first_path);
    assert!(question(&o.h).is_some());
    answer_question(&mut o.h, false);
    assert_eq!((fields(&o.h, o.id), saved(&o.h.ctx, case.command)), (before, now));
    load(&mut o, &first_path);
    answer_question(&mut o.h, true);
    // The same values; a whole number may come back as 10.0 where the first save wrote 10.
    let replaced = saved(&o.h.ctx, case.command);
    assert_eq!(replaced.iter().map(|preset| &preset.name).collect::<Vec<_>>(), held.iter().map(|preset| &preset.name).collect::<Vec<_>>());
    assert_same_settings(&replaced[0].values, &held[0].values, "Replace takes the file's values");
    assert!(near(&settings(&o.h, o.id)[*key], value));
}

/// Done when 6: a damaged or foreign preset file gives a message that names the file and changes nothing.
pub(crate) fn a_damaged_or_foreign_file_says_why_and_changes_nothing(case: &Case) {
    let mut o = open(case);
    let (key, value) = &case.edits[0];
    set(&mut o.h, o.id, key, value.clone());
    save_as(&mut o, "Good");
    let good: Value = serde_json::from_slice(&std::fs::read(o.dir.path().join(format!("Good.{EXT}"))).unwrap()).unwrap();
    set(&mut o.h, o.id, key, case.again.clone());
    let with = |edit: &dyn Fn(&mut Value)| {
        let mut file = good.clone();
        edit(&mut file);
        serde_json::to_vec(&file).unwrap()
    };
    let (large_key, large) = &case.too_large;
    let bad: Vec<(&str, Vec<u8>)> = vec![
        ("garbage", vec![0xff, 0x00, 0x7b, 0x22]),
        ("empty", Vec::new()),
        ("not-an-object", b"[1, 2, 3]".to_vec()),
        ("deep", [vec![b'['; 100_000 / 4], vec![b']'; 100_000 / 4]].concat()),
        ("other-tag", with(&|f| f["photocraft"] = json!("toolPreset"))),
        ("newer", with(&|f| f["version"] = json!(2))),
        ("newer-layout", serde_json::to_vec(&json!({"photocraft": "filterPreset", "version": 2, "settings": [1, 2]})).unwrap()),
        ("version-zero", with(&|f| f["version"] = json!(0))),
        ("other-filter", with(&|f| f["command"] = json!(case.other))),
        ("too-large-value", with(&|f| f["values"][*large_key] = large.clone())),
        ("wrong-type", with(&|f| f["values"][*key] = json!({"a": [1, 2]}))),
        ("null-value", with(&|f| f["values"][*key] = Value::Null)),
        ("no-values", with(&|f| f["values"] = json!("none"))),
        ("named-default", with(&|f| f["name"] = json!("Default"))),
        // A good preset, padded past the limit: only the size refuses it.
        ("oversize", [with(&|_| {}), vec![b' '; MAX_FILE as usize + 1]].concat()),
    ];
    let before = (fields(&o.h, o.id), saved(&o.h.ctx, case.command));
    for (name, bytes) in bad {
        let path = o.dir.path().join(format!("{name}.{EXT}"));
        std::fs::write(&path, bytes).unwrap();
        load(&mut o, &path);
        let message = take_alert(&mut o.h).unwrap_or_else(|| panic!("{name}: the refused file gives a message"));
        assert!(message.contains(&format!("{name}.{EXT}")), "{name}: the message names the file: {message}");
        if name == "newer-layout" {
            assert!(message.contains("newer version"), "{name}: a newer file is called newer: {message}");
        }
        assert!(question(&o.h).is_none(), "{name}");
        assert_eq!((fields(&o.h, o.id), saved(&o.h.ctx, case.command)), before, "{name}: nothing changed");
    }
    // The other filter's own file, as that dialog saves it.
    let other = Case { command: case.other, other: case.command, edits: case.edits.clone(), again: json!(null), too_large: case.too_large.clone() };
    let mut theirs = open(&other);
    let foreign = save_as(&mut theirs, "Theirs");
    load(&mut o, &foreign);
    let message = take_alert(&mut o.h).expect("another filter's preset is refused");
    assert!(message.contains("Theirs"), "{message}");
    assert_eq!((fields(&o.h, o.id), saved(&o.h.ctx, case.command)), before);
    // A cancelled picker says nothing.
    set(&mut o.h, o.id, KEY, json!("load"));
    o.files.answer(Picked::Cancelled).unwrap();
    o.h.state_mut().poll_file_dialog();
    o.h.run_steps(3);
    assert_eq!(take_alert(&mut o.h), None);
    assert_eq!((fields(&o.h, o.id), saved(&o.h.ctx, case.command)), before);
}

/// Tabs until the Preset dropdown has the focus.
pub(crate) fn focus_menu(h: &mut H) {
    for _ in 0..200 {
        if h.get_by_role_and_label(Role::ComboBox, "Preset").is_focused() {
            return;
        }
        h.key_press(Key::Tab);
        h.run_steps(1);
    }
    panic!("Tab never reaches the Preset menu");
}

/// Done when 7: the dropdown and its entries work by keyboard.
pub(crate) fn the_menu_and_its_entries_work_by_keyboard(case: &Case) {
    let mut o = open(case);
    let (key, value) = &case.edits[0];
    set(&mut o.h, o.id, key, value.clone());
    let edited = settings(&o.h, o.id);
    focus_menu(&mut o.h);
    // The closed menu's entries are actions: an arrow over it runs none.
    for key in [Key::ArrowDown, Key::ArrowUp, Key::End, Key::Home] {
        o.h.key_press(key);
        o.h.run_steps(2);
    }
    assert_eq!((menu(&o.h, o.id), settings(&o.h, o.id)), (CUSTOM.to_owned(), edited.clone()));
    assert!(o.files.requests().is_empty() && o.h.query_all_by_role(Role::ListBoxOption).next().is_none());
    // Space opens the list on the current entry; one step down is Default.
    o.h.key_press(Key::Space);
    o.h.run_steps(4);
    assert!(o.h.query_all_by_role(Role::ListBoxOption).next().is_some(), "Space opens the menu");
    o.h.key_press(Key::ArrowDown);
    o.h.run_steps(2);
    assert_eq!((menu(&o.h, o.id), settings(&o.h, o.id)), (CUSTOM.to_owned(), edited.clone()), "stepping onto Default is no pick");
    o.h.key_press(Key::Enter);
    o.h.run_steps(4);
    assert_eq!(menu(&o.h, o.id), DEFAULT, "Enter on Default picks it");
    assert_ne!(settings(&o.h, o.id), edited, "and the defaults are back");
    assert!(o.h.state().framework.dialogs.get_by_id::<HostedParamDialog>(o.id).is_some(), "Enter in the menu does not confirm the dialog");
    // Down past Default and Load Preset… is Save Preset…: Enter asks where to save.
    focus_menu(&mut o.h);
    o.h.key_press(Key::Space);
    o.h.run_steps(4);
    for _ in 0..3 {
        o.h.key_press(Key::ArrowDown);
        o.h.run_steps(2);
    }
    assert!(o.files.requests().is_empty(), "the entries the keys pass are not picked");
    assert_eq!(menu(&o.h, o.id), DEFAULT);
    o.h.key_press(Key::Enter);
    o.h.run_steps(4);
    let request = o.files.requests().pop().expect("Save Preset… asks where to write");
    assert_eq!(request.kind, PickKind::Save);
    assert_eq!(menu(&o.h, o.id), DEFAULT, "the menu keeps its entry while the picker is open");
    // Cancelling the save picker leaves the menu on its entry and says nothing.
    o.files.answer(Picked::Cancelled).unwrap();
    o.h.state_mut().poll_file_dialog();
    o.h.run_steps(3);
    assert_eq!((take_alert(&mut o.h), menu(&o.h, o.id)), (None, DEFAULT.to_owned()), "a cancelled save says nothing");
}

/// Rule 9: no stored or scripted value makes the menu panic, and a preset with unknown or missing keys loads what
/// fits.
pub(crate) fn a_preset_with_unknown_or_missing_keys_does_not_panic(case: &Case) {
    let mut o = open(case);
    let (key, value) = &case.edits[0];
    let before = settings(&o.h, o.id);
    // A file with one known key, an unknown key and the document's rows: the known key is set, the rest ignored.
    let file = json!({"photocraft": "filterPreset", "version": 1, "command": case.command, "name": "  Sparse  ",
        "values": {*key: value, "noSuchRow": 5, "path": "Elsewhere", "newLayer": "yes", "__preset": "default", "__presetBase": 7}});
    let path = o.dir.path().join("sparse.json");
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    load(&mut o, &path);
    assert_eq!(take_alert(&mut o.h), None);
    let mut want = before.clone();
    want.insert((*key).to_owned(), value.clone());
    assert_same_settings(&settings(&o.h, o.id), &want, "the named field alone changed");
    assert_eq!(menu(&o.h, o.id), format!("{USER}Sparse"), "the name is trimmed");
    let held = saved(&o.h.ctx, case.command);
    // The rows the file doesn't name are listed with the dialog's values; unknown and document keys are not.
    let listed = &held[0].values;
    assert!(near(&listed[*key], value), "{listed:?}");
    assert!(
        listed.keys().all(|name| name != "noSuchRow" && name != "path" && name != "newLayer" && !name.starts_with("__")),
        "the list keeps the dialog's own keys alone: {listed:?}"
    );
    // A file without a name is called after the file.
    let mut unnamed = file.clone();
    unnamed.as_object_mut().unwrap().remove("name");
    std::fs::write(o.dir.path().join("Plain.pcpreset"), serde_json::to_vec(&unnamed).unwrap()).unwrap();
    let plain = o.dir.path().join("Plain.pcpreset");
    load(&mut o, &plain);
    assert_eq!(menu(&o.h, o.id), format!("{USER}Plain"));

    // Entries a script can set that the menu doesn't have, or of the wrong type: the menu keeps its entry.
    for odd in [json!("user:Nobody"), json!("user:"), json!(""), json!("current"), json!("nonsense"), json!(7), json!(null), json!({"a": 1}), json!([1])] {
        let asked = o.files.requests().len();
        let _ = control(&mut o.h, "ui.dialog.set", json!({"dialog": o.id.value().to_string(), "field": KEY, "value": odd}));
        o.h.run_steps(2);
        assert!(question(&o.h).is_none() && o.files.requests().len() == asked, "{odd}");
    }
    assert_eq!(menu(&o.h, o.id), format!("{USER}Plain"));
    // The bookkeeping keys are not rows: a script can't set them.
    for hidden in [APPLIED, BASE] {
        let reply = control(&mut o.h, "ui.dialog.set", json!({"dialog": o.id.value().to_string(), "field": hidden, "value": "default"}));
        assert_eq!(reply["ok"], false, "{reply}");
    }
    // A stored list from elsewhere: bad names are dropped, values that fit no row are skipped, the list is capped.
    let mut stored: Vec<Saved> = vec![
        Saved { name: String::new(), values: Map::new() },
        Saved { name: "Default".into(), values: Map::new() },
        Saved { name: "x".repeat(500), values: Map::new() },
        Saved {
            name: "Odd".into(),
            values: [((*key).to_owned(), json!({"deep": [[[]]]})), (case.too_large.0.to_owned(), case.too_large.1.clone())].into_iter().collect(),
        },
    ];
    stored.extend((0..MAX_PRESETS + 50).map(|n| Saved { name: format!("n{n:04}"), values: Map::new() }));
    craft::ui::runtime::memory::set_saved_value(&o.h.ctx, super::list_key(case.command).unwrap(), stored);
    o.h.run_steps(3);
    let listed = names(&o.h, case);
    assert_eq!(listed.len(), MAX_PRESETS);
    assert_eq!(listed[0], "Odd");
    assert_eq!(menu(&o.h, o.id), CUSTOM, "the preset that left the list is no longer shown");
    let kept = settings(&o.h, o.id);
    set(&mut o.h, o.id, KEY, json!(format!("{USER}Odd")));
    assert_eq!(menu(&o.h, o.id), format!("{USER}Odd"));
    assert_same_settings(&settings(&o.h, o.id), &kept, "values no row takes are skipped");
    let message = take_alert(&mut o.h).expect("a preset applied in part says so");
    assert!(message.contains("Odd"), "{message}");
    // A full list refuses one more with a message and writes no file.
    save_as(&mut o, "OneMore");
    let message = take_alert(&mut o.h).expect("a full list says so");
    assert!(message.contains("full"), "{message}");
    assert_eq!(names(&o.h, case).len(), MAX_PRESETS);
    assert!(!o.dir.path().join(format!("OneMore.{EXT}")).exists(), "no file without a list entry");
}

/// A picker or a question can answer after its dialog was cancelled and opened again under the same id: the new
/// dialog keeps its fields.
pub(crate) fn an_answer_for_a_closed_dialog_changes_nothing(case: &Case) {
    let mut o = open(case);
    let (key, value) = &case.edits[0];
    set(&mut o.h, o.id, key, value.clone());
    let path = save_as(&mut o, "Late");
    set(&mut o.h, o.id, KEY, json!(DEFAULT));
    set(&mut o.h, o.id, KEY, json!("load"));
    let ctx = o.h.ctx.clone();
    crate::dialogs::cancel(o.h.state_mut(), &ctx, o.id).unwrap();
    o.h.run_steps(3);
    let reopened = crate::dialogs::filter_dialog::open(o.h.state_mut(), case.command).unwrap();
    o.h.run_steps(3);
    assert_eq!(reopened, o.id, "the command's dialog id repeats");
    let before = fields(&o.h, o.id);
    answer(&mut o, &path);
    assert_eq!(fields(&o.h, o.id), before, "the reopened dialog keeps its fields");
    // A question, and Smart Sharpen's chooser, close with their dialog.
    set(&mut o.h, o.id, KEY, json!(format!("{USER}Late")));
    set(&mut o.h, o.id, KEY, json!("delete"));
    let asked = match style(case.command) {
        Style::Render => question(&o.h).is_some(),
        Style::Chooser => chooser(&o.h).is_some(),
    };
    assert!(asked, "Delete Preset… asks, or for Smart Sharpen chooses, before anything is deleted");
    crate::dialogs::cancel(o.h.state_mut(), &ctx, o.id).unwrap();
    o.h.run_steps(3);
    assert!(question(&o.h).is_none() && chooser(&o.h).is_none(), "the question closed with the dialog");
    assert_eq!(names(&o.h, case), ["Late"]);
    if style(case.command) == Style::Chooser {
        // A Yes/No question the chooser asked closes with the filter dialog too, and deletes nothing.
        let id = crate::dialogs::filter_dialog::open(o.h.state_mut(), case.command).unwrap();
        o.h.run_steps(3);
        set(&mut o.h, id, KEY, json!("delete"));
        let chooser_id = chooser(&o.h).expect("the chooser");
        crate::dialogs::confirm(o.h.state_mut(), &ctx, chooser_id).unwrap();
        o.h.run_steps(3);
        assert!(question(&o.h).is_some(), "the chooser asks");
        crate::dialogs::cancel(o.h.state_mut(), &ctx, id).unwrap();
        o.h.run_steps(3);
        assert!(question(&o.h).is_none());
        assert_eq!(names(&o.h, case), ["Late"]);
    }
}

/// The open chooser of Smart Sharpen's Delete Preset…, if one is open.
pub(crate) fn chooser(h: &H) -> Option<DialogId> {
    let id = craft::ui::dialog::dialog_id(super::CHOOSE_KEY);
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|_| id)
}

/// The open name dialog of Save Preset…, if one is open.
pub(crate) fn name_dialog(h: &H) -> Option<DialogId> {
    let id = craft::ui::dialog::dialog_id(super::NAME_KEY);
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).map(|_| id)
}

/// Picks Save Preset… where the save can't ask for a name, and answers the name dialog with `name`: the file dialog
/// then gets `<name>.pcpreset`, as the browser download does, and the preset is written.
fn save_named(o: &mut Open, name: &str, offered: &str) -> std::path::PathBuf {
    let asked = o.files.requests().len();
    set(&mut o.h, o.id, KEY, json!("save"));
    assert_eq!(o.files.requests().len(), asked, "the name is asked before anything is saved");
    let dialog = name_dialog(&o.h).expect("Save Preset… asks for the name");
    assert_eq!(fields(&o.h, dialog).get("name"), Some(&json!(offered)), "the offered name");
    set(&mut o.h, dialog, "name", json!(name));
    let ctx = o.h.ctx.clone();
    crate::dialogs::confirm(o.h.state_mut(), &ctx, dialog).unwrap();
    o.h.run_steps(3);
    assert!(name_dialog(&o.h).is_none(), "OK closes the name dialog");
    assert_eq!(o.files.requests().len(), asked + 1, "OK goes on to the save");
    let request = o.files.requests().pop().expect("then the preset is saved");
    assert_eq!((request.kind, request.file_name.as_deref()), (PickKind::Save, Some(format!("{name}.{EXT}").as_str())));
    let path = o.dir.path().join(format!("{name}.{EXT}"));
    answer(o, &path);
    path
}

/// Where the save can't ask for a file name (the web, whose download takes the name it is given), Save Preset… asks
/// for the preset's name in the app, so each save can give another name; a new name is offered, a taken one is asked
/// about, and a name no preset can have keeps the name dialog open.
pub(crate) fn a_save_without_a_file_dialog_asks_for_the_name(case: &Case) {
    let mut o = open(case);
    o.h.state_mut().services.write_unconfirmed = true;
    let (key, value) = &case.edits[0];
    set(&mut o.h, o.id, key, value.clone());
    let warm = settings(&o.h, o.id);
    save_named(&mut o, "Warm", "Untitled");
    assert!(question(&o.h).is_none() && take_alert(&mut o.h).is_none());
    assert_eq!((names(&o.h, case), menu(&o.h, o.id)), (vec!["Warm".to_owned()], format!("{USER}Warm")));

    // After an edit, the next save offers a new name and adds a second preset.
    set(&mut o.h, o.id, key, case.again.clone());
    assert_eq!(menu(&o.h, o.id), CUSTOM);
    save_named(&mut o, "Untitled", "Untitled");
    save_named(&mut o, "Cool", "Untitled");
    set(&mut o.h, o.id, key, value.clone());
    save_named(&mut o, "Third", "Untitled 2");
    assert_eq!(names(&o.h, case), ["Cool", "Third", "Untitled", "Warm"]);
    set(&mut o.h, o.id, KEY, json!(format!("{USER}Warm")));
    assert_same_settings(&settings(&o.h, o.id), &warm, "the first preset keeps its values");

    // With a saved preset current its name is offered, and keeping it asks before replacing.
    set(&mut o.h, o.id, KEY, json!("save"));
    let dialog = name_dialog(&o.h).expect("the name dialog");
    assert_eq!(fields(&o.h, dialog).get("name"), Some(&json!("Warm")));
    let ctx = o.h.ctx.clone();
    crate::dialogs::confirm(o.h.state_mut(), &ctx, dialog).unwrap();
    o.h.run_steps(3);
    o.files.requests().pop().expect("the save");
    let warm_path = o.dir.path().join(format!("Warm.{EXT}"));
    answer(&mut o, &warm_path);
    assert!(question(&o.h).is_some(), "a taken name is asked about");
    answer_question(&mut o.h, false);

    // A name no preset can have keeps the dialog open; Cancel saves nothing.
    let held = saved(&o.h.ctx, case.command);
    let asked = o.files.requests().len();
    set(&mut o.h, o.id, KEY, json!("save"));
    let dialog = name_dialog(&o.h).expect("the name dialog");
    for refused in ["Default", "   ", &"x".repeat(65)] {
        let _ = control(&mut o.h, "ui.dialog.set", json!({"dialog": dialog.value().to_string(), "field": "name", "value": refused}));
        let _ = crate::dialogs::confirm(o.h.state_mut(), &ctx, dialog);
        o.h.run_steps(3);
        assert!(name_dialog(&o.h).is_some() && o.files.requests().len() == asked, "{refused:?} is no name");
    }
    crate::dialogs::cancel(o.h.state_mut(), &ctx, dialog).unwrap();
    o.h.run_steps(3);
    assert!(name_dialog(&o.h).is_none() && o.files.requests().len() == asked);
    assert_eq!(saved(&o.h.ctx, case.command), held, "nothing was saved");

    // A name dialog whose filter dialog closed saves nothing.
    set(&mut o.h, o.id, KEY, json!("save"));
    let dialog = name_dialog(&o.h).expect("the name dialog");
    let _ = control(&mut o.h, "ui.dialog.set", json!({"dialog": dialog.value().to_string(), "field": "name", "value": "Late"}));
    crate::dialogs::cancel(o.h.state_mut(), &ctx, o.id).unwrap();
    o.h.run_steps(3);
    assert!(name_dialog(&o.h).is_none(), "the name dialog closes with its filter dialog");
    assert_eq!(o.files.requests().len(), asked);
    assert_eq!(saved(&o.h.ctx, case.command), held);
}

/// A file that names only some rows lists a whole preset (the other rows keep the dialog's values), and loading it
/// again after a change to a row it doesn't name asks nothing.
pub(crate) fn a_file_naming_some_rows_is_listed_whole(case: &Case) {
    let mut o = open(case);
    save_as(&mut o, "Full");
    let rows: Vec<String> = saved(&o.h.ctx, case.command)[0].values.keys().cloned().collect();
    let (key, value) = &case.edits[0];
    let file = json!({"photocraft": "filterPreset", "version": 1, "command": case.command, "name": "Part", "values": {*key: value}});
    let path = o.dir.path().join(format!("Part.{EXT}"));
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    load(&mut o, &path);
    assert!(question(&o.h).is_none() && take_alert(&mut o.h).is_none(), "a new name is listed at once");
    let part = saved(&o.h.ctx, case.command).into_iter().find(|preset| preset.name == "Part").expect("listed");
    assert_eq!(part.values.keys().cloned().collect::<Vec<_>>(), rows, "the listed preset holds every row");
    assert!(near(&part.values[*key], value), "and the file's value: {:?}", part.values);
    let (other, changed) = &case.edits[1];
    set(&mut o.h, o.id, other, changed.clone());
    load(&mut o, &path);
    assert!(question(&o.h).is_none() && take_alert(&mut o.h).is_none(), "the same file matches its own listing");
    // The file names one row: the changed one keeps its value, which the preset does not hold, so the menu shows Custom.
    assert_eq!(menu(&o.h, o.id), CUSTOM);
    let part = saved(&o.h.ctx, case.command).into_iter().find(|preset| preset.name == "Part").expect("listed");
    assert!(!near(&part.values[*other], changed), "the listed preset is unchanged: {:?}", part.values);
    // A file that leaves nothing beside the preset keeps it in the menu.
    set(&mut o.h, o.id, KEY, json!(format!("{USER}Part")));
    load(&mut o, &path);
    assert_eq!(menu(&o.h, o.id), format!("{USER}Part"));
}

/// A full list refuses a new preset, and one delete frees a place for it.
pub(crate) fn a_delete_frees_a_place_in_a_full_list(case: &Case) {
    let mut o = open(case);
    let full: Vec<Saved> = (0..MAX_PRESETS).map(|at| Saved { name: format!("P{at:03}"), values: Map::new() }).collect();
    craft::ui::runtime::memory::set_saved_value(&o.h.ctx, super::list_key(case.command).unwrap(), full);
    save_as(&mut o, "New");
    let message = take_alert(&mut o.h).expect("a full list says so");
    assert!(message.contains("full"), "{message}");
    assert!(!names(&o.h, case).contains(&"New".to_owned()));
    set(&mut o.h, o.id, KEY, json!(format!("{USER}P000")));
    set(&mut o.h, o.id, KEY, json!("delete"));
    if style(case.command) == Style::Chooser {
        // Smart Sharpen picks the preset in a dialog first; it offers the first name, P000.
        let chooser = chooser(&o.h).expect("Delete Preset… opens the chooser first");
        let ctx = o.h.ctx.clone();
        crate::dialogs::confirm(o.h.state_mut(), &ctx, chooser).unwrap();
        o.h.run_steps(3);
    }
    answer_question(&mut o.h, true);
    let left = names(&o.h, case);
    assert!(!left.contains(&"P000".to_owned()) && left.contains(&"P001".to_owned()), "only the chosen preset left the list");
    save_as(&mut o, "New");
    assert_eq!(take_alert(&mut o.h), None, "the delete made room");
    assert!(names(&o.h, case).contains(&"New".to_owned()));
}

/// Filter dialogs without the menu keep their rows.
pub(crate) fn other_filter_dialogs_have_no_preset_row() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    for command in ["filter.render.fibers", "filter.blur.gaussianBlur", "filter.sharpen.unsharpMask", "edit.colorSettings"] {
        assert!(!super::offers(command), "{command}");
        let spec = photocraft_engine::commands::find(command).unwrap();
        let rows = crate::dialogs::filter_dialog::params(&mut app, command, spec.params);
        assert!(rows.iter().all(|row| row.key != KEY), "{command}");
    }
}
