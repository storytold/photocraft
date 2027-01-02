//! #31502: with two type layers selected, the Transform fields show their joined box and a typed W, H, X or Y changes
//! both layers in one history step: a size edit scales both by the same factor about the joined box's top left corner,
//! a position edit moves both by the same distance. Selections the reference application was not measured on (a hidden
//! layer, more than two layers) keep acting on the active layer alone.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::{PhotocraftApp, Services, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 900 x 600 document at 72 ppi with a point text, a paragraph text in a 300 x 150 box and a third point text, under
/// the Move tool. Returns the harness and the three ids.
fn harness() -> (H, [u64; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 900, "height": 600, "resolution": 72})).unwrap();
    app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
    let mut make = |params: serde_json::Value| app.run("type.create", params).unwrap()["layer"].as_u64().unwrap();
    let ids = [
        make(json!({"x": 100, "y": 150, "text": "Hello World", "size": 48})),
        make(json!({"box": [100, 300, 300, 150], "text": "A paragraph of text in a box", "size": 18})),
        make(json!({"x": 100, "y": 500, "text": "Third", "size": 24})),
    ];
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1400.0, 900.0))
        .with_pixels_per_point(1.0)
        .with_step_dt(1.0 / 60.0)
        .build_eframe(move |_cc| app);
    crate::panel_docking::show_panel(h.state_mut(), "properties", Some(true)).unwrap();
    h.run_steps(8);
    (h, ids)
}

fn select(h: &mut H, ids: &[u64]) {
    h.state_mut().run("layer.select", json!({"layer": ids[0], "mode": "replace"})).unwrap();
    for id in &ids[1..] {
        h.state_mut().run("layer.select", json!({"layer": id, "mode": "add"})).unwrap();
    }
    h.run_steps(6);
}

fn field_at(h: &H, label: &str) -> Pos2 {
    let node = h.query_all_by_role_and_label(Role::SpinButton, label).find(|node| node.rect().min.y > 100.0);
    node.unwrap_or_else(|| panic!("the panel's {label} field")).rect().center()
}

/// What the panel's W, H, X and Y read.
fn values(h: &H) -> [f64; 4] {
    ["Width", "Height", "X position", "Y position"].map(|label| {
        let node = h.query_all_by_role_and_label(Role::SpinButton, label).find(|node| node.rect().min.y > 100.0);
        node.and_then(|node| node.accesskit_node().numeric_value()).unwrap_or_else(|| panic!("the panel's {label} value"))
    })
}

