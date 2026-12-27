//! #30025: File › Scripts › Delete All Empty Layers never deletes the last layer of a document, without an error.
//! Layer › Delete › Hidden Layers keeps refusing when every layer is hidden.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::Session;

const DELETE_EMPTY: &str = "file.scripts.deleteAllEmptyLayers";
const DELETE_HIDDEN: &str = "layer.delete.hiddenLayers";

/// A transparent document with no layer yet, or with one empty layer named "layer 1" per entry of `names`.
fn transparent(names: &[&str]) -> (Session, Vec<LayerId>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    let mut ids = Vec::new();
    for name in names {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        ids.push(s.active().unwrap().active_layer.unwrap());
    }
    (s, ids)
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn has(s: &Session, id: LayerId) -> bool {
    s.active().unwrap().doc.layer(id).is_some()
}

fn count(s: &Session) -> usize {
    s.active().unwrap().doc.layer_count()
}

/// A document that opens with one layer: drop the others so only `keep` is left.
fn only(s: &mut Session, keep: LayerId) {
    s.edit("test setup", |doc, _| {
        doc.layers.retain(|l| l.id == keep);
        Ok(())
    })
    .unwrap();
}

#[test]
fn two_empty_layers_keep_the_top_one_in_one_history_state() {
    let (mut s, ids) = transparent(&["bottom", "top"]);
    only_roots(&mut s, &ids);
    let before = past(&s);
    let r = s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert_eq!(r["deleted"], 1);
    assert!(!has(&s, ids[0]) && has(&s, ids[1]));
    assert_eq!(past(&s), before + 1);
}

/// Removes every root layer that is not in `ids` (a new transparent document may start with other layers).
fn only_roots(s: &mut Session, ids: &[LayerId]) {
    s.edit("test setup", |doc, _| {
        doc.layers.retain(|l| ids.contains(&l.id));
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_group_holding_only_an_empty_layer_keeps_the_group() {
    let (mut s, ids) = transparent(&["inner"]);
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    only_roots(&mut s, &[group]);
    let r = s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert_eq!(r["deleted"], 1);
    assert!(!has(&s, ids[0]) && has(&s, group));
}

#[test]
fn three_empty_layers_leave_one() {
    let (mut s, ids) = transparent(&["a", "b", "c"]);
    only_roots(&mut s, &ids);
    s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert_eq!(count(&s), 1);
    assert!(has(&s, ids[2]));
}

#[test]
fn a_single_empty_layer_changes_nothing_and_adds_no_history_state() {
    let (mut s, ids) = transparent(&["only"]);
    only(&mut s, ids[0]);
    let before = past(&s);
    let r = s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert_eq!(r["deleted"], 0);
    assert!(has(&s, ids[0]));
    assert_eq!(past(&s), before);
}

#[test]
fn a_single_empty_layer_with_lock_all_changes_nothing_and_adds_no_history_state() {
    let (mut s, ids) = transparent(&["only"]);
    only(&mut s, ids[0]);
    s.edit("lock", |doc, _| {
        doc.layer_mut(ids[0]).unwrap().locks.all = true;
        Ok(())
    })
    .unwrap();
    let before = past(&s);
    let r = s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert_eq!(r["deleted"], 0);
    assert!(has(&s, ids[0]));
    assert_eq!(past(&s), before);
}

#[test]
fn a_lone_background_changes_nothing_and_adds_no_history_state() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let before = past(&s);
    let r = s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert_eq!(r["deleted"], 0);
    assert_eq!(count(&s), 1);
    assert_eq!(past(&s), before);
}

#[test]
fn a_background_and_a_filled_layer_still_add_a_history_state() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("fill", |doc, _| {
        let l = doc.layer_mut(id).unwrap();
        l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 2, 2), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let before = past(&s);
    let r = s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert_eq!(r["deleted"], 0);
    assert_eq!(count(&s), 2);
    assert_eq!(past(&s), before + 1);
}

#[test]
fn delete_hidden_layers_still_refuses_when_every_layer_is_hidden() {
    let (mut s, ids) = transparent(&["a"]);
    only_roots(&mut s, &ids);
    s.edit("hide", |doc, _| {
        for l in &mut doc.layers {
            l.visible = false;
        }
        Ok(())
    })
    .unwrap();
    let before = past(&s);
    let err = s.execute(DELETE_HIDDEN, json!({})).unwrap_err().to_string();
    assert!(err.contains("a document must keep at least one layer"), "{err}");
    assert_eq!(count(&s), 1);
    assert_eq!(past(&s), before);
}

#[test]
fn a_32_bit_or_lab_document_keeps_refusing_when_every_layer_is_empty() {
    for (mode, depth) in [("rgb", 32), ("lab", 8)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
        let before = (count(&s), past(&s));
        let err = s.execute(DELETE_EMPTY, json!({})).unwrap_err().to_string();
        assert!(err.contains("a document must keep at least one layer"), "{mode} {depth}: {err}");
        assert_eq!((count(&s), past(&s)), before, "{mode} {depth}");
    }
}

#[test]
fn a_lone_locked_empty_embedded_smart_object_changes_nothing_and_adds_no_history_state() {
    use photocraft_doc::{Layer, LayerContent, SmartObject, SmartSource};
    use photocraft_geom::Affine;
    use photocraft_raster::Surface;

    let (mut s, ids) = transparent(&["only"]);
    only_roots(&mut s, &ids);
    let fmt = s.active().unwrap().doc.layers[0].surface().unwrap().format();
    let source = SmartSource::Embedded { file_name: "contents.png".into(), bytes: std::sync::Arc::new(vec![0]) };
    let mut layer = Layer::new("smart", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, Some(Surface::new(fmt)))));
    layer.locks.all = true;
    let id = layer.id;
    s.edit("test setup", |doc, _| {
        doc.layers.clear();
        doc.layers.push(layer);
        Ok(())
    })
    .unwrap();
    let before = past(&s);
    let r = s.execute(DELETE_EMPTY, json!({})).unwrap();
    assert_eq!(r["deleted"], 0);
    assert!(has(&s, id));
    assert_eq!(past(&s), before);
}
