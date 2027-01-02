//! #13469: Custom Shape path operations come from the press, geometry from the live modifiers.
//! The fixture is our own single rectangular contour, not the reference application's Tiger asset.
//! Proportional corner placement and History labels remain the separate #13464/#13461 work.

use egui::Modifiers;
use photocraft_doc::{
    LayerContent, LayerId, ShapeLayer,
    vector::{Path, PathOp, Subpath},
};

use super::*;
use crate::canvas::{ToolEvent, tool_event};

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "transparent"})).unwrap();
    let path = Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 58.0), (0.0, 58.0)])]);
    let preset = app.run("shape.presets.new", json!({"name": "Press contour", "path": photocraft_engine::vector_cmds::path_json(&path)})).unwrap();
    app.ui.presets_ui.custom_shape = preset["name"].as_str().unwrap().into();
    app.run("shape.create", json!({"kind": "rect", "rect": [399, 299, 201, 101], "fill": "#000000", "stroke": null, "useAlignedRendering": false})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
    // The rectangle's contextual task bar would sit over the lower canvas gestures below.
    app.ui.panels.context_task_bar = false;
    app.ui.tool = Tool::CustomShape;
    app.ui.tool_options.shape_mode = super::super::VectorMode::Shape;
    app.ui.tool_options.shape_path_op = "newLayer".into();
    app.ui.tool_options.shape_fill = true;
    app.ui.tool_options.stroke_width = 0.0;
    app.sync_views();
    app
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}
fn shape(app: &PhotocraftApp) -> &ShapeLayer {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("shape layer") };
    shape
}
fn count(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layer_count()
}
fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}
fn component_bounds(app: &PhotocraftApp) -> [f64; 4] {
    let path = Path::new(vec![shape(app).path.subpaths.last().unwrap().clone()]);
    let (a, b, c, d) = path.control_bounds().unwrap();
    [a, b, c, d]
}
fn near(got: [f64; 4], expected: [f64; 4]) {
    assert!(got.iter().zip(expected).all(|(a, b)| (a - b).abs() <= 1.0), "{got:?}, expected {expected:?} within the issue's 1px press offset");
}
fn covered(app: &mut PhotocraftApp, x: f64, y: f64) -> bool {
    app.session.execute("document.sampleColor", json!({"x":x,"y":y})).unwrap()[3].as_f64().unwrap() > 0.5
}
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], press: Modifiers, live: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, press);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, live);
    if !press.alt || custom_shape_press_target(app) {
        assert!(crate::canvas::testing::in_gesture(app), "the pointer drag reaches the canvas tool");
    }
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, live);
}
fn joined(app: &PhotocraftApp, target: LayerId, layers: usize, history: usize, op: PathOp) {
    assert_eq!(active(app), target);
    assert_eq!(count(app), layers, "the drag adds no layer");
    assert_eq!(past(app), history + 1, "one operation is one History step; #13461 owns its name");
    assert_eq!(shape(app).path.subpaths.len(), 2);
    assert_eq!(shape(app).path.subpaths.last().unwrap().op, op);
    assert!(app.ui.presets_ui.placed_custom_shape.is_none(), "joining does not give the existing layer a new placement box");
}

#[test]
fn shift_at_press_combines_a_proportional_component() {
    let mut app = app();
    app.ui.tool_options.shape_path_op = "subtract".into();
    let (target, layers, history) = (active(&app), count(&app), past(&app));
    drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::SHIFT, Modifiers::SHIFT);
    joined(&app, target, layers, history, PathOp::Combine);
    let [x0, y0, x1, y1] = component_bounds(&app);
    assert!(((y1 - y0) / (x1 - x0) - 0.58).abs() < 1e-5, "the preset keeps its defined proportions");
    // Corner anchoring of this proportional box is separately tracked by #13464 / #13604.
    assert!(covered(&mut app, 500.0, 500.0) && covered(&mut app, 575.0, 375.0));
}

