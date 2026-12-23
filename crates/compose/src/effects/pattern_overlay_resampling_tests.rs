//! #14961 - BUG-LAYER-STYLE-PATTERN-OVERLAY-RESAMPLING.
//!
//! The issue's test document: 400 x 300 px, RGB 8 bit, white Background, an orange
//! (255, 128, 0) pixel layer covering x 100..299, y 75..224, with a Pattern Overlay of a
//! 20 x 20 tile (quadrants red top-left, green top-right, blue bottom-left, black bottom-right,
//! one white pixel at tile (0, 0)), Normal 100 %, angle 0, Link with Layer off. Rows are read at
//! y 150 from x 100, columns at x 110 from y 75. The expected runs are the reference
//! application's measurements from the issue; the scale and phase samples are covered here, the
//! rotated ones are still open on the issue.

use photocraft_color::{BlendMode, Color, ColorMode, SampleType};
use photocraft_doc::{Document, Effect, Fill, FxCommon, Layer, LayerContent, Pattern, PixelFormat, Surface};
use photocraft_geom::{Rect, Size};

const R: [u8; 3] = [255, 0, 0];
const G: [u8; 3] = [0, 255, 0];
const B: [u8; 3] = [0, 0, 255];
const K: [u8; 3] = [0, 0, 0];
const W: [u8; 3] = [255, 255, 255];

