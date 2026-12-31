//! The Histogram panel counts pure red at Luminosity 76 and cyan at 179 in an 8-bit RGB document, greys at their level,
//! and the Color Sampler marks agree with the bars. Colours that were not measured keep their weighted-sum level, and so
//! do the channel counts the Levels, Curves and Threshold editors read, the other colour spaces, Indexed and
//! Multichannel documents and 16/32-bit documents.

use photocraft_doc::adjust::ToneSpace;
use photocraft_doc::{ColorMode, SampleType};
use serde_json::json;

use super::histogram_panel::{HistChannel, channel_level};
use crate::PhotocraftApp;
use crate::tone::{self, HistScope};

const PIXELS: u32 = 40 * 20;

fn histograms(background: &str, depth: u32, space: ToneSpace) -> tone::Histograms {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 20, "depth": depth, "background": background})).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.mode, ColorMode::Rgb);
    tone::compute_histograms(doc, tone::IMAGE, space, HistScope::WholeInput)
}

/// The one level the whole document sits at in `bins`.
fn only_level(bins: &[u32; 256]) -> usize {
    let used: Vec<usize> = (0..256).filter(|&level| bins[level] != 0).collect();
    assert_eq!(used.len(), 1, "one colour fills the document: {used:?}");
    assert_eq!(bins[used[0]], PIXELS);
    used[0]
}

fn sampler(rgb: [u8; 3], channel: HistChannel) -> u8 {
    channel_level(
        ColorMode::Rgb,
        SampleType::U8,
        channel,
        [rgb[0], rgb[1], rgb[2]].map(|v| f32::from(v) / 255.0).into_iter().chain([1.0]).collect::<Vec<_>>().try_into().unwrap(),
    )
}

#[test]
fn pure_red_counts_at_76_and_cyan_at_179_in_8_bit_rgb() {
    assert_eq!(only_level(&histograms("#ff0000", 8, ToneSpace::Rgb).lum), 76);
    assert_eq!(only_level(&histograms("#00ffff", 8, ToneSpace::Rgb).lum), 179);
}

#[test]
fn neutral_greys_keep_their_level() {
    for grey in [0u8, 1, 63, 64, 127, 128, 129, 200, 254, 255] {
        let h = histograms(&format!("#{grey:02x}{grey:02x}{grey:02x}"), 8, ToneSpace::Rgb);
        assert_eq!(only_level(&h.lum), usize::from(grey), "grey {grey}");
        assert_eq!(sampler([grey; 3], HistChannel::Luminosity), grey, "sampler on grey {grey}");
    }
}

/// A Color Sampler mark sits on the bar of the same colour.
#[test]
fn the_sampler_marks_the_level_of_the_bar() {
    for (hex, rgb) in [
        ("#ff0000", [255, 0, 0]),
        ("#00ffff", [0, 255, 255]),
        ("#00ff00", [0, 255, 0]),
        ("#0000ff", [0, 0, 255]),
        ("#ffff00", [255, 255, 0]),
        ("#ff00ff", [255, 0, 255]),
    ] {
        let bar = only_level(&histograms(hex, 8, ToneSpace::Rgb).lum);
        assert_eq!(usize::from(sampler(rgb, HistChannel::Luminosity)), bar, "{hex}");
    }
    assert_eq!(sampler([255, 0, 0], HistChannel::Luminosity), 76);
    assert_eq!(sampler([0, 255, 255], HistChannel::Luminosity), 179);
}

/// Colours the issue did not measure (anything but pure red, cyan and the neutral greys) keep the level the weighted sum
/// gave them, in the bars and in the sampler marks.
#[test]
fn other_colours_are_within_one_level_of_the_old_sum() {
    for r in (0..=255u32).step_by(15) {
        for g in (0..=255u32).step_by(15) {
            for b in (0..=255u32).step_by(15) {
                if (r == g && g == b) || [r, g, b] == [255, 0, 0] || [r, g, b] == [0, 255, 255] {
                    continue;
                }
                let old = ((r as f32 / 255.0 * 0.30 + g as f32 / 255.0 * 0.59 + b as f32 / 255.0 * 0.11) * 255.0).round() as i32;
                let new = i32::from(sampler([r as u8, g as u8, b as u8], HistChannel::Luminosity));
                assert_eq!(old, new, "{r},{g},{b}");
            }
        }
    }
    // RGB (0, 0, 50) sits on a half of the exact sum, which the whole-number formula would move: it stays at 6.
    assert_eq!(sampler([0, 0, 50], HistChannel::Luminosity), 6);
    assert_eq!(only_level(&histograms("#000032", 8, ToneSpace::Rgb).lum), 6);
}

