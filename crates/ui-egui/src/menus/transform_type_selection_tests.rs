//! #29669: with one point type layer active and a pixel selection in an RGB 8-bit document, Edit > Free Transform and
//! every Edit > Transform entry, Again included, are greyed, as in the reference, and Ctrl+T opens no box, adds no
//! History step and leaves the selection as it was. Without a selection, after Deselect too, they work as before, and
//! other layer kinds and the cases the reference was not measured on keep today's states.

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

/// Only the type itself is greyed: with its vector mask targeted, Flip still turns the mask's path and leaves the text.
#[test]
fn a_targeted_vector_mask_of_type_still_flips_with_a_selection() {
    let mut app = type_app();
    app.run("path.set", json!({"path": {"subpaths": [{"knots": [[12, 12], [60, 12], [12, 80]]}]}})).unwrap();
    app.run("layer.vectorMask.currentPath", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 80, "height": 60})).unwrap();
    app.ui.vector_mask_target = true;
    assert!(app.vector_mask_targeted());
    let layer = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().clone()
    };
    let before = layer(&app);
    assert!(enabled(&app, "edit.transform.flipHorizontal"));
    app.run("edit.transform.flipHorizontal", json!({})).unwrap();
    let after = layer(&app);
    assert!(after.vector_mask != before.vector_mask, "the path turns");
    assert!(after.content == before.content, "the text stays");
    app.ui.vector_mask_target = false;
    assert!(!enabled(&app, "edit.transform.flipHorizontal"), "the type itself is greyed");
}

/// Paragraph type, another bit depth or colour mode, a group selected with its type, and a link to the Background were
/// not measured, so they keep Free Transform and Again.
#[test]
fn unmeasured_type_documents_and_selections_keep_the_transforms() {
    type Setup = fn(&mut PhotocraftApp);
    let cases: [(&str, Setup); 5] = [
        ("paragraph type layer", |app| {
            app.run("type.create", json!({"box": [20, 20, 120, 60], "text": "Hello", "size": 36})).unwrap();
        }),
        ("16-bit document", |app| {
            app.run("image.mode.bits16", json!({})).unwrap();
        }),
        ("Grayscale document", |app| {
            app.run("image.mode.grayscale", json!({})).unwrap();
        }),
        ("group selected with its type layer", |app| {
            let text = app.session.active().unwrap().active_layer.unwrap();
            app.run("layer.new.groupFromLayers", json!({})).unwrap();
            let group = app.session.active().unwrap().active_layer.unwrap();
            assert_ne!(group, text);
            app.run("layer.select", json!({"layer": group.0})).unwrap();
            app.run("layer.select", json!({"layer": text.0, "mode": "add"})).unwrap();
        }),
        ("link to the Background", |app| {
            let st = app.session.active().unwrap();
            let (text, background) = (st.active_layer.unwrap(), st.doc.layers[0].id);
            app.run("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
            app.run("layer.linkLayers", json!({"linked": true})).unwrap();
            app.run("layer.select", json!({"layer": text.0})).unwrap();
        }),
    ];
    for (case, setup) in cases {
        let mut app = type_app();
        setup(&mut app);
        app.run("select.rect", json!({"x": 10, "y": 10, "width": 80, "height": 60})).unwrap();
        let st = app.session.active().unwrap();
        let active = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
        assert!(matches!(active.content, photocraft_doc::LayerContent::Text(_)), "{case}: type is active");
        for id in ["edit.freeTransform", "edit.transform.again"] {
            assert!(enabled(&app, id), "{id} with a {case}");
        }
    }
}

/// A targeted layer mask, a path under the Path Selection tool and a linked layer keep Again along with Free Transform.
#[test]
fn a_targeted_mask_or_path_and_a_linked_type_layer_keep_the_transforms() {
    type Setup = fn(&mut PhotocraftApp);
    let cases: [(&str, Setup); 3] = [
        ("layer mask", |app| {
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
            app.ui.mask_target = true;
        }),
        ("path", |app| {
            app.run("path.set", json!({"path": {"subpaths": [{"knots": [[12, 12], [60, 12], [12, 80]]}]}})).unwrap();
            app.ui.tool = crate::state::Tool::PathSelection;
        }),
        ("linked layer", |app| {
            let text = app.session.active().unwrap().active_layer.unwrap();
            app.run("layer.new.layer", json!({})).unwrap();
            app.run("layer.select", json!({"layer": text.0, "mode": "add"})).unwrap();
            app.run("layer.linkLayers", json!({})).unwrap();
            app.run("layer.select", json!({"layer": text.0})).unwrap();
        }),
    ];
    for (case, setup) in cases {
        let mut app = type_app();
        setup(&mut app);
        app.run("select.rect", json!({"x": 10, "y": 10, "width": 80, "height": 60})).unwrap();
        for id in ["edit.freeTransform", "edit.transform.again"] {
            assert!(enabled(&app, id), "{id} with a {case}");
        }
    }
}
