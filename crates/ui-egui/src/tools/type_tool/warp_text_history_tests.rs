//! Warp Text joins an existing type edit's history step.

use photocraft_doc::LayerContent;
use serde_json::json;

use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.run("type.create", json!({"x": 20, "y": 120, "text": "Warp", "size": 60})).unwrap();
    app
}

fn warp(app: &PhotocraftApp) -> bool {
    let st = app.session.active().unwrap();
    let LayerContent::Text(text) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("expected text") };
    text.warp.is_some()
}

fn confirm_warp(app: &mut PhotocraftApp) {
    let id = crate::filter_dialog::open(app, "type.warpText").unwrap();
    let ctx = app.ctx().clone();
    PhotocraftApp::setup_context(&ctx, Default::default());
    app.framework.dialogs.set_json_field(&ctx, id, "style", json!("fish")).unwrap();
    crate::dialogs::testing::confirm(app, id).unwrap();
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
    assert!(warp(app), "the dialog applied the warp");
}

#[test]
fn warp_in_an_existing_edit_has_one_named_step_and_undoes() {
    let mut app = app();
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    let before = app.session.active().unwrap().history.entries().len();
    confirm_warp(&mut app);
    assert!(app.ui.text_edit.is_some(), "the edit remains open");
    crate::type_tool::commit(&mut app);
    let history = &app.session.active().unwrap().history;
    assert_eq!(history.entries().len(), before + 1);
    assert_eq!(history.undo_label(), Some("Edit Type Layer"));
    assert!(app.session.undo());
    assert!(!warp(&app));
}

#[test]
fn cancelling_an_edit_drops_the_warp_and_adding_it_outside_an_edit_keeps_its_name() {
    let mut app = app();
    let ctx = app.ctx().clone();
    crate::type_tool::edit_active(&mut app, &ctx).unwrap();
    let before = app.session.active().unwrap().history.entries().len();
    confirm_warp(&mut app);
    crate::type_tool::cancel(&mut app);
    assert!(!warp(&app));
    assert_eq!(app.session.active().unwrap().history.entries().len(), before);
    confirm_warp(&mut app);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Warp Text"));
}
