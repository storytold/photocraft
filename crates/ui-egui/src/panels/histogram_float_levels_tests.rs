//! #30362: a 32-bit RGB document's Histogram panel counts gamma-encoded sRGB levels matching its
//! 8-bit source, while 8-bit, 16-bit, and adjustment-editor histograms stay unchanged.

use photocraft_doc::adjust::ToneSpace;
use serde_json::json;

use photocraft_color::ColorMode;

use crate::PhotocraftApp;
use crate::panels::histogram_panel::{HistChannel, sampler_markers};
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
    // Linear bins: half the pixels are the inverted 192 grey (63, linear level 13), 37.5% the inverted 64 grey (191, level 133)
    // and 12.5% the inverted red (RGB bin 170), so the mean is 77.6 and the median 13. A gamma-encoded count would have a mean of about
    // 124 and a median of 63, a darkened one a lower mean.
    assert!((mean_rgb - 77.6).abs() <= 1.0 && median_rgb.abs_diff(13) <= 1, "editor histogram keeps linear counts: mean {mean_rgb}, median {median_rgb}");
}

/// A uniform grey document at 8 bits or 32 (flattened), with one Point Sample Color Sampler on it.
fn grey_doc_with_sampler(hex: &str, bits32: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    app.run("edit.fill", json!({"color": hex})).unwrap();
    if bits32 {
        app.run("image.mode.bits32", json!({"flatten": true})).unwrap();
    }
    app.run("view.colorSamplers.add", json!({"x": 8, "y": 8})).unwrap();
    app
}

fn peak(bins: &[u32; 256]) -> usize {
    bins.iter().enumerate().max_by_key(|(_, n)| **n).map_or(0, |(i, _)| i)
}

/// The Color Sampler marker and the histogram peak of the same uniform grey, by channel, on `app`.
fn marker_and_peak(app: &mut Box<PhotocraftApp>, channel: HistChannel) -> (f32, usize) {
    let h = tone::compute_histograms(&app.session.active().unwrap().doc, IMAGE, ToneSpace::Rgb, HistScope::Selection);
    let marks = sampler_markers(app, ColorMode::Rgb, channel);
    assert_eq!(marks.len(), 1);
    (marks[0].0, peak(crate::panels::histogram_panel::bins(&h, ColorMode::Rgb, channel)))
}

#[test]
fn float_rgb_sampler_marker_sits_on_the_histogram_peak() {
    for (hex, level) in [("#808080", 128), ("#050505", 5)] {
        let mut app8 = grey_doc_with_sampler(hex, false);
        let mut app32 = grey_doc_with_sampler(hex, true);
        for channel in [HistChannel::Composite, HistChannel::Red, HistChannel::Green, HistChannel::Blue, HistChannel::Luminosity] {
            let (m8, p8) = marker_and_peak(&mut app8, channel);
            let (m32, p32) = marker_and_peak(&mut app32, channel);
            assert!((m8 - p8 as f32).abs() <= 1.0, "8-bit {hex} {channel:?}: marker {m8}, peak {p8}");
            assert!((m32 - p32 as f32).abs() <= 1.0, "32-bit {hex} {channel:?}: marker {m32}, peak {p32}");
            assert!((m32 - level as f32).abs() <= 1.0, "32-bit {hex} {channel:?}: marker {m32} is the 8-bit level {level}");
        }
    }
}

#[test]
fn float_rgb_sampler_marker_bins_non_finite_channels_like_the_histogram() {
    for px in [[f32::INFINITY; 3], [f32::INFINITY, f32::NAN, f32::NEG_INFINITY]] {
        let mut app = grey_doc_with_sampler("#808080", true);
        app.session
            .edit("paint", |d, layer| {
                let surface = layer.and_then(|id| d.layer_mut(id)).and_then(|l| l.surface_mut()).unwrap();
                surface.fill_rect(photocraft_geom::Rect::new(0, 0, 16, 16), &[px[0], px[1], px[2], 1.0]);
                Ok(())
            })
            .unwrap();
        for channel in [HistChannel::Composite, HistChannel::Red, HistChannel::Green, HistChannel::Blue, HistChannel::Luminosity] {
            let (marker, peak) = marker_and_peak(&mut app, channel);
            assert!((marker - peak as f32).abs() <= 1.0, "{px:?} {channel:?}: marker {marker}, peak {peak}");
        }
    }
}
