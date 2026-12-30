//! #26029: the Preset Manager's gear menu. Contours and Tools list Reset… and Replace…, then the named sets, then (Tools)
//! the saved sets; Reset and a set ask OK / Cancel / Append; OK and Replace… ask to save first only when the list
//! changed since it was last loaded or saved, and cancelling that save dialog still replaces the list.
// The scripted file service and real files are the desktop's.
#![cfg(not(target_arch = "wasm32"))]

use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::tools::{ToolPreset, builtin, print_size_set, type_set};
use serde_json::json;
use std::sync::Arc;

use super::{ManagerReplaceQuestion, ManagerSaveQuestion, menu_entries, open_manager, take};
use crate::dialogs::alerts;
use crate::{PhotocraftApp, Services};

/// An app with a held file service and a writer that really writes, its Preset Manager open on Contours.
fn app(files: &Arc<ScriptedFiles>) -> (Box<PhotocraftApp>, DialogId) {
    let services = Services {
        files: Some(files.clone()),
        write: Some(Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    let id = open_manager(&mut app);
    (app, id)
}

/// The labels of `kind`'s gear menu, a separator as "-".
fn labels(app: &PhotocraftApp, kind: &str) -> Vec<String> {
    menu_entries(app, kind).iter().map(|entry| if entry.is_separator() { "-".to_string() } else { entry.label().as_str().to_string() }).collect()
}

/// Switches the manager to `kind`, as the Preset Type select does.
fn show(app: &mut PhotocraftApp, id: DialogId, kind: &str) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "kind", json!(kind)).unwrap();
    take(app, &ctx);
}

/// Picks the gear menu entry labelled `label` of the kind the manager shows.
fn pick(app: &mut PhotocraftApp, id: DialogId, kind: &str, label: &str) {
    let ctx = app.ctx().clone();
    let entries = menu_entries(app, kind);
    let row = entries.iter().find(|entry| !entry.is_separator() && entry.label().as_str() == label).and_then(|entry| entry.value().copied());
    let row = row.unwrap_or_else(|| panic!("{kind}'s gear menu has {label}: {:?}", labels(app, kind)));
    app.framework.dialogs.set_json_field(&ctx, id, "menu", json!(row)).unwrap();
    take(app, &ctx);
}

/// Answers the open question tagged `T` with `choice` ("proceed", "alternate" or "cancel").
fn answer<T: std::any::Any>(app: &mut PhotocraftApp, choice: &str) {
    let ctx = app.ctx().clone();
    let id = alerts::prompt_tagged::<T>(app).unwrap_or_else(|| panic!("the {} question is open", std::any::type_name::<T>()));
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn no_save_question(app: &PhotocraftApp) -> bool {
    alerts::prompt_tagged::<ManagerSaveQuestion>(app).is_none()
}

/// The user answers the open file dialog with `picked`.
fn choose(app: &mut PhotocraftApp, files: &ScriptedFiles, picked: Picked) {
    files.answer(picked).expect("a file dialog is open");
    app.poll_file_dialog();
}

fn tools(app: &PhotocraftApp) -> Vec<ToolPreset> {
    app.session.presets().tool_presets.clone()
}

fn user_contours(app: &mut PhotocraftApp) -> Vec<String> {
    let v = app.session.execute("layer.layerStyle.contours.list", json!({})).unwrap();
    v["contours"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect()
}

fn set_contours() -> Vec<String> {
    let mut s = photocraft_engine::Session::new();
    s.execute("layer.layerStyle.contours.loadSet", json!({"set": "contours", "mode": "replace"})).unwrap();
    let v = s.execute("layer.layerStyle.contours.list", json!({})).unwrap();
    v["contours"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap().to_string()).collect()
}

fn new_tool_preset(app: &mut PhotocraftApp, name: &str) {
    app.run("tool.presets.new", json!({"name": name, "tool": "crop", "options": {}})).unwrap();
}

#[test]
fn the_gear_menu_lists_its_groups_in_order_and_the_saved_sets_only_when_there_are_some() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut app, _) = app(&files);
    assert_eq!(labels(&app, "contours"), ["Reset Contours…", "Replace Contours…", "-", "Contours"].map(String::from));
    assert_eq!(labels(&app, "tools"), ["Reset Tool Presets…", "Replace Tool Presets…", "-", "Crop and Marquee", "Text"].map(String::from), "no saved sets yet");
    let dir = tempfile::tempdir().unwrap();
    for name in ["b set.pcpresets", "A set.pcpresets"] {
        app.run("tool.presets.save", json!({"path": dir.path().join(name)})).unwrap();
    }
    let rows = labels(&app, "tools");
    assert_eq!(rows[rows.len() - 4..], ["Text", "-", "A set", "b set"].map(String::from), "each saved set by its file name, by name, after a separator");
    assert!(labels(&app, "brushes").is_empty(), "the other kinds have no gear menu entries");
}

