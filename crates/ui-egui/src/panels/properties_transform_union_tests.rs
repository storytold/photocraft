//! #17862: with several layers selected, Properties' Transform section shows the box of all of them, before a transform
//! box opens and while one is open, where the values follow the box as it is dragged. One selected layer still shows
//! its own frame.

use craft::behavior::geometry::BoxState;
use craft::behavior::kurbo::Point;
use craft::behavior::{EditEvent, GestureId, Mixed};
use craft::draw::ui::transform::TransformEdit;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 1000 x 700 document with layer A filled at 100,100-300,300 and layer B at 500,300-800,500; B is active and alone
/// selected. Properties is shown. Returns A's id.
fn harness() -> (H, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    let mut fill = |name: &str, x: u32, y: u32, w: u32, h: u32| {
        let id = app.run("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#2050c0"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        id
    };
    let a = fill("A", 100, 100, 200, 200);
    fill("B", 500, 300, 300, 200);
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(800.0, 1600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::properties::panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, a)
}

/// Adds layer `a` to the selection; B stays active.
fn select_both(h: &mut H, a: u64) {
    let b = h.state().session.active().unwrap().active_layer.unwrap().0;
    h.state_mut().run("layer.select", json!({"layer": a, "mode": "add"})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": b, "mode": "add"})).unwrap();
    h.run_steps(4);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.selected_layers().len(), 2, "both layers are selected");
    assert_ne!(st.active_layer.map(|l| l.0), Some(a), "B stays the active layer");
}

/// The Transform field `label`'s value in px.
fn field(h: &H, label: &str) -> f64 {
    let node =
        h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l == label)).unwrap_or_else(|| panic!("no field {label}"));
    node.accesskit_node().numeric_value().unwrap_or_else(|| panic!("{label} shows no value"))
}

/// W, H, X and Y.
fn fields(h: &H) -> [f64; 4] {
    ["Width", "Height", "X position", "Y position"].map(|l| field(h, l))
}

fn open(h: &mut H, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
    h.run_steps(4);
    let t = h.state().ui.transform.as_ref().expect("the box is open");
    assert_eq!(t.layers.len(), 2, "one box over both layers");
}

#[test]
fn one_selected_layer_shows_its_own_frame() {
    let (h, _) = harness();
    assert_eq!(fields(&h), [300.0, 200.0, 500.0, 300.0], "B alone: its own bounds");
}

#[test]
fn several_selected_layers_show_their_union_before_and_in_the_box() {
    let (mut h, a) = harness();
    select_both(&mut h, a);
    let union = [700.0, 400.0, 100.0, 100.0];
    assert_eq!(fields(&h), union, "both selected: the box around A and B, not the active B");

    open(&mut h, "edit.transform.distort");
    assert_eq!(fields(&h), union, "the open Distort box shows the same values");

    // A running drag of the top-left corner out to 50,60: the values follow the box's bounds while it runs.
    let t = h.state_mut().ui.transform.as_mut().unwrap();
    let before: BoxState = *t.session.state();
    let mut after = before;
    after.quad[0] = Point::new(50.0, 60.0);
    let id = GestureId::new(17_862);
    t.session.apply(TransformEdit::Box(EditEvent::begin(id, Mixed::Same(before), "Distort".into(), None)), 0.0);
    t.session.apply(TransformEdit::Box(EditEvent::update(id, after)), 0.0);
    h.run_steps(4);
    assert_eq!(fields(&h), [750.0, 440.0, 50.0, 60.0], "the values follow the dragged corner");

    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "Cancel closes the box");
    assert_eq!(fields(&h), union, "after Cancel the union shows again");
}

/// The whole window, so a panel that is not told about the box keeps its old values: A and B selected under the Move tool.
fn window() -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 1000, "height": 700})).unwrap();
        let mut ids = Vec::new();
        for (x, y, width, height) in [(100, 100, 200, 200), (500, 300, 300, 200)] {
            ids.push(app.run("layer.new.layer", json!({})).unwrap()["layer"].clone());
            app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
            app.run("edit.fill", json!({"contents": "color", "color": "#2050c0"})).unwrap();
            app.run("select.deselect", json!({})).unwrap();
        }
        app.run("layer.select", json!({"layer": ids[0], "mode": "add"})).unwrap();
        app.ui.tool = crate::Tool::Move;
        app
    });
    h.run_steps(5);
    h
}

/// Properties' W, H, X and Y in the window, whose options bar has fields of the same names at the top.
fn window_fields(h: &H) -> [f64; 4] {
    ["Width", "Height", "X position", "Y position"].map(|label| {
        h.query_all_by_role_and_label(Role::SpinButton, label)
            .find(|n| n.rect().min.y > 100.0)
            .unwrap_or_else(|| panic!("Properties shows no {label}"))
            .accesskit_node()
            .numeric_value()
            .unwrap_or_else(|| panic!("{label} shows no value"))
    })
}

