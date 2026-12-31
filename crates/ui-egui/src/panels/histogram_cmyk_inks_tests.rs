//! #30364: in a CMYK document the panel counts the inks the document holds, and its CMYK channel pools the four.

use photocraft_engine::Session;
use serde_json::json;

use super::*;
use crate::tone::{IMAGE, compute_panel_histograms};

const INKS: [HistChannel; 4] = [HistChannel::Cyan, HistChannel::Magenta, HistChannel::Yellow, HistChannel::Black];

/// A 40 × 20 CMYK document whose left half holds `left` and right half `right`.
fn halves(left: [f32; 4], right: [f32; 4]) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 20, "mode": "cmyk", "background": "white"})).unwrap();
    s.edit("inks", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, [c, m, y, k]) in [(0, left), (20, right)] {
            surface.fill_rect(photocraft_geom::Rect::from_xywh(x, 0, 20, 20), &[c, m, y, k, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn counted(s: &Session) -> Histograms {
    compute_panel_histograms(&s.active().unwrap().doc, IMAGE, ToneSpace::Cmyk, tone::MAX_CACHE_LEVEL)
}

/// The levels of `channel` that hold pixels, with their counts.
fn bars(h: &Histograms, channel: HistChannel) -> Vec<(usize, u32)> {
    bins(h, ColorMode::Cmyk, channel).iter().copied().enumerate().filter(|(_, n)| *n > 0).collect()
}

/// The level an ink is counted at: 255 is no ink.
fn level(ink: f32) -> usize {
    ((1.0 - ink) * 255.0).round() as usize
}

/// Inks that black generation from the displayed colour would split another way.
#[test]
fn known_inks_give_one_bar_each_at_their_level() {
    let inks = [0.6, 0.4, 0.2, 0.0];
    let h = counted(&halves(inks, inks));
    for (channel, ink) in INKS.into_iter().zip(inks) {
        let bars = bars(&h, channel);
        assert!(matches!(bars[..], [(at, 800)] if at.abs_diff(level(ink)) <= 1), "{channel:?}: {bars:?} for {ink}");
    }
}

#[test]
fn the_cmyk_channel_pools_the_inks_and_pixels_count_once() {
    let h = counted(&halves([1.0, 0.0, 0.0, 0.0], [0.0; 4]));
    assert_eq!(bars(&h, HistChannel::Composite), [(0, 400), (255, 2800)], "one full ink on half of the picture");
    assert_eq!(h.pixel_count, 800);
}

#[test]
fn a_selection_keeps_the_other_inks_out() {
    let mut s = halves([1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    let h = counted(&s);
    assert_eq!(bars(&h, HistChannel::Cyan), [(0, 400)]);
    assert_eq!(bars(&h, HistChannel::Magenta), [(255, 400)]);
}
