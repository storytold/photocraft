//! #13355: the Triangle tool's options-bar Radius (the framework's, since craft-libs#2165) is the Triangle's own:
//! it rounds the next triangle drawn and leaves the Rectangle's radius alone.

use egui::Key;
use photocraft_doc::LiveShape;

use super::testing::{bar, drag, enter, live, new_app, shown};
use crate::state::Tool;

#[test]
fn the_triangle_radius_rounds_the_next_triangle_and_leaves_the_rectangle_radius() {
    let mut h = bar(new_app(Tool::Triangle));
    let rectangle_radius = h.state().ui.tool_options.corner_radius;
    enter(&mut h, "Radius", "20", Key::Tab);
    assert_eq!(shown(&h, "Radius"), "20", "the field shows the Triangle's own radius");
    let o = &h.state().ui.tool_options;
    assert!(o.triangle_corner_radius > 0.0, "the Triangle keeps the typed radius");
    assert_eq!(o.corner_radius, rectangle_radius, "the Rectangle's radius is not the Triangle's");

    drag(h.state_mut(), [400.0, 300.0], [600.0, 400.0]);
    let LiveShape::Triangle { corner_radius, .. } = live(h.state()) else { panic!("the drag made no live triangle") };
    assert!(corner_radius > 0.0, "the next triangle is rounded");
}