/// #33426: Shift joins neither a hidden nor a fully locked shape layer; the drag makes a new layer.
#[test]
fn shift_at_press_makes_a_new_layer_over_a_locked_or_hidden_shape() {
    for (command, params, joins) in
        [("layer.lockLayers", json!({"all": true}), false), ("layer.hideLayers", json!({}), false), ("layer.lockLayers", json!({"position": true}), true)]
    {
        let mut app = app();
        app.run(command, params.clone()).unwrap();
        let (target, layers, history) = (active(&app), count(&app), past(&app));
        drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::SHIFT, Modifiers::SHIFT);
        if joins {
            joined(&app, target, layers, history, PathOp::Combine);
            continue;
        }
        assert_eq!((count(&app), past(&app)), (layers + 1, history + 1), "{command} {params}");
        let doc = &app.session.active().unwrap().doc;
        let LayerContent::Shape(old) = &doc.layer(target).unwrap().content else { panic!("shape layer") };
        assert_eq!(old.path.subpaths.len(), 1, "{command} leaves the old layer unchanged");
        assert_eq!(doc.path_of(active(&app)).unwrap()[0], doc.path_of(target).unwrap()[0] + 1, "the new layer is just above");
        assert!(doc.layer(active(&app)).unwrap().visible);
    }
}

#[test]
fn shift_uses_the_selected_single_contour_among_duplicate_names() {
    use crate::panels::preset_browser::{shape_keys, shape_ref};
    use photocraft_engine::presets::shapes::{CUSTOM_GROUP, all_groups};

    let mut app = app();
    let triangle = Subpath::polygon(&[(0.0, 0.0), (40.0, 0.0), (20.0, 30.0)]);
    let other = Subpath::polygon(&[(60.0, 0.0), (80.0, 0.0), (60.0, 20.0)]);
    for paths in [vec![triangle.clone(), other], vec![triangle]] {
        let path = photocraft_engine::vector_cmds::path_json(&Path::new(paths));
        app.run("path.set", json!({"name": "work", "path": path})).unwrap();
        app.run("edit.defineCustomShape", json!({"name": "Twin contour"})).unwrap();
    }
    let groups = all_groups(&app.session);
    let gi = groups.iter().position(|group| group.name == CUSTOM_GROUP).unwrap();
    let keys = &shape_keys(&groups, photocraft_engine::presets::shapes::has_custom_shapes(&app.session))[gi];
    let [compound, selected] = keys.as_slice() else { panic!("two same-named custom shapes") };
    assert_ne!(compound, selected);
    assert_eq!(shape_ref(selected, true), json!({"preset": "Twin contour", "group": CUSTOM_GROUP, "position": 1}));
    app.ui.presets_ui.custom_shape = selected.clone();

    let (target, layers, history) = (active(&app), count(&app), past(&app));
    drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::SHIFT, Modifiers::NONE);
    joined(&app, target, layers, history, PathOp::Combine);
    assert_eq!(shape(&app).path.subpaths.last().unwrap().knots.len(), 3, "the chosen triangle joined, not its compound twin");
}

#[test]
fn adding_a_component_does_not_submit_the_next_new_layers_stroke() {
    let mut app = app();
    let (target, layers, history) = (active(&app), count(&app), past(&app));
    let stroke = shape(&app).stroke.clone();
    app.ui.tool_options.stroke_width = 2_000_000.0;
    let geometry = ShapeGeometry::Custom { rect: Rect::new(450.0, 450.0, 550.0, 550.0), keep_proportions: false };
    finish_drag_pressed(&mut app, ShapeKind::Custom, &geometry, Mods::default(), Mods { shift: true, ..Mods::default() });
    joined(&app, target, layers, history, PathOp::Combine);
    assert_eq!(shape(&app).stroke, stroke, "the target's style is retained");
}

#[test]
fn alt_at_press_subtracts_from_the_centre_without_sampling() {
    let mut app = app();
    let (target, layers, history) = (active(&app), count(&app), past(&app));
    let foreground = app.session.tools.foreground;
    drag(&mut app, [450.0, 250.0], [550.0, 350.0], Modifiers::ALT, Modifiers::ALT);
    joined(&app, target, layers, history, PathOp::Subtract);
    near(component_bounds(&app), [349.0, 149.0, 550.0, 350.0]);
    assert_eq!(app.session.tools.foreground, foreground);
    assert!(!covered(&mut app, 450.0, 310.0) && covered(&mut app, 575.0, 375.0));
}

#[test]
fn shift_alt_at_press_intersects_a_proportional_centred_component() {
    let mut app = app();
    let (target, layers, history) = (active(&app), count(&app), past(&app));
    let mods = Modifiers { shift: true, alt: true, ..Modifiers::NONE };
    drag(&mut app, [450.0, 250.0], [550.0, 350.0], mods, mods);
    joined(&app, target, layers, history, PathOp::Intersect);
    near(component_bounds(&app), [349.0, 192.0, 550.0, 308.0]);
    assert!(covered(&mut app, 450.0, 303.0));
    assert!(!covered(&mut app, 575.0, 375.0) && !covered(&mut app, 450.0, 250.0), "only the overlap draws");
}

