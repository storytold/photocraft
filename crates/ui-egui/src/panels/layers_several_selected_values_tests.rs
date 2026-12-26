//! #31406: with several layers selected the Layers panel's blend mode, Opacity and Fill show the topmost selected
//! layer's values in either click order, and an edit still changes every selected layer but the Background.

use craft::layers::ui::tree::LayerTree;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::BlendMode;
use photocraft_doc::Layer;
use photocraft_engine::Session;
use serde_json::json;

use super::PhotoLayers;
use crate::PhotocraftApp;
use crate::layers_panel_nodes::{H, click, harness, layer_id, name_point};

/// From the top: the open "Group" (Screen, 80 %, fill 90 %) holding "Inside" (Darken, 20 %, fill 30 %), "Red"
/// (Multiply, 50 %, fill 70 %), "Masked" (Normal, 60 %, fill 40 %) and the Background.
fn session() -> Session {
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
    run("layer.setExpanded", json!({"all": true, "expanded": true}));
    s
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

/// Selects the layer `first`, then adds `second`, as a click and a Ctrl+click on the rows do.
fn select(app: &mut PhotocraftApp, first: &str, second: &str) {
    for (name, mode) in [(first, "replace"), (second, "toggle")] {
        let id = layer_id(app, name);
        app.run("layer.select", json!({"layer": id.0, "mode": mode})).unwrap();
    }
}

#[test]
fn both_click_orders_show_the_topmost_selected_layers_values_and_edit_every_layer_but_the_background() {
    let mut app = PhotocraftApp::new(session(), Default::default());
    let red = ("multiply", 50.0, 70.0);
    // A group stands above the layers in it.
    for (upper, lower, want, edited) in [
        ("Red", "Masked", red, vec!["Red", "Masked"]),
        ("Red", "Background", red, vec!["Red"]),
        ("Group", "Inside", ("screen", 80.0, 90.0), vec!["Group", "Inside"]),
        ("Inside", "Red", ("darken", 20.0, 30.0), vec!["Inside", "Red"]),
    ] {
        for (first, second) in [(upper, lower), (lower, upper)] {
            select(&mut app, first, second);
            let tree = PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
            let shown = tree.properties().unwrap();
            assert_eq!((shown.blend_key.as_str(), shown.opacity.round(), shown.fill.round()), want, "{first}, then {second}");
            let mut targets = tree.targets();
            let mut ids: Vec<_> = edited.iter().map(|name| layer_id(&app, name)).collect();
            targets.sort();
            ids.sort();
            assert_eq!(targets, ids, "an edit after {first}, then {second}");
        }
    }
}

/// In the window: the layer clicked last, which is the active one, is the lower one, so neither the values nor the edit
/// can come from it alone.
#[test]
fn an_edit_changes_every_selected_layer_and_leaves_a_selected_background_as_it_is() {
    let mut h = harness(session());
    select_both(&mut h, "Red", "Masked");
    assert_eq!(shown(&h), ("Multiply".to_string(), Some(50.0), Some(70.0)), "the upper layer's values");
    type_opacity(&mut h, "35");
    for name in ["Red", "Masked"] {
        assert!((layer(&h, name).opacity - 0.35).abs() < 1e-3, "{name}");
    }
    assert_eq!((layer(&h, "Red").blend, layer(&h, "Masked").blend), (BlendMode::Multiply, BlendMode::Normal), "only the opacity changes");

    let background = layer_id(h.state(), "Background");
    select_both(&mut h, "Red", "Background");
    type_opacity(&mut h, "45");
    assert!((layer(&h, "Red").opacity - 0.45).abs() < 1e-3, "Red with the Background");
    assert!(h.state().session.active().unwrap().doc.is_background(background), "the Background stays");
}
