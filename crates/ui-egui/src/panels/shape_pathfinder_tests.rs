//! #31386: the Properties panel of one live shape layer has a Path Operations section with four buttons, the current
//! mode pressed: Combine Shapes, Subtract Front Shape, Intersect Shape Areas and Exclude Overlapping Shapes. A pick is
//! one "Change Path Mode" step that keeps the shape live. On a lone shape (800 x 600 canvas, as measured) Subtract
//! fills the canvas around it; Intersect and Exclude look like the plain shape. With components named only they
//! change; with none every component does, the first one too, and with Exclude the overlap of two becomes a hole.
//! The engine does the same through `shape.edit` with `stepName` "Change Path Mode". Cases not measured keep
//! today's behaviour: `shape.edit`'s plain `op`, a work path's first component, and shapes no longer live.

use egui::Key;
use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LayerId, PathOp, ShapeLayer};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const STEP: &str = "Change Path Mode";
const LABELS: [&str; 4] = ["Combine Shapes", "Subtract Front Shape", "Intersect Shape Areas", "Exclude Overlapping Shapes"];

/// The Properties panel body for the active layer, as the Properties panel shows it.
fn panel(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(420.0, 2400.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let app: &mut PhotocraftApp = app;
            let layer = app.session.active().and_then(|s| s.active_layer.and_then(|id| s.doc.layer(id).cloned()));
            if let Some(layer) = layer {
                crate::layer_props_ui::properties(app, ui, &layer, false, None);
            }
        },
        app,
    );
    h.run_steps(4);
    h
}

/// An 800 x 600 document with a red live rectangle from 100,100 to 300,220.
fn rectangle() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 200, 120], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    (app, LayerId(id))
}

fn shape(app: &PhotocraftApp, id: LayerId) -> ShapeLayer {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => sh.clone(),
        other => panic!("not a shape: {}", other.kind_name()),
    }
}

fn ops(app: &PhotocraftApp, id: LayerId) -> Vec<PathOp> {
    shape(app, id).path.subpaths.iter().map(|sp| sp.op).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn undo_label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_string)
}

/// Whether the flattened document is red at `x`, `y` (the fill), not the white background.
fn red(app: &PhotocraftApp, x: usize, y: usize) -> bool {
    let image = photocraft_compose::flatten(&app.session.active().unwrap().doc);
    let [r, g, b, _] = image.px[y * 800 + x];
    assert!((r - 1.0).abs() < 1e-3, "{x},{y}: red or white, not {r} {g} {b}");
    g < 1e-3 && b < 1e-3
}

fn pressed(h: &H, label: &str) -> Option<Toggled> {
    h.get_by_role_and_label(Role::Button, label).accesskit_node().toggled()
}

fn change(app: &mut PhotocraftApp, id: LayerId, op: &str, extra: Value) -> Result<Value, String> {
    let mut p = json!({"layer": id.0, "op": op, "stepName": STEP});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    app.run("shape.edit", p)
}

/// The tooltip shown while the pointer rests on the button named `label`, after the tooltip delay.
fn tooltip(h: &mut H, label: &str) -> String {
    let at = h.get_by_role_and_label(Role::Button, label).rect().center();
    h.event(egui::Event::PointerGone);
    h.run_steps(2);
    h.hover_at(at);
    // The harness clock steps a quarter of a second, so a few steps pass the tooltip delay.
    h.run_steps(6);
    h.query_all_by_role(Role::Tooltip).find_map(|node| node.accesskit_node().label()).unwrap_or_else(|| panic!("{label} has a tooltip"))
}

#[test]
fn one_live_shape_shows_four_buttons_with_the_current_mode_pressed_and_tooltips() {
    let (app, _) = rectangle();
    let mut h = panel(app);
    for label in LABELS {
        assert_eq!(tooltip(&mut h, label), label, "{label}: its tooltip");
        let want = if label == "Combine Shapes" { Toggled::True } else { Toggled::False };
        assert_eq!(pressed(&h, label), Some(want), "{label}: a new shape combines");
    }
}

