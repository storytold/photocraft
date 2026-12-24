//! #29669: with one type layer active and a pixel selection, Edit > Free Transform and every Edit > Transform entry,
//! Again included, are greyed, as in the reference, and Ctrl+T opens no box, adds no History step and leaves the
//! selection as it was. Without a selection, after Deselect too, they work as before, and other layer kinds with a
//! selection keep today's states.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::{PhotocraftApp, Services};

const TRANSFORMS: [&str; 13] = [
    "edit.freeTransform",
    "edit.transform.again",
    "edit.transform.scale",
    "edit.transform.rotate",
    "edit.transform.skew",
    "edit.transform.distort",
    "edit.transform.perspective",
    "edit.transform.warp",
    "edit.transform.rotate180",
    "edit.transform.rotate90Cw",
    "edit.transform.rotate90Ccw",
    "edit.transform.flipHorizontal",
    "edit.transform.flipVertical",
];

/// The transforms that work on editable type without a selection (Again once a transform has run).
const TYPE_TRANSFORMS: [&str; 10] = [
    "edit.freeTransform",
    "edit.transform.again",
    "edit.transform.scale",
    "edit.transform.rotate",
    "edit.transform.skew",
    "edit.transform.rotate180",
    "edit.transform.rotate90Cw",
    "edit.transform.rotate90Ccw",
    "edit.transform.flipHorizontal",
    "edit.transform.flipVertical",
];

/// A 200 × 120 document with a type layer active that a Free Transform has already moved, so Transform Again has a
/// transform to repeat.
fn type_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    app.run("type.create", json!({"x": 20, "y": 60, "text": "Hello", "size": 36})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    if let Some(t) = app.ui.transform.as_mut() {
        t.edit_box(|b| b.quad = b.quad.map(|q| (q.x + 10.0, q.y).into()));
    }
    crate::transform_tool::commit(&mut app);
    assert!(app.ui.transform.is_none(), "the move is committed");
    app
}

fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::row(&rows, id).unwrap_or_else(|| panic!("missing menu item {id}")).enabled
}

#[test]
fn type_with_a_selection_greys_free_transform_and_every_transform_entry() {
    let mut app = type_app();
    for id in TYPE_TRANSFORMS {
        assert!(enabled(&app, id), "{id} is enabled on type without a selection");
    }
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 80, "height": 60})).unwrap();
    for id in TRANSFORMS {
        assert!(!enabled(&app, id), "{id} is greyed on type with a selection");
    }
    app.run("select.deselect", json!({})).unwrap();
    for id in TYPE_TRANSFORMS {
        assert!(enabled(&app, id), "{id} is enabled again after Deselect");
    }
}

#[test]
fn the_shortcut_opens_no_box_on_type_with_a_selection() {
    let mut app = type_app();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 80, "height": 60})).unwrap();
    let mut harness = app_harness(app);
    let state = harness.state().session.active().unwrap();
    let (selection, history_len) = (state.doc.selection.clone(), state.history.entries().len());
    tap(&mut harness, Key::T, Modifiers::COMMAND);
    assert!(harness.state().ui.transform.is_none(), "no box");
    let state = harness.state().session.active().unwrap();
    assert_eq!(state.doc.selection, selection, "the selection is as it was");
    assert_eq!(state.history.entries().len(), history_len, "no History step");
}

#[test]
fn a_pixel_layer_with_a_selection_keeps_free_transform() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 120, "height": 100})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 60, "height": 50})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    for id in ["edit.freeTransform", "edit.transform.scale", "edit.transform.rotate180", "edit.transform.distort"] {
        assert!(enabled(&app, id), "{id} stays enabled on pixels with a selection");
    }
}
