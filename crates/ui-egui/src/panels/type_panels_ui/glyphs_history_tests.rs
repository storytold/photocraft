//! #30295: a glyph inserted during a text edit is part of the edit's one state, Edit Type Layer,
//! as in the reference application.

use super::insert;
use crate::{PhotocraftApp, Services};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

fn app_with_type() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.ui.tool = crate::state::Tool::Type;
    app.sync_views();
    let layer = app.run("type.create", json!({"x": 20, "y": 80, "text": "Hello", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    (app, layer)
}

/// Starts a text edit with the caret at the end, as a click into the text does.
fn start_edit(app: &mut PhotocraftApp, layer: u64) {
    app.run("layer.select", json!({"layer": layer, "mode": "replace"})).unwrap();
    let ctx = crate::canvas::testing::ctx(app);
    crate::type_tool::edit_active(app, &ctx).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("the edit starts");
    ed.caret = 5;
    ed.anchor = 5;
}

fn type_x(app: &mut PhotocraftApp) {
    let ed = app.ui.text_edit.clone().expect("the edit is running");
    let at = ed.caret;
    app.run("type.edit", json!({"layer": ed.layer, "replace": {"start": at, "end": at, "text": "x"}, "coalesce": ed.session})).unwrap();
    let e = app.ui.text_edit.as_mut().unwrap();
    e.caret = at + 1;
    e.anchor = at + 1;
}

fn entries(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

fn text(app: &PhotocraftApp, layer: u64) -> String {
    match &app.session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        other => panic!("not type: {other:?}"),
    }
}

#[test]
fn glyphs_in_one_edit_are_one_edit_type_layer_state() {
    let (mut app, layer) = app_with_type();
    let before = entries(&app).len();
    start_edit(&mut app, layer);
    for g in ["→", "€", "©", "™", "§"] {
        assert!(insert(&mut app, g));
    }
    crate::type_tool::commit(&mut app);
    assert_eq!(text(&app, layer), "Hello→€©™§");
    assert_eq!(entries(&app)[before..], ["Edit Type Layer"]);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(text(&app, layer), "Hello", "one Undo removes all of them");
}

#[test]
fn a_glyph_and_typing_in_one_edit_are_one_state() {
    for glyph_first in [true, false] {
        let (mut app, layer) = app_with_type();
        let before = entries(&app).len();
        start_edit(&mut app, layer);
        if glyph_first {
            assert!(insert(&mut app, "→"));
            type_x(&mut app);
        } else {
            type_x(&mut app);
            assert!(insert(&mut app, "→"));
        }
        crate::type_tool::commit(&mut app);
        assert_eq!(entries(&app)[before..], ["Edit Type Layer"], "glyph first: {glyph_first}");
        app.run("edit.undo", json!({})).unwrap();
        assert_eq!(text(&app, layer), "Hello", "glyph first: {glyph_first}");
    }
}

/// Not measured: the command with no edit running keeps today's name. The panel inserts only during an edit (#30282).
#[test]
fn the_command_without_an_edit_keeps_insert_glyph() {
    let (mut app, layer) = app_with_type();
    let before = entries(&app).len();
    app.run("type.insertText", json!({"text": "→"})).unwrap();
    assert_eq!(text(&app, layer), "Hello→");
    assert_eq!(entries(&app)[before..], ["Insert Glyph"]);
}
