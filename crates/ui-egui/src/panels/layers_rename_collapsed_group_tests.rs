//! #28448: Layer › Rename Layer on a layer inside closed groups opens the groups, scrolls to the row and opens the name
//! field on it.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, harness, layer_id, row_drawn};

const NAME: &str = "Child";

fn field_open(h: &H) -> bool {
    h.query_all_by_role(Role::TextInput).any(|node| node.accesskit_node().value().as_deref() == Some(NAME))
}

fn history(h: &H) -> Vec<String> {
    h.state().session.active().unwrap().history.entries().to_vec()
}

#[test]
fn rename_layer_opens_nested_closed_groups_and_names_the_layer() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({"name": NAME})).unwrap();
    let child = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.execute("layer.setExpanded", json!({"all": true, "expanded": false})).unwrap();
    // The groups lie below the visible rows, so the panel also has to scroll.
    for index in 0..40 {
        s.execute("layer.new.layer", json!({"name": format!("Top {index}")})).unwrap();
    }
    s.execute("layer.select", json!({"layer": child.0})).unwrap();
    let mut h = harness(s);
    assert!(!row_drawn(&h, NAME), "the layer starts out of view");
    let before = history(&h);

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "layer.renameLayer", json!({})).unwrap();
    h.run_steps(8);
    assert!(field_open(&h), "the name field is open on the layer's row");

    h.event(egui::Event::Text("Renamed".into()));
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::NONE, Key::Enter);
    h.run_steps(4);
    assert_eq!(layer_id(h.state(), "Renamed"), child);
    assert!(row_drawn(&h, "Renamed"), "the groups stay open");
    assert_eq!(&history(&h)[before.len()..], ["Name Change"], "one state for the rename, none for the groups");
}
