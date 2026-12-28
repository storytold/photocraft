//! View › Show Active Layer Only (#9705) on the canvas: the picture shows only the active layer and follows it to
//! another one, the display key moves with it so the canvas draws again, and the document keeps every layer shown.

use super::*;
use serde_json::json;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app
}

/// Each top-level layer of the canvas picture of document 0 and whether it is drawn.
fn drawn(app: &mut PhotocraftApp) -> Vec<(photocraft_doc::LayerId, bool)> {
    let (doc, _) = display_doc(app, 0);
    doc.layers.iter().map(|l| (l.id, l.visible)).collect()
}

/// The CPU canvas's display key of document 0 on the main display.
fn display_key(app: &PhotocraftApp) -> u64 {
    canvas_display(app, &app.session.documents()[0].doc, None).1
}

#[test]
fn the_canvas_shows_only_the_active_layer_and_follows_it() {
    let mut app = app();
    let (bg, top) = {
        let st = &app.session.documents()[0];
        (st.doc.layers[0].id, st.active_layer.unwrap())
    };
    let off = display_key(&app);
    let (plain, _) = display_doc(&mut app, 0);
    assert!(std::sync::Arc::ptr_eq(&plain, &app.session.documents()[0].doc), "off: the canvas shows the document itself");

    app.run("view.showActiveLayerOnly", json!({})).unwrap();
    assert_eq!(drawn(&mut app), vec![(bg, false), (top, true)], "only the active layer is drawn");
    let on_top = display_key(&app);
    assert_ne!(on_top, off, "turning the view on draws the canvas again");
    let (a, _) = display_doc(&mut app, 0);
    let (b, _) = display_doc(&mut app, 0);
    assert!(std::sync::Arc::ptr_eq(&a, &b), "the picture is built once per document and active layer");

    app.run("layer.select", json!({"layer": bg.0})).unwrap();
    assert_eq!(drawn(&mut app), vec![(bg, true), (top, false)], "the view follows the active layer");
    assert_ne!(display_key(&app), on_top, "another active layer draws the canvas again");
    assert!(app.session.documents()[0].doc.layers.iter().all(|l| l.visible), "the document keeps every layer shown");

    app.run("view.showActiveLayerOnly", json!({"on": false})).unwrap();
    assert_eq!(display_key(&app), off, "turning it off gives the plain display back");
    let (plain, _) = display_doc(&mut app, 0);
    assert!(std::sync::Arc::ptr_eq(&plain, &app.session.documents()[0].doc));
}

/// A gradient drawn on an empty active layer shows that layer under the gradient preview's own id: the view keeps
/// drawing it, alone, instead of the whole preview.
#[test]
fn a_gradient_preview_of_the_empty_active_layer_is_drawn_alone() {
    let mut app = app();
    let (bg, top) = {
        let st = &app.session.documents()[0];
        (st.doc.layers[0].id, st.active_layer.unwrap())
    };
    app.run("view.showActiveLayerOnly", json!({"on": true})).unwrap();
    let mut preview = (*app.session.documents()[0].doc).clone();
    preview.layer_mut(top).unwrap().id = crate::gradient_ui::PREVIEW_LAYER;
    let shown = super::display::active_only(&mut app, 0, std::sync::Arc::new(preview));
    assert!(shown.layer(crate::gradient_ui::PREVIEW_LAYER).is_some_and(|l| l.visible), "the gradient is drawn");
    assert!(shown.layer(bg).is_some_and(|l| !l.visible), "the layer beside it is not");
}

/// The view's canvas copies share the document's pixels: turning the view off or closing the document lets them go.
#[test]
fn the_canvas_copies_go_when_the_view_is_off_or_the_document_closes() {
    let mut app = app();
    app.run("view.showActiveLayerOnly", json!({"on": true})).unwrap();
    let _ = display_doc(&mut app, 0);
    assert!(!app.active_only_memo.is_empty());
    app.run("view.showActiveLayerOnly", json!({"on": false})).unwrap();
    assert!(app.active_only_memo.is_empty(), "turning the view off drops its copies");

    app.run("view.showActiveLayerOnly", json!({"on": true})).unwrap();
    let _ = display_doc(&mut app, 0);
    assert!(!app.active_only_memo.is_empty());
    app.run("file.close", json!({"save": false})).unwrap();
    assert!(app.active_only_memo.is_empty(), "closing the document drops its copies");
}

/// Making or releasing a clipping mask on the active layer changes what the view draws (its clipping base).
#[test]
fn making_or_releasing_a_clipping_mask_on_the_active_layer_draws_the_canvas_again() {
    let mut app = app();
    app.run("view.showActiveLayerOnly", json!({})).unwrap();
    let alone = display_key(&app);
    app.run("layer.createClippingMask", json!({})).unwrap();
    let clipped = display_key(&app);
    assert_ne!(clipped, alone, "the clipping base is drawn now");
    app.run("layer.releaseClippingMask", json!({})).unwrap();
    assert_eq!(display_key(&app), alone, "released, the base is hidden again");
}

/// Moving the active layer into a group (or an artboard) changes what the view draws beside it: the group that now holds
/// it, an artboard's background. The canvas draws again, not only the moved layer's damage.
#[test]
fn moving_the_active_layer_into_a_group_draws_the_canvas_again() {
    let mut app = app();
    let top = app.session.documents()[0].active_layer.unwrap();
    app.run("layer.new.group", json!({})).unwrap();
    let group = app.session.documents()[0].active_layer.unwrap();
    assert_ne!(group, top);
    app.run("layer.select", json!({"layer": top.0})).unwrap();
    app.run("view.showActiveLayerOnly", json!({"on": true})).unwrap();
    let outside = display_key(&app);
    app.run("layer.moveTo", json!({"layer": top.0, "target": group.0, "position": "into"})).unwrap();
    assert_eq!(app.session.documents()[0].active_layer, Some(top), "the moved layer stays active");
    assert_ne!(display_key(&app), outside, "the group holding the layer is drawn now");
}
