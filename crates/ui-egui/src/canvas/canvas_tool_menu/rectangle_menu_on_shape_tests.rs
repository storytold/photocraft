//! #27746: with a rectangle shape layer active, a right-click with the Rectangle tool inside another
//! shape, or on one of the active rectangle's corner radius widgets, opens the menu that empty
//! canvas opens.

use craft::draw::geometry::ShapeGeometry;
use craft::draw::ui::VectorMode;
use craft::draw::ui::corner::CornerWidgets;
use egui_kittest::Harness;
use serde_json::json;

use super::line_menu_tests::{greyed, shown};
use super::rectangle_menu_tests::{EMPTY, INSIDE, entries_at, opens_nothing, shape_layer, with_tool};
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

#[test]
fn a_hidden_or_locked_active_rectangle_keeps_the_menu_rule() {
    for (command, params) in [("layer.hideLayers", json!({})), ("layer.lockLayers", json!({"all": true}))] {
        let mut h = two_rectangles();
        h.state_mut().run(command, params).unwrap();
        h.run_steps(2);
        opens_nothing(&mut h, [155.0, 155.0], command);
        let widget = 130.0 + CornerWidgets::INSET / h.state().point_zoom();
        entries_at(&mut h, Tool::Rectangle, [widget, widget]);
    }
}

/// An unfilled five-sided polygon from (40, 40) to (120, 120), and the active rectangle from
/// (130, 130) to (180, 180), both selected in a 200 × 200 document.
fn polygon_and_active_rectangle() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let mut app = with_tool(app, Tool::Rectangle, VectorMode::Shape);
    app.ui.tool_options.shape_fill = false;
    app.ui.tool_options.stroke_width = 2.0;
    let rect = craft::behavior::kurbo::Rect::new(40.0, 40.0, 120.0, 120.0);
    let polygon = ShapeGeometry::Polygon { rect, sides: 5, star_ratio: 1.0 };
    crate::vector_ui::create_geometry(&mut app, &polygon, crate::vector_ui::kind_of(Tool::Polygon), None).unwrap();
    let below = app.session.active().unwrap().active_layer.unwrap();
    let rect = craft::behavior::kurbo::Rect::new(130.0, 130.0, 180.0, 180.0);
    let shape = ShapeGeometry::Rect { rect, radii: [0.0; 4] };
    crate::vector_ui::create_geometry(&mut app, &shape, crate::vector_ui::kind_of(Tool::Rectangle), None).unwrap();
    let active = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.select", json!({"layer": below.0})).unwrap();
    app.run("layer.select", json!({"layer": active.0, "mode": "toggle"})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!((st.active_layer, st.selected_layers().len()), (Some(active), 2), "both shapes selected, the rectangle active");
    harness(app)
}

#[test]
fn on_another_selected_layers_widget_off_every_shape_opens_nothing() {
    let mut h = polygon_and_active_rectangle();
    let targets = crate::shape_controls::corner_targets(h.state());
    assert_eq!(targets.iter().map(|t| t.corners.len()).collect::<Vec<_>>(), [4, 1], "the rectangle's four widgets and the polygon's one");
    // The polygon's widget, below its top vertex; its stroke is not there.
    let widget = [80.0, 60.0];
    let st = h.state().session.active().unwrap();
    assert!(crate::vector_ui::pick_shape_at(&st.doc, widget, crate::path_components::press_tolerance(h.state())).is_none());
    opens_nothing(&mut h, [widget[0] as f32, widget[1] as f32], "on the other layer's widget");
    entries_at(&mut h, Tool::Rectangle, EMPTY);
}

/// A rectangle at (30, 30), `w` × `h` screen points at the view's zoom and a 2:1 pixel aspect, active in a
/// 200 × 200 document, and its top-left widget's document point.
fn anamorphic_rectangle(w: f64, h: f64) -> (Harness<'static, Box<PhotocraftApp>>, [f64; 2]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let mut app = with_tool(app, Tool::Rectangle, VectorMode::Shape);
    app.ui.view.pixel_aspect = "anamorphic2To1".into();
    app.ui.view.pixel_aspect_correction = true;
    assert_eq!(app.ui.view.display_aspect(), 2.0, "document pixels show twice as wide");
    let mut harness = harness(app);
    let zoom = f64::from(harness.state().point_zoom());
    // `w` and `h` are on-screen points at aspect 1: the rectangle is `w` wide in document units at that scale.
    let rect = craft::behavior::kurbo::Rect::new(30.0, 30.0, 30.0 + w / zoom, 30.0 + h / zoom);
    let shape = ShapeGeometry::Rect { rect, radii: [0.0; 4] };
    crate::vector_ui::create_geometry(harness.state_mut(), &shape, crate::vector_ui::kind_of(Tool::Rectangle), None).unwrap();
    harness.run_steps(2);
    let inset = f64::from(CornerWidgets::INSET) / zoom;
    (harness, [30.0 + inset, 30.0 + inset])
}

#[test]
fn a_side_that_shows_its_widgets_only_with_the_pixel_aspect_opens_the_menu_on_them() {
    // 20 points wide at square pixels, 40 on the screen at 2:1: the widgets show.
    let (mut h, widget) = anamorphic_rectangle(20.0, 80.0);
    entries_at(&mut h, Tool::Rectangle, [widget[0] as f32, widget[1] as f32]);
}

#[test]
fn a_point_within_reach_in_document_units_but_beyond_it_on_the_screen_opens_nothing() {
    let (mut h, widget) = anamorphic_rectangle(60.0, 60.0);
    // Along x, 0.75 of the reach in document units is 1.5 times the reach on the screen.
    let reach = h.state().tool_reach();
    opens_nothing(&mut h, [(widget[0] + 0.75 * reach) as f32, widget[1] as f32], "beside the widget, inside the rectangle");
    entries_at(&mut h, Tool::Rectangle, [widget[0] as f32, widget[1] as f32]);
}

/// Two views of the document side by side: the front one so small that the active rectangle shows no widgets, the
/// other one at 200 %. A right-click on the other view goes by what that view shows.
#[test]
fn in_another_view_the_widgets_are_where_that_view_shows_them() {
    use crate::canvas::document_display::CanvasHost;
    use crate::canvas::document_windows::{front_key, view_mut, views_of};
    let mut h = two_rectangles();
    let ctx = h.ctx.clone();
    for command in ["window.arrange.newWindowForDocument", "window.arrange.tile"] {
        crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
        h.run_steps(4);
    }
    let front = front_key(h.state(), 0).unwrap();
    let other = views_of(h.state(), front.doc).into_iter().find(|key| *key != front).unwrap();
    for (key, zoom) in [(front, 0.5), (other, 2.0)] {
        let view = view_mut(h.state_mut(), key).unwrap();
        view.zoom = zoom;
        view.center = [100.0, 100.0];
        view.clear_pending();
    }
    h.run_steps(4);
    let canvas = CanvasHost { view: other.view, ..CanvasHost::main(0) }.canvas_id();
    let view = craft::ui::canvas::ToolHost::shown_space(&h.ctx, canvas).unwrap().view;
    let widget = 130.0 + f64::from(CornerWidgets::INSET) / view.zoom;
    for (at, opens) in [(widget, true), (155.0, false)] {
        let at = view.to_screen(craft::behavior::kurbo::Point::new(at, at));
        super::tests::right_click(&mut h, at, egui::Modifiers::NONE);
        assert_eq!(h.state().ui.canvas_tool_menu.is_some(), opens, "at {at:?}");
        h.state_mut().ui.canvas_tool_menu = None;
        h.run_steps(2);
    }
}
