//! #22082: a selection of layers dragged onto the middle of a group's row in the Layers panel moves into that group,
//! as in the reference application, whether the group is empty or already holds a layer. An empty group's row takes
//! that drop since craft-layers lets a group take a drop on its middle without children (storytold/craft-libs#6758).

use egui::Modifiers;
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, drag, harness, layer_id, name_point};

/// The id of the active document's layer named `name`.
fn id(s: &Session, name: &str) -> u64 {
    let st = s.active().expect("a document");
    st.doc.walk().into_iter().find(|(_, _, l)| l.name == name).map(|(_, _, l)| l.id.0).unwrap_or_else(|| panic!("no layer named {name:?}"))
}

/// A Background, "A" and "B" above it, both selected, and the group "Folder" above them: empty, or holding "C".
fn session(holding: bool) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    for name in ["A", "B"] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
    }
    if holding {
        s.execute("layer.new.layer", json!({"name": "C"})).unwrap();
    }
    s.execute("layer.new.group", json!({"name": "Folder"})).unwrap();
    if holding {
        let (c, folder) = (id(&s, "C"), id(&s, "Folder"));
        s.execute("layer.moveTo", json!({"layer": c, "target": folder, "position": "into"})).unwrap();
    }
    let (a, b) = (id(&s, "A"), id(&s, "B"));
    s.execute("layer.select", json!({"layer": a, "mode": "replace"})).unwrap();
    s.execute("layer.select", json!({"layer": b, "mode": "add"})).unwrap();
    s
}

/// The names of the layers in "Folder", bottom first.
fn in_folder(h: &H) -> Vec<String> {
    let app = h.state();
    let doc = &app.session.active().expect("a document").doc;
    let folder = doc.layer(layer_id(app, "Folder")).expect("the group");
    folder.children().expect("Folder is a group").iter().map(|l| l.name.clone()).collect()
}

/// The names of the top-level layers, bottom first.
fn top_level(h: &H) -> Vec<String> {
    h.state().session.active().expect("a document").doc.layers.iter().map(|l| l.name.clone()).collect()
}

fn steps(h: &H) -> usize {
    h.state().session.active().expect("a document").history.past_len()
}

#[test]
fn a_selection_dropped_on_a_group_row_moves_into_the_group() {
    for holding in [false, true] {
        let case = if holding { "a group holding a layer" } else { "an empty group" };
        let mut h = harness(session(holding));
        let (before, n) = (in_folder(&h), steps(&h));
        let (from, to) = (name_point(&h, "A"), name_point(&h, "Folder"));
        drag(&mut h, from, to, Modifiers::NONE);

        let inside = in_folder(&h);
        let at = |name: &str| inside.iter().position(|l| l == name);
        assert!(at("A").is_some() && at("B").is_some(), "{case}: both selected layers are in the group: {inside:?}");
        assert!(at("A") < at("B"), "{case}: B stays above A: {inside:?}");
        assert!(before.iter().all(|name| inside.contains(name)), "{case}: what the group held stays in it: {inside:?}");
        let top = top_level(&h);
        assert!(!top.iter().any(|l| l == "A" || l == "B"), "{case}: neither stays beside the group: {top:?}");
        assert_eq!(h.state().session.active().expect("a document").selected_layers().len(), 2, "{case}: both stay selected");
        assert_eq!(steps(&h), n + 1, "{case}: in one step");

        h.state_mut().run("edit.undo", json!({})).unwrap();
        h.run_steps(2);
        assert_eq!(in_folder(&h), before, "{case}: one undo takes them out again");
    }
}
