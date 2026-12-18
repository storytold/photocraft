//! #14181: in the hosted Check Spelling dialog, Change To holds the word itself when it has no suggestions and the
//! first suggestion otherwise, and typing replaces it at once for each word that comes up.

use craft::ui::dialog::StackDialog as _;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A type layer with a word that has no suggestions before one that has, and the dialog opened from the menu on it.
fn open() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 120, "background": "white"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "xjqvzkwp recieve"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.checkSpelling", json!({})).unwrap();
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1000.0, 700.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(3);
    h
}

fn change_to(h: &H) -> serde_json::Value {
    h.state().framework.dialogs.get::<CheckSpellingDialog>().expect("the dialog").json_fields().unwrap()["changeTo"].clone()
}

#[test]
fn change_to_holds_the_word_without_suggestions_and_typing_replaces_it() {
    let mut h = open();
    assert_eq!(change_to(&h), json!("xjqvzkwp"), "no suggestions: the word itself");
    h.get_by_label("Ignore").click();
    h.run_steps(3);
    let first = h.state().framework.dialogs.get::<CheckSpellingDialog>().unwrap().current().unwrap().suggestions.first().cloned();
    assert_eq!(change_to(&h), json!(first.expect("\"recieve\" has suggestions")), "the first suggestion, as before");
    h.event(egui::Event::Text("x".into()));
    h.run_steps(3);
    assert_eq!(change_to(&h), json!("x"), "Change To has the keyboard with its text selected");
}