fn type_into(h: &mut H, field: &str, text: &str) {
    let at = field_at(h, field);
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// The frames the Transform section shows for `ids`.
fn frames(h: &mut H, ids: &[u64]) -> Vec<[f64; 4]> {
    ids.iter().map(|&id| crate::layer_props_ui::current_frame(h.state_mut(), LayerId(id)).unwrap()).collect()
}

fn width(f: [f64; 4]) -> f64 {
    f[2] - f[0]
}

#[test]
fn width_typed_on_two_type_layers_scales_both_in_one_step() {
    let (mut h, [a, b, _]) = harness();
    select(&mut h, &[a, b]);
    let before = frames(&mut h, &[a, b]);
    let [w, _, x, y] = values(&h);
    assert_eq!(w, before.iter().map(|f| f[2]).fold(f64::MIN, f64::max) - before.iter().map(|f| f[0]).fold(f64::MAX, f64::min), "the union");
    let steps_before = steps(&h);
    type_into(&mut h, "Width", "400");
    let after = frames(&mut h, &[a, b]);
    let [w_now, _, x_now, y_now] = values(&h);
    assert!((w_now - 400.0).abs() <= 1.0, "the union is 400 wide, got {w_now}");
    assert_eq!((x_now, y_now), (x, y), "the top left corner stays");
    let factor = |i: usize| width(after[i]) / width(before[i]);
    assert!((factor(0) - factor(1)).abs() < 0.02, "both scale by one factor: {} and {}", factor(0), factor(1));
    assert!(factor(0) > 1.0 && factor(1) > 1.0, "both layers changed");
    assert_eq!(steps(&h), steps_before + 1, "one history step");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(frames(&mut h, &[a, b]), before, "one undo restores both");
}

#[test]
fn x_and_y_typed_on_two_type_layers_move_both_by_the_same_distance_in_one_step() {
    let (mut h, [a, b, _]) = harness();
    select(&mut h, &[a, b]);
    let before = frames(&mut h, &[a, b]);
    let [_, _, x, y] = values(&h);
    for (field, text, dx, dy) in [("X position", format!("{}", x + 50.0), 50.0, 0.0), ("Y position", format!("{}", y + 20.0), 0.0, 20.0)] {
        let now = frames(&mut h, &[a, b]);
        let steps_before = steps(&h);
        type_into(&mut h, field, &text);
        let moved = frames(&mut h, &[a, b]);
        for i in 0..2 {
            assert_eq!([moved[i][0] - now[i][0], moved[i][1] - now[i][1]], [dx, dy], "{field}, layer {i}");
        }
        assert_eq!(steps(&h), steps_before + 1, "{field}: one history step");
    }
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(frames(&mut h, &[a, b]), before, "two undos restore both layers");
}

#[test]
fn a_hidden_layer_in_the_selection_keeps_the_active_layer_alone() {
    let (mut h, [a, b, _]) = harness();
    h.state_mut().run("layer.hideLayers", json!({"layer": a})).unwrap();
    select(&mut h, &[a, b]);
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(LayerId(b)), "the visible layer is active");
    let hidden_before = frames(&mut h, &[a])[0];
    let active_before = frames(&mut h, &[b])[0];
    let [_, _, x, _] = values(&h);
    type_into(&mut h, "X position", &format!("{}", x + 50.0));
    assert_eq!(frames(&mut h, &[a])[0], hidden_before, "the hidden layer stays");
    let active_after = frames(&mut h, &[b])[0];
    assert_eq!(active_after[0] - active_before[0], 50.0, "the active layer moves by 50");
}

/// Adds a pixel layer filled over `rect` ([x, y, w, h]) and returns its id.
fn add_pixels(h: &mut H, rect: [u32; 4]) -> u64 {
    let app = h.state_mut();
    let id = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
    app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    id
}

/// Links layer `a` with layer `b`.
fn link(h: &mut H, a: u64, b: u64) {
    select(h, &[a, b]);
    assert_eq!(h.state_mut().run("layer.linkLayers", json!({})).unwrap()["linked"], true);
}

/// The pixel bounds of layer `id`, [x0, y0, x1, y1].
fn pixel_bounds(h: &H, id: u64) -> [i32; 4] {
    let st = h.state().session.active().unwrap();
    let b = st.doc.layer(LayerId(id)).and_then(|l| l.surface()).map(|s| s.content_bounds()).expect("the layer has pixels");
    [b.x0, b.y0, b.x1, b.y1]
}

/// A layer linked to one of the two type layers is scaled with them, as the active layer's link group was before, and
/// the box the edit scales is the one the fields show (#31502 review).
#[test]
fn width_typed_on_two_type_layers_scales_a_layer_linked_to_one_of_them() {
    let (mut h, [a, b, _]) = harness();
    let c = add_pixels(&mut h, [500, 100, 100, 100]);
    link(&mut h, b, c);
    select(&mut h, &[a, b]);
    let c_before = pixel_bounds(&h, c);
    let [w, _, x, y] = values(&h);
    assert!(x + w >= 600.0, "the shown box takes the linked layer in: x {x}, w {w}");
    type_into(&mut h, "Width", &format!("{}", w * 2.0));
    let c_after = pixel_bounds(&h, c);
    let c_width = |b: [i32; 4]| f64::from(b[2] - b[0]);
    assert!((c_width(c_after) / c_width(c_before) - 2.0).abs() < 0.05, "the linked layer doubles: {c_before:?} -> {c_after:?}");
    let [w_now, _, x_now, y_now] = values(&h);
    assert!((w_now - w * 2.0).abs() <= 1.0, "the shown box is the typed width, got {w_now}");
    assert_eq!((x_now, y_now), (x, y), "the top left corner stays");
}

