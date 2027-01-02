//! #17820: the Tool Presets panel menu's preset sets. Reset and the bundled and saved sets ask OK / Cancel / Append and
//! then whether to save first; Save Tool Presets… writes every preset and lists the file by name; Load appends; Replace
//! asks to save and then loads in place of the list; a broken file is refused in an alert and changes nothing.
// The scripted file service and real files are the desktop's.
#![cfg(not(target_arch = "wasm32"))]

use craft::host::{Picked, ScriptedFiles};
use craft::ui::runtime::commands::CommandRef;
use photocraft_engine::presets::tools::{ToolPreset, builtin, print_size_set, type_set};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::Services;
use crate::dialogs::alerts;
use crate::panels::preset_panels::tool_preset_sets::{ReplaceQuestion, SUGGESTED_FILE, SaveQuestion, last_read, listed_by};

fn mine() -> Vec<ToolPreset> {
    [("Mine brush", "brush"), ("Mine crop", "crop")]
        .map(|(name, tool)| ToolPreset { name: name.into(), tool: tool.into(), options: json!({"toolOptions": {"x": name}}) })
        .into()
}

/// An app whose tool presets are [`mine`], with a held file service and a writer that really writes.
fn app(files: &Arc<ScriptedFiles>) -> Box<PhotocraftApp> {
    let services = Services {
        files: Some(files.clone()),
        write: Some(Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.session.presets_mut().tool_presets = mine();
    app
}

fn presets(app: &PhotocraftApp) -> Vec<ToolPreset> {
    app.session.presets().tool_presets.clone()
}

/// Picks a row of the panel menu, as the dock does.
fn pick(app: &mut PhotocraftApp, command: CommandRef) {
    let ctx = app.ctx().clone();
    assert!(tool_presets_run(app, &ctx, &command), "{command:?} is a Tool Presets menu command");
}

/// Answers the open question tagged `T` with `choice` ("proceed", "alternate" or "cancel").
fn answer<T: std::any::Any>(app: &mut PhotocraftApp, choice: &str) {
    let ctx = app.ctx().clone();
    let id = alerts::prompt_tagged::<T>(app).unwrap_or_else(|| panic!("the {} question is open", std::any::type_name::<T>()));
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// The user answers the open file dialog with `picked`.
fn choose(app: &mut PhotocraftApp, files: &ScriptedFiles, picked: Picked) {
    files.answer(picked).expect("a file dialog is open");
    app.poll_file_dialog();
}

/// The labels of the menu's rows, a separator as "-".
fn row_labels(app: &PhotocraftApp) -> Vec<String> {
    tool_presets_rows(app)
        .into_iter()
        .map(|row| match row {
            PanelRow::Command(c) => tool_presets_title(ToolPresetsCommand::from_ref(&c).unwrap()).to_owned(),
            PanelRow::Labelled(label, _) => label.as_str().to_owned(),
            PanelRow::Separator => "-".into(),
            _ => "?".into(),
        })
        .collect()
}

#[test]
fn the_set_entries_follow_the_preset_manager_and_saved_sets_come_last_by_name() {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);
    let rows = row_labels(&app);
    let at = rows.iter().position(|r| r == "Preset Manager…").unwrap();
    assert_eq!(
        rows[at..],
        [
            "Preset Manager…",
            "-",
            "Reset Tool Presets…",
            "Load Tool Presets…",
            "Save Tool Presets…",
            "Replace Tool Presets…",
            "-",
            "Convert to Brush Preset",
            "Convert All to Brush Presets…",
            "-",
            "Print Size Presets",
            "Type Size Presets"
        ]
        .map(String::from),
        "no saved sets yet: the bundled sets end the menu"
    );
    let dir = tempfile::tempdir().unwrap();
    for name in ["b set.pcpresets", "A set.pcpresets"] {
        let path = dir.path().join(name);
        std::fs::write(&path, "a saved set").unwrap();
        app.run("tool.presets.save", json!({"path": path, "listOnly": true})).unwrap();
    }
    let rows = row_labels(&app);
    assert_eq!(rows[rows.len() - 4..], ["Type Size Presets", "-", "A set", "b set"].map(String::from), "each saved set by its file name, by name");
    // The options bar's picker cannot name a saved set: its gear menu ends with the bundled sets.
    let entries = tool_presets_menu_entries(&app);
    assert_eq!(entries.last().and_then(|e| e.value()), Some(&ToolPresetsCommand::TypeSet), "{entries:?}");
}

#[test]
fn reset_asks_to_replace_and_then_to_save_first() {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);

    pick(&mut app, ToolPresetsCommand::ResetPresets.into());
    answer::<ReplaceQuestion>(&mut app, "cancel");
    assert_eq!(presets(&app), mine(), "Cancel leaves the list");

    pick(&mut app, ToolPresetsCommand::ResetPresets.into());
    answer::<ReplaceQuestion>(&mut app, "proceed");
    answer::<SaveQuestion>(&mut app, "cancel");
    assert_eq!(presets(&app), mine(), "Cancel in the save question leaves the list too");

    pick(&mut app, ToolPresetsCommand::ResetPresets.into());
    answer::<ReplaceQuestion>(&mut app, "proceed");
    answer::<SaveQuestion>(&mut app, "alternate");
    assert_eq!(presets(&app), builtin(), "OK, then No: the defaults");

    let mut app = self::app(&files);
    tool_presets::remember_selection(&mut app, "Mine crop");
    pick(&mut app, ToolPresetsCommand::ResetPresets.into());
    answer::<ReplaceQuestion>(&mut app, "alternate");
    assert!(alerts::prompt_tagged::<SaveQuestion>(&app).is_none(), "Append asks nothing more");
    let after = presets(&app);
    assert_eq!(after[..mine().len()], mine()[..], "Append keeps the list");
    assert_eq!(after.len(), mine().len() + builtin().len(), "and adds the defaults after it");
    assert_eq!(app.ui.presets_ui.selected.get("toolPresets").map(String::as_str), Some("Mine crop"));
    assert!(tool_presets::selection_is_current(&app), "Append preserves the selected row identity");
}

#[test]
fn yes_saves_every_preset_lists_the_file_and_then_replaces() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Before reset.pcpresets").to_string_lossy().into_owned();
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);
    // Current Tool Only hides the crop preset; the file still gets it.
    crate::tool_memory::select(&mut app, Tool::Brush);
    remember_current_tool_only(&mut app, true);

    pick(&mut app, ToolPresetsCommand::PrintSizeSet.into());
    answer::<ReplaceQuestion>(&mut app, "proceed");
    answer::<SaveQuestion>(&mut app, "proceed");
    let asked = files.requests().pop().expect("Yes opens the save dialog");
    assert_eq!(asked.file_name.as_deref(), Some(SUGGESTED_FILE), "{asked:?}");
    assert_eq!(presets(&app), mine(), "nothing is replaced before the file is written");
    choose(&mut app, &files, Picked::Paths(vec![path.clone().into()]));

    assert_eq!(presets(&app), print_size_set(), "once saved, the set takes the list's place");
    assert_eq!(photocraft_engine::presets::tools::saved_sets(&app.session).unwrap(), [("Before reset".to_string(), path.clone())]);
    let mut other = photocraft_engine::Session::new();
    other.execute("tool.presets.load", json!({"path": path, "mode": "replace"})).unwrap();
    assert_eq!(other.presets().tool_presets, mine(), "the file holds every preset, the hidden one too");

    // The saved set's row loads it back: Append adds it after the set.
    let row = tool_presets_rows(&app)
        .into_iter()
        .find_map(|row| match row {
            PanelRow::Labelled(label, command) if label.as_str() == "Before reset" => Some(command),
            _ => None,
        })
        .expect("the saved set is listed at once");
    // `ui.inspect` names the file too: every saved set has the same command id (#31470).
    crate::panel_docking::show_panel(&mut app, "toolPresets", Some(true)).unwrap();
    let menus = crate::control::inspect(&app, app.ctx())["panelMenus"].clone();
    let listed = menus["toolPresets"].as_array().unwrap().iter().find(|row| row["label"] == "Before reset").expect("ui.inspect lists the saved set");
    assert_eq!((&listed["id"], &listed["params"]), (&json!(row.id), &json!({"path": path})));
    pick(&mut app, row);
    answer::<ReplaceQuestion>(&mut app, "alternate");
    assert_eq!(presets(&app), [print_size_set(), mine()].concat());
}

