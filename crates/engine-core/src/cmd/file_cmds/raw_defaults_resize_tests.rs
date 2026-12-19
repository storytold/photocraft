//! RAW Defaults › Image Sizing › Resize to Fit (#17775).

use photocraft_raw::testgen::{DngSpec, mosaic};
use serde_json::json;

use crate::prefs::{Interpolation, RawDefaults, RawResize, SavedPrefsExt};
use crate::{Session, file_cmds};

/// A 60 x 40 raw: the 6000 x 4000 of the issue at a hundredth.
fn raw() -> Vec<u8> {
    let (w, h) = (60, 40);
    let scene: Vec<_> = (0..w * h).map(|i| if i % w < w / 2 { [0.2; 3] } else { [0.4; 3] }).collect();
    DngSpec::cfa(w, h, mosaic(&scene, w, [0, 1, 1, 2], 0, 65535)).build()
}

fn opened(defaults: RawDefaults) -> (u32, u32) {
    let mut s: Session = crate::session();
    s.execute("edit.colorSettings", json!({"askOnMismatch": false, "askOnMissing": false})).unwrap();
    s.batch_raw_open = Some(defaults);
    file_cmds::open_bytes_as(&mut s, "IMG_0001.dng", &raw(), None, None).unwrap();
    let size = s.active().unwrap().doc.size;
    (size.width, size.height)
}

/// The developed pixels of the raw opened with `defaults`, with Preferences › General › Image Interpolation set to `interpolation`.
fn opened_pixels(defaults: RawDefaults, interpolation: Interpolation) -> Vec<[f32; 4]> {
    let mut s: Session = crate::session();
    s.execute("edit.colorSettings", json!({"askOnMismatch": false, "askOnMissing": false})).unwrap();
    s.edit_prefs(|p| p.general.image_interpolation = interpolation);
    s.batch_raw_open = Some(defaults);
    file_cmds::open_bytes_as(&mut s, "IMG_0001.dng", &raw(), None, None).unwrap();
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds()).px.to_vec()
}

fn fit(mode: RawResize, width: f64, height: f64) -> RawDefaults {
    RawDefaults { resize_to_fit: true, resize_mode: mode, resize_width: width, resize_height: height, ..RawDefaults::default() }
}

#[test]
fn a_raw_opens_at_its_long_side_and_off_keeps_its_size() {
    assert_eq!(opened(RawDefaults::default()), (60, 40), "Resize to Fit is off by default");
    assert_eq!(opened(fit(RawResize::LongSide, 0.0, 10.0)), (10, 7), "Long Side 10 on 60 x 40, as 1000 on 6000 x 4000 gives 1000 x 667");
}

#[test]
fn the_resize_uses_the_image_interpolation_preference() {
    let shrink = fit(RawResize::LongSide, 0.0, 10.0);
    let smooth = opened_pixels(shrink.clone(), Interpolation::BicubicAutomatic);
    let nearest = opened_pixels(shrink, Interpolation::Nearest);
    assert_eq!(smooth.len(), nearest.len(), "both open at the size set");
    assert!(smooth != nearest, "Nearest Neighbor resamples differently from Bicubic Automatic");
}

#[test]
fn dont_enlarge_keeps_a_smaller_raw_at_its_size() {
    let mut bigger = fit(RawResize::LongSide, 0.0, 120.0);
    assert_eq!(opened(bigger.clone()), (120, 80), "without Don't Enlarge the raw grows");
    bigger.dont_enlarge = true;
    assert_eq!(opened(bigger.clone()), (60, 40));
    bigger.resize_height = 30.0;
    assert_eq!(opened(bigger), (30, 20), "Don't Enlarge still lets a raw shrink");
}

#[test]
fn each_mode_bounds_what_it_names() {
    let inside = |(w, h): (u32, u32), (bw, bh): (u32, u32)| w <= bw && h <= bh && (w == bw || h == bh);
    let size = |d: RawDefaults, w, h| d.resized(w, h).unwrap();
    // Width & Height fits the raw inside the box as it is; Dimensions turns the box to the raw.
    assert!(inside(size(fit(RawResize::WidthHeight, 20.0, 50.0), 60, 40), (20, 50)));
    assert!(inside(size(fit(RawResize::Dimensions, 20.0, 50.0), 60, 40), (50, 20)));
    assert!(inside(size(fit(RawResize::Dimensions, 20.0, 50.0), 40, 60), (20, 50)));
    let (w, h) = size(fit(RawResize::ShortSide, 0.0, 10.0), 60, 40);
    assert_eq!(w.min(h), 10, "Short Side sets the shorter side");
    assert!(w > h, "the raw keeps its shape");
    let megapixels = RawDefaults { resize_megapixels: 0.1, ..fit(RawResize::Megapixels, 0.0, 0.0) };
    let (w, h) = size(megapixels, 600, 400);
    assert!((f64::from(w * h) - 100_000.0).abs() < f64::from(w + h), "about 0.1 MP: {w} x {h}");
    let percent = RawDefaults { resize_percent: 50.0, ..fit(RawResize::Percentage, 0.0, 0.0) };
    assert_eq!(size(percent, 60, 40), (30, 20));
}

