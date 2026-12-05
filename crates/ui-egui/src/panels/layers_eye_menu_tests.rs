//! #17359: the eye's right-click menu starts with Hide this layer (Show this layer on a hidden row) and Show/Hide all
//! other layers; the first runs as a click on the eye, the second as Alt-click on it. #18489: the colour entries still
//! colour the layer.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{click, layer_id};

type H = Harness<'static, Box<PhotocraftApp>>;

/// 400 × 300 with Background, "Middle" and "Top"; the Layers panel showing.
fn harness() -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Middle"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    let ctx = h.ctx.clone();
    let (r, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color", "properties", "history", "navigator"]}}));
    crate::control::handle(h.state_mut(), &ctx, &r);
    h.run_steps(8);
    h
}

fn visible(h: &H, name: &str) -> bool {
    let id = layer_id(h.state(), name);
    h.state().session.active().unwrap().doc.layer(id).unwrap().visible
}

fn history_len(h: &H) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

fn right_click(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
}

/// Right-clicks `layer`'s eye and picks the menu entry `entry`.
fn pick_in_eye_menu(h: &mut H, layer: &str, entry: &str) {
    let eye = h.get_by_label(&format!("Visibility {layer}")).rect().center();
    right_click(h, eye);
    // A colour entry is a check item.
    let item = [Role::MenuItem, Role::MenuItemCheckBox]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .find(|node| node.accesskit_node().label().as_deref() == Some(entry));
    let at = item.unwrap_or_else(|| panic!("the eye menu of {layer} has no entry {entry:?}")).rect().center();
    click(h, at, Modifiers::NONE);
    h.run_steps(3);
}

#[test]
fn hide_this_layer_hides_the_row_and_show_this_layer_brings_it_back() {
    let mut h = harness();
    let before = history_len(&h);
    pick_in_eye_menu(&mut h, "Middle", "Hide this layer");
    assert!(!visible(&h, "Middle"), "Hide this layer hid the row's layer");
    assert!(visible(&h, "Top") && visible(&h, "Background"), "the other layers stay shown");
    assert_eq!(history_len(&h), before + 1, "one history state, as a click on the eye");

    pick_in_eye_menu(&mut h, "Middle", "Show this layer");
    assert!(visible(&h, "Middle"), "Show this layer showed the hidden row again");
}

#[test]
fn show_hide_all_other_layers_hides_the_others_and_restores_them() {
    let mut h = harness();
    pick_in_eye_menu(&mut h, "Middle", "Show/Hide all other layers");
    assert!(visible(&h, "Middle"), "the row's layer stays shown");
    assert!(!visible(&h, "Top") && !visible(&h, "Background"), "every other layer is hidden");

    pick_in_eye_menu(&mut h, "Middle", "Show/Hide all other layers");
    assert!(visible(&h, "Top") && visible(&h, "Background"), "the second pick shows the others again, as a second Alt-click does");
}

#[test]
fn a_colour_in_the_eye_menu_still_colours_the_layer() {
    let mut h = harness();
    pick_in_eye_menu(&mut h, "Middle", "Red");
    let id = layer_id(h.state(), "Middle");
    let label = h.state().session.active().unwrap().doc.layer(id).unwrap().label;
    assert_eq!(label, photocraft_doc::LabelColor::Red, "the pick coloured the layer");
}
