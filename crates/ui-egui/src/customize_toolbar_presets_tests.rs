//! #14624: the Customize Toolbar dialog's Save Preset… and Load Preset…. A loaded `.tbr` fills both
//! lists and the letters in the dialog only; Done keeps it with its letters and Show flags, Cancel
//! drops it. A damaged file changes nothing and gives an alert. Save Preset… writes what the dialog
//! shows, not what is stored. The file format itself is tested in the engine
//! (`prefs/toolbar_presets_tests.rs`).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::paint::tile::b64_decode;
use serde_json::json;

use super::{CustomizeToolbarDialog, PresetAsk, ToolLists, load_preset, save_preset};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

const MOVE: &str = "tools.select.move";

/// The path and bytes of the last file the host was asked to write.
type Written = Rc<RefCell<Option<(String, Vec<u8>)>>>;

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, "edit.toolbar", json!({})).expect("Edit › Toolbar… opens a dialog");
    let want = reply["dialog"].as_str().expect("a dialog id").to_owned();
    app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).expect("the dialog is open")
}

fn dialog(app: &PhotocraftApp, id: DialogId) -> &CustomizeToolbarDialog {
    app.framework.dialogs.get_by_id::<CustomizeToolbarDialog>(id).expect("the dialog is open")
}

fn lists(app: &PhotocraftApp, id: DialogId) -> ToolLists {
    dialog(app, id).lists.clone()
}

/// The letter the dialog's row shows for `tool`.
fn row_letter(app: &PhotocraftApp, id: DialogId, tool: Tool) -> String {
    dialog(app, id).letters.get(&tool).cloned().unwrap_or_default()
}

/// A preset made in another session: Zoom first, Move on Q, the colour chips hidden.
fn preset() -> Vec<u8> {
    let mut s = photocraft_engine::Session::new();
    s.execute("edit.toolbar", json!({"toolbar": [["Zoom"], ["Move", "Artboard"]], "showColors": false})).unwrap();
    s.execute("edit.keyboardShortcuts", json!({"set": {MOVE: "Q"}, "removeConflicts": false})).unwrap();
    let r = s.execute("edit.toolbar", json!({"savePreset": true})).unwrap();
    b64_decode(r["preset"].as_str().unwrap()).unwrap()
}

#[test]
fn a_loaded_preset_shows_in_the_dialog_and_cancel_keeps_the_toolbar() {
    let mut app = app();
    let id = open(&mut app);
    let before = app.session.prefs().clone();
    load_preset(&mut app, &preset()).unwrap();
    assert_eq!(lists(&app, id).toolbar[0], ["Zoom"], "the preset's lists are in the dialog");
    assert_eq!(row_letter(&app, id, Tool::Move), "Q", "and its letters");
    assert_eq!(*app.session.prefs(), before, "nothing is kept before Done");

    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert_eq!(*app.session.prefs(), before, "Cancel drops the preset");
}

#[test]
fn done_keeps_a_loaded_preset_with_its_letters_and_show_flags() {
    let mut app = app();
    let id = open(&mut app);
    load_preset(&mut app, &preset()).unwrap();
    let shown = lists(&app, id);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let prefs = app.session.prefs();
    assert_eq!(prefs.toolbar.layout().toolbar, shown.toolbar);
    assert_eq!(prefs.shortcut(MOVE, Some("V")), Some("Q"));
    assert!(!prefs.toolbar.show_colors, "the preset's Show flags are kept");
}

/// A preset file says nothing about the Compare with Original button (#28256), so its toggle stays as the dialog has it,
/// stored or not.
#[test]
fn loading_a_preset_keeps_the_compare_toggle_as_set_in_the_dialog() {
    let mut app = app();
    let id = open(&mut app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "showCompare", json!(false)).unwrap();
    load_preset(&mut app, &preset()).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let toolbar = &app.session.prefs().toolbar;
    assert!(!toolbar.show_compare, "the toggle turned off before the load is stored off");
    assert!(!toolbar.show_colors, "with the preset's own flags");
}

#[test]
fn a_letter_edited_after_loading_a_preset_is_kept_by_done() {
    let mut app = app();
    let id = open(&mut app);
    load_preset(&mut app, &preset()).unwrap();
    app.framework.dialogs.get_mut_by_id::<CustomizeToolbarDialog>(id).unwrap().set_letter(Tool::Move, "J").unwrap();
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.prefs().shortcut(MOVE, Some("V")), Some("J"), "the edit wins over the preset's letter");
    assert!(!app.session.prefs().toolbar.show_colors, "and the rest of the preset is kept");
}

