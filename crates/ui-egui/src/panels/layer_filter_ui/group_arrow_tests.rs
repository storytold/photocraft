//! #28097: a group the Layers panel filter lists keeps its disclosure arrow when the filter leaves out what it holds.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, layer_id, panel_harness, row_drawn};

/// Whether the row of the group `name` draws a disclosure arrow, and the open state it reports.
fn arrow(h: &H, name: &str) -> (bool, Option<bool>) {
    let node = h.get_by_role_and_label(Role::TreeItem, name).accesskit_node();
    (craft::layers::testing::disclosure_rect(&h.ctx, node.locate().0).is_some(), node.data().is_expanded())
}

/// The issue's document: a hidden group and a locked group whose layers do not match the name.
#[test]
fn groups_listed_by_name_keep_the_arrow_without_a_matching_layer() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    for (layer, group) in [("InHid", "HidGroup"), ("InLock", "LockGroup")] {
        s.execute("layer.new.layer", json!({"name": layer})).unwrap();
        s.execute("layer.groupLayers", json!({"name": group})).unwrap();
        s.execute("layer.select", json!({"name": "Background"})).unwrap();
    }
    let mut h = panel_harness(s);
    let (hidden, locked) = (layer_id(h.state(), "HidGroup"), layer_id(h.state(), "LockGroup"));
    h.state_mut().run("layer.setExpanded", json!({"all": true, "expanded": true})).unwrap();
    h.state_mut().run("layer.setProps", json!({"layer": hidden.0, "visible": false})).unwrap();
    h.state_mut().run("layer.setProps", json!({"layer": locked.0, "locks": {"all": true}})).unwrap();
    h.run_steps(3);
    let groups = ["HidGroup", "LockGroup"];
    let unfiltered = groups.map(|name| arrow(&h, name));
    assert_eq!(unfiltered, [(true, Some(true)); 2], "both groups are open");

    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.set", json!({"layerFilter": {"by": "name", "name": "group"}}));
    crate::control::handle(h.state_mut(), &ctx, &request);
    h.run_steps(4);
    for layer in ["InHid", "InLock"] {
        assert!(!row_drawn(&h, layer), "{layer} does not match");
    }
    assert_eq!(groups.map(|name| arrow(&h, name)), unfiltered, "the arrows stay under the filter");
}
