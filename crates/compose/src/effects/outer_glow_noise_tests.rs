//! #14952 - BUG-LAYER-STYLE-OUTER-GLOW-NOISE-TOO-WEAK.
//!
//! Measured on the issue's test document: 400 x 300 px, RGB 8 bit, white Background, an orange
//! (255, 128, 0) pixel layer covering x 100..299, y 75..224. Outer Glow black, Normal, 100 %,
//! Softer, Spread 0, Size 10, Contour Linear, Range 50 %. The issue counts the R channel of the
//! flattened band just above the rectangle, y 66..74, x 110..289 (1620 px): R 255 is the white
//! backdrop (no glow), R 0 is full black glow. Today `noise` only scales the coverage by
//! `1 + (n - 0.5) * 2 * amount`, so Noise 50 removes the glow nowhere (0 px at R 255) while the
//! reference application shows 314 px without glow there.

use super::*;

const DOC_W: usize = 400;
const DOC_H: usize = 300;

/// The layer's alpha over the whole document: solid over x 100..=299, y 75..=224.
fn document_shape() -> Map {
    let mut m = Map::new(DOC_W, DOC_H, 0.0);
    for y in 75..=224 {
        for x in 100..=299 {
            m.v[y * DOC_W + x] = 1.0;
        }
    }
    m
}

/// The issue's Outer Glow settings: black, Normal, 100 %, Softer, Spread 0, Size 10, Contour
/// Linear, Range 50 %, Jitter 0, Anti-aliased off, Noise `noise`.
fn glow(noise: f32) -> Glow {
    Glow {
        common: photocraft_doc::FxCommon::new(BlendMode::Normal, 1.0),
        paint: FxPaint::Color(photocraft_color::Color::BLACK),
        technique: GlowTechnique::Softer,
        spread: 0.0,
        size: 10.0,
        contour: Contour::Linear,
        anti_alias: false,
        range: 0.5,
        jitter: 0.0,
        noise,
        source: GlowSource::Edge,
        interpolation: None,
    }
}

fn map(noise: f32) -> Map {
    glow_map(&document_shape(), &glow(noise), false, (0, 0))
}

/// The R channel of the white backdrop under a black Normal outer glow of coverage `c`.
fn r_u8(c: f32) -> u8 {
    (255.0 * (1.0 - c)).round().clamp(0.0, 255.0) as u8
}

/// The issue's band, y 66..=74 and x 110..=289 (1620 px), as R channel values.
fn band(m: &Map) -> Vec<u8> {
    let mut out = Vec::with_capacity(180 * 9);
    for y in 66..=74 {
        for x in 110..=289 {
            out.push(r_u8(m.get(x, y)));
        }
    }
    out
}

/// Done when: Noise 50 on that band leaves 240..400 pixels at R 255 (no glow at all), at most
/// 30 pixels equal to the noiseless result, and reaches R 0. Today the multiplicative law
/// removes the glow nowhere: 0 pixels sit at R 255.
#[test]
fn noise_fifty_scatters_the_glow_across_the_band() {
    let plain = band(&map(0.0));
    let noisy = band(&map(0.5));
    let gone = noisy.iter().filter(|v| **v == 255).count();
    let equal = noisy.iter().zip(&plain).filter(|(a, b)| a == b).count();
    let min = noisy.iter().copied().min().unwrap_or(255);
    assert!((240..=400).contains(&gone), "Noise 50: {gone} pixels without glow, want 240..400 (reference: 314)");
    assert!(equal <= 30, "Noise 50: {equal} pixels equal to the noiseless result, want at most 30 (reference: 9)");
    assert_eq!(min, 0, "Noise 50: minimum R {min}, want 0");
}

/// Done when: Noise 100 leaves 400..600 pixels at R 255 (reference: 498). Today: 14.
#[test]
fn noise_hundred_thins_the_glow_further() {
    let noisy = band(&map(1.0));
    let gone = noisy.iter().filter(|v| **v == 255).count();
    let min = noisy.iter().copied().min().unwrap_or(255);
    assert!((400..=600).contains(&gone), "Noise 100: {gone} pixels without glow, want 400..600 (reference: 498)");
    assert_eq!(min, 0, "Noise 100: minimum R {min}, want 0");
}

/// Done when: the noise does not reach beyond the glow's falloff: the row y 40 (25 px above the
/// rectangle, ten times the Size 10 reach) stays 255.
#[test]
fn noise_keeps_the_backdrop_beyond_the_glow_clean() {
    let plain = map(0.0);
    for noise in [0.5f32, 1.0] {
        let noisy = map(noise);
        for y in (16..=64).step_by(6) {
            for x in (110..=289).step_by(7) {
                assert_eq!(plain.get(x, y), 0.0, "noiseless coverage at ({x},{y}) is not empty");
                assert_eq!(noisy.get(x, y), 0.0, "noise {noise} lit up ({x},{y}): {}", noisy.get(x, y));
                assert_eq!(r_u8(noisy.get(x, y)), 255, "noise {noise} moved the backdrop at ({x},{y}) off 255");
            }
        }
    }
}

/// Done when: the same settings give the identical image twice.
#[test]
fn the_same_noise_renders_identically_twice() {
    for noise in [0.5f32, 1.0] {
        let a = map(noise);
        let b = map(noise);
        assert_eq!(a.v, b.v, "noise {noise} is not deterministic");
    }
}

