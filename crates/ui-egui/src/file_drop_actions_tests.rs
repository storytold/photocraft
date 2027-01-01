//! #30928: dropping an `.atn` actions file anywhere on the window loads its actions into a set of
//! its own (with a numbered name if that set name is taken) and shows the Actions panel, without
//! changing the document or replacing existing sets.

use std::sync::Arc;

use craft::automation::ui::actions::ActionsEvent;
use craft::host::{Picked, ScriptedFiles};
use craft::ui::runtime::drag::OsFile;
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::json;

use super::*;
use crate::file_open::DropTo;
use crate::panel_docking::{is_front, show_panel};

/// A small valid Photoshop `.atn` set, built without external fixtures.
fn atn_bytes(set: &str, action: &str) -> Vec<u8> {
    use craft_psd::atn::{AtnAction, AtnEvent, AtnFile, AtnItem};
    use craft_psd::descriptor::UnicodeString;
    craft_psd::atn::write(&AtnFile {
        name: UnicodeString::new_nul(set),
        actions: vec![AtnAction {
            name: UnicodeString::new_nul(action),
            items: vec![AtnItem { event: AtnEvent::Code(*b"Invr"), dictionary: "Invert".into(), ..Default::default() }],
            ..Default::default()
        }],
        ..Default::default()
    })
    .unwrap()
}

/// [`atn_bytes`] whose action holds the function key F`key`.
fn atn_bytes_with_key(set: &str, action: &str, key: u16) -> Vec<u8> {
    let mut file = craft_psd::atn::parse(&atn_bytes(set, action)).unwrap();
    file.actions[0].function_key = key;
    craft_psd::atn::write(&file).unwrap()
}

fn png_bytes(w: u32, h: u32) -> Vec<u8> {
    let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgba, vec![200u8; (w * h * 4) as usize]).unwrap();
    photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

fn dropped_file(name: &str, bytes: &[u8]) -> OsFile {
    let mut f = OsFile::default();
    f.name = name.into();
    f.bytes = Some(bytes.to_vec().into());
    f
}

fn app_with_doc() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    app
}

fn doc_state(app: &PhotocraftApp) -> Option<(usize, usize)> {
    app.session.active().map(|st| (st.doc.layers.len(), st.history.past_len()))
}

/// Whether Home would be drawn now, as the frame asks (`ChromeState::shows_home`).
fn home_shown(app: &mut PhotocraftApp) -> bool {
    let (documents, generation) = (app.session.documents().len(), app.session.documents_generation());
    app.ui.chrome.shows_home(documents, generation, true)
}

fn actions_in_set(app: &PhotocraftApp, set: &str) -> Vec<String> {
    app.session.actions().list.actions().iter().filter(|a| a.set.as_deref() == Some(set)).map(|a| a.name.clone()).collect()
}

#[test]
fn dropping_atn_on_canvas_tab_bar_panel_or_home_screen_loads_set_and_shows_actions_panel() {
    let atn = atn_bytes("Commands", "Invert One");
    for (with_doc, to) in [(true, DropTo::Canvas { at: None }), (true, DropTo::Slot(0)), (true, DropTo::Window), (false, DropTo::Window)] {
        let mut app = if with_doc { app_with_doc() } else { PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default()) };
        show_panel(&mut app, "actions", Some(false)).unwrap();
        assert!(!is_front(&app, "actions"), "Actions panel starts hidden ({with_doc}, {to:?})");
        let docs_before = app.session.documents().len();
        let state_before = doc_state(&app);
        let ctx = app.ctx().clone();

        // The file name differs from the set name stored inside the .atn: the set keeps its own name.
        app.open_dropped(&ctx, vec![dropped_file("unrelated_file.atn", &atn)], to);

        assert_eq!(app.session.actions().list.sets(), ["Commands"], "set loaded ({with_doc}, {to:?})");
        assert_eq!(actions_in_set(&app, "Commands"), ["Invert One"], "action loaded ({with_doc}, {to:?})");
        assert!(is_front(&app, "actions"), "Actions panel opened ({with_doc}, {to:?})");
        assert!(!home_shown(&mut app), "Home no longer covers the Actions panel ({with_doc}, {to:?})");
        assert_eq!(app.session.documents().len(), docs_before, "no document opened ({with_doc}, {to:?})");
        assert_eq!(doc_state(&app), state_before, "layers and history unchanged ({with_doc}, {to:?})");
        assert!(!app.ui.status_error, "no error status ({with_doc}, {to:?}): {}", app.ui.status);
        assert!(app.framework.dialogs.is_empty(), "no alert shown ({with_doc}, {to:?})");
    }
}