/// With Pattern Preview on, moving the pair wraps a raster layer linked to one of them, as moving one layer does.
#[test]
fn x_typed_on_two_type_layers_wraps_a_linked_raster_layer_with_pattern_preview_on() {
    let (mut h, [a, b, _]) = harness();
    let c = add_pixels(&mut h, [860, 20, 40, 20]);
    link(&mut h, b, c);
    select(&mut h, &[a, b]);
    h.state_mut().ui.view.pattern_preview = true;
    assert!(crate::view_cmds::pattern_preview_on(h.state()));
    h.run_steps(2);
    let before = frames(&mut h, &[a, b]);
    let [_, _, x, _] = values(&h);
    type_into(&mut h, "X position", &format!("{}", x + 50.0));
    let after = frames(&mut h, &[a, b]);
    for i in 0..2 {
        assert_eq!(after[i][0] - before[i][0], 50.0, "type layer {i} moves by 50");
    }
    let moved = pixel_bounds(&h, c);
    assert!(moved[2] <= 900 && moved[0] < 100, "the linked pixels wrap to the left edge: {moved:?}");
}

/// A type layer with no ink (only spaces) adds nothing to the shown box, so W scales the other layer about its own
/// top left corner, not about the canvas's (#31502 review).
#[test]
fn width_typed_with_an_empty_type_layer_scales_about_the_shown_box() {
    let (mut h, [a, _, _]) = harness();
    let empty = h.state_mut().run("type.create", json!({"x": 400, "y": 300, "text": "   ", "size": 24})).unwrap()["layer"].as_u64().unwrap();
    h.run_steps(2);
    select(&mut h, &[empty, a]);
    let before = frames(&mut h, &[a])[0];
    let [w, _, x, y] = values(&h);
    assert_eq!([x, w], [before[0], width(before)], "the shown box is the inked layer's");
    type_into(&mut h, "Width", &format!("{}", w * 2.0));
    let after = frames(&mut h, &[a])[0];
    assert!((after[0] - before[0]).abs() <= 1.0 && (after[1] - before[1]).abs() <= 1.0, "the corner stays: {before:?} -> {after:?}");
    assert!((width(after) - 2.0 * width(before)).abs() <= 2.0, "the layer doubles: {before:?} -> {after:?}");
    let [_, _, x_now, y_now] = values(&h);
    assert_eq!((x_now, y_now), (x, y), "the shown corner stays");
}

#[test]
fn three_type_layers_keep_the_active_layer_alone() {
    let (mut h, [a, b, c]) = harness();
    select(&mut h, &[a, b, c]);
    let before = frames(&mut h, &[a, b, c]);
    let [_, _, x, _] = values(&h);
    type_into(&mut h, "X position", &format!("{}", x + 50.0));
    let after = frames(&mut h, &[a, b, c]);
    assert_eq!(after[0], before[0], "the first layer stays");
    assert_eq!(after[1], before[1], "the second layer stays");
    assert_ne!(after[2], before[2], "the active layer moved");
}

/// The link switched off was not measured: a typed W changes the active layer alone, as it did before.
#[test]
fn width_typed_with_the_link_off_keeps_the_active_layer_alone() {
    let (mut h, [a, b, _]) = harness();
    select(&mut h, &[a, b]);
    h.state_mut().ui.properties_linked = false;
    h.run_steps(2);
    let before = frames(&mut h, &[a, b]);
    type_into(&mut h, "Width", "400");
    let after = frames(&mut h, &[a, b]);
    assert_eq!(after[0], before[0], "the other layer stays");
    assert_ne!(after[1], before[1], "the active layer changed");
}

/// The link is a W/H setting: with it off a typed X still moves both selected type layers, as with it on.
#[test]
fn x_typed_with_the_link_off_still_moves_both_type_layers() {
    let (mut h, [a, b, _]) = harness();
    select(&mut h, &[a, b]);
    h.state_mut().ui.properties_linked = false;
    h.run_steps(2);
    let before = frames(&mut h, &[a, b]);
    let [_, _, x, _] = values(&h);
    type_into(&mut h, "X position", &format!("{}", x + 50.0));
    let after = frames(&mut h, &[a, b]);
    for i in 0..2 {
        assert_eq!(after[i][0] - before[i][0], 50.0, "layer {i} moved");
    }
}
