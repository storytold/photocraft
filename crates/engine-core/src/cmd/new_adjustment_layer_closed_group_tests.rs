use serde_json::json;

use crate::Session;
use photocraft_doc::{Layer, LayerContent, LayerId};

fn run(s: &mut Session, cmd: &str, p: serde_json::Value) -> LayerId {
    LayerId(s.execute(cmd, p).unwrap()["layer"].as_u64().unwrap())
}

/// A closed plain group holding one layer, with another layer above it: (group, its child, the layer above).
fn closed_group_below_a_layer(s: &mut Session) -> (LayerId, LayerId, LayerId) {
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let child = run(s, "layer.new.layer", json!({}));
    let above = run(s, "layer.new.layer", json!({}));
    s.execute("layer.select", json!({"layer": child.0})).unwrap();
    let group = run(s, "layer.groupLayers", json!({}));
    s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": false})).unwrap();
    s.execute("layer.select", json!({"layer": group.0})).unwrap();
    (group, child, above)
}

fn ids(layers: &[Layer]) -> Vec<LayerId> {
    layers.iter().map(|l| l.id).collect()
}

fn children(s: &Session, group: LayerId) -> Vec<LayerId> {
    ids(s.active().unwrap().doc.layer(group).unwrap().children().unwrap())
}

/// #28269, measured with the group seen collapsed in the panel; it replaces #25647's placement inside the group.
#[test]
fn adjustment_goes_directly_above_closed_group_and_undo_restores_it() {
    for kind in ["exposure", "invert"] {
        let mut s = crate::session();
        let (group, child, above) = closed_group_below_a_layer(&mut s);
        let closed = |s: &Session| matches!(&s.active().unwrap().doc.layer(group).unwrap().content, LayerContent::Group(g) if !g.expanded);
        let adj = run(&mut s, &format!("layer.newAdjustmentLayer.{kind}"), json!({}));
        let doc = &s.active().unwrap().doc;
        assert_eq!(ids(&doc.layers)[1..], [group, adj, above]);
        assert!(!doc.layer(adj).unwrap().clipped);
        assert_eq!(children(&s, group), [child]);
        assert!(closed(&s));
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(ids(&s.active().unwrap().doc.layers)[1..], [group, above]);
        assert_eq!(children(&s, group), [child]);
        assert!(closed(&s));
    }
}

/// Not measured, so unchanged by #28269: a closed artboard, and a closed active group with another layer selected.
#[test]
fn closed_artboard_and_multiple_selection_still_take_the_adjustment_inside() {
    let mut s = crate::session();
    let (group, child, above) = closed_group_below_a_layer(&mut s);
    s.execute("layer.select", json!({"layers": [above.0, group.0]})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(group));
    let adj = run(&mut s, "layer.newAdjustmentLayer.invert", json!({}));
    assert_eq!(children(&s, group), [child, adj]);

    let board = run(&mut s, "layer.new.artboard", json!({"rect": [0, 0, 16, 16]}));
    s.execute("layer.setExpanded", json!({"layer": board.0, "expanded": false})).unwrap();
    s.execute("layer.select", json!({"layer": board.0})).unwrap();
    let adj = run(&mut s, "layer.newAdjustmentLayer.invert", json!({}));
    assert_eq!(children(&s, board).last(), Some(&adj));
}

#[test]
fn open_group_child_and_pixel_layer_keep_their_placement() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let child = run(&mut s, "layer.new.layer", json!({}));
    let group = run(&mut s, "layer.groupLayers", json!({}));
    s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": true})).unwrap();
    s.execute("layer.select", json!({"layer": group.0})).unwrap();
    let adj = run(&mut s, "layer.newAdjustmentLayer.exposure", json!({}));
    assert_eq!(s.active().unwrap().doc.layer(group).unwrap().children().unwrap().last().unwrap().id, adj);
    s.execute("layer.select", json!({"layer": child.0})).unwrap();
    let next = run(&mut s, "layer.newAdjustmentLayer.invert", json!({}));
    assert_eq!(s.active().unwrap().doc.layer(group).unwrap().children().unwrap()[1].id, next);
    s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": false})).unwrap();
    s.execute("layer.select", json!({"layer": group.0})).unwrap();
    let pixel = run(&mut s, "layer.new.layer", json!({}));
    assert!(s.active().unwrap().doc.layer(pixel).is_some());
    assert!(!s.active().unwrap().doc.layer(group).unwrap().children().unwrap().iter().any(|l| l.id == pixel));
}
