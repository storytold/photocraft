//! #30532: the Create Layer warning belongs to the interactive Inner Bevel case.
use crate::PhotocraftApp;
use crate::dialogs::{alerts, create_layer_warning};
use egui::Key;
use serde_json::json;

fn styled(bevel: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":16,"height":16})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color":"#67898d"})).unwrap();
    app.run("layer.layerStyle.stroke", json!({"position":"outside","size":2})).unwrap();
    if bevel {
        app.run("layer.layerStyle.bevelEmboss", json!({"style":"inner","size":2})).unwrap();
    }
    app
}

fn create(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "layer.layerStyle.createLayer", json!({})).unwrap();
}

fn answer_and_skip(app: &mut PhotocraftApp, key: Key) {
    let ctx = app.ctx().clone();
    crate::dialogs::testing::show(app);
    let id = alerts::prompt_tagged::<create_layer_warning::CreateLayer>(app).expect("Create Layer asks");
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    let event = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    crate::testing::run_ui(&ctx, egui::RawInput { events: vec![event], ..Default::default() }, |ui| crate::dialogs::run(app, ui));
    assert!(!alerts::prompt_open(app));
}

#[test]
fn escape_keeps_the_effects_and_the_warning_then_enter_converts_and_remembers() {
    let mut app = styled(true);
    let st = app.session.active().unwrap();
    let (before, history) = (st.doc.clone(), st.history.entries());
    create(&mut app);
    answer_and_skip(&mut app, Key::Escape);
    let st = app.session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &st.doc));
    assert_eq!(st.history.entries(), history);
    create(&mut app);
    answer_and_skip(&mut app, Key::Enter);
    assert!(app.session.active().unwrap().doc.layer_count() > before.layer_count());
    assert!(app.session.undo());
    create(&mut app);
    assert!(!alerts::prompt_open(&app));
    assert!(app.session.active().unwrap().doc.layer_count() > before.layer_count());
}

#[test]
fn stroke_alone_and_playback_with_a_bevel_run_directly() {
    for playback in [false, true] {
        let mut app = styled(playback);
        app.programmatic_playback = playback;
        let before = app.session.active().unwrap().doc.layer_count();
        create(&mut app);
        assert!(!alerts::prompt_open(&app));
        assert!(app.session.active().unwrap().doc.layer_count() > before);
    }
}
