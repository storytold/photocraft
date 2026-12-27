//! #32339: Type › OpenType › Oldstyle sets proportional old-style figures, and goes back to the normal ones.

use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use super::{NumeralsStyle, numerals_style_of};
use crate::Session;

const CMD: &str = "type.openType.oldstyle";

/// The figure style of each run, in order.
fn figures(s: &Session, id: LayerId) -> Vec<Option<NumeralsStyle>> {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.char_runs().iter().map(|r| numerals_style_of(&r.style)).collect(),
        c => panic!("not text: {}", c.kind_name()),
    }
}

#[test]
fn oldstyle_is_proportional_and_keeps_figures_set_before() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120, "background": "white"})).unwrap();
    let r = s.execute("type.create", json!({"x": 20, "y": 70, "text": "012345", "size": 36})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    s.execute("type.openType.numerals.tabular", json!({"range": [3, 6]})).unwrap();
    let before = figures(&s, id);

    s.execute(CMD, json!({})).unwrap();
    assert_eq!(figures(&s, id), [Some(NumeralsStyle::ProportionalOldstyle), Some(NumeralsStyle::TabularOldstyle)]);
    s.execute(CMD, json!({})).unwrap();
    assert_eq!(figures(&s, id), before);
}
