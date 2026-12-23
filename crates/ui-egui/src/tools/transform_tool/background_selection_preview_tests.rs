use super::*;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A white 64 x 64 Background, its middle selected, with a red background colour.
fn app() -> PhotocraftApp {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.sync_views();
    app.session.execute("select.rect", json!({"x": 16, "y": 16, "width": 24, "height": 24})).unwrap();
    app.session.tools.background = RED;
    app
}

/// The Background's pixel in the document under the open box.
fn under(app: &PhotocraftApp, x: i32, y: i32) -> [f32; 4] {
    let surf = app.transform_preview.as_ref().unwrap().doc.layers[0].surface().unwrap();
    photocraft_raster::to_rgba(&surf.format(), &surf.pixel(x, y))
}

/// #28099: under the open box, the area a selected part of the Background leaves shows the background
/// colour, as the commit leaves it, also one picked while the box is open.
#[test]
fn the_box_over_a_background_selection_shows_the_background_colour_behind_it() {
    let mut app = app();
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    follow_edits(&mut app);
    assert_eq!(under(&app, 20, 20), RED);
    assert_eq!(under(&app, 4, 4), [1.0; 4], "the unselected part stays");
    let key = app.transform_preview.as_ref().unwrap().key();
    app.session.tools.background = BLUE;
    follow_edits(&mut app);
    assert_eq!(under(&app, 20, 20), BLUE, "the colour picked while the box is open");
    assert_eq!(under(&app, 4, 4), [1.0; 4], "the unselected part still stays");
    assert_ne!(app.transform_preview.as_ref().unwrap().key(), key, "the canvas draws it again");
}

/// The Background moved together with another layer.
#[test]
fn a_box_over_several_layers_shows_the_background_colour_behind_the_background() {
    let mut app = app();
    let background = app.session.active().unwrap().doc.layers[0].id;
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("edit.fill", json!({"contents": "color", "color": "#00ff00"})).unwrap();
    app.session.execute("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
    let ctx = app.ctx().clone();
    begin(&mut app, &ctx).unwrap();
    assert!(app.transform_preview.as_ref().unwrap().several.is_some());
    assert_eq!(under(&app, 20, 20), RED);
    app.session.tools.background = BLUE;
    follow_edits(&mut app);
    assert_eq!(under(&app, 20, 20), BLUE);
}
