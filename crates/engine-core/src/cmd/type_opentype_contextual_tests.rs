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
    // How the row reads after a PSD save and reopen.
    let reopened = |s: &Session| {
        let psd = photocraft_io::export(&s.active().unwrap().doc, "row.psd", &Default::default()).unwrap();
        let back = photocraft_io::import("row.psd", &psd.bytes).unwrap().document;
        let on: Vec<_> =
            back.layers.iter().filter_map(|l| if let LayerContent::Text(t) = &l.content { Some(feature_on_at(t, 0, "calt")) } else { None }).collect();
        assert_eq!(on.len(), 1);
        on[0]
    };
    const CMD: &str = "type.openType.contextualAlternates";
    let new = shown(&s);
    assert!(new.0, "new type draws the forms, so the row reads on");
    s.execute(CMD, json!({"range": [1, 2], "on": false})).unwrap();
    assert!(shown(&s).1 != new.1);
    s.execute(CMD, json!({"range": [1, 2], "on": true})).unwrap();
    assert!(shown(&s) == new, "on for a part joins it to the rest again");
    s.execute(CMD, json!({})).unwrap();
    let off = shown(&s);
    assert!(!off.0);
    assert!(off.1 != new.1, "off draws the plain glyphs");
    s.execute(CMD, json!({})).unwrap();
    assert!(shown(&s) == new, "on brings the forms back");
    s.execute("type.setStyle", json!({"features": {"calt": 2}, "range": [0, 1]})).unwrap();
    assert!(shown(&s) == new, "any value but 0 is on");
    assert!(reopened(&s), "on stays on in a PSD");
    s.execute("type.setStyle", json!({"features": {"calt": 0}})).unwrap();
    assert!(shown(&s) == off, "the same as `calt` 0");
    assert!(!reopened(&s), "off stays off in a PSD");
}
