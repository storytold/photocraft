use super::*;
use craft::behavior::geometry::quad::BoxState;
use craft::behavior::kurbo::Point;

const GREEN: [f32; 3] = [0.2, 0.6, 0.3];

/// A 64 x 48 green Background with an ellipse selected in it.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 48, "background": "backgroundColor", "backgroundColor": GREEN})).unwrap();
    app.sync_views();
    app.session.execute("select.rect", json!({"ellipse": true, "x": 8, "y": 8, "width": 40, "height": 24})).unwrap();
    app
}

fn pixel(app: &PhotocraftApp, x: i32, y: i32) -> [f32; 4] {
    let surf = app.transform_preview.as_ref().unwrap().doc.layers[0].surface().unwrap();
    photocraft_raster::to_rgba(&surf.format(), &surf.pixel(x, y))
}

/// #31861: the picture under the open box keeps its colours: no texel of the preview has any
/// opacity, and the document the canvas shows under it is the document's own pixels.
#[test]
fn the_picture_under_the_box_keeps_its_colours() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let before = pixel_in_document(&app, 28, 20);
    begin_selection(&mut app, &ctx).unwrap();
    let pv = app.transform_preview.as_ref().unwrap();
    let (raw, _) = pv.textures.level_image(0).unwrap();
    assert!(raw.pixels.iter().all(|p| p.a() == 0), "nothing is painted over the selection");
    assert_eq!(pixel(&app, 28, 20), before, "the picture inside the selection is untouched");
    assert_eq!(pixel(&app, 2, 2), before, "so is the rest");
}

fn pixel_in_document(app: &PhotocraftApp, x: i32, y: i32) -> [f32; 4] {
    let st = app.session.active().unwrap();
    let surf = st.doc.layers[0].surface().unwrap();
    photocraft_raster::to_rgba(&surf.format(), &surf.pixel(x, y))
}

/// #31861: the outline of a selection that is not a rectangle (its marching ants) is drawn through
/// the open box: `selection_map` is there, and it is the box's own map, so the outline follows a scale.
#[test]
fn the_outline_of_the_selection_follows_the_box() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let doc = app.session.active().unwrap().doc.id;
    assert!(super::draw::selection_map(&app, doc).is_none(), "no box open: the ants are where they are");
    begin_selection(&mut app, &ctx).unwrap();
    assert!(super::draw::selection_map(&app, doc).is_some(), "the ants go through the box");
    // Scale the box to twice its width about its top left corner; the homography the map is built from follows.
    let t = app.ui.transform.as_mut().unwrap();
    t.edit_box(|b| {
        let q = b.quad;
        let o = q[0];
        *b = BoxState::new(q.map(|p| Point::new(o.x + (p.x - o.x) * 2.0, p.y)), b.pivot);
    });
    let t = app.ui.transform.as_ref().unwrap();
    let h = t.session.homography().unwrap();
    let rect = t.session.rect();
    let right = h.apply_in_front(Point::new(rect.x1, rect.y0 + 12.0), rect).unwrap();
    assert!((right.x - (rect.x0 + (rect.x1 - rect.x0) * 2.0)).abs() < 1e-6, "the far edge of the outline moved to {right:?}");
}