#[test]
fn a_set_asks_and_ok_replaces_append_appends_and_cancel_leaves_the_list() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut app, id) = app(&files);
    app.run("layer.layerStyle.contours.new", json!({"contour": "Gaussian", "name": "Mine"})).unwrap();
    let set = set_contours();

    pick(&mut app, id, "contours", "Contours");
    answer::<ManagerReplaceQuestion>(&mut app, "cancel");
    assert_eq!(user_contours(&mut app), ["Mine"], "Cancel leaves the list");

    pick(&mut app, id, "contours", "Contours");
    answer::<ManagerReplaceQuestion>(&mut app, "alternate");
    assert!(no_save_question(&app), "Append asks nothing more");
    assert_eq!(user_contours(&mut app), [vec!["Mine".to_string()], set.clone()].concat(), "Append adds the set after the list");

    // The appended list is the loaded one: OK replaces it without the save question.
    pick(&mut app, id, "contours", "Reset Contours…");
    answer::<ManagerReplaceQuestion>(&mut app, "proceed");
    assert!(no_save_question(&app), "nothing changed since the set was loaded");
    assert!(user_contours(&mut app).is_empty(), "OK resets to the defaults: the standard contours alone");

    show(&mut app, id, "tools");
    pick(&mut app, id, "tools", "Text");
    answer::<ManagerReplaceQuestion>(&mut app, "proceed");
    assert!(no_save_question(&app), "the starting presets are unchanged");
    assert_eq!(tools(&app), type_set(), "OK replaces the tool presets with the set");
}

#[test]
fn the_save_question_comes_after_a_change_and_a_cancelled_save_dialog_still_replaces() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Before.pcpresets").to_string_lossy().into_owned();
    let files = Arc::new(ScriptedFiles::held());
    let (mut app, id) = app(&files);
    show(&mut app, id, "tools");
    new_tool_preset(&mut app, "Mine");
    let edited = tools(&app);

    pick(&mut app, id, "tools", "Crop and Marquee");
    answer::<ManagerReplaceQuestion>(&mut app, "proceed");
    answer::<ManagerSaveQuestion>(&mut app, "cancel");
    assert_eq!(tools(&app), edited, "Cancel in the save question changes nothing");

    pick(&mut app, id, "tools", "Crop and Marquee");
    answer::<ManagerReplaceQuestion>(&mut app, "proceed");
    answer::<ManagerSaveQuestion>(&mut app, "alternate");
    assert_eq!(tools(&app), print_size_set(), "No replaces without saving");

    new_tool_preset(&mut app, "Again");
    pick(&mut app, id, "tools", "Reset Tool Presets…");
    answer::<ManagerReplaceQuestion>(&mut app, "proceed");
    answer::<ManagerSaveQuestion>(&mut app, "proceed");
    assert!(files.requests().pop().is_some(), "Yes opens the save dialog");
    choose(&mut app, &files, Picked::Cancelled);
    assert_eq!(tools(&app), builtin(), "cancelling the save dialog still replaces the list");

    new_tool_preset(&mut app, "Kept");
    let before = tools(&app);
    pick(&mut app, id, "tools", "Text");
    answer::<ManagerReplaceQuestion>(&mut app, "proceed");
    answer::<ManagerSaveQuestion>(&mut app, "proceed");
    choose(&mut app, &files, Picked::Paths(vec![path.clone().into()]));
    assert_eq!(tools(&app), type_set(), "the set takes the list's place");
    let mut other = photocraft_engine::Session::new();
    other.execute("tool.presets.load", json!({"path": path, "mode": "replace"})).unwrap();
    assert_eq!(other.presets().tool_presets, before, "the file holds the list as it was before the set");
    assert!(labels(&app, "tools").contains(&"Before".to_string()), "the saved file is listed among the saved sets");
}

#[test]
fn replace_loads_a_file_in_place_of_the_list() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut app, id) = app(&files);
    let mut other = photocraft_engine::Session::new();
    other.execute("layer.layerStyle.contours.loadSet", json!({"set": "contours", "mode": "replace"})).unwrap();
    let shc = other.execute("layer.layerStyle.contours.save", json!({})).unwrap();
    let shc = photocraft_engine::paint::tile::b64_decode(shc["data"].as_str().unwrap()).unwrap();

    app.run("layer.layerStyle.contours.new", json!({"contour": "Gaussian", "name": "Mine"})).unwrap();
    pick(&mut app, id, "contours", "Replace Contours…");
    assert!(alerts::prompt_tagged::<ManagerReplaceQuestion>(&app).is_none(), "Replace… asks no OK / Append question");
    answer::<ManagerSaveQuestion>(&mut app, "alternate");
    assert_eq!(user_contours(&mut app), ["Mine"], "nothing changes before a file is chosen");
    choose(&mut app, &files, Picked::Contents(vec![("/sets/Set.shc".into(), shc)]));
    assert_eq!(user_contours(&mut app), set_contours(), "the file's contours take the list's place");

    show(&mut app, id, "tools");
    let file = other.execute("tool.presets.save", json!({})).unwrap();
    let bytes = photocraft_engine::paint::tile::b64_decode(file["data"].as_str().unwrap()).unwrap();
    pick(&mut app, id, "tools", "Replace Tool Presets…");
    assert!(no_save_question(&app), "unchanged tool presets go straight to the Load dialog");
    choose(&mut app, &files, Picked::Contents(vec![("/sets/Defaults.pcpresets".into(), bytes)]));
    assert_eq!(tools(&app), builtin(), "the file's presets take the list's place");
}
