//! #26632: changing a Solid Color fill's colour (the Color Picker's OK, `layer.fill.solidColor.set`)
//! adds one History state named "Modify Color Fill Layer", as in the reference application, and
//! undo and redo still work on it.

use serde_json::json;

use crate::Session;
use photocraft_doc::{Fill, LayerContent, LayerId};

fn fill_doc() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    let r = s.execute("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap();
    (s, LayerId(r["layer"].as_u64().unwrap()))
}

fn color(s: &Session, id: LayerId) -> photocraft_doc::Color {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Fill(Fill::Solid(c)) => *c,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_colour_change_is_one_modify_color_fill_layer_state() {
    let (mut s, id) = fill_doc();
    let (before, original) = (s.active().unwrap().history.past_len(), color(&s, id));
    s.execute("layer.fill.solidColor.set", json!({"layer": id.0, "color": "#cc0000"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), before + 1, "one History state");
    assert_eq!(st.history.undo_label(), Some("Modify Color Fill Layer"));
    let changed = color(&s, id);
    assert_ne!(changed, original);
    s.undo();
    assert_eq!(color(&s, id), original, "undo restores the colour");
    s.redo();
    assert_eq!(color(&s, id), changed, "redo applies it again");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Modify Color Fill Layer"));
}

#[test]
fn an_unchanged_colour_adds_no_state() {
    let (mut s, id) = fill_doc();
    let before = s.active().unwrap().history.past_len();
    s.execute("layer.fill.solidColor.set", json!({"layer": id.0, "color": "#336699"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), before);
}
