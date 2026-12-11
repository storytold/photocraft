//! Star corner options, the measured shared-edge clamp, and native persistence (#16868).

use craft::ui::runtime::inspect;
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

fn options_bar_probe() -> egui::Id {
    egui::Id::unique("photocraft.star_corner_radius_tests.options_bar_probe")
}

fn bar(record_hits: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let app = new_app();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1280.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app| {
            if record_hits {
                let _ = inspect::record(ui, options_bar_probe(), |ui| crate::panels::options_bar(app, ui));
            } else {
                crate::panels::options_bar(app, ui);
            }
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

// Private diagnostic for the existing pointer assertion. These are the framework's sensing
// bounds and clip, including targets under the actual kittest click in screen coordinates.
fn align_hit_probe(ctx: &egui::Context, align: &egui_kittest::Node<'_>) -> String {
    let bounds = align.rect();
    let center = bounds.center();
    let Some(record) = inspect::recorded(ctx, options_bar_probe()) else {
        return format!("Align AccessKit bounds {bounds:?}, click {center:?}: options bar record missing");
    };
    let (node, _) = align.accesskit_node().locate();
    let to_screen = ctx.layer_transform_to_global(record.layer).unwrap_or_default();
    let checkbox = record.elements.iter().find(|element| element.node().accesskit_id() == node);
    let hits = record
        .hits
        .iter()
        .filter_map(|hit| {
            let clipped = hit.clipped_rect().map(|rect| to_screen * rect);
            let belongs_to_align = checkbox.is_some_and(|element| element.id == hit.owner);
            if !belongs_to_align && !clipped.is_some_and(|rect| rect.contains(center)) {
                return None;
            }
            let target = record.elements.iter().find(|element| element.id == hit.owner && element.part == hit.part);
            let name = target.and_then(|element| element.facts.as_ref()?.name.as_deref());
            Some((name, hit.owner, hit.part, to_screen * hit.bounds, clipped))
        })
        .collect::<Vec<_>>();
    let neighbors = record
        .elements
        .iter()
        .filter_map(|element| {
            let name = element.facts.as_ref()?.name.as_deref()?;
            matches!(name, OUTER | INNER | LINK | "Path arrangement" | "Search for tools, help, and more").then(|| (name, to_screen * element.rect))
        })
        .collect::<Vec<_>>();
    let checkbox = checkbox.map(|element| (element.id, to_screen * element.rect));
    format!(
        "Align AccessKit bounds {bounds:?}, click {center:?}, checkbox {checkbox:?}, neighboring bounds {neighbors:?}, hit areas (name, owner, part, raw, clipped) {hits:?}"
    )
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

#[test]
fn star_radius_options_link_only_on_edit_and_round_the_next_drag() {
    let mut h = bar(true);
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
    let hit_probe = align_hit_probe(&h.ctx, &align);
    align.click();
    h.run_steps(3);
    assert!(!h.state().ui.tool_options.align_edges, "Align Edges still receives a pointer click after both fields: {hit_probe}");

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
    let mut h = bar(false);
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
    let mut h = bar(false);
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
        let (actual_outer, actual_inner) = radii(shape);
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
    assert_eq!(radii(shape), (20.0, 0.0));
    assert_eq!(shape.path, before);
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
