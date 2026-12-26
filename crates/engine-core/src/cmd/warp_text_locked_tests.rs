//! #32433: Type > Warp Text is greyed while a selected type layer has Lock All.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::Session;

const WARP: &str = "type.warpText";

fn lock(s: &mut Session, id: LayerId, locks: serde_json::Value) {
    s.execute("layer.setProps", json!({"layer": id.0, "locks": locks})).unwrap();
}

fn warped(s: &Session, id: LayerId) -> bool {
    matches!(&s.active().unwrap().doc.layer(id).unwrap().content, LayerContent::Text(t) if t.warp.is_some())
}

#[test]
fn lock_all_on_a_selected_type_layer_greys_warp_text() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let [free, locked] = [20, 60].map(|y| {
        let made = s.execute("type.create", json!({"x": 10, "y": y, "text": "Ab", "size": 12})).unwrap();
        LayerId(made["layer"].as_u64().unwrap())
    });
    lock(&mut s, locked, json!({"position": true}));
    assert!(s.is_enabled(WARP), "a position lock does not grey it");

    lock(&mut s, locked, json!({"all": true}));
    for selected in [vec![locked.0], vec![locked.0, free.0]] {
        s.execute("layer.select", json!({"layers": selected})).unwrap();
        assert!(s.disabled_reason(WARP).is_some_and(|why| why.contains("is locked")), "{selected:?}");
        assert!(s.execute(WARP, json!({"style": "arc"})).unwrap_err().to_string().contains("is locked"), "{selected:?}");
        assert!(!warped(&s, locked) && !warped(&s, free), "{selected:?}");
        assert!(s.is_enabled("type.antiAlias.sharp") && s.is_enabled("type.openType.swash"), "{selected:?}");
    }

    // A call naming the unlocked layer runs while the locked one is selected, alone or with it.
    for params in [json!({"layer": free.0, "style": "arc"}), json!({"layers": [free.0], "style": "arc"})] {
        for selected in [vec![locked.0], vec![locked.0, free.0]] {
            s.execute("layer.select", json!({"layers": selected})).unwrap();
            assert!(s.is_enabled_with(WARP, &params), "{params}, {selected:?} selected");
            s.execute(WARP, params.clone()).unwrap_or_else(|e| panic!("{params}, {selected:?} selected: {e}"));
            assert!(warped(&s, free) && !warped(&s, locked));
            assert!(s.undo());
        }
    }
}
