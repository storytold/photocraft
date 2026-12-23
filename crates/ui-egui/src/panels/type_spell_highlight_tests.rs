//! #14188: while Check Spelling shows a word, that word is a text selection in its layer on the canvas: the layer is
//! in type-edit state with the word selected, a word in another layer moves the edit there, and Done ends it with the
//! layer selection the run opened with. Showing words adds no history state. The dialog is the hosted one, driven
//! through its buttons.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use serde_json::json;

use craft::ui::dialog::StackDialog as _;

use super::*;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// "Teh cat" on the bottom type layer and "brwn dog" on the top one; the bottom one is active, the Move tool in hand.
fn two_layers() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "Teh cat"})).unwrap();
    let bottom = app.session.active().unwrap().active_layer.unwrap();
    app.run("type.create", json!({"x": 10, "y": 100, "text": "brwn dog"})).unwrap();
    let top = app.session.active().unwrap().active_layer.unwrap();
    app.session.select_layer(bottom).unwrap();
    app.ui.tool = Tool::Move;
    app.sync_views();
    (app, bottom, top)
}

/// The dialog host of `app`, with Edit > Check Spelling... opened as the menu does (Check All Layers on).
fn open(mut app: Box<PhotocraftApp>) -> H {
    super::super::menu(&mut app, "edit.checkSpelling", &json!({"allLayers": true})).unwrap().unwrap();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1000.0, 700.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(3);
    h
}

fn press(h: &mut H, button: &str) {
    h.get_by_label(button).click();
    h.run_steps(3);
}

/// Change To set to `to`, then Change.
fn change(h: &mut H, to: &str) {
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.get::<CheckSpellingDialog>().expect("the dialog").id();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "changeTo", json!(to)).unwrap();
    h.run_steps(1);
    press(h, "Change");
}

/// The type edit on the canvas: its layer and its selected characters.
fn selected(app: &PhotocraftApp) -> Option<(LayerId, std::ops::Range<usize>)> {
    app.ui.text_edit.as_ref().map(|ed| (LayerId(ed.layer), ed.caret.min(ed.anchor)..ed.caret.max(ed.anchor)))
}

fn rows(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

#[test]
fn the_shown_word_is_selected_in_its_layer_and_follows_the_dialog() {
    let (app, bottom, top) = two_layers();
    let before = rows(&app);
    let mut h = open(app);
    assert_eq!(selected(h.state()), Some((bottom, 0..3)), "\"Teh\" is selected in the bottom layer");
    assert!(h.state().ui.tool.is_type(), "the layer is in type-edit state");

    press(&mut h, "Ignore");
    assert_eq!(selected(h.state()), Some((top, 0..4)), "the highlight moved to \"brwn\" in the top layer");
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(top), "the edited layer is the active one");

    press(&mut h, "Done");
    let app = h.state();
    assert!(app.ui.type_panels.spell.is_none());
    assert_eq!(selected(app), None, "Done ends the highlight");
    assert_eq!(app.ui.tool, Tool::Move, "and gives the tool back");
    let st = app.session.active().unwrap();
    assert_eq!((st.active_layer, st.selected_layers.clone()), (Some(bottom), vec![bottom]), "the active layer is the one the run opened on");
    assert_eq!(rows(app), before, "showing words adds no history state");
}

#[test]
fn a_change_moves_the_highlight_to_the_next_word_and_adds_only_its_own_state() {
    let (app, bottom, top) = two_layers();
    let before = rows(&app);
    let mut h = open(app);
    change(&mut h, "The");
    assert_eq!(text_of(h.state(), bottom.0), "The cat", "Change replaced \"Teh\"");
    assert_eq!(selected(h.state()), Some((top, 0..4)), "the next word is selected");
    press(&mut h, "Done");
    let app = h.state();
    assert_eq!(selected(app), None);
    assert_eq!(rows(app).len(), before.len() + 1, "only the correction's state: {:?}", rows(app));
    assert_eq!(app.session.active().unwrap().active_layer, Some(bottom));
}