#[test]
fn modifiers_that_start_after_the_press_only_constrain_a_new_shape() {
    for live in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT, Modifiers { shift: true, alt: true, ..Modifiers::NONE }] {
        let mut app = app();
        let (target, layers, history) = (active(&app), count(&app), past(&app));
        drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::NONE, live);
        assert_eq!(count(&app), layers + 1);
        assert_eq!(past(&app), history + 1);
        assert_ne!(active(&app), target);
        assert_eq!(shape(&app).path.subpaths.len(), 1);
    }
}

#[test]
fn releasing_shift_keeps_the_press_operation_but_not_the_live_proportions() {
    let mut app = app();
    let (target, layers, history) = (active(&app), count(&app), past(&app));
    drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::SHIFT, Modifiers::NONE);
    joined(&app, target, layers, history, PathOp::Combine);
    near(component_bounds(&app), [450.0, 450.0, 550.0, 550.0]);
}

#[test]
fn the_next_plain_press_does_not_inherit_the_previous_operation() {
    let mut app = app();
    let layers = count(&app);
    drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::SHIFT, Modifiers::SHIFT);
    assert_eq!(count(&app), layers);
    drag(&mut app, [650.0, 450.0], [750.0, 550.0], Modifiers::NONE, Modifiers::NONE);
    assert_eq!(count(&app), layers + 1);
    assert_eq!(shape(&app).path.subpaths.len(), 1);
}

#[test]
fn a_pixel_target_keeps_shift_constraint_and_alt_color_sampling() {
    let mut shifted = app();
    shifted.run("layer.new.layer", json!({})).unwrap();
    let layers = count(&shifted);
    drag(&mut shifted, [450.0, 450.0], [550.0, 550.0], Modifiers::SHIFT, Modifiers::SHIFT);
    assert_eq!(count(&shifted), layers + 1);
    let [x0, y0, x1, y1] = component_bounds(&shifted);
    assert!(((y1 - y0) / (x1 - x0) - 0.58).abs() < 1e-5);

    let mut sampled = app();
    sampled.run("layer.new.layer", json!({})).unwrap();
    sampled.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    let (layers, history) = (count(&sampled), past(&sampled));
    drag(&mut sampled, [450.0, 250.0], [550.0, 350.0], Modifiers::ALT, Modifiers::ALT);
    assert_eq!(count(&sampled), layers);
    assert_eq!(past(&sampled), history);
    assert_eq!(sampled.session.tools.foreground.map(|c| (c * 255.0).round() as u8), [220, 30, 30, 255]);
}

#[test]
fn unmeasured_multiple_selection_keeps_new_layer_behavior() {
    let mut app = app();
    let first = active(&app);
    app.run("shape.create", json!({"kind":"rect","rect":[600,100,40,40]})).unwrap();
    app.run("layer.select", json!({"layer":first.0,"mode":"add"})).unwrap();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    let layers = count(&app);
    drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::SHIFT, Modifiers::SHIFT);
    assert_eq!(count(&app), layers + 1);
}

/// #13469: a shape with a hole joins as one piece, so its hole neither cuts nor adds to the layer under it.
#[test]
fn a_shape_with_a_hole_takes_the_press_operation_as_one_component() {
    let both = Modifiers { shift: true, alt: true, ..Modifiers::NONE };
    // Coverage of the rectangle outside the ring, of the ring's band and hole inside the
    // rectangle, and of the band below the rectangle.
    for (press, op, want) in [
        (Modifiers::SHIFT, PathOp::Combine, [true, true, true, true]),
        (Modifiers::ALT, PathOp::Subtract, [true, false, true, false]),
        (both, PathOp::Intersect, [false, true, false, false]),
    ] {
        let mut app = app();
        app.ui.presets_ui.custom_shape = "Ring".into();
        app.ui.tool_options.align_edges = true;
        let (target, layers, history) = (active(&app), count(&app), past(&app));
        drag(&mut app, [450.0, 330.0], [550.0, 430.0], press, Modifiers::NONE);
        assert_eq!((active(&app), count(&app), past(&app)), (target, layers, history + 1), "{op:?} edits the layer in one step");
        assert_eq!(shape(&app).path.subpaths[1].op, op);
        assert!(!shape(&app).use_aligned_rendering, "the layer keeps its own Align Edges");
        let got = [(420.0, 350.0), (459.0, 380.0), (500.0, 380.0), (500.0, 421.0)].map(|(x, y)| covered(&mut app, x, y));
        assert_eq!(got, want, "{op:?}");
    }
}

