//! #29415: a slice keeps the background Matte, next to None and a colour.

use photocraft_doc::Slice;
use serde_json::{Value, json};

use crate::Session;

/// A document with one slice.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s.execute("slice.new", json!({"rect": [5, 5, 10, 10]})).unwrap();
    s
}

/// What `slice.list` reports as the background of the drawn slice.
fn background(s: &mut Session) -> Value {
    let list = s.execute("slice.list", json!({})).unwrap();
    let slices = list["slices"].as_array().unwrap();
    slices.iter().find(|s| s["origin"] == "user").unwrap()["background"].clone()
}

fn set(s: &mut Session, background: &str) -> crate::Result<Value> {
    s.execute("slice.set", json!({"slice": 1, "background": background}))
}

#[test]
fn matte_replaces_a_colour_and_a_colour_or_none_replaces_matte() {
    let mut s = session();
    assert_eq!(background(&mut s), Value::Null);
    for (given, reported) in
        [("#112233", json!("#112233")), ("matte", json!("matte")), ("#445566", json!("#445566")), ("matte", json!("matte")), ("none", Value::Null)]
    {
        set(&mut s, given).unwrap();
        assert_eq!(background(&mut s), reported, "{given}");
    }
    set(&mut s, "matte").unwrap();
    assert!(set(&mut s, "Matt").is_err());
    s.execute("slice.set", json!({"slice": 1, "name": "hero"})).unwrap();
    assert_eq!(background(&mut s), json!("matte"), "other options leave it");
}

#[test]
fn a_photocraft_document_keeps_all_three_and_one_from_before_still_loads() {
    for given in ["matte", "#112233", "none"] {
        let mut s = session();
        set(&mut s, given).unwrap();
        let before = background(&mut s);
        let file = photocraft_format::save_to_bytes(&s.active().unwrap().doc, &Default::default()).unwrap();
        let mut again = crate::session();
        again.add_document(photocraft_format::load_from_bytes(&file).unwrap(), None);
        assert_eq!(background(&mut again), before, "{given}");
    }
    for (stored, color) in [(json!([255, 17, 34, 51]), Some([255, 17, 34, 51])), (Value::Null, None)] {
        let slice: Slice = serde_json::from_value(json!({"id": 1, "background": stored})).unwrap();
        assert_eq!((slice.background, slice.matte), (color, false));
    }
}

#[test]
fn a_psd_file_says_that_it_does_not_hold_matte() {
    let warned = |given: &str| {
        let mut s = session();
        set(&mut s, given).unwrap();
        let out = photocraft_io::export(&s.active().unwrap().doc, "x.psd", &Default::default()).unwrap();
        out.warnings.iter().any(|w| w.contains("Matte"))
    };
    assert_eq!(["matte", "#112233", "none"].map(warned), [true, false, false]);
}