#[test]
fn a_cancelled_save_dialog_replaces_nothing() {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);
    pick(&mut app, ToolPresetsCommand::TypeSet.into());
    answer::<ReplaceQuestion>(&mut app, "proceed");
    answer::<SaveQuestion>(&mut app, "proceed");
    choose(&mut app, &files, Picked::Cancelled);
    assert_eq!(presets(&app), mine());

    pick(&mut app, ToolPresetsCommand::TypeSet.into());
    answer::<ReplaceQuestion>(&mut app, "proceed");
    answer::<SaveQuestion>(&mut app, "alternate");
    assert_eq!(presets(&app), type_set());
}

/// The web shell can't confirm a download: Save Tool Presets… still reports the save and goes on to the replacement, but
/// lists no file and marks nothing as saved.
#[test]
fn an_unconfirmed_download_still_goes_on_to_the_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);
    app.services.write_unconfirmed = true;
    pick(&mut app, ToolPresetsCommand::TypeSet.into());
    answer::<ReplaceQuestion>(&mut app, "proceed");
    answer::<SaveQuestion>(&mut app, "proceed");
    choose(&mut app, &files, Picked::Paths(vec![dir.path().join("Before.pcpresets")]));

    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.status.starts_with("Saved tool presets to"), "{}", app.ui.status);
    assert_eq!(presets(&app), type_set(), "the replacement goes on");
    assert!(photocraft_engine::presets::tools::saved_sets(&app.session).unwrap().is_empty(), "the download is not listed as a saved set");
}

