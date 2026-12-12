use super::*;
use crate::PhotocraftApp;

#[test]
fn automation_remembers_the_tab_and_rejects_unknown_tabs() {
    let ctx = Context::default();
    assert_eq!(command(&ctx, "ui.learn.open", &json!({})).unwrap(), json!({"open": true, "tab": "skills"}));
    command(&ctx, "ui.learn.setTab", &json!({"tab": "forYou"})).unwrap();
    assert!(command(&ctx, "ui.learn.setTab", &json!({"tab": "missing"})).is_err());
    command(&ctx, "ui.learn.close", &json!({})).unwrap();
    assert!(!is_open(&ctx));
    assert_eq!(command(&ctx, "ui.learn.open", &json!({})).unwrap(), json!({"open": true, "tab": "forYou"}));
}

#[test]
fn bulb_and_commands_leave_the_document_and_history_unchanged() {
    use egui::vec2;
    use egui_kittest::{Harness, kittest::Queryable};

    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app
    });
    h.run_steps(8);
    let session_snapshot = |app: &PhotocraftApp| {
        let active = app.session.active().unwrap();
        (active.doc.id, active.history.entries().len())
    };
    let before = session_snapshot(h.state());
    let search = h.get_by_label("Search for tools, help, and more").rect();
    let bulb = h.get_by_label("Explore starter tutorials");
    let workspace = h.get_by_label("Choose a Workspace").rect();
    assert!(search.right() <= bulb.rect().left());
    assert!(bulb.rect().right() <= workspace.left());
    bulb.click();
    h.run_steps(4);
    assert!(is_open(h.state().ctx()));
    h.get_by_label("Organize Layers").click();
    h.run_steps(4);
    h.get_by_label("Organize layers in a group").click();
    h.run_steps(4);
    h.get_by_label("1. Choose Window > Layers if the Layers panel is hidden.");
    assert_eq!(h.state_mut().run("ui.learn.setTab", json!({"tab": "forYou"})).unwrap()["tab"], "forYou");
    h.run_steps(4);
    h.get_by_label("Browse Skills");
    h.get_by_label("Explore starter tutorials").click();
    h.run_steps(4);
    assert!(!is_open(h.state().ctx()));
    assert_eq!(h.state_mut().run("ui.learn.open", json!({})).unwrap()["tab"], "forYou");
    assert_eq!(h.state_mut().run("ui.learn.close", json!({})).unwrap()["open"], false);
    assert_eq!(session_snapshot(h.state()), before);
}
