//! #14244: Color Settings › Advanced Controls › Desaturate Monitor Colors By: a checkbox (off by
//! default) and a whole percent 0 to 100 (20 by default). `edit.colorSettings` reads and changes
//! it, refuses values out of range or of the wrong type, and older settings load as off / 20. When
//! on, the canvas display (CPU and GPU) is desaturated by that percent; document pixels are not.

use super::*;
use crate::display_color::CanvasDisplay;
use photocraft_color::{Color, SampleType};
use photocraft_doc::{Document, Size};
use photocraft_geom::Rect;

const CMD: &str = "edit.colorSettings";

fn settings(s: &Session) -> (u32, bool) {
    let c = &s.color().settings;
    (c.desaturate_monitor_colors, c.desaturate_monitor_colors_on)
}

/// An untagged 8-bit RGB document filled with red 200,30,30: shown in the working sRGB, so on the
/// tests' sRGB monitor its display is the identity until desaturation is on.
fn red_doc() -> Document {
    Document::with_background("t", Size::new(4, 4), ColorMode::Rgb, SampleType::U8, Color::rgb(200.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0))
}

/// One opaque pixel of `rgb` (0..255) through the CPU canvas display.
fn shown(d: &CanvasDisplay, rgb: [u8; 3]) -> [u8; 4] {
    let px = vec![[f32::from(rgb[0]) / 255.0, f32::from(rgb[1]) / 255.0, f32::from(rgb[2]) / 255.0, 1.0]];
    let img = d.to_rgba8(&photocraft_compose::Buffer { rect: Rect::new(0, 0, 1, 1), px });
    [img.pixels[0], img.pixels[1], img.pixels[2], img.pixels[3]]
}

/// Red 200,30,30 desaturated by `k` toward its Rec. 709 luma.
fn expected(k: f32) -> [u8; 3] {
    let [r, g, b] = [200.0f32, 30.0, 30.0];
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    [r, g, b].map(|v| (v + (y - v) * k).round() as u8)
}

#[test]
fn defaults_are_off_at_20_percent() {
    let s = crate::session();
    assert_eq!(settings(&s), (20, false));
    assert_eq!(s.color().settings.monitor_desaturation(), 0.0);
    let r = crate::session().execute(CMD, json!({})).unwrap();
    assert_eq!(r["settings"]["desaturateMonitorColors"], 20);
    assert_eq!(r["settings"]["desaturateMonitorColorsOn"], false);
}

#[test]
fn a_percent_checks_the_box_and_a_bool_sets_it_alone() {
    let mut s = crate::session();
    s.execute(CMD, json!({"desaturateMonitorColors": 35})).unwrap();
    assert_eq!(settings(&s), (35, true), "a value is the field's and checks the box");
    s.execute(CMD, json!({"desaturateMonitorColors": false})).unwrap();
    assert_eq!(settings(&s), (35, false), "the box off keeps the value");
    s.execute(CMD, json!({"desaturateMonitorColorsOn": true})).unwrap();
    assert_eq!(settings(&s), (35, true));
    assert!((s.color().settings.monitor_desaturation() - 0.35).abs() < 1e-6);
    s.execute(CMD, json!({"desaturateMonitorColors": 0, "desaturateMonitorColorsOn": false})).unwrap();
    assert_eq!(settings(&s), (0, false), "the box can be sent off with a value");
    s.execute(CMD, json!({"desaturateMonitorColors": 100})).unwrap();
    assert_eq!(settings(&s), (100, true), "100 is in range");
    s.execute(CMD, json!({"desaturateMonitorColors": 12.6})).unwrap();
    assert_eq!(settings(&s), (13, true), "a fraction rounds to a whole percent");
}

#[test]
fn out_of_range_or_wrong_type_params_are_refused() {
    let mut s = crate::session();
    s.execute(CMD, json!({"desaturateMonitorColors": 40})).unwrap();
    for bad in [
        json!({"desaturateMonitorColors": 150}),
        json!({"desaturateMonitorColors": -5}),
        json!({"desaturateMonitorColors": 100.5}),
        json!({"desaturateMonitorColors": "20"}),
        json!({"desaturateMonitorColors": [20]}),
        json!({"desaturateMonitorColors": f64::MAX}),
        json!({"desaturateMonitorColorsOn": "yes"}),
        json!({"desaturateMonitorColorsOn": 1}),
    ] {
        assert!(s.execute(CMD, bad.clone()).is_err(), "{bad}");
        assert_eq!(settings(&s), (40, true), "{bad} changed nothing");
    }
}

