use super::*;

/// #28099: under the open box, the area a selected part of the Background leaves shows the background
/// colour, as the commit leaves it.
#[test]
fn the_box_over_a_background_selection_shows_the_background_colour_behind_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.sync_views();
    app.session.execute("select.rect", json!({"x": 16, "y": 16, "width": 24, "height": 24})).unwrap();
    app.session.tools.background = [1.0, 0.0, 0.0, 1.0];
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    let under = app.transform_preview.as_ref().unwrap().doc.clone();
    let surf = under.layers[0].surface().unwrap();
    let at = |x, y| photocraft_raster::to_rgba(&surf.format(), &surf.pixel(x, y));
    assert_eq!(at(20, 20), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(at(4, 4), [1.0; 4], "the unselected part stays");
}