#[test]
fn load_appends_and_a_broken_file_is_refused_in_an_alert() {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);
    let file = app.run("tool.presets.save", json!({})).unwrap();
    let bytes = photocraft_engine::paint::tile::b64_decode(file["data"].as_str().unwrap()).unwrap();

    pick(&mut app, ToolPresetsCommand::LoadPresets.into());
    choose(&mut app, &files, Picked::Contents(vec![("/sets/Broken.pcpresets".into(), b"not a preset file".to_vec())]));
    assert_eq!(alerts::alerts(&app).len(), 1, "a broken file is refused in an alert");
    assert_eq!(presets(&app), mine(), "and changes nothing");
    let ctx = app.ctx().clone();
    for id in alerts::alerts(&app) {
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    }

    pick(&mut app, ToolPresetsCommand::LoadPresets.into());
    assert!(alerts::prompt_tagged::<ReplaceQuestion>(&app).is_none() && alerts::prompt_tagged::<SaveQuestion>(&app).is_none(), "Load asks nothing");
    choose(&mut app, &files, Picked::Contents(vec![("/sets/Mine.pcpresets".into(), bytes.clone())]));
    assert_eq!(presets(&app).len(), 2 * mine().len(), "Load appends, duplicates too");
    assert_eq!(presets(&app)[..mine().len()], mine()[..]);
}

#[test]
fn replace_asks_to_save_and_then_loads_in_place_of_the_list() {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);
    let mut other = photocraft_engine::Session::new();
    let file = other.execute("tool.presets.save", json!({})).unwrap();
    let bytes = photocraft_engine::paint::tile::b64_decode(file["data"].as_str().unwrap()).unwrap();

    pick(&mut app, ToolPresetsCommand::ReplacePresets.into());
    assert!(alerts::prompt_tagged::<ReplaceQuestion>(&app).is_none(), "Replace asks no OK / Append question");
    answer::<SaveQuestion>(&mut app, "alternate");
    assert_eq!(presets(&app), mine(), "nothing changes before a file is chosen");
    choose(&mut app, &files, Picked::Contents(vec![("/sets/Defaults.pcpresets".into(), bytes)]));
    assert_eq!(presets(&app), builtin(), "the file's presets take the list's place");
}