#[test]
fn subtract_on_one_shape_fills_the_canvas_around_it_in_one_step_and_stays_live() {
    let (app, id) = rectangle();
    let mut h = panel(app);
    assert!(red(h.state(), 200, 160) && !red(h.state(), 10, 10), "the plain rectangle");
    let before = steps(h.state());
    h.get_by_role_and_label(Role::Button, "Subtract Front Shape").click();
    h.run_steps(4);
    let app = h.state();
    assert_eq!(ops(app, id), [PathOp::Subtract]);
    assert!(shape(app, id).live.is_some(), "the shape stays live");
    assert_eq!((steps(app), undo_label(app).as_deref()), (before + 1, Some(STEP)), "one Change Path Mode step");
    assert!(!red(app, 200, 160) && red(app, 10, 10) && red(app, 799, 599), "a hole, the fill around it");
    let info = h.state_mut().run("shape.info", json!({"layer": id.0})).unwrap();
    assert_eq!(info["bounds"], json!([0, 0, 800, 600]), "the layer covers the canvas");
    assert_eq!(pressed(&h, "Subtract Front Shape"), Some(Toggled::True));
    assert_eq!(pressed(&h, "Combine Shapes"), Some(Toggled::False));

    assert!(h.state_mut().session.undo());
    h.run_steps(3);
    assert_eq!(ops(h.state(), id), [PathOp::Combine]);
    assert!(red(h.state(), 200, 160) && !red(h.state(), 10, 10), "undo brings the plain shape back");
}

#[test]
fn intersect_and_exclude_on_one_shape_look_like_the_plain_shape() {
    for op in ["intersect", "exclude"] {
        let (mut app, id) = rectangle();
        let plain = photocraft_compose::flatten(&app.session.active().unwrap().doc).into_px();
        change(&mut app, id, op, json!({})).unwrap();
        assert_eq!(ops(&app, id), [if op == "intersect" { PathOp::Intersect } else { PathOp::Exclude }]);
        assert!(shape(&app, id).live.is_some(), "{op}: still live");
        assert!(photocraft_compose::flatten(&app.session.active().unwrap().doc).into_px() == plain, "{op}: the same pixels");
    }
}

#[test]
fn the_buttons_work_from_the_keyboard() {
    let (app, id) = rectangle();
    let mut h = panel(app);
    h.get_by_role_and_label(Role::Button, "Combine Shapes").focus();
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::Button, "Subtract Front Shape").is_focused(), "Tab reaches the next mode");
    h.key_press(Key::Tab);
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::Button, "Intersect Shape Areas").is_focused());
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert_eq!(ops(h.state(), id), [PathOp::Intersect], "Enter picks the focused mode");
    assert_eq!(undo_label(h.state()).as_deref(), Some(STEP));
    let before = steps(h.state());
    h.key_press(Key::Space);
    h.run_steps(4);
    assert_eq!(steps(h.state()), before, "the pressed mode again adds no step");
}

/// Two components (a shape drawn with Combine onto the rectangle: no longer live, so through the engine): named
/// components change alone; none named, every one does, and with Exclude their overlap becomes a hole.
#[test]
fn named_components_change_alone_and_without_any_every_component_changes() {
    let (mut app, id) = rectangle();
    app.run("shape.create", json!({"kind": "rect", "rect": [200, 160, 200, 120], "addTo": id.0, "op": "combine"})).unwrap();
    assert_eq!(ops(&app, id), [PathOp::Combine, PathOp::Combine]);
    change(&mut app, id, "subtract", json!({"subpaths": [1]})).unwrap();
    assert_eq!(ops(&app, id), [PathOp::Combine, PathOp::Subtract], "only the named component");
    change(&mut app, id, "exclude", json!({})).unwrap();
    assert_eq!(ops(&app, id), [PathOp::Exclude, PathOp::Exclude], "every component, the first too");
    assert_eq!(undo_label(&app).as_deref(), Some(STEP));
    assert!(red(&app, 150, 130) && red(&app, 350, 250), "outside the overlap");
    assert!(!red(&app, 250, 190), "the overlap is a hole");
    change(&mut app, id, "subtract", json!({"subpaths": [0]})).unwrap();
    assert_eq!(ops(&app, id), [PathOp::Subtract, PathOp::Exclude], "the first component alone");
}

#[test]
fn a_live_shape_keeps_its_mode_when_its_geometry_changes() {
    let (mut app, id) = rectangle();
    change(&mut app, id, "subtract", json!({})).unwrap();
    app.run("shape.edit", json!({"layer": id.0, "rect": [50, 50, 300, 200]})).unwrap();
    assert_eq!(ops(&app, id), [PathOp::Subtract]);
    assert!(shape(&app, id).live.is_some());
    assert!(!red(&app, 200, 160) && red(&app, 10, 10) && red(&app, 360, 260), "the bigger hole");
}

#[test]
fn a_shape_that_is_no_longer_live_has_no_path_operations_section() {
    let (mut app, _) = rectangle();
    let path = json!({"subpaths": [{"closed": true, "knots": [[100, 100], [300, 100], [300, 220], [100, 220]]}]});
    app.run("shape.create", json!({"kind": "path", "path": path, "fill": "#ff0000"})).unwrap();
    let h = panel(app);
    for label in LABELS {
        assert!(h.query_by_role_and_label(Role::Button, label).is_none(), "{label}");
    }
}

