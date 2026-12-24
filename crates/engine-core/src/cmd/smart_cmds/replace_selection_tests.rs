//! #31773: Replace Contents acts on the active smart object and every instance sharing its
//! contents, so with several layers selected and no `layer` it is greyed and refused with the
//! reason, whichever way it is reached (the command, or the bytes of a file the caller read). A
//! call that names its `layer` and a single selected smart object, hidden or with only its position
//! locked, keep working.
use photocraft_doc::{LayerId, SmartSource};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const REPLACE: &str = "layer.smartObjects.replaceContents";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    s
}

/// Adds a painted smart object on top and returns its id.
fn smart_object(s: &mut Session) -> u64 {
    let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.edit("setup", |doc, _| {
        doc.layer_mut(LayerId(id)).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap()
}

/// Selects `ids`, the last one as the active layer.
fn select(s: &mut Session, ids: &[u64]) {
    for (i, id) in ids.iter().enumerate() {
        s.execute("layer.select", if i == 0 { json!({"layer": id}) } else { json!({"layer": id, "mode": "add"}) }).unwrap();
    }
    assert_eq!(s.active().unwrap().selected_layers().len(), ids.len(), "the fixture selects {ids:?}");
}

fn png(s: &Session) -> Vec<u8> {
    photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes
}

fn is_embedded_as(s: &Session, id: u64, name: &str) -> bool {
    let layer = s.active().unwrap().doc.layer(LayerId(id)).unwrap();
    matches!(&layer.content, photocraft_doc::LayerContent::Smart(sm) if matches!(&sm.source, SmartSource::Embedded { file_name, .. } if file_name == name))
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

#[test]
fn several_selected_smart_objects_refuse_replace_contents_without_a_layer() {
    let mut s = session();
    let a = smart_object(&mut s);
    let b = smart_object(&mut s);
    select(&mut s, &[a, b]);
    assert!(!s.is_enabled(REPLACE));
    assert!(s.disabled_reason(REPLACE).unwrap_or_default().contains("one smart object"));
    let (before, doc) = (states(&s), s.active().unwrap().doc.clone());
    let err = s.execute(REPLACE, json!({"path": "unused.png"})).unwrap_err().to_string();
    assert!(err.contains("one smart object"), "the error says why: {err}");
    assert_eq!(states(&s), before, "no history state");
    assert!(s.active().unwrap().doc == doc, "nothing changed");
    // A call that names its layer works as before.
    assert!(s.is_enabled_with(REPLACE, &json!({"layer": a})));
}

#[test]
fn replacing_from_bytes_without_a_layer_refuses_several_selected_and_keeps_an_explicit_layer() {
    let mut s = session();
    let a = smart_object(&mut s);
    let b = smart_object(&mut s);
    select(&mut s, &[a, b]);
    let bytes = png(&s);
    let (before, doc) = (states(&s), s.active().unwrap().doc.clone());
    let err = super::replace_contents_from_bytes(&mut s, &json!({}), "new.png", bytes.clone()).unwrap_err().to_string();
    assert!(err.contains("one smart object"), "the error says why: {err}");
    assert_eq!(states(&s), before, "no history state");
    assert!(s.active().unwrap().doc == doc, "nothing changed");
    // Naming the layer replaces that one object.
    super::replace_contents_from_bytes(&mut s, &json!({"layer": a}), "new.png", bytes).unwrap();
    assert!(is_embedded_as(&s, a, "new.png"));
    assert!(!is_embedded_as(&s, b, "new.png"), "the active object keeps its source");
}

#[test]
fn one_selected_smart_object_keeps_replace_contents_enabled_hidden_or_position_locked() {
    let mut s = session();
    let a = smart_object(&mut s);
    let b = smart_object(&mut s);
    select(&mut s, &[a, b]);
    select(&mut s, &[b]);
    assert!(s.is_enabled(REPLACE), "{:?}", s.disabled_reason(REPLACE));
    s.edit("hide", |doc, _| {
        doc.layer_mut(LayerId(b)).unwrap().visible = false;
        Ok(())
    })
    .unwrap();
    assert!(s.is_enabled(REPLACE), "hidden: {:?}", s.disabled_reason(REPLACE));
    s.execute("layer.lockLayers", json!({"position": true})).unwrap();
    assert!(s.is_enabled(REPLACE), "position locked: {:?}", s.disabled_reason(REPLACE));
}
