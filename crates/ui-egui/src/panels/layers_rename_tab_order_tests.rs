//! #28444: Tab and Shift+Tab in the Layers panel's name field commit and select the layer they move to, pass hidden
//! layers and end on the Background, as in the reference application. The real window, the real keys.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, layer_id};

/// Top first: a type layer, a hidden layer, a group with a layer in it, a hidden layer and, when `background`, the
/// Background.
fn renaming(from: &str, background: bool) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    if !background {
        s.execute("layer.new.layerFromBackground", json!({"name": "Lowest"})).unwrap();
    }
    for (name, visible) in [("Hidden low", false), ("Inner", true), ("Hidden high", false)] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        s.execute("layer.setProps", json!({"visible": visible})).unwrap();
    }
    s.execute("type.create", json!({"text": "Words", "x": 5, "y": 30, "size": 12})).unwrap();
    s.execute("layer.setProps", json!({"name": "Words"})).unwrap();
    // Grouped last: a new layer goes into the group that is selected.
    let inner = s.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == "Inner").map(|(_, _, l)| l.id).unwrap();
    s.execute("layer.select", json!({"layer": inner.0})).unwrap();
    s.execute("layer.groupLayers", json!({"name": "Folder"})).unwrap();
    let mut h = harness(s);
    let id = layer_id(h.state(), from);
    h.state_mut().run("layer.select", json!({"layer": id.0})).unwrap();
    h.state_mut().layers_rename = Some(id);
    h.run_steps(6);
    assert_eq!(state(&h), at(from, Some(from)), "the field opens on {from}");
    h
}

/// The names of the selected layers, and the text of the open name field.
fn state(h: &H) -> (Vec<String>, Option<String>) {
    let st = h.state().session.active().unwrap();
    let names = st.selected_layers().iter().filter_map(|id| st.doc.layer(*id)).map(|l| l.name.clone()).collect();
    let field = h.query_all_by_role(Role::TextInput).find(|node| node.is_focused()).and_then(|node| node.accesskit_node().value());
    (names, field.map(|value| value.to_string()))
}

fn at(layer: &str, field: Option<&str>) -> (Vec<String>, Option<String>) {
    (vec![layer.to_owned()], field.map(str::to_owned))
}

fn tab(h: &mut H, mods: Modifiers) -> (Vec<String>, Option<String>) {
    h.key_press_modifiers(mods, Key::Tab);
    h.run_steps(8);
    state(h)
}

#[test]
fn tab_selects_each_visible_layer_below_and_ends_on_the_background() {
    let mut h = renaming("Words", true);
    assert_eq!(tab(&mut h, Modifiers::NONE), at("Folder", Some("Folder")), "the hidden layer is passed");
    assert_eq!(tab(&mut h, Modifiers::NONE), at("Inner", Some("Inner")));
    assert_eq!(tab(&mut h, Modifiers::NONE), at("Background", None));
}

#[test]
fn shift_tab_selects_each_visible_layer_above_and_goes_from_the_top_to_the_background() {
    let mut h = renaming("Inner", true);
    assert_eq!(tab(&mut h, Modifiers::SHIFT), at("Folder", Some("Folder")));
    assert_eq!(tab(&mut h, Modifiers::SHIFT), at("Words", Some("Words")), "the hidden layer is passed");
    assert_eq!(tab(&mut h, Modifiers::SHIFT), at("Background", None));
}

#[test]
fn tab_commits_the_typed_name_of_the_layer_it_leaves() {
    let mut h = renaming("Folder", true);
    h.event(egui::Event::Text("Renamed".into()));
    h.run_steps(3);
    assert_eq!(tab(&mut h, Modifiers::NONE), at("Inner", Some("Inner")));
    layer_id(h.state(), "Renamed");
}

/// Not measured in the reference application, so it stays as it was: the field closes on the layer it was on.
#[test]
fn without_a_background_tab_past_either_end_keeps_the_layer() {
    let mut h = renaming("Lowest", false);
    assert_eq!(tab(&mut h, Modifiers::NONE), at("Lowest", None));
    let mut h = renaming("Words", false);
    assert_eq!(tab(&mut h, Modifiers::SHIFT), at("Words", None));
}
