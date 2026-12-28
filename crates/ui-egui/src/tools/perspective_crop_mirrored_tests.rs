//! #12489: a Perspective Crop box flipped on one axis (⌥ dragging a corner past the opposite one
//! along x only) is wound counter-clockwise. It commits mirrored, each corner
//! mapped as it lies, as in the reference application: `image.perspectiveCrop`, which the tool sends
//! its corners to, takes them so. A box turned 180° commits upside down, and a self-crossing quad stays
//! invalid (`photocraft_algo` tests the other invalid ones).

use std::sync::Arc;

use serde_json::json;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const YELLOW: [f32; 4] = [1.0, 1.0, 0.0, 1.0];

/// A 160 x 100 document of red (top left), green (top right), blue (bottom left) and yellow (bottom right) quadrants.
fn session() -> photocraft_engine::Session {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 160, "height": 100})).unwrap();
    let surf = Arc::make_mut(session.active_mut().unwrap().doc_mut()).layers[0].surface_mut().unwrap();
    for (x, y, c) in [(0, 0, RED), (80, 0, GREEN), (0, 50, BLUE), (80, 50, YELLOW)] {
        surf.fill_rect(photocraft_geom::Rect::from_xywh(x, y, 80, 50), &c);
    }
    session
}

#[test]
fn the_command_maps_each_corner_as_it_lies() {
    let cases = [
        ("mirrored", [[100, 30], [60, 30], [60, 60], [100, 60]], [GREEN, RED, YELLOW, BLUE]),
        ("turned 180 degrees", [[100, 60], [60, 60], [60, 30], [100, 30]], [YELLOW, BLUE, GREEN, RED]),
    ];
    for (case, corners, colours) in cases {
        let mut session = session();
        session.execute("image.perspectiveCrop", json!({ "corners": corners })).unwrap();
        let doc = &session.active().unwrap().doc;
        assert_eq!((doc.size.width, doc.size.height), (40, 30), "{case}");
        let surf = doc.layers[0].surface().unwrap();
        assert_eq!([surf.rgba(3, 3), surf.rgba(36, 3), surf.rgba(3, 26), surf.rgba(36, 26)], colours, "{case}");
    }
    let crossed = json!({"corners": [[60, 30], [100, 30], [60, 60], [100, 60]]});
    assert!(session().execute("image.perspectiveCrop", crossed).is_err(), "a self-crossing quad is refused");
}
