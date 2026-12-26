//! #31406: with several layers selected the Layers panel's blend mode, Opacity and Fill show the topmost selected
//! layer's values in either click order, and an edit still changes every selected layer but the Background. The real
//! window, the real pointer and keys.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::BlendMode;
use photocraft_doc::Layer;
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, harness, layer_id, name_point};

/// From the top: the open "Group" (Screen, 80 %, fill 90 %) holding "Inside" (Darken, 20 %, fill 30 %), "Red"
/// (Multiply, 50 %, fill 70 %), "Masked" (Normal, 60 %, fill 40 %) and the Background.
fn panel() -> H {
    let mut s = Session::new();
    let mut run = |id: &str, p| s.execute(id, p).unwrap();
    run("file.new", json!({"width": 64, "height": 64, "background": "white"}));
    run("layer.new.layer", json!({"name": "Masked"}));
    run("layer.setProps", json!({"opacity": 0.6, "fill": 0.4}));
    run("layer.new.layer", json!({"name": "Red"}));
    run("layer.setProps", json!({"opacity": 0.5, "fill": 0.7, "blend": "Multiply"}));
    run("layer.new.layer", json!({"name": "Inside"}));
    run("layer.setProps", json!({"opacity": 0.2, "fill": 0.3, "blend": "Darken"}));
    run("layer.groupLayers", json!({"name": "Group"}));
    run("layer.setProps", json!({"opacity": 0.8, "fill": 0.9, "blend": "Screen"}));
    let mut h = harness(s);
    let group = layer_id(h.state(), "Group");
    h.state_mut().run("layer.setExpanded", json!({"layer": group.0, "expanded": true})).unwrap();
    h.run_steps(4);
    h
}

/// Clicks the row of `first`, then Ctrl+clicks the row of `second`.
fn select_both(h: &mut H, first: &str, second: &str) {
    let at = name_point(h, first);
    click(h, at, Modifiers::NONE);
    let at = name_point(h, second);
    click(h, at, Modifiers::COMMAND);
    let selected = h.state().session.active().unwrap().selected_layers();
    assert_eq!(selected.len(), 2, "{first} and {second} are selected");
    assert!(selected.contains(&layer_id(h.state(), first)) && selected.contains(&layer_id(h.state(), second)));
}

/// The blend mode, Opacity and Fill the panel shows.
fn shown(h: &H) -> (String, Option<f64>, Option<f64>) {
    let percent = |name| h.get_by_role_and_label(Role::SpinButton, name).accesskit_node().numeric_value().map(f64::round);
    let blend = h.get_by_role_and_label(Role::ComboBox, "Blend Mode").accesskit_node().value().unwrap_or_default().to_string();
    (blend, percent("Opacity"), percent("Fill"))
}

fn layer(h: &H, name: &str) -> Layer {
    h.state().session.active().unwrap().doc.layer(layer_id(h.state(), name)).unwrap().clone()
}

/// Types `text` over the Opacity field's value, then Enter.
fn type_opacity(h: &mut H, text: &str) {
    let at = h.get_by_role_and_label(Role::SpinButton, "Opacity").rect().center();
    click(h, at, Modifiers::NONE);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

#[test]
fn both_click_orders_show_the_topmost_selected_layers_values() {
    let mut h = panel();
    let red = ("Multiply".to_string(), Some(50.0), Some(70.0));
    let group = ("Screen".to_string(), Some(80.0), Some(90.0));
    let inside = ("Darken".to_string(), Some(20.0), Some(30.0));
    // A group stands above the layers in it.
    for (upper, lower, want) in [("Red", "Masked", &red), ("Red", "Background", &red), ("Group", "Inside", &group), ("Inside", "Red", &inside)] {
        for (first, second) in [(upper, lower), (lower, upper)] {
            select_both(&mut h, first, second);
            assert_eq!(&shown(&h), want, "{first}, then {second}");
        }
    }
}

#[test]
fn an_edit_changes_every_selected_layer_in_either_click_order() {
    for (first, second) in [("Red", "Masked"), ("Masked", "Red")] {
        let mut h = panel();
        select_both(&mut h, first, second);
        type_opacity(&mut h, "35");
        for name in ["Red", "Masked"] {
            assert!((layer(&h, name).opacity - 0.35).abs() < 1e-3, "{name} after {first}, then {second}");
        }
        assert_eq!((layer(&h, "Red").blend, layer(&h, "Masked").blend), (BlendMode::Multiply, BlendMode::Normal), "only the opacity changes");
    }
}

#[test]
fn an_edit_leaves_a_selected_background_as_it_is_in_either_click_order() {
    for (first, second) in [("Red", "Background"), ("Background", "Red")] {
        let mut h = panel();
        let background = layer_id(h.state(), "Background");
        select_both(&mut h, first, second);
        type_opacity(&mut h, "35");
        assert!((layer(&h, "Red").opacity - 0.35).abs() < 1e-3, "Red after {first}, then {second}");
        assert!(h.state().session.active().unwrap().doc.is_background(background), "the Background stays after {first}, then {second}");
    }
}
