//! Star corner options, the measured shared-edge clamp, and native persistence (#16868).

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LiveShape, ShapeLayer};
use photocraft_format::{SaveOptions, load_from_bytes, save_to_bytes};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const OUTER: &str = "Outer Corner Radius";
const INNER: &str = "Inner Corner Radius";
const LINK: &str = "Link Star Corner Radii";

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.ui.tool = Tool::Star;
    app
}

fn bar() -> Harness<'static, Box<PhotocraftApp>> {
    let app = new_app();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1280.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn type_radius(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str, text: &str) {
    h.query_all_by_role(Role::SpinButton).find(|node| node.accesskit_node().label().as_deref() == Some(label)).expect(label).click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(3);
}

fn options(app: &PhotocraftApp) -> (f32, f32) {
    let o = &app.ui.tool_options;
    (o.star_outer_corner_radius, o.star_inner_corner_radius)
}

fn active_shape(app: &PhotocraftApp) -> &ShapeLayer {
    let doc = app.session.active().unwrap();
    match &doc.doc.layer(doc.active_layer.unwrap()).unwrap().content {
        LayerContent::Shape(shape) => shape,
        _ => panic!("a shape layer"),
    }
}

fn radii(shape: &ShapeLayer) -> (f64, f64) {
    match shape.live.as_ref().unwrap() {
        LiveShape::Polygon { corner_radius, inner_corner_radius, .. } => (*corner_radius, *inner_corner_radius),
        _ => panic!("a live star"),
    }
}

/// The radii the star is drawn with: the stored ones, each within what the star's edges allow.
fn effective(shape: &ShapeLayer) -> (f64, f64) {
    let LiveShape::Polygon { rect: [x, y, w, h], sides, star_ratio, corner_radius, inner_corner_radius, fills_box } = *shape.live.as_ref().unwrap() else {
        panic!("a live star")
    };
    let sharp = photocraft_vector::shapes::regular_polygon(x, y, w, h, sides, star_ratio, fills_box);
    photocraft_vector::shapes::star_corner_radii(&sharp.subpaths[0], corner_radius, inner_corner_radius)
}

#[test]
fn star_radius_options_link_only_on_edit_and_round_the_next_drag() {
    let mut h = bar();
    assert_eq!(options(h.state()), (0.0, 0.0));
    type_radius(&mut h, OUTER, "20");
    assert_eq!(options(h.state()), (20.0, 20.0));

    h.get_by_label(LINK).click();
    h.run_steps(3);
    type_radius(&mut h, INNER, "5");
    assert_eq!(options(h.state()), (20.0, 5.0));
    h.get_by_label(LINK).click();
    h.run_steps(3);
    assert_eq!(options(h.state()), (20.0, 5.0));
    type_radius(&mut h, INNER, "6");
    assert_eq!(options(h.state()), (6.0, 6.0));

    let outer = h.get_by_role_and_label(Role::SpinButton, OUTER).rect();
    let link = h.get_by_label(LINK).rect();
    let inner = h.get_by_role_and_label(Role::SpinButton, INNER).rect();
    let align = h.get_by_label("Align Edges");
    assert!(outer.right() <= link.left() && link.right() <= inner.left() && inner.right() <= align.rect().left());
    align.click();
    h.run_steps(3);
    assert!(!h.state().ui.tool_options.align_edges, "Align Edges still receives a pointer click after both fields");

    let app = h.state_mut();
    app.sync_views();
    let mods = Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: 300.0, y: 200.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: 400.0, y: 300.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: 500.0, y: 400.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: 500.0, y: 400.0 }, mods);
    let shape = active_shape(app);
    assert_eq!(radii(shape), (6.0, 6.0));
    assert_eq!(shape.path.subpaths[0].knots.len(), 20);
    assert!(matches!(shape.live, Some(LiveShape::Polygon { star_ratio: 0.5, .. })));
}