#[test]
fn bad_change_path_mode_params_are_refused_without_a_step() {
    let (mut app, id) = rectangle();
    let before = steps(&app);
    for (p, why) in [
        (json!({"layer": id.0, "stepName": STEP}), "`op`"),
        (json!({"layer": id.0, "op": "join", "stepName": STEP}), "`op`"),
        (json!({"layer": id.0, "op": 3, "stepName": STEP}), "`op`"),
        (json!({"layer": id.0, "op": "subtract", "stepName": STEP, "subpaths": [5]}), "no subpath 5"),
        (json!({"layer": id.0, "op": "subtract", "stepName": STEP, "subpaths": []}), "`subpaths`"),
        (json!({"layer": id.0, "op": "subtract", "stepName": STEP, "subpaths": [-1]}), "index"),
        (json!({"layer": id.0, "op": "subtract", "stepName": STEP, "subpaths": "all"}), "`subpaths`"),
        (json!({"layer": id.0, "op": "subtract", "stepName": STEP, "subpath": 0}), "`subpaths`"),
        (json!({"layer": id.0, "op": "subtract", "subpaths": [0]}), "Change Path Mode"),
    ] {
        let e = app.run("shape.edit", p.clone()).unwrap_err();
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(steps(&app), before);
    assert_eq!(ops(&app, id), [PathOp::Combine]);
}

/// Not measured, so as before: `shape.edit`'s plain `op` leaves the shape a path shape in an "Edit Shape" step, and
/// a work path whose first component subtracts still selects (and masks) the component's own area.
#[test]
fn unmeasured_cases_keep_todays_behaviour() {
    let (mut app, id) = rectangle();
    app.run("shape.edit", json!({"layer": id.0, "op": "subtract", "subpath": 0})).unwrap();
    assert!(shape(&app, id).live.is_none());
    assert_eq!(undo_label(&app).as_deref(), Some("Edit Shape"));

    let path =
        photocraft_doc::Path::new(vec![photocraft_doc::Subpath::polyline(&[(10.0, 10.0), (50.0, 10.0), (50.0, 50.0), (10.0, 50.0)]).with_op(PathOp::Subtract)]);
    let r = photocraft_vector::fill_rasterizer(&path, photocraft_vector::DEFAULT_TOLERANCE);
    assert_eq!(r.render(photocraft_geom::Rect::new(30, 30, 31, 31)), [1.0], "a path's first component combines");
    assert_eq!(r.render(photocraft_geom::Rect::new(0, 0, 1, 1)), [0.0]);
}

/// The issue's repro: `shape.edit {op: "subtract", subpath: 0}` on one rectangle now makes the hole, with the fill
/// around it (the plain `op` still leaves a path shape, as above).
#[test]
fn a_first_component_that_subtracts_cuts_a_hole_in_a_fill_around_it() {
    let (mut app, id) = rectangle();
    app.run("shape.edit", json!({"layer": id.0, "op": "subtract", "subpath": 0})).unwrap();
    assert_eq!(ops(&app, id), [PathOp::Subtract]);
    assert!(!red(&app, 200, 160), "inside the rectangle: the hole");
    assert!(red(&app, 10, 10), "outside it: the fill");
}

/// A live line's arrowhead adds a component: the mode its components shared goes with it.
#[test]
fn a_live_line_keeps_its_mode_when_an_arrowhead_comes_or_goes() {
    let (mut app, _) = rectangle();
    let id = LayerId(
        app.run("shape.create", json!({"kind": "line", "from": [100, 300], "to": [600, 300], "weight": 20, "fill": "#ff0000"})).unwrap()["layer"]
            .as_u64()
            .unwrap(),
    );
    change(&mut app, id, "subtract", json!({})).unwrap();
    let before = shape(&app, id).path.subpaths.len();
    app.run("shape.edit", json!({"layer": id.0, "arrowEnd": true})).unwrap();
    app.run("shape.edit", json!({"layer": id.0, "arrowStart": true})).unwrap();
    let sh = shape(&app, id);
    assert!(sh.live.is_some());
    let heads: Vec<PathOp> = sh.path.components().into_iter().map(|c| sh.path.subpaths[c.start].op).collect();
    assert!(heads.iter().all(|op| *op == PathOp::Subtract), "{before} -> {} subpaths: {heads:?}", sh.path.subpaths.len());
}

/// While a transform box is open the buttons are greyed: the box holds its own copy of the layer.
#[test]
fn the_buttons_are_greyed_while_a_transform_box_is_open() {
    let (app, id) = rectangle();
    let mut h = panel(app);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "Free Transform opens a box");
    for label in LABELS {
        assert!(h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled(), "{label}");
    }
    h.get_by_role_and_label(Role::Button, "Subtract Front Shape").click();
    h.run_steps(3);
    assert_eq!(ops(h.state(), id), [PathOp::Combine]);
}