/// A hash over every coverage value of a map: the map is bit-for-bit unchanged iff this is.
fn bit_hash(m: &Map) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for v in &m.v {
        h = (h ^ u64::from(v.to_bits())).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Noise 0 stays bit-identical: this is the whole-map FNV hash `glow_map` gives for the
/// issue's document with Noise 0 on upstream/main, so the new law must not touch it. Re-pinned
/// for #15871, whose Range rule moves this Range 50 % map towards the measured #14958 profile.
#[test]
fn noise_zero_maps_stay_bit_identical() {
    assert_eq!(bit_hash(&map(0.0)), 0x49c1_01e2_0b3d_c395, "the Noise 0 outer glow map moved");
}

/// #24914: low Noise must not erase strong glow pixels to white; per-pixel change in R stays
/// within the Noise amplitude (Photoshop 28: ±3 at 1 %, ±13 at 5 %, ±26 at 10 %, ±38 at 15 %),
/// and 1 % Noise leaves no white dropouts in the band.
#[test]
fn low_noise_stays_within_amplitude_bound() {
    let base = band(&map(0.0));
    for p in [1u32, 5, 10, 15, 20, 30, 50] {
        let amount = p as f32 / 100.0;
        let bound = (255.0 * amount).ceil() as i16 + 1;
        let noisy = band(&map(amount));
        let min_delta = noisy.iter().zip(&base).map(|(&v, &b)| i16::from(v) - i16::from(b)).min().unwrap_or(0);
        let max_delta = noisy.iter().zip(&base).map(|(&v, &b)| i16::from(v) - i16::from(b)).max().unwrap_or(0);
        assert!(min_delta >= -bound && max_delta <= bound, "Noise {p}%: R delta {min_delta}..={max_delta} exceeded ±{bound}");
        assert!(min_delta < 0 && max_delta > 0, "Noise {p}%: expected grain in both directions, got {min_delta}..={max_delta}");
        if p == 1 {
            let white = noisy.iter().filter(|&&v| v == 255).count();
            assert_eq!(white, 0, "Noise 1%: {white} white pixels, want 0");
        }
    }
    // At 5 % Noise, strong inner rows (y 70..=74, baseline coverage >= 0.30) keep their glow.
    let five = map(0.05);
    for y in 70..=74 {
        for x in 110..=289 {
            assert!(r_u8(five.get(x, y)) < 255, "Noise 5%: strong glow erased at ({x},{y})");
        }
    }
    // Non-positive / non-finite noise leaves the map untouched.
    let plain = map(0.0);
    for odd in [-0.5f32, f32::NAN, f32::INFINITY] {
        assert_eq!(map(odd).v, plain.v, "odd noise {odd} changed the outer glow");
    }
}

/// #24914: Photoshop 28 limits darkening near the outer edge; at 100 % Noise, peak 255 - R on
/// rows 66..=69 was measured as 21, 64, 127, 213 (on baseline 5, 15, 30, 51).
#[test]
fn outer_edge_darkening_stays_bounded_at_full_noise() {
    let noisy = map(1.0);
    let expected = [(66, 15u8..=27), (67, 54..=74), (68, 115..=140), (69, 195..=230)];
    let mut prev = 0u8;
    for (y, range) in expected {
        let peak = (110..=289).map(|x| 255 - r_u8(noisy.get(x, y))).max().unwrap_or(0);
        assert!(range.contains(&peak), "Noise 100%, row y={y}: peak 255-R was {peak}, want {range:?}");
        assert!(peak > prev, "Noise 100%, row y={y}: peak {peak} did not grow past {prev}");
        prev = peak;
    }
}

/// #24914 end-to-end through the full compositor: a 5 % black Outer Glow around an orange
/// rectangle on white keeps every pixel in the glow band within the 5 % amplitude bound.
#[test]
fn composited_low_noise_outer_glow_has_no_white_dropouts_in_strong_band() {
    use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
    use photocraft_doc::{Document, Layer, LayerContent};
    use photocraft_geom::{Rect, Size};
    use photocraft_raster::{Surface, from_rgba};

    let make_doc = |noise: f32| {
        let mut doc = Document::new("glow", Size::new(DOC_W as u32, DOC_H as u32), ColorMode::Rgb, SampleType::U8);
        let fmt = PixelFormat::RGBA8;
        let mut bg = Surface::new(fmt);
        bg.fill_rect(Rect::new(0, 0, DOC_W as i32, DOC_H as i32), &from_rgba(&fmt, [1.0, 1.0, 1.0, 1.0]));
        doc.layers.push(Layer::new("Background", LayerContent::Raster(bg)));
        let mut fg = Surface::new(fmt);
        fg.fill_rect(Rect::new(100, 75, 300, 225), &from_rgba(&fmt, [1.0, 128.0 / 255.0, 0.0, 1.0]));
        let mut layer = Layer::new("Orange", LayerContent::Raster(fg));
        layer.effects.items.push(Effect::OuterGlow(Glow { paint: FxPaint::Color(Color::BLACK), ..glow(noise) }));
        doc.layers.push(layer);
        doc
    };

    let base = crate::flatten(&make_doc(0.0));
    let noisy = crate::flatten(&make_doc(0.05));
    let mut max_delta = 0i16;
    let mut min_delta = 0i16;
    for y in 66..=74 {
        for x in 110..=289 {
            let i = y * DOC_W + x;
            let b = (base.px[i][0] * 255.0).round() as i16;
            let n = (noisy.px[i][0] * 255.0).round() as i16;
            let d = n - b;
            max_delta = max_delta.max(d);
            min_delta = min_delta.min(d);
        }
    }
    assert!(min_delta >= -14 && max_delta <= 14, "composited 5% Outer Glow R delta {min_delta}..={max_delta} exceeded ±14");
}