#[test]
fn star_radius_link_stays_off_after_resetting_another_tool_and_applying_a_preset() {
    let mut h = bar();
    type_radius(&mut h, OUTER, "20");
    h.get_by_label(LINK).click();
    h.run_steps(3);

    crate::tools::tool_reset::reset_options(&mut h.state_mut().ui.tool_options, Tool::Brush);
    type_radius(&mut h, INNER, "5");
    assert_eq!(options(h.state()), (20.0, 5.0));

    let app = h.state_mut();
    app.run("tool.presets.new", json!({"name": "Star test preset", "tool": Tool::Star.id(), "options": {"toolOptions": {"star_outer_corner_radius": 24.0}}}))
        .unwrap();
    crate::panels::preset_panels::select_tool_preset(app, "Star test preset");
    h.run_steps(3);
    assert_eq!(options(h.state()), (24.0, 5.0));

    type_radius(&mut h, INNER, "7");
    assert_eq!(options(h.state()), (24.0, 7.0));
}

#[test]
fn both_star_radius_fields_use_the_closest_value_alert() {
    let mut h = bar();
    type_radius(&mut h, INNER, "99999999");
    assert_eq!(options(h.state()), (150000.0, 150000.0));
    assert_eq!(crate::dialogs::alerts::alerts(h.state()).len(), 1);
    h.get_by_label("OK").click();
    h.run_steps(4);

    type_radius(&mut h, OUTER, "-5");
    assert_eq!(options(h.state()), (0.0, 0.0));
    assert_eq!(crate::dialogs::alerts::alerts(h.state()).len(), 1);
}

#[test]
fn star_radii_use_the_measured_whole_edge_with_inner_first() {
    let mut app = new_app();
    let cases = [
        (101.501, 38.570, 20.0, 0.0, 20.0, 0.0, 15),
        (101.501, 38.570, 20.0, 5.0, 20.0, 5.0, 20),
        (101.501, 38.570, 0.0, 10.0, 0.0, 10.0, 15),
        (101.501, 38.570, 1000.0, 0.0, 23.821, 0.0, 15),
        (201.501, 76.570, 1000.0, 0.0, 47.290, 0.0, 15),
        (101.501, 38.570, 1000.0, 5.0, 22.644, 5.0, 20),
        (101.501, 38.570, 0.0, 1000.0, 0.0, 101.197, 15),
        (101.501, 38.570, 20.0, 1000.0, 0.0, 101.197, 15),
    ];
    for (r, inner_r, outer, inner, expected_outer, expected_inner, anchors) in cases {
        app.run(
            "shape.create",
            json!({"kind": "star", "rect": [200.0, 100.0, r * 2.0, r * 2.0], "sides": 5, "starRatio": inner_r / r,
                "cornerRadius": outer, "innerCornerRadius": inner}),
        )
        .unwrap();
        let shape = active_shape(&app);
        assert_eq!(radii(shape), (outer, inner), "the requested radii are stored as asked");
        let (actual_outer, actual_inner) = effective(shape);
        assert!((actual_outer - expected_outer).abs() < 0.002, "outer {actual_outer}, expected {expected_outer}");
        assert!((actual_inner - expected_inner).abs() < 0.002, "inner {actual_inner}, expected {expected_inner}");
        assert_eq!(shape.path.subpaths[0].knots.len(), anchors, "requested {outer} / {inner}");
    }
}

#[test]
fn straight_inner_vertices_leave_outer_rounding_on_a_three_point_star() {
    let mut app = new_app();
    app.run(
        "shape.create",
        json!({"kind": "star", "rect": [0.0, 0.0, 200.0, 200.0], "sides": 3, "starRatio": 0.5,
            "cornerRadius": 20.0, "innerCornerRadius": 0.0}),
    )
    .unwrap();
    let shape = active_shape(&app);
    assert_eq!(radii(shape), (20.0, 0.0));
    assert_eq!(effective(shape), (20.0, 0.0));
    let knots = &shape.path.subpaths[0].knots;
    assert_eq!(knots.len(), 9);
    let sharp = photocraft_vector::shapes::polygon(0.0, 0.0, 200.0, 200.0, 3, 0.5);
    for (i, knot) in knots.iter().skip(2).step_by(3).enumerate() {
        assert_eq!(knot, &sharp.subpaths[0].knots[i * 2 + 1]);
    }

    let before = shape.path.clone();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.run("shape.edit", json!({"layer": layer.0, "innerCornerRadius": 20.0})).unwrap();
    let shape = active_shape(&app);
    assert_eq!(radii(shape), (20.0, 20.0), "the asked inner radius is kept");
    assert_eq!(effective(shape), (20.0, 0.0), "but straight inner vertices draw none");
    assert_eq!(shape.path, before);
}

