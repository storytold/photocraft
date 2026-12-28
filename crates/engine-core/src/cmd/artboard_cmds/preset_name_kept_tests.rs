use super::*;

#[test]
fn resizing_neither_assigns_nor_forgets_an_artboard_preset() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "transparent"})).unwrap();
    let new = s.execute("layer.new.artboard", json!({})).unwrap();
    let id = LayerId(new["layer"].as_u64().unwrap());
    let board = |s: &Session| s.active().unwrap().doc.layer(id).unwrap().artboard().unwrap().clone();
    let set = "layer.artboard.set";

    s.execute(set, json!({"width":750, "height":1334})).unwrap();
    assert!(board(&s).preset.is_empty(), "typing a preset size must not assign its name");
    s.execute(set, json!({"preset":"iPhone 8/7/6"})).unwrap();
    s.execute(set, json!({"width":800})).unwrap();
    let resized = board(&s);
    assert_eq!(resized.rect.width(), 800);
    assert_eq!(resized.preset, "iPhone 8/7/6");
    s.execute(set, json!({"preset":""})).unwrap();
    assert!(board(&s).preset.is_empty(), "an explicit clear still works");
}
