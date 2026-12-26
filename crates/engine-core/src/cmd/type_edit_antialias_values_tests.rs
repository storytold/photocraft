//! #32314: `type.edit` keeps each anti-alias method it is given; a value that names none is refused and changes nothing.

use photocraft_doc::text::AntiAlias;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::{EngineError, Session};

fn method(s: &Session, id: u64) -> AntiAlias {
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("not a type layer") };
    t.antialias
}

#[test]
fn type_edit_keeps_the_windows_methods_and_refuses_unknown_ones() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "transparent"})).unwrap();
    let id = s.execute("type.create", json!({"text": "A", "size": 12, "x": 5, "y": 25})).unwrap()["layer"].as_u64().unwrap();
    for (value, want) in [("smooth", AntiAlias::Smooth), ("windows", AntiAlias::Windows), ("windowsLcd", AntiAlias::WindowsLcd)] {
        s.execute("type.edit", json!({"layer": id, "antialias": value})).unwrap();
        assert_eq!(method(&s, id), want, "{value}");
    }

    // A floating selection drops when a command runs, so a refused call must be refused before that.
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let states = s.active().unwrap().history.entries().len();
    for value in [json!("Windows"), json!("blurry"), json!(3)] {
        let refused = s.execute("type.edit", json!({"layer": id, "text": "B", "antialias": value}));
        assert!(matches!(refused, Err(EngineError::BadParams { .. })), "{value}: {refused:?}");
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "{value}: the piece still floats");
        assert_eq!(s.active().unwrap().history.entries().len(), states, "{value}: no History step");
        assert_eq!(method(&s, id), AntiAlias::WindowsLcd, "{value}: the layer keeps its method");
    }
}