#[test]
fn dropping_same_set_name_again_adds_numbered_set_without_touching_existing() {
    let mut app = app_with_doc();
    let ctx = app.ctx().clone();

    app.open_dropped(&ctx, vec![dropped_file("a.atn", &atn_bytes("Commands", "First"))], DropTo::Canvas { at: None });
    app.open_dropped(&ctx, vec![dropped_file("b.atn", &atn_bytes("Commands", "Second"))], DropTo::Slot(0));
    app.open_dropped(&ctx, vec![dropped_file("c.atn", &atn_bytes("Commands", "Third"))], DropTo::Window);
    app.open_dropped(&ctx, vec![dropped_file("d.atn", &atn_bytes(" Commands 4 ", "Fourth"))], DropTo::Window);
    app.open_dropped(&ctx, vec![dropped_file("e.atn", &atn_bytes("Commands ", "Fifth"))], DropTo::Window);

    assert_eq!(app.session.actions().list.sets(), ["Commands", "Commands 2", "Commands 3", " Commands 4 ", "Commands 5"]);
    assert_eq!(actions_in_set(&app, "Commands"), ["First"], "existing set was neither replaced nor merged into");
    assert_eq!(actions_in_set(&app, "Commands 2"), ["Second"]);
    assert_eq!(actions_in_set(&app, "Commands 3"), ["Third"]);
    assert_eq!(actions_in_set(&app, " Commands 4 "), ["Fourth"]);
    assert_eq!(actions_in_set(&app, "Commands 5"), ["Fifth"]);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.framework.dialogs.is_empty(), "no prompt or alert");
}

#[test]
fn dropping_a_set_never_takes_a_function_key_from_an_existing_action() {
    let key_of = |app: &PhotocraftApp, set: &str| {
        let list = &app.session.actions().list;
        let row = list.actions().iter().position(|a| a.set.as_deref() == Some(set)).unwrap();
        app.session.prefs().shortcuts.get(&photocraft_engine::actions_cmds::play_shortcut_id(list.actions(), row).unwrap()).cloned()
    };
    let mut app = app_with_doc();
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![dropped_file("a.atn", &atn_bytes_with_key("Commands", "Original", 5))], DropTo::Window);
    assert_eq!(key_of(&app, "Commands").as_deref(), Some("F5"));
    app.open_dropped(&ctx, vec![dropped_file("b.atn", &atn_bytes_with_key("Commands", "Copy", 5))], DropTo::Window);
    assert_eq!(app.session.actions().list.sets(), ["Commands", "Commands 2"]);
    assert_eq!(key_of(&app, "Commands").as_deref(), Some("F5"), "the original action keeps its key");
    assert_eq!(key_of(&app, "Commands 2"), None, "the conflicting key is skipped");
    app.open_dropped(&ctx, vec![dropped_file("c.atn", &atn_bytes_with_key("Commands", "Other", 6))], DropTo::Window);
    assert_eq!(key_of(&app, "Commands 3").as_deref(), Some("F6"), "a key no action holds is assigned");
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

#[test]
fn dropping_clipped_blank_set_name_skips_a_taken_numeric_name() {
    let mut app = app_with_doc();
    let ctx = app.ctx().clone();
    let spaces = " ".repeat(1024);
    let set = format!("{spaces}Name");
    app.open_dropped(&ctx, vec![dropped_file("a.atn", &atn_bytes(&set, "First"))], DropTo::Window);
    app.open_dropped(&ctx, vec![dropped_file("b.atn", &atn_bytes("2", "Keep"))], DropTo::Window);
    app.open_dropped(&ctx, vec![dropped_file("c.atn", &atn_bytes(&set, "Second"))], DropTo::Window);

    assert_eq!(app.session.actions().list.sets(), [spaces.as_str(), "2", "3"]);
    assert_eq!(actions_in_set(&app, &spaces), ["First"]);
    assert_eq!(actions_in_set(&app, "2"), ["Keep"]);
    assert_eq!(actions_in_set(&app, "3"), ["Second"]);
}

#[test]
fn opening_native_atn_checks_busy_state_and_size_before_reading() {
    use photocraft_engine::cmd::preset_import_cmds::MAX_FILE_BYTES;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Oversized.ATN");
    // Set just the file length. The reader should refuse it before inspecting its contents.
    std::fs::File::create(&path).unwrap().set_len(MAX_FILE_BYTES + 1).unwrap();
    let path = path.to_str().unwrap();
    let mut app = app_with_doc();
    app.background_jobs = true;
    app.session.recording.playing = 1;
    let error = app.open_path(path).unwrap_err();
    assert!(error.contains("Stop recording or playback"), "{error}");
    app.session.recording.playing = 0;
    let error = app.open_path(path).unwrap_err();
    assert!(error.starts_with(path) && error.contains("larger than"), "{error}");
    std::fs::remove_file(path).unwrap();
    assert!(app.open_path(path).unwrap_err().starts_with(path));
    assert!(app.session.actions().list.sets().is_empty());

    std::fs::write(path, atn_bytes("Commands", "First")).unwrap();
    app.open_path(path).unwrap();
    app.open_path(path).unwrap();
    app.open_file(path, &atn_bytes("Snapshot", "Second")).unwrap();
    assert_eq!(app.session.actions().list.sets(), ["Commands", "Commands 2", "Snapshot"]);
    assert_eq!(actions_in_set(&app, "Snapshot"), ["Second"]);
}

