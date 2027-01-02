//! #30787: OK of the transparency warning opens the workspace on the original pixels.
use crate::PhotocraftApp;
use egui::Key;
use serde_json::{Value, json};

fn layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80, "background":"white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color":"#5687a3"})).unwrap();
    app.run("layer.setProps", json!({"locks":{"transparency":true}})).unwrap();
    app
}

fn start(app: &mut PhotocraftApp) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "filter.liquify", json!({}))
}

fn press(app: &mut PhotocraftApp, key: Key) {
    let ctx = app.ctx().clone();
    crate::dialogs::testing::show(app);
    let event = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    crate::testing::run_ui(&ctx, egui::RawInput { events: vec![event], ..Default::default() }, |ui| crate::dialogs::run(app, ui));
    assert!(!crate::dialogs::alerts::prompt_open(app));
}

#[test]
fn the_warning_waits_for_ok_and_neither_answer_edits_the_document() {
    for key in [Key::Escape, Key::Enter] {
        let mut app = layer();
        let st = app.session.active().unwrap();
        let before = (st.doc.clone(), st.history.entries());
        assert!(start(&mut app).unwrap()["warning"].as_str().unwrap().contains("locked"));
        assert!(app.liquify.is_none());
        press(&mut app, key);
        assert_eq!(app.liquify.is_some(), key == Key::Enter);
        let st = app.session.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&before.0, &st.doc));
        assert_eq!(st.history.entries(), before.1);
    }
}

#[test]
fn changing_to_a_channel_does_not_redirect_the_warning() {
    let mut app = layer();
    start(&mut app).unwrap();
    app.run("channel.target", json!({"channel":"red"})).unwrap();
    press(&mut app, Key::Enter);
    assert!(app.liquify.is_none());
    start(&mut app).unwrap();
    assert!(app.liquify.is_some());
}

#[test]
fn transparency_locked_only_on_the_parent_group_still_warns() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80, "background":"white"})).unwrap();
    let child = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("edit.fill", json!({"color":"#5687a3"})).unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    let group = app.session.active().unwrap().doc.layers.iter().find(|l| l.children().is_some()).map(|l| l.id.0).unwrap();
    app.run("layer.setProps", json!({"layer": group, "locks":{"transparency":true}})).unwrap();
    app.run("layer.select", json!({"layer": child})).unwrap();
    let st = app.session.active().unwrap();
    let child_layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(!child_layer.locks.transparency && st.doc.effective_locks(child_layer.id).transparency);

    assert!(start(&mut app).unwrap()["warning"].as_str().unwrap().contains("locked"));
    assert!(app.liquify.is_none());
    press(&mut app, Key::Escape);
    assert!(app.liquify.is_none());

    app.control_invoked = true;
    assert!(start(&mut app).unwrap()["warning"].as_str().unwrap().contains("locked"));
    assert!(app.liquify.is_none() && crate::dialogs::alerts::prompt_open(&app));
    press(&mut app, Key::Enter);
    assert!(app.liquify.is_some());
}

#[test]
fn a_control_menu_click_is_asked_and_the_client_answers() {
    for key in [Key::Escape, Key::Enter] {
        let mut app = layer();
        app.control_invoked = true;
        assert!(start(&mut app).unwrap()["warning"].as_str().unwrap().contains("locked"));
        assert!(app.liquify.is_none() && crate::dialogs::alerts::prompt_open(&app));
        press(&mut app, key);
        assert_eq!(app.liquify.is_some(), key == Key::Enter);
    }
}

#[test]
fn automation_gets_the_warning_without_a_prompt_and_can_still_send_strokes() {
    for synthetic in [true, false] {
        let mut app = layer();
        app.automation_input = synthetic;
        app.programmatic_playback = !synthetic;
        let reply = start(&mut app).unwrap();
        assert!(reply["warning"].as_str().unwrap().contains("locked"));
        assert!(reply["liquify"].is_object());
        assert!(app.liquify.is_some() && !crate::dialogs::alerts::prompt_open(&app));
    }
    let mut app = layer();
    app.automation_input = true;
    app.ui.status.clear();
    let ctx = app.ctx().clone();
    crate::shortcut_dispatch::dispatch(&mut app, &ctx, "filter.liquify");
    assert!(app.liquify.is_some() && !crate::dialogs::alerts::prompt_open(&app));
    assert!(app.ui.status.contains("locked") && !app.ui.status_error, "the injected shortcut's warning reaches the status: {:?}", app.ui.status);
    let mut app = layer();
    app.control_invoked = true;
    let stroke = json!({"tool":"forwardWarp","size":20,"points":[[20,30,1],[32,30,1]]});
    app.run("filter.liquify", json!({"strokes":[stroke]})).unwrap();
    assert!(app.liquify.is_none() && !crate::dialogs::alerts::prompt_open(&app));
}