/// A composite sample between levels (blending at partial opacity) only rounds to pure red or a grey: it was not
/// measured, so it keeps the rounded weighted sum. RGB (254.75, 0.25, 0.25) stays at 77, not pure red's 76.
#[test]
fn a_sample_between_levels_keeps_the_old_sum() {
    let v = |level: f32| level / 255.0;
    assert_eq!(tone::luminosity_bin(true, [v(254.75), v(0.25), v(0.25)]), 77);
    assert_eq!(tone::luminosity_bin(true, [v(255.0), v(0.0), v(0.0)]), 76, "pure red itself");
}

/// Colours that are not on a half keep today's levels too.
#[test]
fn colours_off_a_tie_keep_their_level() {
    for (hex, level) in [("#00ff00", 150), ("#0000ff", 28), ("#ffff00", 227), ("#ff00ff", 105), ("#ff8000", 152), ("#336699", 92)] {
        assert_eq!(only_level(&histograms(hex, 8, ToneSpace::Rgb).lum), level, "{hex}");
    }
}

/// The counts the Levels, Curves and Threshold editors read (`ch`: the channel mean, red, green and blue) are not
/// touched, nor is the red, green, blue and RGB channel selection of the panel.
#[test]
fn editor_channel_counts_are_unchanged() {
    for (hex, mean, rgb) in [("#ff0000", 85, [255, 0, 0]), ("#00ffff", 170, [0, 255, 255]), ("#808080", 128, [128; 3]), ("#3f3f3f", 63, [63; 3])] {
        let h = histograms(hex, 8, ToneSpace::Rgb);
        assert_eq!(h.ch.len(), 4);
        assert_eq!(only_level(&h.ch[0]), mean, "{hex} mean");
        for c in 0..3 {
            assert_eq!(only_level(&h.ch[c + 1]), rgb[c], "{hex} channel {c}");
            assert_eq!(usize::from(sampler(rgb.map(|v| v as u8), [HistChannel::Red, HistChannel::Green, HistChannel::Blue][c])), rgb[c]);
        }
        assert_eq!(usize::from(sampler(rgb.map(|v| v as u8), HistChannel::Composite)), mean);
    }
}

/// 16- and 32-bit documents, Indexed and Multichannel documents, and the CMYK and Lab counts keep the weighted sum they
/// had (not measured).
#[test]
fn deeper_documents_and_other_spaces_keep_their_levels() {
    for depth in [16, 32] {
        assert_eq!(only_level(&histograms("#ff0000", depth, ToneSpace::Rgb).lum), 77, "red at {depth} bit");
        assert_eq!(only_level(&histograms("#00ffff", depth, ToneSpace::Rgb).lum), 179, "cyan at {depth} bit");
        assert_eq!(only_level(&histograms("#808080", depth, ToneSpace::Rgb).lum), 128, "grey at {depth} bit");
    }
    for depth in [SampleType::U16, SampleType::F32] {
        assert_eq!(channel_level(ColorMode::Rgb, depth, HistChannel::Luminosity, [1.0, 0.0, 0.0, 1.0]), 77, "sampler on red at {depth:?}");
    }
    for space in [ToneSpace::Cmyk, ToneSpace::Lab] {
        assert_eq!(only_level(&histograms("#ff0000", 8, space).lum), 77, "red counted in {space:?}");
    }
    // Indexed and Multichannel documents are counted in the RGB space but are not RGB documents.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 20, "depth": 8, "background": "#ff0000"})).unwrap();
    app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.mode, ColorMode::Indexed);
    let h = tone::compute_histograms(doc, tone::IMAGE, ToneSpace::Rgb, HistScope::WholeInput);
    assert_eq!(only_level(&h.lum), 77, "red in an Indexed document");
    for mode in [ColorMode::Indexed, ColorMode::Multichannel] {
        assert_eq!(channel_level(mode, SampleType::U8, HistChannel::Luminosity, [1.0, 0.0, 0.0, 1.0]), 77, "sampler on red in {mode:?}");
    }
}