#[test]
fn restore_defaults_drops_a_loaded_preset() {
    let mut app = app();
    let id = open(&mut app);
    load_preset(&mut app, &preset()).unwrap();
    app.framework.dialogs.get_mut_by_id::<CustomizeToolbarDialog>(id).unwrap().restore_defaults();
    assert_eq!(row_letter(&app, id, Tool::Move), "V", "the rows show the stored letters again");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.prefs().shortcut(MOVE, Some("V")), Some("V"), "the preset's letters went with it");
    assert!(app.session.prefs().toolbar.show_colors);
}

#[test]
fn a_damaged_preset_changes_nothing_in_the_dialog() {
    let mut app = app();
    let id = open(&mut app);
    let before = lists(&app, id);
    let good = preset();
    for bad in [Vec::new(), vec![b'x'; 100], good[..good.len() / 2].to_vec()] {
        assert!(load_preset(&mut app, &bad).is_err(), "{} bytes are refused", bad.len());
        assert_eq!(lists(&app, id), before, "the lists stay as they were");
        assert_eq!(row_letter(&app, id, Tool::Move), "V");
    }
}

#[test]
fn a_damaged_file_picked_with_load_preset_gives_an_alert() {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    let id = open(&mut app);
    let before = lists(&app, id);
    app.framework.dialogs.get_mut_by_id::<CustomizeToolbarDialog>(id).unwrap().ask = Some(PresetAsk::Load);
    let ctx = app.ctx().clone();
    super::take(&mut app, &ctx);
    // The file comes after the pump that asked for it, as from the system dialog.
    files.answer(Picked::Contents(vec![("Broken.tbr".into(), vec![b'x'; 100])])).expect("the Open dialog is up");
    app.poll_file_dialog();
    super::take(&mut app, &ctx);
    assert!(!crate::dialogs::alerts::alerts(&app).is_empty(), "the refused file gives an alert");
    assert_eq!(lists(&app, id), before, "and the dialog stays as it was");
}

#[test]
fn save_preset_leaves_out_a_tool_on_a_key_that_is_not_a_letter() {
    let mut app = app();
    let written = capture_writes(&mut app);
    // The command refuses a tool key that is not A-Z, so the key comes from a settings file instead.
    app.session.prefs.edit(|p| {
        p.shortcuts.insert("tools.select.zoom".into(), "F2".into());
    });
    let id = open(&mut app);
    app.framework.dialogs.get_mut_by_id::<CustomizeToolbarDialog>(id).unwrap().set_letter(Tool::Move, "J").unwrap();
    save_preset(&mut app, "My Tools.tbr").expect("a tool on F2 doesn't stop the save");

    let (_, bytes) = written.borrow_mut().take().expect("the preset was written");
    let mut fresh = photocraft_engine::Session::new();
    let r = fresh.execute("edit.toolbar", json!({"loadPreset": {"data": photocraft_engine::paint::tile::b64_encode(&bytes)}})).unwrap();
    assert_eq!(r["letters"]["Move"], "J", "the other tools' letters are saved");
}

/// Keeps the path and bytes of each file the app writes, the last one in the cell returned.
fn capture_writes(app: &mut PhotocraftApp) -> Written {
    let written: Written = Rc::default();
    let sink = written.clone();
    app.services.write = Some(Box::new(move |path: &str, bytes: &[u8]| {
        *sink.borrow_mut() = Some((path.to_string(), bytes.to_vec()));
        Ok(())
    }));
    written
}

#[test]
fn save_preset_writes_what_the_dialog_shows() {
    let mut app = app();
    let written = capture_writes(&mut app);
    let id = open(&mut app);
    let shown = app.framework.dialogs.get_mut_by_id::<CustomizeToolbarDialog>(id).unwrap();
    shown.lists.clear_tools();
    shown.set_letter(Tool::Move, "J").unwrap();
    let stored = app.session.prefs().clone();
    save_preset(&mut app, "My Tools.tbr").unwrap();
    assert_eq!(*app.session.prefs(), stored, "saving keeps nothing");

    let (path, bytes) = written.borrow_mut().take().expect("the preset was written");
    assert_eq!(path, "My Tools.tbr");
    let mut fresh = photocraft_engine::Session::new();
    let r = fresh.execute("edit.toolbar", json!({"loadPreset": {"data": photocraft_engine::paint::tile::b64_encode(&bytes)}})).unwrap();
    assert_eq!(r["toolbar"], json!([]), "the dialog's cleared Toolbar list, not the stored one");
    assert_eq!(r["letters"]["Move"], "J", "and the letter edited in the dialog");
}

#[test]
fn the_preset_buttons_are_shown_and_stay_on_screen_in_a_short_window() {
    let mut app = app();
    let _id = open(&mut app);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1100.0, 600.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(5);
    for label in ["Save Preset…", "Load Preset…"] {
        let bottom = h.get_by_role_and_label(Role::Button, label).rect().bottom();
        assert!(bottom <= 600.0, "{label} ends at {bottom}, inside the 600-point window");
    }
}

