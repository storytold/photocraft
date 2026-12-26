//! Filter > Last Filter repeats the RAW Develop Filter (#27219).

use super::*;
use serde_json::json;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.edit("gray", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let format = surface.format();
        for y in 0..16 {
            for x in 0..16 {
                surface.write_pixel(x, y, &photocraft_raster::from_rgba(&format, [0.5, 0.5, 0.5, 1.0]));
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn gray(s: &Session) -> f32 {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(8, 8)[0]
}

#[test]
fn last_filter_applies_the_raw_develop_settings_again() {
    let mut s = session();
    assert!(!s.is_enabled("filter.lastFilter"));
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    let start = gray(&s);
    s.execute("filter.cameraRaw", json!({"exposure": 0.5})).unwrap();
    let once = gray(&s);
    let steps = s.active().unwrap().history.entries().len();
    assert!(s.is_enabled("filter.lastFilter"));
    s.execute("filter.lastFilter", json!({})).unwrap();
    assert!(once > start && gray(&s) > once, "{start} {once} {}", gray(&s));
    assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
    // The repeat is journaled (and so recorded) as the filter it ran.
    let (id, params) = s.journal.last().unwrap();
    assert_eq!((id.as_str(), params.get("exposure")), ("filter.cameraRaw", Some(&json!(0.5))));
}

#[test]
fn a_repeated_raw_develop_is_refused_where_the_filter_is() {
    let mut s = session();
    s.execute("filter.cameraRaw", json!({"exposure": 0.5})).unwrap();
    s.execute("image.mode.cmyk", json!({})).unwrap();
    assert!(!s.is_enabled("filter.lastFilter"));
    assert!(s.execute("filter.lastFilter", json!({})).is_err());
}

/// In a mode RAW Develop refuses, a Type layer is told about the mode, not offered rasterizing.
#[test]
fn the_mode_is_reported_before_a_type_layer_is_offered_rasterizing() {
    let mut s = session();
    s.execute("filter.cameraRaw", json!({"exposure": 0.5})).unwrap();
    s.execute("image.mode.cmyk", json!({})).unwrap();
    s.execute("type.create", json!({"x": 2, "y": 12, "text": "I", "size": 12})).unwrap();
    // The filter's own rule too: the selection context menu asks it for the Last Filter row.
    for id in ["filter.lastFilter", "filter.cameraRaw"] {
        let why = s.disabled_reason(id).expect("disabled in CMYK");
        assert!(why.contains("RGB or Grayscale"), "{id}: {why}");
    }
}