/// A running drag that has put the open box's corners at `quad`.
fn drag(h: &mut H, quad: [[f64; 2]; 4]) {
    let t = h.state_mut().ui.transform.as_mut().unwrap();
    let before: BoxState = *t.session.state();
    let mut after = before;
    after.quad = quad.map(|[x, y]| Point::new(x, y));
    let gesture = GestureId::new(19_064);
    t.session.apply(TransformEdit::Box(EditEvent::begin(gesture, Mixed::Same(before), "Drag".into(), None)), 0.0);
    t.session.apply(TransformEdit::Box(EditEvent::update(gesture, after)), 0.0);
    h.run_steps(4);
}

/// #19064: the values are the bounds of the layers in the box, not of the box, whose dragged corners may hold no layer.
/// Skew and Perspective show the values measured in the reference application. Its Distort reads 645 and 155 where the
/// mapped left edge is at 153.85: that pixel comes and goes with the corner's height, so no rounding of the edges gives it.
#[test]
fn the_values_are_the_bounds_of_the_layers_in_a_changed_box() {
    let mut h = window();
    let union = [700.0, 400.0, 100.0, 100.0];
    for (id, quad, want) in [
        ("edit.transform.skew", [[200.0, 100.0], [900.0, 100.0], [800.0, 500.0], [100.0, 500.0]], [700.0, 400.0, 150.0, 100.0]),
        ("edit.transform.perspective", [[200.0, 100.0], [700.0, 100.0], [800.0, 500.0], [100.0, 500.0]], [642.0, 400.0, 158.0, 100.0]),
        ("edit.transform.distort", [[200.0, 150.0], [800.0, 100.0], [800.0, 500.0], [100.0, 500.0]], [646.0, 363.0, 154.0, 137.0]),
    ] {
        open(&mut h, id);
        assert_eq!(window_fields(&h), union, "{id}: an unchanged box shows the union");
        drag(&mut h, quad);
        assert_eq!(window_fields(&h), want, "{id}: during the drag");
        crate::transform_tool::cancel(h.state_mut());
        h.run_steps(4);
        assert_eq!(window_fields(&h), union, "{id}: after Cancel");
    }
}

/// A corner dragged past the opposite one puts parts of the layers behind the box's horizon, where they map far off.
#[test]
fn a_box_dragged_inside_out_shows_its_own_bounds() {
    let mut h = window();
    open(&mut h, "edit.transform.distort");
    drag(&mut h, [[850.0, 600.0], [800.0, 100.0], [800.0, 500.0], [100.0, 500.0]]);
    assert_eq!(window_fields(&h), [750.0, 500.0, 100.0, 100.0]);
}

/// A group selected together with a layer in it moves as one root: the values still follow the drag, and are the bounds
/// of the layers in the group. A pixel selection does not limit them, as the group moves whole.
#[test]
fn a_group_selected_with_its_child_follows_the_box() {
    let mut h = window();
    let child = h.state().session.active().unwrap().active_layer.unwrap().0;
    h.state_mut().run("layer.groupLayers", json!({})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": child, "mode": "add"})).unwrap();
    h.state_mut().run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.skew", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 2, "the group and its child are selected");
    assert_eq!(h.state().ui.transform.as_ref().expect("the box is open").layers.len(), 1, "the group carries its child");
    drag(&mut h, [[200.0, 100.0], [900.0, 100.0], [800.0, 500.0], [100.0, 500.0]]);
    assert_eq!(window_fields(&h), [700.0, 400.0, 150.0, 100.0]);
}

/// A stroked shape selected with two layers: opening the box changes no value, as the closed readout frames the shape's
/// path, not the pixels its stroke adds around it.
#[test]
fn a_shape_in_the_box_shows_its_path_not_its_stroke() {
    let mut h = window();
    let [a, b] = [0, 1].map(|i| h.state().session.active().unwrap().selected_layers()[i].0);
    h.state_mut()
        .run("shape.create", json!({"kind": "rect", "rect": [600, 50, 100, 100], "fill": "#3366cc", "stroke": {"width": 20, "color": "#000000"}}))
        .unwrap();
    let shape = h.state().session.active().unwrap().active_layer.unwrap().0;
    for id in [a, b, shape] {
        h.state_mut().run("layer.select", json!({"layer": id, "mode": "add"})).unwrap();
    }
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 3, "the shape and both layers are selected");
    let closed = window_fields(&h);
    assert_eq!(closed, [700.0, 450.0, 100.0, 50.0], "the closed readout frames the path");
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.skew", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().ui.transform.as_ref().expect("the box is open").layers.len(), 3, "one box over all three layers");
    assert_eq!(window_fields(&h), closed, "the open box shows the same values before any drag");
}
