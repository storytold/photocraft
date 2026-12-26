//! Edit › Purge asks before it deletes the clipboard or the histories (#29699).

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use serde_json::json;

use super::alerts;
use super::purge_prompt::{PurgeAsk, asks};
use crate::PhotocraftApp;

/// An app whose preferences live in `files`, with two documents that have a history and pixels on the clipboard.
fn launch(files: &Arc<MemoryFiles>) -> Box<PhotocraftApp> {
    let dir = std::env::temp_dir().join("photocraft-purge-prompt");
    let options = craft::settings::OpenOptions::new(craft::settings::Location::Dir(dir)).files(files.clone());
    let services = crate::Services { settings: Some(craft::settings::SettingsStore::open_with(options)), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    for _ in 0..2 {
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    }
    app.run("select.all", json!({})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
    app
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

/// Whether the clipboard holds something, and how many documents have steps to undo.
fn held(app: &PhotocraftApp) -> (bool, usize) {
    (app.session.clipboard.is_some(), app.session.documents().iter().filter(|st| st.history.can_undo()).count())
}

#[test]
fn each_entry_waits_for_the_answer_and_purges_only_what_was_chosen() {
    for (id, left) in [("edit.purge.clipboard", (false, 2)), ("edit.purge.histories", (true, 0)), ("edit.purge.all", (false, 0))] {
        let mut app = launch(&Arc::new(MemoryFiles::new()));
        menu(&mut app, id);
        assert_eq!(held(&app), (true, 2), "{id} waits for the answer");
        answer(&mut app, "cancel", true);
        assert_eq!(held(&app), (true, 2), "{id} cancelled");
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

    for id in ["edit.purge.clipboard", "edit.purge.histories", "edit.purge.all"] {
        let mut app = launch(&files);
        menu(&mut app, id);
        assert!(!asking(&app) && held(&app) != (true, 2), "{id} runs at once");
    }
    let mut app = launch(&files);
    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    menu(&mut app, "edit.purge.clipboard");
    assert!(asking(&app));
}

#[test]
fn injected_ok_is_judged_as_the_purge_before_the_question_closes() {
    let mut app = launch(&Arc::new(MemoryFiles::new()));
    menu(&mut app, "edit.purge.all");
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "edit.purge.all" { Err(photocraft_engine::EngineError::Other("purge denied".into())) } else { Ok(()) }));
    app.automation_input = true;
    let id = alerts::prompt_tagged::<PurgeAsk>(&app).expect("the purge question is open");
    let ctx = app.ctx().clone();
    let error = crate::dialogs::confirm(&mut app, &ctx, id).unwrap_err();
    assert!(error.contains("purge denied"), "{error}");
    assert!(asking(&app), "the question stays open");
    assert_eq!(held(&app), (true, 2), "nothing was purged");
}

#[test]
fn injected_enter_or_drawn_ok_is_judged_before_the_purge_runs() {
    let mut app = launch(&Arc::new(MemoryFiles::new()));
    menu(&mut app, "edit.purge.all");
    let judged = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = judged.clone();
    app.services.automation_command = Some(Box::new(move |id, _| {
        seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if id == "edit.purge.all" { Err(photocraft_engine::EngineError::Other("purge denied".into())) } else { Ok(()) }
    }));
    app.automation_input = true;
    let id = alerts::prompt_tagged::<PurgeAsk>(&app).expect("the purge question is open");
    let ctx = app.ctx().clone();
    // The framework closes the question itself, as Enter or a click on OK does: no `dialogs::confirm`.
    assert!(app.framework.dialogs.confirm_by_id(&ctx, id));
    crate::dialogs::prompts_take(&mut app, &ctx);
    assert_eq!(judged.load(std::sync::atomic::Ordering::SeqCst), 1, "judged once, before the purge runs");
    assert!(app.ui.status.contains("purge denied") && app.ui.status_error, "{}", app.ui.status);
    assert_eq!(held(&app), (true, 2), "nothing was purged");
}

/// The box height of the text layer `id` in the active document.
fn box_height(app: &PhotocraftApp, id: photocraft_doc::LayerId) -> f32 {
    use photocraft_doc::{LayerContent, text::TextShape};
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(text) => match text.shape {
            TextShape::Box { height, .. } => height,
            ref shape => panic!("not a box: {shape:?}"),
        },
        _ => panic!("not a text layer"),
    }
}

#[test]
fn a_denied_injected_ok_leaves_a_held_type_box_drag_unapplied() {
    use crate::canvas::{ToolEvent, tool_event};
    let mut app = launch(&Arc::new(MemoryFiles::new()));
    app.run("file.new", json!({"width": 1600, "height": 900})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let layer =
        app.run("type.create", json!({"text": "Hello", "size": 32, "x": 300, "y": 420, "box": [300, 300, 240, 180]})).unwrap()["layer"].as_u64().unwrap();
    let id = photocraft_doc::LayerId(layer);
    app.run("type.edit", json!({"layer": layer, "transform": [1.0, 0.0, 0.0, 1.0, 300.0, 300.0]})).unwrap();
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    // A background drag of the bottom-edge handle, held: the box it reached is not in the document yet.
    app.background_jobs = true;
    tool_event(&mut app, ToolEvent::Down { x: 420.0, y: 480.0, pressure: 1.0 }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 420.0, y: 560.0, pressure: 1.0 }, egui::Modifiers::NONE);
    assert!(crate::type_box_preview::holds_drag(&app), "the drag is held");
    let (height, steps) = (box_height(&app, id), app.session.active().unwrap().history.past_len());

    menu(&mut app, "edit.purge.all");
    assert!(asking(&app), "a held drag is a history step to come, so the purge asks");
    app.services.automation_command =
        Some(Box::new(|id, _| if id == "edit.purge.all" { Err(photocraft_engine::EngineError::Other("purge denied".into())) } else { Ok(()) }));
    app.automation_input = true;
    let question = alerts::prompt_tagged::<PurgeAsk>(&app).expect("the purge question is open");
    assert!(app.framework.dialogs.confirm_by_id(&ctx, question));
    crate::dialogs::prompts_take(&mut app, &ctx);
    assert!(app.ui.status.contains("purge denied") && app.ui.status_error, "{}", app.ui.status);
    assert_eq!(box_height(&app, id), height, "the drag's box was not applied");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "no history step was added");
    assert!(crate::type_box_preview::holds_drag(&app), "the drag is still held");
}

#[test]
fn scripts_and_purges_with_nothing_to_lose_never_ask() {
    for id in ["edit.purge.clipboard", "edit.purge.histories", "edit.purge.all"] {
        for injected in [true, false] {
            let mut app = launch(&Arc::new(MemoryFiles::new()));
            app.automation_input = injected;
            app.programmatic_playback = !injected;
            menu(&mut app, id);
            assert!(!asking(&app) && held(&app) != (true, 2), "{id} runs at once");
        }
    }
    let mut app = launch(&Arc::new(MemoryFiles::new()));
    menu(&mut app, "edit.purge.videoCache");
    assert!(!asking(&app));
    app.run("edit.purge.all", json!({})).unwrap();
    assert_eq!(asks(&app, "edit.purge.all", &json!({})), None, "only render caches are left");
}
