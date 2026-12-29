//! #30362: a 32-bit RGB document's Histogram panel counts gamma-encoded sRGB levels matching its
//! 8-bit source, while 8-bit, 16-bit, and adjustment-editor histograms stay unchanged.

use photocraft_doc::adjust::ToneSpace;
use serde_json::json;

use crate::PhotocraftApp;
use crate::tone::{self, HistScope, Histograms, IMAGE};

fn test_doc(bits: Option<u32>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    // Left half grey 64, right half grey 192.
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#404040"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 0, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#c0c0c0"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    // 50 x 50 red square in the top-left corner on layer "Red".
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    // Invert adjustment layer on top.
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    if let Some((cmd, p)) = match bits {
        Some(16) => Some(("image.mode.bits16", json!({}))),
        Some(32) => Some(("image.mode.bits32", json!({"flatten": true}))),
        _ => None,
    } {
        app.run(cmd, p).unwrap();
    }
    app
}

fn mean_and_median(bins: &[u32; 256]) -> (f64, usize) {
    let total: u64 = bins.iter().map(|&v| u64::from(v)).sum();
    let sum: f64 = bins.iter().enumerate().map(|(i, &v)| i as f64 * u64::from(v) as f64).sum();
    let half = total.div_ceil(2);
    let mut acc = 0u64;
    let mut median = 0;
    for (i, &v) in bins.iter().enumerate() {
        acc += u64::from(v);
        if acc >= half {
            median = i;
            break;
        }
    }
    (sum / total as f64, median)
}

fn stats(h: &Histograms) -> [(f64, usize); 5] {
    [mean_and_median(&h.ch[0]), mean_and_median(&h.ch[1]), mean_and_median(&h.ch[2]), mean_and_median(&h.ch[3]), mean_and_median(&h.lum)]
}

#[test]
fn float_rgb_histogram_matches_8_bit_mean_and_median_across_channels() {
    let app8 = test_doc(None);
    let app16 = test_doc(Some(16));
    let app32 = test_doc(Some(32));

    let h8 = tone::compute_histograms(&app8.session.active().unwrap().doc, IMAGE, ToneSpace::Rgb, HistScope::Selection);
    let h16 = tone::compute_histograms(&app16.session.active().unwrap().doc, IMAGE, ToneSpace::Rgb, HistScope::Selection);
    let h32 = tone::compute_histograms(&app32.session.active().unwrap().doc, IMAGE, ToneSpace::Rgb, HistScope::Selection);

    let s8 = stats(&h8);
    let s16 = stats(&h16);
    let s32 = stats(&h32);

    for (idx, name) in ["RGB", "Red", "Green", "Blue", "Luminosity"].iter().enumerate() {
        assert!((s16[idx].0 - s8[idx].0).abs() <= 1.0 && s16[idx].1.abs_diff(s8[idx].1) <= 1, "16-bit {name}: {:?} vs {:?}", s16[idx], s8[idx]);
        assert!((s32[idx].0 - s8[idx].0).abs() <= 1.0 && s32[idx].1.abs_diff(s8[idx].1) <= 1, "32-bit {name}: {:?} vs {:?}", s32[idx], s8[idx]);
    }
}

#[test]
fn adjustment_editor_histograms_keep_linear_f32_bins() {
    let mut app32 = test_doc(Some(32));
    app32.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    let levels_id = app32.session.active().unwrap().active_layer.unwrap();
    let editor = tone::histograms_with_scope(&mut app32, tone::HistSource::BelowLayer(levels_id), ToneSpace::Rgb, HistScope::WholeInput);
    let (mean_rgb, median_rgb) = mean_and_median(&editor.ch[0]);
    // Linear bins keep grey 63 around level 13 and mean ~77.6 (not gamma ~124.4 / median 63).
    assert!(mean_rgb < 90.0 && median_rgb < 20, "editor histogram keeps linear counts: mean {mean_rgb}, median {median_rgb}");
}
