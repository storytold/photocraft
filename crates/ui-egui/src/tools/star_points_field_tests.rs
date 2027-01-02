//! #16867: the Star tool's number-of-points field sets the next star's points, whole numbers 3 to 20 (a value typed
//! past either end becomes the closest one with the reference's "An integer between 3 and 20 is required. Closest
//! value inserted." alert), 5 to start and after Reset Tool, and kept apart from the Polygon tool's sides.

use egui::Key;
use photocraft_doc::LiveShape;

use super::testing::{bar, drag, enter, live, new_app, pick, shown};
use crate::state::Tool;

const ALERT: &str = "An integer between 3 and 20 is required. Closest value inserted.";

#[test]
fn the_star_field_shows_and_sets_the_next_stars_points_apart_from_the_polygon_sides() {
    let mut h = bar(new_app(Tool::Star));
    let counts = |h: &super::testing::Bar| (h.state().ui.tool_options.star_points, h.state().ui.tool_options.polygon_sides);
    assert_eq!(enter(&mut h, "Sides", "8", Key::Tab), None);
    assert_eq!(counts(&h), (8, 5), "the star's points leave the sides");
    pick(&mut h, Tool::Polygon);
    assert_eq!(enter(&mut h, "Sides", "30", Key::Tab), None, "30 sides are in the Polygon tool's range");
    assert_eq!(counts(&h), (8, 30), "the sides leave the star's points");
    pick(&mut h, Tool::Star);
    assert_eq!(shown(&h, "Sides"), "8", "the star's points, not the polygon's sides");

    drag(h.state_mut(), [400.0, 300.0], [501.0, 401.0]);
    let star = live(h.state());
    assert!(matches!(star, LiveShape::Polygon { sides: 8, .. }), "an 8-point star, got {star:?}");
    let anchors: usize = photocraft_vector::shapes::live_path(&star).subpaths.iter().map(|s| s.knots.len()).sum();
    assert_eq!(anchors, 16, "8 points give 16 anchors");
}

#[test]
fn points_past_the_range_take_the_closest_value_with_the_3_to_20_alert() {
    let mut h = bar(new_app(Tool::Star));
    // 25 is past the star's range only, 2 and 1000 are also past the field's own 3 to 100.
    for (typed, kept, alert) in [("25", 20, Some(ALERT)), ("2", 3, Some(ALERT)), ("20", 20, None), ("3", 3, None), ("1000", 20, Some(ALERT))] {
        assert_eq!(enter(&mut h, "Sides", typed, Key::Tab).as_deref(), alert, "{typed}");
        assert_eq!(h.state().ui.tool_options.star_points, kept, "{typed}");
    }
}

#[test]
fn reset_tool_gives_5_points() {
    let mut o = crate::state::ToolOptions::default();
    assert_eq!(o.star_points, 5, "5 to start");
    o.star_points = 12;
    crate::tools::tool_reset::reset_options(&mut o, Tool::Star);
    assert_eq!(o.star_points, 5, "Reset Tool gives 5");
}

#[test]
fn an_arrow_step_past_20_stops_there_without_an_alert() {
    assert_eq!(super::star_points(21, 20, true), (Some(20), false), "a step from 20 stops at 20");
    assert_eq!(super::star_points(21, 8, true), (Some(20), true), "21 typed over 8 alerts");
    assert_eq!(super::star_points(40, 20, false), (None, false), "a running gesture past 20 keeps the points");
    assert_eq!(super::star_points(12, 5, true), (Some(12), false), "in range");
    assert_eq!(super::star_points(12, 5, false), (Some(12), false), "in range while the gesture runs");
}
