//! #29171: a paragraph style carries the line composer to the text that uses it.

use super::*;

#[test]
fn the_composer_of_a_style_reaches_its_layers_and_leaves_a_paragraphs_own() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    let style = s.execute("type.paragraphStyle.new", json!({"fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    let mut layer = || {
        let id = s.execute("type.create", json!({"box": [0, 0, 100, 100], "text": "One two"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("type.paragraphStyle.apply", json!({"id": style, "layer": id})).unwrap();
        id
    };
    let (follows, own) = (layer(), layer());
    s.execute("type.paragraphStyle.set", json!({"id": style, "attrs": {"every_line_composer": true}})).unwrap();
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