#[test]
fn dropping_atn_and_image_together_on_canvas_loads_set_and_starts_place_session() {
    let mut app = app_with_doc();
    show_panel(&mut app, "actions", Some(false)).unwrap();
    let ctx = app.ctx().clone();
    let atn = atn_bytes("Commands", "Invert One");
    let png = png_bytes(12, 10);

    app.open_dropped(&ctx, vec![dropped_file("commands.atn", &atn), dropped_file("photo.png", &png)], DropTo::Canvas { at: None });
    app.place_next_dropped(&ctx);

    assert_eq!(app.session.actions().list.sets(), ["Commands"]);
    assert_eq!(actions_in_set(&app, "Commands"), ["Invert One"]);
    assert!(is_front(&app, "actions"), "Actions panel opened");
    assert_eq!(app.ui.transform.as_ref().and_then(|t| t.made), Some(crate::state::MadeLayer::Place), "image place session started");
    assert!(app.framework.dialogs.is_empty(), "no alert shown");
}

#[test]
fn dropping_damaged_atn_shows_error_naming_file_and_changes_nothing() {
    for to in [DropTo::Canvas { at: None }, DropTo::Slot(0), DropTo::Window] {
        let mut app = app_with_doc();
        app.open_dropped(&app.ctx().clone(), vec![dropped_file("good.atn", &atn_bytes("Mine", "Keep"))], DropTo::Window);
        show_panel(&mut app, "actions", Some(false)).unwrap();
        let state_before = doc_state(&app);
        let ctx = app.ctx().clone();

        app.open_dropped(&ctx, vec![dropped_file("broken.atn", b"not an actions file")], to);

        assert!(app.ui.status_error, "error status expected ({to:?})");
        assert!(app.ui.status.contains("broken.atn"), "error must name the file ({to:?}): {}", app.ui.status);
        assert!(!app.framework.dialogs.is_empty(), "error alert shown ({to:?})");
        assert_eq!(app.session.actions().list.sets(), ["Mine"], "existing sets unchanged ({to:?})");
        assert_eq!(actions_in_set(&app, "Mine"), ["Keep"], "existing actions unchanged ({to:?})");
        assert!(!is_front(&app, "actions"), "Actions panel stayed closed ({to:?})");
        assert_eq!(doc_state(&app), state_before, "document unchanged ({to:?})");
    }
}

#[test]
fn dropping_atn_while_recording_or_playing_refuses_and_changes_nothing() {
    let atn = atn_bytes("Incoming", "Invert One");

    // While recording an action.
    let mut app = app_with_doc();
    app.run("actions.record", json!({"name": "Rec", "set": "Mine"})).unwrap();
    show_panel(&mut app, "actions", Some(false)).unwrap();
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![dropped_file("incoming.atn", &atn)], DropTo::Canvas { at: None });
    assert!(app.ui.status_error, "recording refuses drop");
    assert!(app.ui.status.contains("Stop recording or playback"), "{}", app.ui.status);
    assert_eq!(app.session.actions().list.sets(), ["Mine"], "nothing added while recording");
    assert!(!is_front(&app, "actions"), "Actions panel stayed closed while recording");

    // While playing an action.
    let mut app = app_with_doc();
    app.session.recording.playing = 1;
    show_panel(&mut app, "actions", Some(false)).unwrap();
    let ctx = app.ctx().clone();
    app.open_dropped(&ctx, vec![dropped_file("incoming.atn", &atn)], DropTo::Slot(0));
    assert!(app.ui.status_error, "playback refuses drop");
    assert!(app.ui.status.contains("Stop recording or playback"), "{}", app.ui.status);
    assert!(app.session.actions().list.sets().is_empty(), "nothing added while playing");
    assert!(!is_front(&app, "actions"), "Actions panel stayed closed while playing");
}

#[test]
fn load_actions_dialog_keeps_replacing_a_set_of_the_same_name() {
    let files = Arc::new(ScriptedFiles::answering([
        Picked::Contents(vec![("first.atn".into(), atn_bytes("Commands", "First"))]),
        Picked::Contents(vec![("second.atn".into(), atn_bytes("Commands", "Second"))]),
    ]));
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { files: Some(files), ..Default::default() });
    crate::panels::actions::apply_actions_events(&mut app, vec![ActionsEvent::Load]);
    app.poll_file_dialog();
    assert_eq!(app.session.actions().list.sets(), ["Commands"]);
    assert_eq!(actions_in_set(&app, "Commands"), ["First"]);

    crate::panels::actions::apply_actions_events(&mut app, vec![ActionsEvent::Load]);
    app.poll_file_dialog();
    assert_eq!(app.session.actions().list.sets(), ["Commands"], "Load Actions… still replaces the same-named set");
    assert_eq!(actions_in_set(&app, "Commands"), ["Second"]);
}