#[test]
fn older_settings_load_off_at_20_and_a_stored_value_past_100_is_reported() {
    let mut old = serde_json::to_value(ColorSettings::default()).unwrap();
    let map = old.as_object_mut().unwrap();
    map.remove("desaturateMonitorColors");
    map.remove("desaturateMonitorColorsOn");
    let loaded: ColorSettings = serde_json::from_value(old).unwrap();
    assert_eq!((loaded.desaturate_monitor_colors, loaded.desaturate_monitor_colors_on), (20, false));
    assert_eq!(loaded, ColorSettings::default());

    let saved = ColorSettings { desaturate_monitor_colors: 30, desaturate_monitor_colors_on: true, ..ColorSettings::default() };
    let back: ColorSettings = serde_json::from_value(serde_json::to_value(&saved).unwrap()).unwrap();
    assert_eq!(back, saved, "saved and loaded unchanged");

    let wrong = ColorSettings { desaturate_monitor_colors: 150, ..ColorSettings::default() };
    assert!(validate_settings(&wrong).is_err());
}

/// A settings file holding a percent past 100 (hand-edited) loads as 20 and is reported, as an
/// out-of-range gamma or dot gain is: otherwise `validate_settings` refused every later edit.
#[test]
fn a_saved_percent_past_100_loads_as_20_and_is_reported() {
    use crate::prefs::SavedPrefsExt as _;
    let mut s = crate::session();
    let mut file: Value = serde_json::from_str(&s.prefs_to_json()).unwrap();
    file["colorSettings"]["desaturateMonitorColors"] = json!(150);
    file["colorSettings"]["desaturateMonitorColorsOn"] = json!(true);
    let invalid = s.load_prefs_json(&file.to_string()).unwrap();
    assert!(
        invalid.iter().any(|i| i.keys == ["colorSettings", "desaturateMonitorColors"] && i.value == json!(150)),
        "the value is reported: {:?}",
        invalid.iter().map(|i| &i.keys).collect::<Vec<_>>()
    );
    assert_eq!(settings(&s), (20, true), "the percent loads as 20; the box keeps its saved state");
    s.execute(CMD, json!({"bpc": false})).unwrap();
    s.execute(CMD, json!({"desaturateMonitorColorsOn": false})).unwrap();
    assert_eq!(settings(&s), (20, false));
}

#[test]
fn a_named_setup_turns_it_off_at_20() {
    let mut s = crate::session();
    s.execute(CMD, json!({"desaturateMonitorColors": 60})).unwrap();
    let setup = s.color().preset_settings(&s.color().settings, "North America General Purpose 2").unwrap();
    assert_eq!((setup.desaturate_monitor_colors, setup.desaturate_monitor_colors_on), (20, false));
    let r = s.execute(CMD, json!({"preset": "North America General Purpose 2"})).unwrap();
    assert_eq!(settings(&s), (20, false));
    assert_eq!(r["preset"], "North America General Purpose 2");
    // Changed afterwards, the values are Custom.
    let r = s.execute(CMD, json!({"desaturateMonitorColorsOn": true})).unwrap();
    assert_eq!(r["preset"], CUSTOM_SETTINGS);
}

