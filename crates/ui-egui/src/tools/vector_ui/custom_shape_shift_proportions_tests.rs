//! #13464: ⇧ with the Custom Shape tool keeps the shape's own proportions, as large as fits in the dragged box and
//! anchored at the press corner (⌥: centred on the press point), as the reference application does, instead of fitting
//! the shape into a square. The drag's preview is the outline of the layer it makes, and the other Shape tools keep
//! their own ⇧ rule.

use egui::Modifiers;
use photocraft_doc::LayerContent;
use serde_json::json;

use super::super::{host, shapes};
use super::{chosen_aspect, proportional_box};
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use craft::behavior::kurbo::{Point, Rect};

/// A new 800 × 600 document with the Custom Shape tool and its default shape picked.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::CustomShape;
    app
}

/// Presses at `from` with `at_press` held and moves to `to` with `later` held.
fn drag_to(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], at_press: Modifiers, later: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, at_press);
    tool_event(app, ToolEvent::Move { x: (from[0] + to[0]) / 2.0, y: (from[1] + to[1]) / 2.0, pressure: 1.0 }, later);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, later);
}

/// [`drag_to`], then the release at `to`.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], at_press: Modifiers, later: Modifiers) {
    drag_to(app, from, to, at_press, later);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, later);
}

/// The active shape layer's outline.
fn outline(app: &PhotocraftApp) -> photocraft_doc::vector::Path {
    let st = app.session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Shape(s) => s.path.clone(),
        _ => panic!("a shape layer"),
    }
}

/// The active shape layer's outline box as [x, y, w, h].
fn bounds(app: &PhotocraftApp) -> [f64; 4] {
    let (x0, y0, x1, y1) = outline(app).control_bounds().expect("an outline");
    [x0, y0, x1 - x0, y1 - y0]
}

/// The default shape's width over height.
fn aspect(app: &PhotocraftApp) -> f64 {
    let a = chosen_aspect(app).expect("the default shape has a box");
    assert!((a - 1.0).abs() > 0.01, "the test needs a shape that is not square, got {a}");
    a
}

/// Whether box `got` is `want` within the pixel the drag's box is rounded to.
fn near(got: [f64; 4], want: [f64; 4]) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1.0)
}

/// A wide ⇧-drag keeps the drag's height and the shape's aspect, from the press corner.
#[test]
fn a_wide_shift_drag_keeps_the_height_and_the_shape_aspect() {
    let mut app = app();
    let a = aspect(&app);
    drag(&mut app, [400.0, 300.0], [600.0, 400.0], Modifiers::SHIFT, Modifiers::SHIFT);
    let got = bounds(&app);
    assert!(near(got, [400.0, 300.0, 100.0 * a, 100.0]), "got {got:?}, aspect {a}");
}

/// A tall ⇧-drag keeps the drag's width, from the press corner.
#[test]
fn a_tall_shift_drag_keeps_the_width() {
    let mut app = app();
    let a = aspect(&app);
    drag(&mut app, [400.0, 300.0], [450.0, 500.0], Modifiers::SHIFT, Modifiers::SHIFT);
    let got = bounds(&app);
    assert!(near(got, [400.0, 300.0, 50.0, 50.0 / a]), "got {got:?}, aspect {a}");
}

/// ⇧⌥ pressed after the start: proportional and centred on the press point.
#[test]
fn shift_alt_centres_the_proportional_shape_on_the_press() {
    let mut app = app();
    let a = aspect(&app);
    drag(&mut app, [400.0, 300.0], [600.0, 400.0], Modifiers::NONE, Modifiers::SHIFT | Modifiers::ALT);
    let got = bounds(&app);
    let (w, h) = (200.0 * a, 200.0);
    assert!(near(got, [400.0 - w / 2.0, 300.0 - h / 2.0, w, h]), "got {got:?}, aspect {a}");
}

/// An up-left ⇧-drag anchors the shape at the press corner too, which is its lower right.
#[test]
fn an_up_left_shift_drag_ends_at_the_press_corner() {
    let mut app = app();
    let a = aspect(&app);
    drag(&mut app, [600.0, 400.0], [400.0, 300.0], Modifiers::SHIFT, Modifiers::SHIFT);
    let got = bounds(&app);
    let w = 100.0 * a;
    assert!(near(got, [600.0 - w, 300.0, w, 100.0]), "got {got:?}, aspect {a}");
}

/// The box the drag shows is the box of the layer it makes, and ⇧ let go before the release gives the whole box back.
#[test]
fn the_preview_shows_the_shape_the_drag_makes() {
    let both = Modifiers::SHIFT | Modifiers::ALT;
    for (to, mods) in [([600.0, 400.0], Modifiers::SHIFT), ([450.0, 500.0], Modifiers::SHIFT), ([600.0, 400.0], both)] {
        let mut app = app();
        drag_to(&mut app, [400.0, 300.0], to, Modifiers::NONE, mods);
        let (kind, geometry) = host::shape_preview(&app).map(|(kind, geometry)| (kind, geometry.clone())).expect("a running drag");
        let preview = shapes::shape_preview(&app, kind, &geometry).expect("a preview");
        tool_event(&mut app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
        assert_eq!(preview.path, outline(&app), "preview of → {to:?} with {mods:?}");
    }
    let mut app = app();
    drag_to(&mut app, [400.0, 300.0], [600.0, 400.0], Modifiers::NONE, Modifiers::SHIFT);
    tool_event(&mut app, ToolEvent::Move { x: 600.0, y: 400.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 600.0, y: 400.0 }, Modifiers::NONE);
    assert!(near(bounds(&app), [400.0, 300.0, 200.0, 100.0]), "{:?}", bounds(&app));
}

/// The other Shape tools keep their own ⇧ rule: the chosen custom shape plays no part in it.
#[test]
fn other_shape_tools_keep_their_shift_rule() {
    for tool in [Tool::Rectangle, Tool::EllipseShape] {
        let mut app = app();
        app.ui.tool = tool;
        drag(&mut app, [400.0, 300.0], [600.0, 400.0], Modifiers::SHIFT, Modifiers::SHIFT);
        assert!(near(bounds(&app), [400.0, 300.0, 100.0, 100.0]), "{tool:?}: {:?}", bounds(&app));
    }
}

/// A very elongated shape keeps its whole-pixel size and the press corner: the commit's rounding of each side on its own
/// must not shrink it and centre it away from the press.
#[test]
fn an_elongated_shape_is_fitted_on_whole_pixels_from_the_press_corner() {
    let drawn = Rect::new(400.0, 300.0, 549.0, 500.0);
    let got = proportional_box(drawn, Point::new(549.0, 500.0), false, 100.0);
    assert_eq!([got.x0, got.y0], [400.0, 300.0]);
    assert!(got.width() <= drawn.width() && got.height() <= drawn.height());
    assert_eq!([got.width().fract(), got.height().round() - got.height()], [0.0, 0.0], "{got:?}");
    assert!((got.width() / got.height() - 100.0).abs() < 1e-9, "{got:?}");
}

/// The side the box anchors on is the one opposite the end the drag was drawn to, so a snapped end that crossed the
/// middle of a short drag keeps the box on the press side.
#[test]
fn the_box_anchors_opposite_the_snapped_end() {
    let drawn = Rect::new(100.0, 100.0, 110.0, 200.0);
    let got = proportional_box(drawn, Point::new(110.0, 200.0), false, 0.05);
    assert_eq!([got.x0, got.y0], [100.0, 100.0], "{got:?}");
}
