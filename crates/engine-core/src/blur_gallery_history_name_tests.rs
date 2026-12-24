//! #29914: Field Blur on a pixel layer adds a History state named "Blur Gallery", as in the reference. On a smart
//! object, on an alpha channel and for the other Blur Gallery filters the state keeps the filter's own name.

use serde_json::{Value, json};

use crate::Session;

const PINS: &str = r#"{"pins": [{"x": 0.5, "y": 0.5, "blur": 6.0}]}"#;

/// A 40 × 30 RGB document with a pixel layer holding a painted square, active.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    s.edit("paint", |doc, a| {
        doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(5, 5, 30, 25), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// `command` with `params` adds one state, and returns its name.
fn step(s: &mut Session, command: &str, params: Value) -> String {
    let past = s.active().unwrap().history.past_len();
    s.execute(command, params.clone()).unwrap_or_else(|e| panic!("{command} {params}: {e}"));
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1, "{command}: one state");
    history.entries().last().map(|e| e.to_string()).unwrap_or_default()
}

fn pins() -> Value {
    serde_json::from_str(PINS).unwrap()
}

#[test]
fn field_blur_on_a_pixel_layer_is_blur_gallery() {
    let mut s = session();
    assert_eq!(step(&mut s, "filter.blurGallery.fieldBlur", pins()), "Blur Gallery");
}

#[test]
fn field_blur_on_a_smart_object_stays_field_blur() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(step(&mut s, "filter.blurGallery.fieldBlur", pins()), "Field Blur");
}

#[test]
fn field_blur_on_an_alpha_channel_stays_field_blur() {
    let mut s = session();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    assert_eq!(step(&mut s, "filter.blurGallery.fieldBlur", pins()), "Field Blur");
}

#[test]
fn the_other_blur_gallery_filters_keep_their_names() {
    let mut s = session();
    assert_eq!(step(&mut s, "filter.blurGallery.irisBlur", json!({})), "Iris Blur");
}