#[test]
fn the_cpu_display_is_desaturated_by_the_percent() {
    let mut s = crate::session();
    let doc = red_doc();
    let d = s.color().canvas_display(&doc).unwrap();
    assert!(d.is_identity(), "off: sRGB on the sRGB monitor shows the values as they are");
    assert_eq!(shown(&d, [200, 30, 30]), [200, 30, 30, 255]);

    for (percent, k) in [(50, 0.5), (100, 1.0), (20, 0.2)] {
        s.execute(CMD, json!({"desaturateMonitorColors": percent})).unwrap();
        let d = s.color().canvas_display(&doc).unwrap();
        assert!(!d.is_identity(), "{percent} %");
        let [r, g, b, a] = shown(&d, [200, 30, 30]);
        assert_eq!([r, g, b], expected(k), "{percent} %");
        assert_eq!(a, 255, "alpha kept");
    }
    // 100 % is gray.
    s.execute(CMD, json!({"desaturateMonitorColors": 100})).unwrap();
    let d = s.color().canvas_display(&doc).unwrap();
    let [r, g, b, _] = shown(&d, [200, 30, 30]);
    assert!(r == g && g == b, "{r} {g} {b}");
    // The premultiplied path the canvas uploads through agrees.
    let mut out = [[0u8; 4]; 1];
    d.premultiplied_rgba8(&[[200.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0]], &mut out);
    assert_eq!(out[0], [r, g, b, 255]);

    // The box off again: the display is the identity again (the cache is keyed by the setting).
    s.execute(CMD, json!({"desaturateMonitorColorsOn": false})).unwrap();
    assert!(s.color().canvas_display(&doc).unwrap().is_identity());
    assert_eq!(shown(&s.color().canvas_display(&doc).unwrap(), [200, 30, 30]), [200, 30, 30, 255]);
}

#[test]
fn the_gpu_display_lut_is_desaturated_too() {
    let mut s = crate::session();
    let doc = red_doc();
    assert_eq!(s.color().gpu_canvas_lut_for(&doc, 33, None).unwrap(), None, "off: no LUT on the identity");
    let sig_off = s.color().display_signature(&doc);
    s.execute(CMD, json!({"desaturateMonitorColors": 100})).unwrap();
    assert_ne!(s.color().display_signature(&doc), sig_off, "the GPU LUT is rebuilt");
    assert!(s.color().gpu_canvas_matrix_shaper_for(&doc, None).unwrap().is_none(), "the LUT path carries it");
    let lut = s.color().gpu_canvas_lut_for(&doc, 33, None).unwrap().expect("a LUT while desaturating");
    let n = 33;
    let texel = |r: usize, g: usize, b: usize| {
        let i = (r + g * n + b * n * n) * 4;
        [lut[i], lut[i + 1], lut[i + 2]]
    };
    let y = |rgb: [f32; 3]| (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]).round() as u8;
    assert_eq!(texel(n - 1, 0, 0), [y([255.0, 0.0, 0.0]); 3], "pure red shows as its gray");
    assert_eq!(texel(0, n - 1, 0), [y([0.0, 255.0, 0.0]); 3]);
    assert_eq!(texel(n - 1, n - 1, n - 1), [255; 3], "white stays white");
    assert_eq!(texel(0, 0, 0), [0; 3], "black stays black");

    s.execute(CMD, json!({"desaturateMonitorColors": 50})).unwrap();
    let lut = s.color().gpu_canvas_lut_for(&doc, 33, None).unwrap().unwrap();
    let red = [lut[(n - 1) * 4], lut[(n - 1) * 4 + 1], lut[(n - 1) * 4 + 2]];
    let yr = 0.2126f32 * 255.0;
    assert_eq!(red, [(255.0 + (yr - 255.0) * 0.5).round() as u8, (yr * 0.5).round() as u8, (yr * 0.5).round() as u8]);
}

#[test]
fn document_pixels_are_unchanged() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "backgroundColor", "backgroundColor": [0.784, 0.118, 0.118]})).unwrap();
    let pixel = |s: &mut Session| s.execute("document.pixel", json!({"x": 3, "y": 3})).unwrap();
    let before = pixel(&mut s);
    s.execute(CMD, json!({"desaturateMonitorColors": 100})).unwrap();
    assert_eq!(pixel(&mut s), before, "the document's pixels keep their colour");
    let d = s.color().canvas_display(&s.active().unwrap().doc).unwrap();
    let [r, g, b, _] = shown(&d, [200, 30, 30]);
    assert!(r == g && g == b, "while the display shows them gray");
}

#[test]
fn non_identity_display_keeps_matrix_shaper_when_desaturating() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "profile": "display-p3"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    assert!(s.color().gpu_canvas_matrix_shaper_for(&doc, None).unwrap().is_some(), "off: uses matrix/shaper");

    s.execute(CMD, json!({"desaturateMonitorColors": 50})).unwrap();
    assert!(s.color().gpu_canvas_matrix_shaper_for(&doc, None).unwrap().is_some(), "desaturation keeps the matrix/shaper path");
}