/// The issue's 20 x 20 test pattern.
fn quadrants() -> Pattern {
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(Rect::new(0, 0, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
    s.fill_rect(Rect::new(10, 0, 20, 10), &[0.0, 1.0, 0.0, 1.0]);
    s.fill_rect(Rect::new(0, 10, 10, 20), &[0.0, 0.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(10, 10, 20, 20), &[0.0, 0.0, 0.0, 1.0]);
    s.fill_rect(Rect::new(0, 0, 1, 1), &[1.0, 1.0, 1.0, 1.0]);
    Pattern::new("Quadrants", s, 20, 20)
}

/// The colour of the test pattern's texel at whole tile coordinates (wrapping), read from the
/// description above rather than from the sampler.
fn texel(u: i32, v: i32) -> [f32; 3] {
    let (u, v) = (u.rem_euclid(20), v.rem_euclid(20));
    let c = match (u, v) {
        (0, 0) => W,
        (0..=9, 0..=9) => R,
        (_, 0..=9) => G,
        (0..=9, _) => B,
        _ => K,
    };
    c.map(|v| f32::from(v) / 255.0)
}

fn overlay(pattern: &Pattern, scale: f32, angle: f32, link: bool, phase: (f32, f32)) -> Effect {
    Effect::PatternOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), name: pattern.name.clone(), id: pattern.id.clone(), scale, angle, link, phase }
}

fn doc_with(layer: Layer, pattern: Pattern) -> Document {
    let mut d = Document::with_background("Pattern Overlay", Size::new(400, 300), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    d.patterns.push(pattern);
    d.layers.push(layer);
    d
}

/// The test document with a Pattern Overlay at `scale` (a fraction) and `phase`.
fn shape_doc(scale: f32, phase: (f32, f32)) -> Document {
    let pattern = quadrants();
    let mut l = Layer::raster("Shape", PixelFormat::RGBA8);
    if let Some(s) = l.surface_mut() {
        s.fill_rect(Rect::new(100, 75, 300, 225), &[1.0, 128.0 / 255.0, 0.0, 1.0]);
    }
    l.effects.items = vec![overlay(&pattern, scale, 0.0, false, phase)];
    doc_with(l, pattern)
}

/// `runs` of (count, colour) laid end to end.
fn expand(runs: &[(usize, [u8; 3])]) -> Vec<[u8; 3]> {
    runs.iter().flat_map(|&(n, c)| std::iter::repeat_n(c, n)).collect()
}

/// RGB levels of `len` pixels from (`x`, `y`), stepping along the row or down the column.
fn read(d: &Document, x: i32, y: i32, len: usize, column: bool) -> Vec<[u8; 3]> {
    let n = len as i32;
    let rect = if column { Rect::new(x, y, x + 1, y + n) } else { Rect::new(x, y, x + n, y + 1) };
    let px = &crate::render(d, rect).px;
    let level = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    px.iter().map(|p| [level(p[0]), level(p[1]), level(p[2])]).collect()
}

fn assert_runs(what: &str, got: &[[u8; 3]], want: &[[u8; 3]]) {
    assert_eq!(got.len(), want.len(), "{what}");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!(g.iter().zip(w).all(|(a, b)| a.abs_diff(*b) <= 2), "{what} pixel {i}: got {g:?}, reference {w:?}\n got {got:?}\nwant {want:?}");
    }
}

/// The issue's row (y 150 from x 100) or column (x 110 from y 75) against the measured runs.
fn check(what: &str, scale: f32, phase: (f32, f32), column: bool, runs: &[(usize, [u8; 3])]) {
    let want = expand(runs);
    let (x, y) = if column { (110, 75) } else { (100, 150) };
    let got = read(&shape_doc(scale, phase), x, y, want.len(), column);
    assert_runs(what, &got, &want);
}

/// Done when: Scale 200 puts one 50 % pixel before each quadrant edge, not two mixed ones.
#[test]
fn scale_200_has_one_mixed_pixel_per_edge() {
    let kb = [0, 0, 128];
    check("scale 200 row", 2.0, (0.0, 0.0), false, &[(19, K), (1, kb), (19, B), (1, kb), (1, K)]);
    let kg = [0, 128, 0];
    check("scale 200 column", 2.0, (0.0, 0.0), true, &[(4, K), (1, kg), (19, G), (1, kg), (19, K), (1, kg), (6, G)]);
}

/// Done when: Scale 150 mixes one pixel per edge by a third, and row y 150 lands on the tile's
/// first row alone (with the white marker), not between its first and last rows.
#[test]
fn scale_150_samples_at_pixel_indices() {
    let rg = [170, 85, 0];
    check("scale 150 row", 1.5, (0.0, 0.0), false, &[(4, R), (1, rg), (14, G), (1, [85, 255, 85]), (1, W), (1, [255, 86, 86]), (12, R), (1, rg), (6, G)]);
    check("scale 150 column", 1.5, (0.0, 0.0), true, &[(14, K), (1, [0, 85, 0]), (14, G), (1, [0, 170, 0]), (14, K), (1, [0, 85, 0]), (6, G)]);
}

/// A bilinear edge transition spans one texel, so higher magnification can mix several document
/// pixels. The wrap at x = 130 for Scale 325 ends in pure red on that pixel's integer index.
#[test]
fn scale_325_keeps_a_wider_transition_aligned_to_pixel_indices() {
    let row = read(&shape_doc(3.25, (0.0, 0.0)), 124, 150, 12, false);
    assert_eq!(row.first(), Some(&G));
    assert_eq!(row.last(), Some(&R));
    let mixed = row.iter().filter(|p| p[0] > 0 && p[1] > 0).count();
    assert!(mixed > 1, "magnification can produce multiple mixed pixels: {row:?}");
    assert!(row[5][0] > 0 && row[5][1] > 0, "the pixel immediately before the wrap is mixed: {row:?}");
    assert_eq!(row[6], R, "the texel at the wrap is pure at its scaled index");
}

/// Done when: a whole-pixel phase moves the Scale 200 tile without adding mixed pixels.
#[test]
fn scale_200_with_phase_keeps_one_mixed_pixel_per_edge() {
    let kb = [0, 0, 128];
    check("scale 200 phase 10 / 0 row", 2.0, (10.0, 0.0), false, &[(9, B), (1, kb), (19, K), (1, kb), (19, B), (1, kb), (1, K)]);
}

/// Done when: a half-pixel phase rounds to a whole pixel (25.5 to 26), so no pixel is mixed.
#[test]
fn half_pixel_phase_rounds_to_a_whole_pixel() {
    check("phase 25.5 / 0 row", 1.0, (25.5, 0.0), false, &[(6, K), (10, B), (10, K), (5, B)]);
}

/// Done when: Scale 50 and 100 with whole-pixel phases stay as they were (the issue measured
/// them equal already): at 100 % every pixel is one texel, at 50 % the mean of a 2 x 2 block of
/// texels.
#[test]
fn whole_pixel_phases_at_100_and_50_percent_are_unchanged() {
    for (scale, phase) in [(1.0, (0.0, 0.0)), (1.0, (5.0, 3.0)), (1.0, (-5.0, 0.0)), (0.5, (0.0, 0.0)), (0.5, (5.0, 3.0))] {
        let d = shape_doc(scale, phase);
        let k = (1.0 / scale).round() as i32;
        let (px, py) = (phase.0 as i32, phase.1 as i32);
        let expect = |x: i32, y: i32| {
            let mut acc = [0.0f32; 3];
            for j in 0..k {
                for i in 0..k {
                    let t = texel(k * (x - px) + i, k * (y - py) + j);
                    for c in 0..3 {
                        acc[c] += t[c] / (k * k) as f32;
                    }
                }
            }
            acc.map(|v| (v * 255.0).round() as u8)
        };
        let row: Vec<[u8; 3]> = (100..140).map(|x| expect(x, 150)).collect();
        assert_runs(&format!("scale {scale} phase {phase:?} row"), &read(&d, 100, 150, row.len(), false), &row);
        let col: Vec<[u8; 3]> = (75..115).map(|y| expect(110, y)).collect();
        assert_runs(&format!("scale {scale} phase {phase:?} column"), &read(&d, 110, 75, col.len(), true), &col);
        // Row y 80 crosses the white marker at 100 % and its 2 x 2 block at 50 %.
        let marker: Vec<[u8; 3]> = (100..140).map(|x| expect(x, 80)).collect();
        assert_runs(&format!("scale {scale} phase {phase:?} marker row"), &read(&d, 100, 80, marker.len(), false), &marker);
    }
}

/// A reduced overlay keeps the pixel-centre sampling and fractional phase shared with Pattern Fill.
#[test]
fn minified_overlays_keep_fractional_phase() {
    for (scale, phase) in [(0.5, (0.5, -0.5)), (0.75, (-0.25, 1.5))] {
        let pattern = quadrants();
        let fill = Fill::Pattern { name: pattern.name.clone(), id: pattern.id.clone(), scale, angle: 0.0, link: false, phase };
        let reference = doc_with(Layer::new("Pattern Fill", LayerContent::Fill(fill)), pattern);
        let overlay = shape_doc(scale, phase);
        let rounded = shape_doc(scale, (phase.0.round(), phase.1.round()));
        let mut differs_from_rounded = false;
        for (x, y, column) in [(100, 150, false), (110, 75, true), (100, 80, false)] {
            let want = read(&reference, x, y, 40, column);
            assert_runs(&format!("scale {scale} phase {phase:?}"), &read(&overlay, x, y, want.len(), column), &want);
            differs_from_rounded |= want != read(&rounded, x, y, want.len(), column);
        }
        assert!(differs_from_rounded, "scale {scale} phase {phase:?}: rounding must be visible");
    }
}

/// Not measured, so unchanged: a Pattern Fill layer shares the sampler and keeps its
/// pixel-centre sampling at Scale 200, unlike the overlay (two mixed pixels per edge, as the
/// issue reports for today's overlay).
#[test]
fn pattern_fill_layers_keep_pixel_centre_sampling() {
    let pattern = quadrants();
    let fill = Fill::Pattern { name: pattern.name.clone(), id: pattern.id.clone(), scale: 2.0, angle: 0.0, link: false, phase: (0.0, 0.0) };
    let d = doc_with(Layer::new("Pattern Fill", LayerContent::Fill(fill)), pattern);
    let (kb, bk) = ([0, 0, 64], [0, 0, 191]);
    let want = expand(&[(1, kb), (18, K), (1, kb), (1, bk), (18, B), (1, bk), (1, kb)]);
    assert_runs("pattern fill scale 200 row", &read(&d, 100, 150, want.len(), false), &want);
    // The overlay at the same settings no longer matches it.
    let overlaid = read(&shape_doc(2.0, (0.0, 0.0)), 100, 150, want.len(), false);
    assert_ne!(overlaid, read(&d, 100, 150, want.len(), false));
}
