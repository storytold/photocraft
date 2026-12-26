//! Edit › Purge asks before it deletes the clipboard or the histories (#29699).

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use serde_json::json;

use super::alerts;
use super::purge_prompt::PurgeAsk;
use crate::PhotocraftApp;

/// An app whose preferences live in `files`, with two documents that have a history and pixels on the clipboard.
fn launch(files: &Arc<MemoryFiles>) -> Box<PhotocraftApp> {
    let dir = std::env::temp_dir().join("photocraft-purge-prompt");
    let options = craft::settings::OpenOptions::new(craft::settings::Location::Dir(dir)).files(files.clone());
    let services = crate::Services { settings: Some(craft::settings::SettingsStore::open_with(options)), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    fill(&mut app);
    app
}

fn fill(app: &mut PhotocraftApp) {
    for _ in 0..2 {
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    }
    app.run("select.all", json!({})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
}

fn menu(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
}

fn asking(app: &PhotocraftApp) -> bool {
    alerts::prompt_tagged::<PurgeAsk>(app).is_some()
}

fn answer(app: &mut PhotocraftApp, choice: &str, skip: bool) {
    let id = alerts::prompt_tagged::<PurgeAsk>(app).expect("the purge question is open");
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(skip)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// Whether the clipboard holds something, and whether every open document has steps to undo.
fn held(app: &PhotocraftApp) -> (bool, bool) {
    (app.session.clipboard.is_some(), app.session.documents().iter().all(|st| st.history.can_undo()))
}

#[test]
fn each_entry_waits_for_the_answer_and_purges_only_what_was_chosen() {
    let mut app = launch(&Arc::new(MemoryFiles::new()));
    for (id, left) in [("edit.purge.clipboard", (false, true)), ("edit.purge.histories", (true, false)), ("edit.purge.all", (false, false))] {
        fill(&mut app);
        menu(&mut app, id);
        assert_eq!(held(&app), (true, true), "{id} waits for the answer");
        answer(&mut app, "cancel", true);
        assert_eq!(held(&app), (true, true), "{id} cancelled");
        menu(&mut app, id);
        answer(&mut app, "proceed", false);
        assert_eq!(held(&app), left, "{id} confirmed");
        assert!(!asking(&app), "{id} asks once");
    }
}

#[test]
fn dont_show_again_covers_the_three_entries_after_a_restart_until_the_reset() {
    let files = Arc::new(MemoryFiles::new());
    let mut app = launch(&files);
    menu(&mut app, "edit.purge.histories");
    answer(&mut app, "proceed", true);
    drop(app);

    let mut app = launch(&files);
    for id in ["edit.purge.clipboard", "edit.purge.histories", "edit.purge.all"] {
        fill(&mut app);
        menu(&mut app, id);
        assert!(!asking(&app) && held(&app) != (true, true), "{id} runs at once");
    }
    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    fill(&mut app);
    menu(&mut app, "edit.purge.clipboard");
    assert!(asking(&app));
}

#[test]
fn scripted_input_and_video_cache_never_ask() {
    let mut app = launch(&Arc::new(MemoryFiles::new()));
    menu(&mut app, "edit.purge.videoCache");
    assert!(!asking(&app));
    app.automation_input = true;
    menu(&mut app, "edit.purge.all");
    assert!(!asking(&app));
    assert_eq!(held(&app), (false, false));
}
