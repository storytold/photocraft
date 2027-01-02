use photocraft_geom::Rect;
use serde_json::json;

use super::move_hover_auto_select_off_tests::{app, paint};

/// Red, Blue and Green (top) overlap; at (130, 130) Green is the topmost layer.
#[test]
fn rollover_skips_the_active_layer_and_outlines_others() {
    let mut app = app();
    let red = paint(&mut app, Rect::new(60, 60, 140, 140));
    let blue = paint(&mut app, Rect::new(90, 90, 170, 170));
    let green_bounds = Rect::new(120, 120, 200, 200);
    let green = paint(&mut app, green_bounds);

    // Green active, Green on top under the pointer: no outline.
    app.run("layer.select", json!({"layer": green.0})).unwrap();
    assert_eq!(super::target(&mut app, Some([130.0, 130.0]), false, false), None);
    assert_eq!(app.canvas_hover_layer, None);

    // Blue active, Green on top: Green is outlined as usual, also from the cached hit.
    app.run("layer.select", json!({"layer": blue.0})).unwrap();
    assert_eq!(super::target(&mut app, Some([130.0, 130.0]), false, false), Some(green_bounds));
    assert_eq!(app.canvas_hover_layer, Some(green));

    // Blue active and topmost where Green doesn't reach: no outline; Red elsewhere still is.
    assert_eq!(super::target(&mut app, Some([100.0, 100.0]), false, false), None);
    assert_eq!(app.canvas_hover_layer, None);
    assert!(super::target(&mut app, Some([70.0, 70.0]), false, false).is_some());
    assert_eq!(app.canvas_hover_layer, Some(red));
}