#[test]
fn prefs_set_refuses_sizes_outside_the_ranges_and_keeps_the_last_one() {
    let mut s = crate::session();
    let cases = [
        ("rawDefaults.resizeWidth", json!(2000.0), [json!(0.0), json!(65001.0), json!("wide")]),
        ("rawDefaults.resizeHeight", json!(65000.0), [json!(-1.0), json!(70000.0), json!(null)]),
        ("rawDefaults.resizeMegapixels", json!(0.1), [json!(0.05), json!(537.0), json!("5")]),
        ("rawDefaults.resizePercent", json!(999.99), [json!(0.0), json!(1000.0), json!(true)]),
        ("rawDefaults.resizeMode", json!("shortSide"), [json!("fit"), json!(1), json!("")]),
    ];
    for (path, valid, invalid) in cases {
        s.execute("prefs.set", json!({"path": path, "value": valid})).unwrap();
        for value in invalid {
            assert!(s.execute("prefs.set", json!({"path": path, "value": value})).is_err(), "{path} = {value}");
            assert_eq!(s.execute("prefs.get", json!({"path": path})).unwrap(), valid, "{path} keeps its value");
        }
    }
}

#[test]
fn saved_settings_without_resize_to_fit_load_with_it_off() {
    let mut s = crate::session();
    let saved = json!({"rawDefaults": {"resolution": 240, "sharpenFor": "screen"}});
    assert!(s.load_prefs_json(&saved.to_string()).unwrap().is_empty());
    let defaults = &s.prefs().raw_defaults;
    assert!(!defaults.resize_to_fit);
    assert_eq!(defaults.resized(6000, 4000), None);
}

#[test]
fn a_refused_resize_still_converts_the_bit_depth_and_smart_object_and_is_reported() {
    let mut s: Session = crate::session();
    s.execute("edit.colorSettings", json!({"askOnMismatch": false, "askOnMissing": false})).unwrap();
    let mut defaults = fit(RawResize::LongSide, 0.0, 65000.0);
    defaults.bit_depth = crate::prefs::RawDepth::Eight;
    defaults.open_as_smart_object = true;
    s.batch_raw_open = Some(defaults);
    let error = file_cmds::open_bytes_as(&mut s, "IMG_0001.dng", &raw(), None, None).unwrap_err();
    assert!(error.to_string().contains("megapixels"), "the resize refusal is still the error: {error}");
    let st = s.active().unwrap();
    assert!(st.doc.size.width.max(st.doc.size.height) < 65000, "the refused resize leaves the size alone");
    assert_eq!(st.doc.depth, photocraft_color::SampleType::U8, "Bit depth 8 still applies");
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(matches!(layer.content, photocraft_doc::LayerContent::Smart(_)), "Open as Smart Object still applies");
}

/// A settings file holds whatever it holds, and reads as the nearest value the field takes, as Resolution does, so `prefs.get`, the Preferences row and the open all see the same number (#23703 review).
#[test]
fn saved_resize_sizes_outside_their_ranges_load_as_the_nearest_end() {
    let saved = json!({"rawDefaults": {"resizeToFit": true, "resizeWidth": 0, "resizeHeight": 1e9, "resizeMegapixels": 0, "resizePercent": 5000}});
    let mut s = crate::session();
    assert!(s.load_prefs_json(&saved.to_string()).unwrap().is_empty());
    let d = s.prefs().raw_defaults.clone();
    assert_eq!((d.resize_width, d.resize_height), (*RawDefaults::RESIZE_PIXELS.start(), *RawDefaults::RESIZE_PIXELS.end()));
    assert_eq!(d.resize_megapixels, *RawDefaults::RESIZE_MEGAPIXELS.start());
    assert_eq!(d.resize_percent, *RawDefaults::RESIZE_PERCENT.end());
    // `prefs.set` already refuses such a value in the whole section, and keeps the last one.
    let mut s = crate::session();
    let section = json!({"resizeToFit": true, "resizeWidth": -5, "resizeHeight": 70000, "resizeMegapixels": 600, "resizePercent": 0});
    let error = s.execute("prefs.set", json!({"path": "rawDefaults", "value": section})).unwrap_err().to_string();
    assert!(error.contains("rawDefaults.resize"), "{error}");
    assert_eq!(s.prefs().raw_defaults, RawDefaults::default());
    // One key out of range is still refused, not clamped.
    assert!(s.execute("prefs.set", json!({"path": "rawDefaults.resizePercent", "value": 5000})).is_err());
}

/// More than one step of the open can fail: the error names every one, the first failure first.
#[test]
fn several_failed_open_steps_are_all_reported() {
    use crate::EngineError;
    assert!(file_cmds::joined_errors(Vec::new()).is_ok());
    let one = file_cmds::joined_errors(vec![EngineError::NoDocument]).unwrap_err();
    assert!(matches!(one, EngineError::NoDocument), "a single error is returned as it is");
    let two =
        file_cmds::joined_errors(vec![EngineError::Other("resize refused".into()), EngineError::Other("bit depth refused".into())]).unwrap_err().to_string();
    assert!(two.contains("resize refused") && two.contains("bit depth refused"), "{two}");
    assert!(two.find("resize refused") < two.find("bit depth refused"), "{two}");
}