/// #28404: the open panel menu shows the set files in the tool presets folder, also one another program wrote, and drops
/// a deleted one. The app gets no input meanwhile and draws only the frames it asks for itself; until the panel is shown
/// it reads nothing.
#[test]
fn the_menu_follows_the_files_in_the_tool_presets_folder() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable as _;
    type H = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let dir = tempfile::tempdir().unwrap();
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);
    app.session.presets_mut().tool_presets_folder = Some(dir.path().to_path_buf());
    // Panels are shown beside a document.
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(app);
    // Tall enough for the whole menu.
    h.set_size(egui::vec2(1440.0, 1800.0));
    h.run_steps(8);
    assert_eq!(last_read(&h.ctx), None, "a closed panel reads no disk");

    let app = h.state_mut();
    crate::panels::panel_docking::show_panel(app, TOOL_PRESETS.id, Some(true)).unwrap();
    app.run("window.panel.move", json!({"panel": TOOL_PRESETS.id, "anchor": "layers", "zone": "tab"})).unwrap();
    app.run("window.panel.activate", json!({"panel": TOOL_PRESETS.id})).unwrap();
    h.run_steps(8);

    let at = h.get_by_role_and_label(Role::TabPanel, "Tool Presets").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(12);
    assert!(h.query_by_label("Type Size Presets").is_some(), "the menu is open");

    // Draws the frames the app asks for, each at its time, until the menu shows the copied-in set or shows it no more.
    let follow = |h: &mut H, shown: bool| {
        for _ in 0..1000 {
            if h.query_by_label("Copied in").is_some() == shown {
                return;
            }
            let mut wait = h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            if wait == Duration::MAX {
                // The folder is being read: the thread that reads it asks for the frame.
                assert!(within_seconds(|| h.ctx.has_requested_repaint()), "an idle app with the menu open asks for its next frame");
                wait = Duration::ZERO;
            }
            let time = h.ctx.input(|i| i.time) + wait.as_secs_f64().max(1.0 / 60.0);
            h.input_mut().time = Some(time);
            h.step();
            h.input_mut().time = None;
        }
        panic!("the menu never followed the folder (shown: {shown})");
    };
    let copied = dir.path().join("Copied in.pcpresets");
    std::fs::write(&copied, "a set another program wrote").unwrap();
    follow(&mut h, true);
    std::fs::remove_file(&copied).unwrap();
    follow(&mut h, false);
    let rows = row_labels(h.state());
    assert_eq!(rows[rows.len() - 2..], ["Print Size Presets", "Type Size Presets"], "no saved sets: no group");
}

/// Whether `done` holds within some seconds: another thread brings it about.
fn within_seconds(mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    true
}

/// #28404: a disk that does not answer (a set on a network drive that is gone) holds up no frame: the menu goes on with
/// the sets it has, asks once, and shows the answer when it comes.
#[test]
fn a_disk_that_does_not_answer_holds_up_no_frame() {
    let files = Arc::new(ScriptedFiles::held());
    let app = app(&files);
    let (disk, blocked) = std::sync::mpsc::channel::<()>();
    let late = vec![("Late".to_owned(), "/sets/Late.pcpresets".to_owned())];
    let answer = late.clone();
    let listed = listed_by(&app, Duration::ZERO, move |_, _| {
        let _ = blocked.recv();
        Ok(answer)
    });
    assert!(listed.is_empty(), "the frame goes on while the disk is asked");
    let again = || listed_by(&app, Duration::ZERO, |_, _| panic!("the disk is asked again while it has not answered"));
    assert!(again().is_empty());

    disk.send(()).unwrap();
    assert!(within_seconds(|| *again() == late), "the answer is shown once it is there");
}

/// #28404: Load, Save and Replace start in the tool presets folder; a set saved there is listed at once, and the open
/// document's own folder stays what it was.
#[test]
fn the_dialogs_start_in_the_tool_presets_folder() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Tools");
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(&files);
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.session.presets_mut().tool_presets_folder = Some(folder.clone());
    *app.ui.recent_files = vec!["/documents/a.psd".into()];

    pick(&mut app, ToolPresetsCommand::LoadPresets.into());
    assert_eq!(files.requests().pop().unwrap().directory.as_ref(), Some(&folder), "Load");
    choose(&mut app, &files, Picked::Cancelled);

    pick(&mut app, ToolPresetsCommand::ReplacePresets.into());
    answer::<SaveQuestion>(&mut app, "alternate");
    assert_eq!(files.requests().pop().unwrap().directory.as_ref(), Some(&folder), "Replace");
    choose(&mut app, &files, Picked::Cancelled);

    // The menu was read just before the save, so the new row shows that Save has it read again.
    assert!(!row_labels(&app).contains(&"Mine".to_owned()));
    pick(&mut app, ToolPresetsCommand::SavePresets.into());
    let asked = files.requests().pop().unwrap();
    assert_eq!((asked.directory.as_ref(), asked.file_name.as_deref()), (Some(&folder), Some(SUGGESTED_FILE)), "Save");
    choose(&mut app, &files, Picked::Saved { path: folder.join("Mine.pcpresets"), file_type: None });
    assert_eq!(row_labels(&app).last().map(String::as_str), Some("Mine"), "listed at once");
    assert!(app.save_dirs.is_empty(), "the document's next Save does not start among the tool presets");
}
