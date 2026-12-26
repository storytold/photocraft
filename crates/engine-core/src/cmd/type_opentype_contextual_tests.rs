//! #32338: Type › OpenType › Contextual Alternates switches the drawn contextual forms, and reads as they are drawn.

use super::*;

#[test]
fn contextual_alternates_switch_the_drawn_forms_and_read_as_drawn() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 80})).unwrap();
    // Inter draws `->` as an arrow through `calt`.
    let r = s.execute("type.create", json!({"text": "->", "x": 20, "y": 50, "size": 36, "font": "Inter"})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    let shown = |s: &Session| {
        let layer = s.active().unwrap().doc.layer(id).unwrap();
        let LayerContent::Text(t) = &layer.content else { panic!("not a type layer") };
        let surface = layer.surface().unwrap();
        (feature_on_at(t, 0, "calt"), surface.read_region(photocraft_geom::Rect::new(0, 0, 200, 80)))
    };
    const CMD: &str = "type.openType.contextualAlternates";
    let new = shown(&s);
    assert!(new.0, "new type draws the forms, so the row reads on");
    s.execute(CMD, json!({})).unwrap();
    let off = shown(&s);
    assert!(!off.0);
    assert!(off.1 != new.1, "off draws the plain glyphs");
    s.execute(CMD, json!({})).unwrap();
    assert!(shown(&s) == new, "on brings the forms back");
    s.execute("type.setStyle", json!({"features": {"calt": 0}})).unwrap();
    assert!(shown(&s) == off, "the same as `calt` 0");
}
