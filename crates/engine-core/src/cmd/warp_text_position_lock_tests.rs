//! #32434: `type.warpText` refuses a type layer whose position is locked.

use photocraft_doc::text::TextWarp;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;

/// A document with two type layers, the second one active.
fn session() -> (Session, [LayerId; 2]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    let mut add = |y: i32| {
        s.execute("type.create", json!({"x": 20, "y": y, "text": "Warp", "size": 24})).unwrap();
        s.active().unwrap().active_layer.unwrap()
    };
    let ids = [add(60), add(120)];
    (s, ids)
}

fn lock_position(s: &mut Session, id: LayerId) {
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    s.execute("layer.lockLayers", json!({"position": true})).unwrap();
}

fn warp(s: &Session, id: LayerId) -> Option<TextWarp> {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.warp.clone(),
        _ => panic!("a type layer"),
    }
}

/// Runs Warp Text, which is refused for a lock and changes nothing, and returns the message.
fn refused(s: &mut Session, params: Value) -> String {
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.entries().len());
    let error = s.execute("type.warpText", params).unwrap_err().to_string();
    let st = s.active().unwrap();
    assert_eq!(st.history.entries().len(), steps, "no history step");
    assert!(std::sync::Arc::ptr_eq(&st.doc, &doc), "no change");
    assert!(error.contains("locked"), "{error}");
    error
}

#[test]
fn a_locked_position_refuses_the_warp_for_one_layer_and_for_several() {
    let (mut s, [locked, free]) = session();
    lock_position(&mut s, locked);
    assert!(s.is_enabled("type.warpText"), "the entry stays enabled");
    // The key a warp recorded while its text was edited keeps.
    refused(&mut s, json!({"style": "arc", "layer": locked.0, "coalesce": "type-1"}));
    let one = refused(&mut s, json!({"style": "arc"}));
    let several = refused(&mut s, json!({"style": "arc", "layers": [locked.0, free.0]}));
    assert!(one.contains(super::WARP_TEXT_LOCKED), "{one}");
    assert!(several.contains(super::WARP_TEXT_ONE_LOCKED), "{several}");
    s.execute("type.warpText", json!({"style": "arc", "layer": free.0})).unwrap();
    assert!(warp(&s, free).is_some());
    s.edited_text_layer = Some(locked);
    s.execute("type.warpText", json!({"style": "arc", "layer": locked.0})).unwrap();
    assert!(warp(&s, locked).is_some(), "the text being edited");
}

/// Dispatch drops a floating selection before a command runs, which is a change of its own, so the refusal comes first.
#[test]
fn a_refused_warp_leaves_a_floating_selection_floating() {
    let (mut s, [locked, _]) = session();
    lock_position(&mut s, locked);
    s.execute("layer.new.layer", json!({})).unwrap();
    let painted = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        doc.layer_mut(painted).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 40, 40), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 5, "dy": 0})).unwrap();
    assert!(s.active().unwrap().floating.is_some());
    refused(&mut s, json!({"style": "arc", "layer": locked.0}));
    assert!(s.active().unwrap().floating.is_some());
}

#[test]
fn other_text_changes_keep_working_under_a_locked_position() {
    let (mut s, [locked, _]) = session();
    lock_position(&mut s, locked);
    for (id, params) in [("type.setStyle", json!({"size": 30})), ("type.antiAlias.none", json!({})), ("type.orientation.vertical", json!({}))] {
        let before = s.active().unwrap().doc.clone();
        s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(!std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before), "{id} changes the text");
    }
}

/// Not measured: a position lock held by the enclosing group.
#[test]
fn a_locked_groups_layer_is_still_warped() {
    let (mut s, [id, _]) = session();
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    assert_ne!(group, id);
    lock_position(&mut s, group);
    assert!(s.active().unwrap().doc.effective_locks(id).position);
    s.execute("type.warpText", json!({"style": "arc", "layer": id.0})).unwrap();
    assert!(warp(&s, id).is_some());
}
