use serde_json::json;

use crate::Session;
use photocraft_doc::LayerId;

fn run(s: &mut Session, cmd: &str, p: serde_json::Value) -> LayerId {
    LayerId(s.execute(cmd, p).unwrap()["layer"].as_u64().unwrap())
}

#[test]
fn adjustment_enters_closed_group_without_expanding_and_undo_restores_it() {
    for kind in ["exposure", "invert"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
        let child = run(&mut s, "layer.new.layer", json!({}));
        let group = run(&mut s, "layer.groupLayers", json!({}));
        s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": false})).unwrap();
        s.execute("layer.select", json!({"layer": group.0})).unwrap();
        let adj = run(&mut s, &format!("layer.newAdjustmentLayer.{kind}"), json!({}));
        let doc = &s.active().unwrap().doc;
        let children = doc.layer(group).unwrap().children().unwrap();
        assert_eq!(children.iter().map(|l| l.id).collect::<Vec<_>>(), vec![child, adj]);
        assert!(matches!(&doc.layer(group).unwrap().content, photocraft_doc::LayerContent::Group(g) if !g.expanded));
        s.execute("edit.undo", json!({})).unwrap();
        let doc = &s.active().unwrap().doc;
        assert!(doc.layer(adj).is_none());
        assert!(matches!(&doc.layer(group).unwrap().content, photocraft_doc::LayerContent::Group(g) if !g.expanded));
    }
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