#[test]
fn a_preset_leaves_letters_edited_on_tools_it_does_not_name() {
    use craft_psd::tbr::{self, Shortcut, ToolbarPreset};
    // A hand-made preset that names Move (on Q) and nothing else.
    let only_move = tbr::Tool { key: *b"arwT", shortcut: Shortcut::Text("Q".into()) };
    let bytes = tbr::write(&ToolbarPreset { toolbar: vec![vec![only_move]], ..ToolbarPreset::default() }).unwrap();
    let mut app = app();
    let id = open(&mut app);
    app.framework.dialogs.get_mut_by_id::<CustomizeToolbarDialog>(id).unwrap().set_letter(Tool::Zoom, "K").unwrap();
    load_preset(&mut app, &bytes).unwrap();
    assert_eq!(row_letter(&app, id, Tool::Move), "Q", "the preset's letter");
    assert_eq!(row_letter(&app, id, Tool::Zoom), "K", "the edit on a tool the preset doesn't name stays");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(app.session.prefs().shortcut("tools.select.zoom", Some("Z")), Some("K"), "and Done keeps it");
}

#[test]
fn save_preset_offers_only_the_toolbar_preset_type_and_inspect_shows_a_loaded_preset() {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
    let id = open(&mut app);
    app.framework.dialogs.get_mut_by_id::<CustomizeToolbarDialog>(id).unwrap().ask = Some(PresetAsk::Save);
    let ctx = app.ctx().clone();
    super::take(&mut app, &ctx);
    let asked = files.requests().pop().expect("the Save dialog is up");
    let types: Vec<Vec<String>> = asked.filters.iter().map(|f| f.extensions.clone()).collect();
    assert_eq!(types, [vec!["tbr".to_string()]], "no document type to pick instead");

    let fields = |app: &PhotocraftApp| craft::ui::dialog::StackDialog::json_fields(dialog(app, id)).unwrap();
    assert_eq!(fields(&app)["presetLoaded"], false);
    load_preset(&mut app, &preset()).unwrap();
    assert_eq!(fields(&app)["presetLoaded"], true, "an agent sees the preset Done would keep");
}

#[test]
fn a_second_preset_keeps_the_letters_of_the_first_on_tools_it_does_not_name() {
    use craft_psd::tbr::{self, Shortcut, ToolbarPreset};
    let only = |key: &[u8; 4], letter: &str| {
        let tool = tbr::Tool { key: *key, shortcut: Shortcut::Text(letter.into()) };
        tbr::write(&ToolbarPreset { toolbar: vec![vec![tool]], ..ToolbarPreset::default() }).unwrap()
    };
    let mut app = app();
    let id = open(&mut app);
    load_preset(&mut app, &only(b"arwT", "J")).unwrap();
    load_preset(&mut app, &only(b"zoom", "K")).unwrap();
    assert_eq!(row_letter(&app, id, Tool::Move), "J", "the first preset's letter still shows");
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let prefs = app.session.prefs();
    assert_eq!(prefs.shortcut(MOVE, Some("V")), Some("J"), "Done keeps the first preset's letter");
    assert_eq!(prefs.shortcut("tools.select.zoom", Some("Z")), Some("K"), "and the second's");
}

#[test]
fn a_file_too_large_for_a_preset_gives_an_alert_before_it_is_read() {
    let big = vec![b'x'; craft_psd::tbr::MAX_BYTES + 1];
    let on_disk = std::env::temp_dir().join(format!("photocraft-oversized-{}.tbr", std::process::id()));
    std::fs::write(&on_disk, &big).unwrap();
    for picked in [Picked::Contents(vec![("Huge.tbr".into(), big.clone())]), Picked::Paths(vec![on_disk.clone()])] {
        let files = Arc::new(ScriptedFiles::held());
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files.clone()), ..Default::default() });
        let id = open(&mut app);
        let before = lists(&app, id);
        app.framework.dialogs.get_mut_by_id::<CustomizeToolbarDialog>(id).unwrap().ask = Some(PresetAsk::Load);
        let ctx = app.ctx().clone();
        super::take(&mut app, &ctx);
        files.answer(picked).expect("the Open dialog is up");
        app.poll_file_dialog();
        super::take(&mut app, &ctx);
        assert!(!crate::dialogs::alerts::alerts(&app).is_empty(), "the oversized file gives an alert, not only a status line");
        assert_eq!(lists(&app, id), before, "and the dialog stays as it was");
    }
    let _ = std::fs::remove_file(&on_disk);
}