/// Makes `path` the chosen custom shape.
fn choose(app: &mut PhotocraftApp, name: &str, path: &Path) {
    app.run("shape.presets.new", json!({"name": name, "path": photocraft_engine::vector_cmds::path_json(path)})).unwrap();
    app.ui.presets_ui.custom_shape = name.into();
}

/// A press that is refused changes nothing.
fn refused(app: &mut PhotocraftApp, press: Modifiers) {
    let (layers, history, subpaths) = (count(app), past(app), shape(app).path.subpaths.len());
    drag(app, [450.0, 330.0], [550.0, 430.0], press, Modifiers::NONE);
    assert_eq!((count(app), past(app), shape(app).path.subpaths.len()), (layers, history, subpaths));
}

#[test]
fn a_shape_whose_first_part_is_joined_still_takes_the_press_operation() {
    let mut app = app();
    let square = |x: f64| Subpath::polygon(&[(x, 0.0), (x + 40.0, 0.0), (x + 40.0, 40.0), (x, 40.0)]);
    choose(&mut app, "Joined pair", &Path::new(vec![square(0.0).with_op(PathOp::Join), square(60.0)]));
    let (target, layers, history) = (active(&app), count(&app), past(&app));
    drag(&mut app, [450.0, 330.0], [550.0, 430.0], Modifiers::ALT, Modifiers::NONE);
    assert_eq!((active(&app), count(&app), past(&app)), (target, layers, history + 1));
    let ops: Vec<PathOp> = shape(&app).path.subpaths.iter().map(|s| s.op).collect();
    assert_eq!(ops[1..], [PathOp::Subtract, PathOp::Join], "both parts are one component that subtracts");
}

#[test]
fn an_inverted_shape_with_several_parts_is_refused_for_a_press_join() {
    let mut app = app();
    let outer = Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]);
    let hole = Subpath::polygon(&[(30.0, 30.0), (70.0, 30.0), (70.0, 70.0), (30.0, 70.0)]).with_op(PathOp::Subtract);
    choose(&mut app, "Inverted ring", &Path { inverted: true, ..Path::new(vec![outer, hole]) });
    refused(&mut app, Modifiers::ALT);
}

#[test]
fn a_thin_cut_apart_from_the_shape_is_refused_for_a_press_join() {
    let mut app = app();
    let body = Subpath::polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)]);
    // Under half coverage in every sampled pixel, but a long strip: the joined shape would fill it.
    let strip = Subpath::polygon(&[(299.0, 0.0), (300.0, 0.0), (300.0, 300.0), (299.0, 300.0)]).with_op(PathOp::Subtract);
    choose(&mut app, "Shape with a far cut", &Path::new(vec![body, strip]));
    refused(&mut app, Modifiers::ALT);
}

#[test]
fn modified_commands_other_tools_and_unmeasured_modes_keep_the_options_rule() {
    for mode in [super::super::VectorMode::Path, super::super::VectorMode::Pixels] {
        let mut plain = app();
        let mut pressed = app();
        for app in [&mut plain, &mut pressed] {
            app.ui.tool_options.shape_mode = mode;
        }
        let geometry = ShapeGeometry::Custom { rect: Rect::new(450.0, 450.0, 550.0, 550.0), keep_proportions: false };
        finish_drag(&mut plain, ShapeKind::Custom, &geometry, Mods::NONE);
        finish_drag_pressed(&mut pressed, ShapeKind::Custom, &geometry, Mods::NONE, Mods::SHIFT);
        assert_eq!(count(&plain), count(&pressed));
        assert_eq!(shape(&plain).path, shape(&pressed).path);
        assert_eq!(plain.session.active().unwrap().doc.work_path, pressed.session.active().unwrap().doc.work_path);
    }
    for press in [Mods { ctrl: true, shift: true, ..Mods::NONE }, Mods { cmd: true, alt: true, ..Mods::NONE }] {
        let mut app = app();
        app.ui.tool_options.shape_path_op = "subtract".into();
        let geometry = ShapeGeometry::Custom { rect: Rect::new(450.0, 450.0, 550.0, 550.0), keep_proportions: false };
        finish_drag_pressed(&mut app, ShapeKind::Custom, &geometry, Mods::NONE, press);
        assert_eq!(shape(&app).path.subpaths.last().unwrap().op, PathOp::Subtract);
    }
    let mut app = app();
    let layers = count(&app);
    finish_drag_pressed(
        &mut app,
        ShapeKind::Star,
        &ShapeGeometry::Polygon { rect: Rect::new(450.0, 450.0, 550.0, 550.0), sides: 5, star_ratio: 0.5 },
        Mods::NONE,
        Mods::SHIFT,
    );
    assert_eq!(count(&app), layers + 1, "Star does not inherit the Custom Shape press override");
}

