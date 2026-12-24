//! #32314: `type.edit` keeps each anti-alias method it is given; a value that names none is refused and changes nothing.

use photocraft_doc::text::AntiAlias;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::{EngineError, Session};

fn text_and_method(s: &Session, id: u64) -> (&str, AntiAlias) {
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("not a type layer") };
    (&t.text, t.antialias)
}

#[test]
fn type_edit_keeps_the_windows_methods_and_refuses_unknown_ones() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "transparent"})).unwrap();
    let id = s.execute("type.create", json!({"text": "A", "size": 12, "x": 5, "y": 25})).unwrap()["layer"].as_u64().unwrap();
    for (value, want) in [
        (json!("none"), AntiAlias::None),
        (json!("smooth"), AntiAlias::Smooth),
        (json!("sharp"), AntiAlias::Sharp),
        (json!("crisp"), AntiAlias::Crisp),
        (json!("strong"), AntiAlias::Strong),
        (json!("windows"), AntiAlias::Windows),
        (json!("windowsLcd"), AntiAlias::WindowsLcd),
        (json!(null), AntiAlias::WindowsLcd),
    ] {
        s.execute("type.edit", json!({"layer": id, "antialias": value})).unwrap();
        assert_eq!(text_and_method(&s, id), ("A", want), "{value}");
    }

    // A floating selection drops when a command runs, so a refused call must be refused before that.
    s.execute("layer.new.layer", json!({})).unwrap();
    // An empty layer's pixels cannot float (#27188); its mask can.
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1, "target": "mask"})).unwrap();
    let states = s.active().unwrap().history.entries().len();
    for value in [json!("Windows"), json!("blurry"), json!(3)] {
        let refused = s.execute("type.edit", json!({"layer": id, "text": "B", "antialias": value}));
        assert!(matches!(refused, Err(EngineError::BadParams { .. })), "{value}: {refused:?}");
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "{value}: the piece still floats");
        assert_eq!(s.active().unwrap().history.entries().len(), states, "{value}: no History step");
        assert_eq!(text_and_method(&s, id), ("A", AntiAlias::WindowsLcd), "{value}: the layer is unchanged");
    }
}
