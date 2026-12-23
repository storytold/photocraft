//! #27912: Convert to Shape, Rasterize Type Layer and the paragraph/point converts leave a fully locked type
//! layer alone; Create Work Path, which only reads it, still works.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::Session;

const CONVERTS: [&str; 3] = ["type.convertToShape", "type.convertToParagraphText", "type.togglePointParagraph"];
const RASTERIZE: &str = "type.rasterizeTypeLayer";

fn type_layer() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    let r = s.execute("type.create", json!({"x": 20, "y": 60, "text": "Lock", "size": 24})).unwrap();
    (s, LayerId(r["layer"].as_u64().unwrap()))
}

fn is_text(s: &Session, id: LayerId) -> bool {
    matches!(s.active().unwrap().doc.layer(id).unwrap().content, LayerContent::Text(_))
}

/// The command is greyed, and running it changes nothing and says that the layer is locked.
fn assert_refused(s: &mut Session, id: LayerId, command: &str, params: Value) {
    let revision = s.active().unwrap().revision;
    let steps = s.active().unwrap().history.entries().len();
    let err = s.execute(command, params).unwrap_err().to_string();
    assert!(err.contains("\"Lock\" is locked"), "{command}: {err}");
    let st = s.active().unwrap();
    assert_eq!((st.revision, st.history.entries().len()), (revision, steps), "{command} changed the document");
    assert!(is_text(s, id), "{command}");
}

#[test]
fn a_fully_locked_type_layer_is_left_alone() {
    let (mut s, id) = type_layer();
    s.execute("layer.setProps", json!({"layer": id.0, "locks": {"all": true}})).unwrap();
    for command in CONVERTS.into_iter().chain([RASTERIZE]) {
        assert!(!s.is_enabled(command), "{command}");
        assert_refused(&mut s, id, command, json!({}));
    }
    assert!(s.is_enabled("type.createWorkPath"));
    s.execute("type.createWorkPath", json!({})).unwrap();
    assert!(s.active().unwrap().doc.work_path.is_some());
}

#[test]
fn a_locked_paragraph_layer_does_not_become_point_text() {
    let (mut s, id) = type_layer();
    s.execute("type.convertToParagraphText", json!({})).unwrap();
    s.execute("layer.setProps", json!({"layer": id.0, "locks": {"all": true}})).unwrap();
    for command in ["type.convertToPointText", "type.togglePointParagraph"] {
        assert!(!s.is_enabled(command), "{command}");
        assert_refused(&mut s, id, command, json!({}));
    }
}

/// A named layer is judged by its own lock, not by the active layer's.
#[test]
fn a_named_layer_is_judged_by_its_own_lock() {
    let (mut s, locked) = type_layer();
    s.execute("layer.setProps", json!({"layer": locked.0, "locks": {"all": true}})).unwrap();
    for command in ["type.convertToShape", RASTERIZE] {
        let r = s.execute("type.create", json!({"x": 20, "y": 120, "text": "Free", "size": 24})).unwrap();
        let free = LayerId(r["layer"].as_u64().unwrap());
        assert_refused(&mut s, locked, command, json!({"layer": locked.0}));
        s.execute("layer.select", json!({"layer": locked.0})).unwrap();
        s.execute(command, json!({"layer": free.0})).unwrap();
        assert!(!is_text(&s, free), "{command}");
    }
}

/// Asking whether a command can run on a named layer answers for that layer, whichever one is active and locked.
#[test]
fn availability_of_a_named_layer_ignores_the_active_layers_lock() {
    let (mut s, point) = type_layer();
    let r = s.execute("type.create", json!({"x": 20, "y": 120, "text": "Box", "size": 24})).unwrap();
    let paragraph = LayerId(r["layer"].as_u64().unwrap());
    s.execute("type.convertToParagraphText", json!({})).unwrap();
    let r = s.execute("type.create", json!({"x": 20, "y": 180, "text": "Other", "size": 24})).unwrap();
    let other = LayerId(r["layer"].as_u64().unwrap());
    let targets = [
        ("type.convertToShape", point),
        (RASTERIZE, point),
        ("type.convertToParagraphText", point),
        ("type.convertToPointText", paragraph),
        ("type.togglePointParagraph", paragraph),
    ];
    for (command, named) in targets {
        for locked in [named, other] {
            s.execute("layer.setProps", json!({"layer": locked.0, "locks": {"all": true}})).unwrap();
            let params = json!({"layer": named.0});
            assert_eq!(s.is_enabled_with(command, &params), locked == other, "{command}");
            assert_eq!(s.disabled_reason_with(command, &params).is_some_and(|why| why.contains("is locked")), locked == named, "{command}");
            s.execute("layer.setProps", json!({"layer": locked.0, "locks": {"all": false}})).unwrap();
        }
    }
}

#[test]
fn a_position_lock_does_not_stop_converting() {
    for command in CONVERTS.into_iter().chain([RASTERIZE]) {
        let (mut s, id) = type_layer();
        s.execute("layer.setProps", json!({"layer": id.0, "locks": {"position": true}})).unwrap();
        assert!(s.is_enabled(command), "{command}");
        s.execute(command, json!({})).unwrap();
    }
}

/// Inside a Lock All group the converts are refused, but Rasterize Type Layer stays available, as measured.
#[test]
fn a_locked_group_stops_the_converts_but_not_rasterize() {
    let (mut s, id) = type_layer();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    assert_ne!(group, id);
    s.execute("layer.setProps", json!({"layer": group.0, "locks": {"all": true}})).unwrap();
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
    for command in CONVERTS {
        assert!(!s.is_enabled(command), "{command}");
        assert_refused(&mut s, id, command, json!({}));
    }
    assert!(s.is_enabled(RASTERIZE));
    s.execute(RASTERIZE, json!({})).unwrap();
    assert!(!is_text(&s, id));
}
