use photocraft_doc::{Layer, LayerId};
use serde_json::json;

use crate::{EngineError, Session};

/// Background, A, B, Grp { G1, G2 }, bottom to top.
fn stack() -> (Session, [LayerId; 4]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let [a, _, g1, g2] = ["A", "B", "G1", "G2"].map(|name| {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        s.active().unwrap().active_layer.unwrap()
    });
    super::set_selection(&mut s, vec![g1, g2], None, None).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let grp = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": grp.0, "name": "Grp"})).unwrap();
    (s, [a, grp, g1, g2])
}

fn order(s: &Session) -> String {
    fn names(layers: &[Layer]) -> String {
        let row = |l: &Layer| l.children().map_or_else(|| l.name.clone(), |inside| format!("{}({})", l.name, names(inside)));
        layers.iter().map(row).collect::<Vec<_>>().join(" ")
    }
    names(&s.active().unwrap().doc.layers)
}

/// Layers of different groups swapped places across the groups (#30466).
#[test]
fn reverse_takes_only_layers_with_one_parent() {
    let (mut s, [a, grp, g1, g2]) = stack();
    let before = s.active().unwrap().doc.clone();
    let entries = s.active().unwrap().history.entries();

    for (selection, greyed) in [(vec![a, g2], true), (vec![a, grp, g1], true), (vec![grp, g1], false)] {
        super::set_selection(&mut s, selection.clone(), None, None).unwrap();
        let err = s.execute("layer.arrange.reverse", json!({})).unwrap_err();
        assert_eq!(matches!(err, EngineError::Disabled(..)), greyed, "{selection:?}: {err}");
        assert_eq!(s.active().unwrap().doc, before, "{selection:?}");
        assert_eq!(s.active().unwrap().history.entries(), entries, "{selection:?}");
    }

    for (selection, reversed) in [(vec![g1, g2], "Background A B Grp(G2 G1)"), (vec![a, grp], "Background Grp(G2 G1) B A")] {
        super::set_selection(&mut s, selection, None, None).unwrap();
        s.execute("layer.arrange.reverse", json!({})).unwrap();
        assert_eq!(order(&s), reversed);
    }
}
