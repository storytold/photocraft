//! #27746: with a rectangle shape layer active, a right-click with the Rectangle tool inside another
//! shape, or on one of the active rectangle's corner radius widgets, opens the menu that empty
//! canvas opens.

use craft::draw::geometry::ShapeGeometry;
use craft::draw::ui::corner::CornerWidgets;
use egui_kittest::Harness;

use super::line_menu_tests::{greyed, shown};
use super::rectangle_menu_tests::{EMPTY, INSIDE, entries_at, opens_nothing, shape_layer};
use super::tests::harness;
use crate::PhotocraftApp;
use crate::state::Tool;

/// A rectangle from (40, 40) to (120, 120), and the active one from (130, 130) to (180, 180).
fn two_rectangles() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = shape_layer(Tool::Rectangle);
    let below = app.session.active().unwrap().active_layer;
    let rect = craft::behavior::kurbo::Rect::new(130.0, 130.0, 180.0, 180.0);
    let shape = ShapeGeometry::Rect { rect, radii: [0.0; 4] };
    crate::vector_ui::create_geometry(&mut app, &shape, crate::vector_ui::kind_of(Tool::Rectangle), None).unwrap();
    assert_ne!(app.session.active().unwrap().active_layer, below, "a second shape layer is active");
    harness(app)
}

/// A right-click at `at` opens the menu empty canvas opens, and changes neither layer nor history.
fn check_opens_as_on_empty_canvas(at: impl Fn(&PhotocraftApp) -> [f32; 2]) {
    let mut h = two_rectangles();
    let empty = entries_at(&mut h, Tool::Rectangle, EMPTY);
    let mut h = two_rectangles();
    let st = h.state().session.active().unwrap();
    let before = (st.active_layer, st.revision, st.history.past_len());
    let doc = at(h.state());
    let entries = entries_at(&mut h, Tool::Rectangle, doc);
    assert_eq!(shown(&entries), shown(&empty));
    assert_eq!(greyed(&entries), greyed(&empty));
    let st = h.state().session.active().unwrap();
    assert_eq!((st.active_layer, st.revision, st.history.past_len()), before);
}

#[test]
fn inside_another_shape_the_menu_opens_for_the_active_layer() {
    check_opens_as_on_empty_canvas(|_| INSIDE);
}

#[test]
fn on_a_corner_radius_widget_of_the_active_rectangle_the_menu_opens() {
    check_opens_as_on_empty_canvas(|app| {
        let inset = CornerWidgets::INSET / app.point_zoom();
        [130.0 + inset, 130.0 + inset]
    });
}

#[test]
fn inside_the_active_rectangle_away_from_its_widgets_opens_nothing() {
    let mut h = two_rectangles();
    opens_nothing(&mut h, [155.0, 155.0], "inside the active rectangle");
}