#[test]
fn a_geometry_edit_does_not_shrink_the_stored_radii() {
    let mut app = new_app();
    app.run("shape.create", json!({"kind": "star", "rect": [0.0, 0.0, 200.0, 200.0], "sides": 5, "starRatio": 0.5, "cornerRadius": 20.0})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let original = active_shape(&app).path.clone();

    // Many points make the edges too short for the radius; going back gives the room again.
    app.run("shape.edit", json!({"layer": layer.0, "sides": 40})).unwrap();
    assert!(effective(active_shape(&app)).0 < 20.0, "the short edges cap what is drawn");
    assert_eq!(radii(active_shape(&app)), (20.0, 0.0));
    app.run("shape.edit", json!({"layer": layer.0, "sides": 5})).unwrap();
    assert_eq!(radii(active_shape(&app)), (20.0, 0.0));
    assert_eq!(active_shape(&app).path, original);

    // A ratio of 100 % is a polygon, which draws no inner radius; the ratio back gives the star its radii again.
    app.run("shape.edit", json!({"layer": layer.0, "innerCornerRadius": 10.0})).unwrap();
    app.run("shape.edit", json!({"layer": layer.0, "starRatio": 1.0})).unwrap();
    assert_eq!(radii(active_shape(&app)), (20.0, 10.0));
    app.run("shape.edit", json!({"layer": layer.0, "starRatio": 0.5})).unwrap();
    assert_eq!(radii(active_shape(&app)), (20.0, 10.0));
    app.run("shape.edit", json!({"layer": layer.0, "innerCornerRadius": 0.0})).unwrap();
    assert_eq!(active_shape(&app).path, original);

    // An inner radius that takes the whole edge leaves the outer none; lowering it gives the outer back.
    app.run("shape.edit", json!({"layer": layer.0, "innerCornerRadius": 1000.0})).unwrap();
    assert_eq!(effective(active_shape(&app)).0, 0.0);
    app.run("shape.edit", json!({"layer": layer.0, "innerCornerRadius": 0.0})).unwrap();
    assert_eq!(effective(active_shape(&app)), (20.0, 0.0));
    assert_eq!(active_shape(&app).path, original);
}

#[test]
fn star_radii_survive_an_outer_edit_scaling_and_native_reopen() {
    let old_live: LiveShape =
        serde_json::from_value(json!({"kind": "polygon", "rect": [150.0, 100.0, 200.0, 200.0], "sides": 5, "star_ratio": 0.5, "corner_radius": 8.0})).unwrap();
    assert!(matches!(old_live, LiveShape::Polygon { corner_radius: 8.0, inner_corner_radius: 0.0, .. }));

    let mut app = new_app();
    app.run("shape.create", json!({"kind": "star", "rect": [150.0, 100.0, 200.0, 200.0], "cornerRadius": 8.0, "innerCornerRadius": 4.0})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.run("shape.edit", json!({"layer": layer.0, "cornerRadius": 12.0})).unwrap();
    assert_eq!(radii(active_shape(&app)), (12.0, 4.0));

    app.run("shape.edit", json!({"layer": layer.0, "transform": [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]})).unwrap();
    let before = active_shape(&app);
    assert_eq!(radii(before), (24.0, 8.0));
    let bytes = save_to_bytes(&app.session.active().unwrap().doc, &SaveOptions::default()).unwrap();
    let doc = load_from_bytes(&bytes).unwrap();
    let LayerContent::Shape(reopened) = &doc.layer(layer).unwrap().content else { panic!("reopened shape layer") };
    assert_eq!(reopened.live, before.live);
    assert_eq!(reopened.path, before.path);
}

#[test]
fn reset_tool_resets_the_star_radii_only_on_the_star() {
    let mut o = crate::state::ToolOptions { star_outer_corner_radius: 12.0, star_inner_corner_radius: 4.0, ..Default::default() };
    for sibling in [Tool::Polygon, Tool::CustomShape, Tool::Triangle, Tool::EllipseShape, Tool::Rectangle, Tool::Line] {
        crate::tools::tool_reset::reset_options(&mut o, sibling);
        assert_eq!((o.star_outer_corner_radius, o.star_inner_corner_radius), (12.0, 4.0), "{sibling:?} keeps the Star's radii");
    }
    crate::tools::tool_reset::reset_options(&mut o, Tool::Star);
    assert_eq!((o.star_outer_corner_radius, o.star_inner_corner_radius), (0.0, 0.0));
}
