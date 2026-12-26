//! #29171: a paragraph style carries the line composer to the text that uses it.

use super::*;

const TEXT: &str = "Typography is the craft of arranging type to make written language legible, readable and appealing when displayed. Justification, hyphenation and leading shape the texture of a paragraph.";

#[test]
fn the_composer_of_a_style_reaches_its_layers_and_leaves_a_paragraphs_own() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "resolution": 72})).unwrap();
    let style = s.execute("type.paragraphStyle.new", json!({"fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    let mut layer = || {
        let id = s.execute("type.create", json!({"box": [8, 8, 260, 280], "text": TEXT, "size": 14, "font": "Inter"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("type.paragraphStyle.apply", json!({"id": style, "layer": id})).unwrap();
        id
    };
    let (follows, own) = (layer(), layer());
    let breaks = |s: &Session| {
        let LayerContent::Text(t) = &s.active().unwrap().doc.layer(LayerId(follows)).unwrap().content else { panic!("a type layer") };
        photocraft_text::TextEngine::new().layout(t, 72.0).lines.iter().map(|line| line.range.clone()).collect::<Vec<_>>()
    };
    let filled = breaks(&s);
    s.execute("type.paragraphStyle.set", json!({"id": style, "attrs": {"every_line_composer": true}})).unwrap();
    assert_ne!(breaks(&s), filled, "the text that follows the style breaks its lines anew");
    let listed = s.execute("type.paragraphStyle.list", json!({})).unwrap();
    let entry = listed["styles"].as_array().unwrap().iter().find(|e| e["id"] == json!(style)).unwrap().clone();
    assert_eq!((&entry["paragraphAttrs"]["every_line_composer"], &entry["resolved"]["paragraph"]["every_line_composer"]), (&json!(true), &json!(true)));
    s.edit("Own composer", |doc, _| {
        let LayerContent::Text(t) = &mut doc.layer_mut(LayerId(own)).unwrap().content else { panic!("a type layer") };
        t.paragraphs.iter_mut().for_each(|p| p.style.every_line_composer = false);
        Ok(())
    })
    .unwrap();
    s.execute("type.paragraphStyle.set", json!({"id": style, "attrs": {"spaceBefore": 5}})).unwrap();
    let shown = |id: u64| {
        let LayerContent::Text(t) = &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("a type layer") };
        (t.paragraphs[0].style.every_line_composer, t.paragraphs[0].style.space_before_pt)
    };
    assert_eq!((shown(follows), shown(own)), ((true, 5.0), (false, 5.0)));
}
