//! Type › Save Default Type Styles stores a layer's formatting for Load only: `type.create` makes the
//! same new text after a Save as before it, in the same document and in a new one.

use photocraft_doc::text::{CharStyle, ParagraphStyle};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::Session;

/// The first character and paragraph style of a new type layer whose command names no formatting.
fn plain_text(s: &mut Session) -> (CharStyle, ParagraphStyle) {
    let made = s.execute("type.create", json!({"text": "New", "x": 50, "y": 200})).unwrap();
    let layer = LayerId(made["layer"].as_u64().unwrap());
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(layer).unwrap().content else { panic!("a type layer") };
    (t.char_runs()[0].style.clone(), t.paragraph_runs()[0].style.clone())
}

#[test]
fn new_text_is_the_same_before_and_after_a_save() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    let before = plain_text(&mut s);
    s.execute(
        "type.create",
        json!({"text": "Src", "x": 50, "y": 100, "font": "JetBrains Mono", "size": 48, "tracking": 300, "align": "center", "firstLineIndent": 30, "color": "#ff0000"}),
    )
    .unwrap();
    s.execute("type.saveDefaultTypeStyles", json!({})).unwrap();

    assert_eq!(plain_text(&mut s), before, "in the same document");
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    assert_eq!(plain_text(&mut s), before, "in a new document");
}
