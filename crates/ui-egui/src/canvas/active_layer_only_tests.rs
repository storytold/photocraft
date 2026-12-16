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
