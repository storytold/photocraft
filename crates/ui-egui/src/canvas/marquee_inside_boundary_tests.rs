//! #18123: Marquee inside-selection hit is one document pixel right and down of the mask.

use craft::behavior::kurbo::Point;
use craft::imaging::ui::select::SelectionProbe;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::tools::selection::PcSelection;

#[test]
fn inside_selection_is_shifted_one_pixel_right_and_down() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    // Selected columns 450..749 and rows 250..449 (width/height exclusive of the far edge).
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("select.rect", json!({"x": 450, "y": 250, "width": 300, "height": 200})).unwrap();
    set_zoom(&mut app, 1.0);
    let probe = PcSelection::of(&app);

    let inside = |x: f64, y: f64| probe.inside_selection(Point::new(x, y));

    // First selected column/row: crosshair (not inside for the move cursor).
    assert!(!inside(450.5, 300.0), "column 450 stays the crosshair");
    assert!(!inside(500.0, 250.5), "row 250 stays the crosshair");

    // One pixel further in: move-selection cursor.
    assert!(inside(451.5, 300.0), "column 451 is inside");
    assert!(inside(500.0, 251.5), "row 251 is inside");

    // Last selected and one past it: still move; two past: crosshair.
    assert!(inside(749.5, 300.0), "last selected column is inside");
    assert!(inside(750.5, 300.0), "one past the selection is still inside");
    assert!(!inside(751.5, 300.0), "two past the selection is outside");
    assert!(inside(500.0, 449.5), "last selected row is inside");
    assert!(inside(500.0, 450.5), "one past the last row is still inside");
    assert!(!inside(500.0, 451.5), "two past the last row is outside");
}

/// The active view's zoom, `1.0` being 100%.
fn set_zoom(app: &mut PhotocraftApp, zoom: f32) {
    let i = app.session.active_index().unwrap();
    app.ui.views[i].zoom = zoom;
}

#[test]
fn other_zooms_and_shapes_keep_the_plain_hit() {
    let rect = json!({"x": 450, "y": 250, "width": 300, "height": 200});
    let ellipse = json!({"x": 450, "y": 250, "width": 300, "height": 200, "ellipse": true});
    let feathered = json!({"x": 450, "y": 250, "width": 300, "height": 200, "feather": 4});
    for (what, select, zoom) in [("200% rectangle", rect.clone(), 2.0), ("50% rectangle", rect, 0.5), ("ellipse", ellipse, 1.0), ("feathered", feathered, 1.0)]
    {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        app.run("select.rect", select).unwrap();
        set_zoom(&mut app, zoom);
        let probe = PcSelection::of(&app);
        let mask = app.session.active().unwrap().doc.selection.clone().unwrap();
        // Across the selection's left and top edges the hit reads the pixel under the pointer, unshifted.
        for at in [(446.5, 350.0), (449.5, 350.0), (450.5, 350.0), (451.5, 350.0), (600.0, 249.5), (600.0, 250.5), (600.0, 252.5)] {
            let mut v = [0.0f32];
            mask.read_pixel(at.0 as i32, at.1 as i32, &mut v);
            assert_eq!(probe.inside_selection(Point::new(at.0, at.1)), v[0] > 0.0, "{what} at {at:?}");
        }
    }
}
