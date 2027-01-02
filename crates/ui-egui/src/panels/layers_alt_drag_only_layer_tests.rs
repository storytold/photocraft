//! #27084: Alt-dragging the only layer in the Layers panel copies it, above or below by where it is released, and a
//! copy of a Background goes above it. The drop place is craft-layers'; these drive it through PhotoCraft's Layers
//! panel, its drop rules and `layer.moveTo`.

use egui::{Modifiers, Pos2};
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, drag, name_point, panel_harness, row};

/// The one top-level layer of the document.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Only {
    Layer,
    Background,
    ClosedGroup,
    OpenGroup,
}

/// The real panel on a document whose only top-level layer is `only`; that layer's id and name, and the name of the
/// last row.
fn panel(only: Only) -> (H, LayerId, String, String) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    if only != Only::Background {
        s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    }
    if matches!(only, Only::ClosedGroup | Only::OpenGroup) {
        let inside = s.active().unwrap().doc.layers.first().unwrap().id.0;
        s.execute("layer.new.group", json!({"name": "Group"})).unwrap();
        let group = s.active().unwrap().doc.layers.iter().find(|l| l.is_group()).expect("a group").id.0;
        s.execute("layer.moveTo", json!({"layer": inside, "target": group, "position": "into"})).unwrap();
        s.execute("layer.setExpanded", json!({"layer": group, "expanded": only == Only::OpenGroup})).unwrap();
    }
    let doc = &s.active().unwrap().doc;
    let [layer] = doc.layers.as_slice() else { panic!("{only:?}: one top-level layer") };
    let (id, name) = (layer.id, layer.name.clone());
    let last = match layer.children().and_then(|c| c.first()) {
        Some(inside) if only == Only::OpenGroup => inside.name.clone(),
        _ => name.clone(),
    };
    (panel_harness(s), id, name, last)
}

/// The top-level layers, bottom first, and the number of history steps.
fn state(h: &H) -> (Vec<LayerId>, usize) {
    let st = h.state().session.active().expect("a document");
    (st.doc.layers.iter().map(|l| l.id).collect(), st.history.past_len())
}

#[test]
fn alt_dragging_the_only_layer_copies_it_where_it_is_released() {
    for only in [Only::Layer, Only::Background, Only::ClosedGroup, Only::OpenGroup] {
        // On the top half of its row, on the bottom half, and in the empty space below the rows.
        for (place, above) in [("top", true), ("bottom", false), ("space below", false)] {
            let (mut h, id, name, last) = panel(only);
            let shown = row(&h, &name);
            let y = match place {
                "top" => shown.top() + shown.height() * 0.3,
                "bottom" => shown.top() + shown.height() * 0.7,
                _ => row(&h, &last).bottom() + 20.0,
            };
            let (from, to) = (name_point(&h, &name), Pos2::new(shown.center().x, y));
            let (before, steps) = state(&h);

            drag(&mut h, from, to, Modifiers::NONE);
            assert_eq!(state(&h), (before, steps), "{only:?}, {place}: a plain drag changes nothing");

            drag(&mut h, from, to, Modifiers::ALT);
            let (layers, after) = state(&h);
            assert_eq!((layers.len(), after), (2, steps + 1), "{only:?}, {place}: one copy in one step");
            let bottom = if above || only == Only::Background { layers[0] } else { layers[1] };
            assert_eq!(bottom, id, "{only:?}, {place}: the side the copy is on");
            let doc = &h.state().session.active().expect("a document").doc;
            assert_eq!(doc.is_background(id), only == Only::Background, "{only:?}, {place}: the layer itself stays as it was");
        }
    }
}
