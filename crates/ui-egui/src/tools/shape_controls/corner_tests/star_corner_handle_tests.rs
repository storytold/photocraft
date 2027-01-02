//! #16868: a star's on-canvas corner handle follows the radii the star is drawn with (`round_star`): it shows the
//! outer radius the star takes and reaches the whole edge less the inner arc, not half an edge.

use egui::Modifiers;
use photocraft_doc::vector::LiveShape;
use photocraft_doc::{LayerContent, LayerId};
use photocraft_vector::shapes;
use serde_json::json;

use super::super::corner_targets;
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;

/// A 600 × 500 document at 100 % with one live star: the box's ratio and radius make the outer radius the star draws
/// (`outer`, with `inner` taken first) more than half an edge allows.
fn star_app(outer: f64, inner: f64) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 600, "height": 500})).unwrap();
    app.sync_views();
    app.run(
        "shape.create",
        json!({"kind": "star", "rect": [200.0, 100.0, 203.002, 203.002], "sides": 5, "starRatio": 0.38, "cornerRadius": outer, "innerCornerRadius": inner}),
    )
    .unwrap();
    app.ui.tool = Tool::Star;
    app.run("view.actualPixels", json!({})).unwrap();
    testing::frame(&mut app);
    app
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn live_of(app: &PhotocraftApp) -> LiveShape {
    match &app.session.active().unwrap().doc.layer(active(app)).unwrap().content {
        LayerContent::Shape(sh) => sh.live.clone().expect("a live shape"),
        _ => panic!("a shape layer"),
    }
}

fn stored_outer(app: &PhotocraftApp) -> f64 {
    let LiveShape::Polygon { corner_radius, .. } = live_of(app) else { panic!("a live star") };
    corner_radius
}

/// The most and the shown radius of the outer points of the star as `round_star` draws it, for `inner`.
fn drawn(app: &PhotocraftApp, inner: f64) -> (f64, f64) {
    let LiveShape::Polygon { rect: [x, y, w, h], sides, star_ratio, corner_radius, fills_box, .. } = live_of(app) else { panic!("a live star") };
    let sharp = shapes::regular_polygon(x, y, w, h, sides, star_ratio, fills_box);
    (shapes::star_corner_radii(&sharp.subpaths[0], 1e12, inner).0, shapes::star_corner_radii(&sharp.subpaths[0], corner_radius, inner).0)
}

/// The first outer point's widget: the most its radius takes there, and where its arc's centre is.
fn first_handle(app: &PhotocraftApp) -> (f64, [f64; 2]) {
    let targets = corner_targets(app);
    assert_eq!(targets.len(), 1, "one live star selected");
    let c = &targets[0].corners[0];
    let (prev, vertex, next) = ([c.prev.x, c.prev.y], [c.vertex.x, c.vertex.y], [c.next.x, c.next.y]);
    let most = shapes::fillet(prev, vertex, next, 1e12).expect("a corner").radius;
    (most, shapes::fillet(prev, vertex, next, c.radius).expect("a rounded corner").centre)
}

fn drag_down(app: &mut PhotocraftApp, from: [f64; 2], by: f64) {
    testing::press(app, from, NONE);
    testing::move_to(app, [from[0], from[1] + by / 2.0], NONE);
    testing::move_to(app, [from[0], from[1] + by], NONE);
    testing::release(app, [from[0], from[1] + by], NONE);
}

#[test]
fn the_handle_shows_and_reaches_what_the_star_is_drawn_with() {
    let app = star_app(20.0, 0.0);
    let (most, shown) = drawn(&app, 0.0);
    assert!(shown > 15.0 && most > 20.0, "a radius above half an edge is drawn: {shown} of at most {most}");
    let targets = corner_targets(&app);
    assert_eq!(targets[0].corners.len(), 5, "one handle for each outer point");
    for c in &targets[0].corners {
        assert!((c.radius - shown).abs() < 1e-9, "the handle shows the drawn radius: {} against {shown}", c.radius);
    }
    let (reach, _) = first_handle(&app);
    assert!((reach - most).abs() < 1e-6, "the handle reaches the drawn most: {reach} against {most}");

    let with_inner = star_app(20.0, 5.0);
    let (most, _) = drawn(&with_inner, 5.0);
    assert!((first_handle(&with_inner).0 - most).abs() < 1e-6, "the inner arc takes its share of the edge first");
}

#[test]
fn touching_the_handle_does_not_shrink_the_radius_and_a_drag_still_moves_it() {
    let mut app = star_app(20.0, 0.0);
    let id = active(&app);
    let steps = |app: &PhotocraftApp| app.session.active().unwrap().history.entries().len();
    let (most, at) = first_handle(&app);
    let before = steps(&app);

    // A press and release in place is no edit.
    testing::press(&mut app, at, NONE);
    testing::release(&mut app, at, NONE);
    assert_eq!(stored_outer(&app), 20.0);
    assert_eq!(steps(&app), before, "no history step");

    // A small move outwards grows it, beyond what half an edge would allow.
    drag_down(&mut app, at, 4.0);
    let grown = stored_outer(&app);
    assert!(grown > 20.0 && grown <= most + 1e-6, "the radius grew within the most: {grown} of {most}");
    assert_eq!(steps(&app), before + 1);

    // A far drag stops at the most; a drag back shrinks it.
    let (_, at) = first_handle(&app);
    drag_down(&mut app, at, 300.0);
    assert!((stored_outer(&app) - most).abs() < 1e-6, "{} against {most}", stored_outer(&app));
    let (_, at) = first_handle(&app);
    drag_down(&mut app, at, -10.0);
    assert!(stored_outer(&app) < most, "a drag back shrinks the radius");
    assert_eq!(active(&app), id);
}