/// #33423: in Path mode ⇧ and ⌥ at the press choose the Work Path component's operation.
#[test]
fn path_mode_presses_choose_the_work_path_operation() {
    let mut app = app();
    app.ui.tool_options.shape_mode = super::super::VectorMode::Path;
    let both = Modifiers { shift: true, alt: true, ..Modifiers::NONE };
    // The first component combines whatever the press asks for; the modifiers held later do not count.
    for (press, live) in [
        (Modifiers::ALT, Modifiers::ALT),
        (Modifiers::ALT, Modifiers::NONE),
        (Modifiers::SHIFT, Modifiers::ALT),
        (Modifiers::NONE, Modifiers::SHIFT),
        (both, both),
    ] {
        drag(&mut app, [450.0, 250.0], [550.0, 350.0], press, live);
    }
    let path = app.session.active().unwrap().doc.work_path.clone().unwrap();
    let ops: Vec<PathOp> = path.subpaths.iter().map(|sp| sp.op).collect();
    assert_eq!(ops, [PathOp::Combine, PathOp::Subtract, PathOp::Combine, PathOp::Exclude, PathOp::Exclude]);
}

#[test]
fn joining_the_shape_just_placed_clears_its_previous_placement_box() {
    for (press, op) in [
        (Mods { shift: true, ..Mods::default() }, PathOp::Combine),
        (Mods { alt: true, ..Mods::default() }, PathOp::Subtract),
        (Mods { shift: true, alt: true, ..Mods::default() }, PathOp::Intersect),
    ] {
        let mut app = app();
        let placed = ShapeGeometry::Custom { rect: Rect::new(400.0, 300.0, 600.0, 500.0), keep_proportions: false };
        finish_drag_pressed(&mut app, ShapeKind::Custom, &placed, Mods::default(), Mods::default());
        let (target, layers, history) = (active(&app), count(&app), past(&app));
        assert_eq!(app.ui.presets_ui.placed_custom_shape, Some((app.session.active().unwrap().doc.id, target.0)), "a normal placement starts its box");
        let component = ShapeGeometry::Custom { rect: Rect::new(450.0, 350.0, 550.0, 450.0), keep_proportions: false };
        finish_drag_pressed(&mut app, ShapeKind::Custom, &component, Mods::default(), press);
        joined(&app, target, layers, history, op);
    }
}

#[test]
fn joining_a_different_shape_or_failing_keeps_an_unrelated_placement_record() {
    let mut app = app();
    let other = active(&app);
    let placed = ShapeGeometry::Custom { rect: Rect::new(400.0, 300.0, 600.0, 500.0), keep_proportions: false };
    finish_drag_pressed(&mut app, ShapeKind::Custom, &placed, Mods::default(), Mods::default());
    let record = app.ui.presets_ui.placed_custom_shape;
    assert!(record.is_some());
    app.run("layer.select", json!({"layer": other.0})).unwrap();
    let history = past(&app);
    let component = ShapeGeometry::Custom { rect: Rect::new(450.0, 350.0, 550.0, 450.0), keep_proportions: false };
    finish_drag_pressed(&mut app, ShapeKind::Custom, &component, Mods::default(), Mods { shift: true, ..Mods::default() });
    assert_eq!(active(&app), other);
    assert_eq!(past(&app), history + 1, "the join succeeded on the other shape");
    assert_eq!(shape(&app).path.subpaths.len(), 2);
    assert_eq!(app.ui.presets_ui.placed_custom_shape, record);
    let history = past(&app);
    crate::preset_panels::finish_custom_shape(&mut app, [450.0, 350.0, 100.0, 100.0], false, Value::Null, Value::Null, Some((LayerId(u64::MAX), "combine")));
    assert_eq!(past(&app), history, "the refused command records no edit");
    assert_eq!(app.ui.presets_ui.placed_custom_shape, record, "failure must not discard a placement");
}
