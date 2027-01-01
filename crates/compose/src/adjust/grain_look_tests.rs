//! Qualitative invariants for Grain. The fixtures are generated inside PhotoCraft.

use super::{GrainParams, grain_px};
use crate::{ReducedStats, render, render_reduced, render_reduced_with, render_tiled};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Adjustment, Document, Layer, LayerContent};
use photocraft_geom::{Rect, Size};

fn flat_grain(size: Size, paint: Rect, grain_size: f32) -> Document {
    let mut doc = Document::new("Grain fixture", size, ColorMode::Rgb, SampleType::U16);
    let mut backdrop = Layer::raster("Grey", doc.pixel_format());
    backdrop.surface_mut().unwrap().fill_rect(paint, &[0.5, 0.5, 0.5, 1.0]);
    doc.layers.push(backdrop);
    doc.layers.push(Layer::new("Grain", LayerContent::Adjustment(Adjustment::Grain { amount: 76.0, size: grain_size, roughness: 37.0, seed: Some(-9001) })));
    doc
}

#[test]
fn grain_leaves_pure_black_and_white_and_adds_one_encoded_rgb_delta() {
    let canvas = Rect::from_xywh(0, 0, 340, 390);
    let grain = GrainParams::new(91.0, 66.0, 47.0, 103, canvas);
    let rgb = [0.31, 0.47, 0.68];
    let (mut changed, mut clipped) = (false, false);
    for x in -31..39 {
        for hdr in [false, true] {
            assert_eq!(grain_px(&grain, [0.0; 3], x, 13, hdr), [0.0; 3]);
            assert_eq!(grain_px(&grain, [1.0; 3], x, 13, hdr), [1.0; 3]);
        }
        let adjusted = grain_px(&grain, rgb, x, 13, false);
        // One encoded shift precedes clipping. At high Amount a single channel
        // can hit the boundary while the other channels still show the full shift.
        let delta = super::grain_noise(&grain, x, 13) * grain.amount;
        let raw = rgb.map(|v| v + delta);
        clipped |= raw != adjusted;
        changed |= adjusted != rgb;
        assert_eq!(adjusted, raw.map(|v| v.clamp(0.0, 1.0)), "colour shift at x={x}");
    }
    assert!(clipped, "the sample must exercise channel clipping");
    assert!(changed, "the coloured patch received no grain");
}

#[test]
fn grain_has_the_same_shift_across_midtone_greys() {
    let canvas = Rect::from_xywh(0, 0, 301, 257);
    // An Amount whose largest shift stays below 0.31, so that no grey clips and hides part of its shift.
    let grain = GrainParams::new(27.0, 43.0, 29.0, 17, canvas);
    for x in 9..87 {
        let neutral = grain_px(&grain, [0.52; 3], x, 17, false);
        for tone in [0.31, 0.69] {
            let adjusted = grain_px(&grain, [tone; 3], x, 17, false);
            assert_eq!(adjusted, [adjusted[0]; 3], "grain coloured a grey pixel");
            assert!(((adjusted[0] - tone) - (neutral[0] - 0.52)).abs() < 4.0 * f32::EPSILON, "midtone gain changed at x={x}");
        }
    }
}

#[test]
fn size_zero_samples_distinct_adjacent_integer_positions() {
    let canvas = Rect::from_xywh(0, 0, 149, 171);
    let grain = GrainParams::new(79.0, 0.0, 31.0, 407, canvas);
    // A conversion to f32 before the lattice lookup would merge these adjacent coordinates.
    let x = 1 << 25;
    assert!((-12..19).any(|y| grain_px(&grain, [0.5; 3], x, y, false) != grain_px(&grain, [0.5; 3], x + 1, y, false)));
}

/// In one fixed viewport, larger cells make neighbours vary less.
fn horizontal_variation(pixels: &[[f32; 4]], width: usize) -> f32 {
    pixels.chunks_exact(width).flat_map(|row| row.windows(2)).map(|pair| (pair[1][0] - pair[0][0]).abs()).sum()
}

#[test]
fn coarse_grain_uses_canvas_size_and_pixel_grain_keeps_its_pattern() {
    let crop = Rect::from_xywh(19, 23, 48, 38);
    let small = Size::new(149, 171);
    let large = Size::new(1301, 1157);
    let small_pixels = render(&flat_grain(small, crop, 0.0), crop);
    let large_pixels = render(&flat_grain(large, crop, 0.0), crop);
    assert_eq!(small_pixels.px, large_pixels.px, "Size 0 depends on the canvas extent");
    assert!(small_pixels.px.iter().any(|p| p[0] != small_pixels.px[0][0]), "Size 0 does not render any grain");

    let small_cells = render(&flat_grain(small, crop, 63.0), crop);
    let large_doc = flat_grain(large, crop, 63.0);
    let large_cells = render(&large_doc, crop);
    let width = crop.width() as usize;
    assert!(horizontal_variation(&large_cells.px, width) < horizontal_variation(&small_cells.px, width), "a larger canvas did not coarsen the grain");
    assert_eq!(render_tiled(&large_doc, crop, 11).px, large_cells.px, "render tiles disagree on grain phase or scale");
    assert!(large_cells.px.iter().all(|p| p[0] == p[1] && p[1] == p[2]), "the grain tinted a grey layer");
}

#[test]
fn reduced_grain_on_a_flat_layer_matches_the_per_pixel_reference() {
    let size = Size::new(64, 56);
    let doc = flat_grain(size, Rect::from_size(size), 68.0);
    let (w, h) = (23, 19);
    let reduced = render_reduced(&doc, w, h);
    let reference = render_reduced_with(&doc, doc.bounds(), w, h, None, 0, false, &mut ReducedStats::default());
    assert!(reference.px.iter().any(|p| (p[0] - reference.px[0][0]).abs() > f32::EPSILON), "the reference lost its grain");
    assert_eq!(reduced.px, reference.px);
}

#[test]
fn grain_strength_survives_clipping_near_black_and_white() {
    let canvas = Rect::from_xywh(0, 0, 400, 300);
    let spread = |grey: f32, amount, roughness| {
        let g = GrainParams::new(amount, 25.0, roughness, 17, canvas);
        let (mut sum, mut squares) = (0.0, 0.0);
        for y in 0..canvas.height() {
            for x in 0..canvas.width() {
                let v = f64::from(grain_px(&g, [grey; 3], x as i32, y as i32, false)[0]);
                sum += v;
                squares += v * v;
            }
        }
        let n = f64::from(canvas.width() * canvas.height());
        (squares / n - (sum / n).powi(2)).sqrt()
    };
    let mid = spread(0.5, 50.0, 50.0);
    assert!((0.08..0.10).contains(&mid), "midtone spread {mid}");
    assert!((1.9..2.1).contains(&(spread(0.5, 100.0, 50.0) / mid)));
    assert!((1.6..1.9).contains(&(spread(0.5, 50.0, 0.0) / mid)));
    for grey in [8.0 / 255.0, 248.0 / 255.0] {
        let ratio = spread(grey, 50.0, 50.0) / mid;
        assert!((0.38..0.53).contains(&ratio), "edge spread relative to midtones {ratio}");
    }
}

#[test]
fn grain_size_softens_large_cells() {
    let measure = |width, height, size| {
        let rect = Rect::from_xywh(0, 0, width, height);
        let mut buf = crate::Buffer { rect, px: vec![[0.5, 0.5, 0.5, 1.0]; (width * height) as usize] };
        let grain = Adjustment::Grain { amount: 50.0, size, roughness: 50.0, seed: Some(3) };
        crate::adjust::apply(&grain, &mut buf);

        let n = buf.px.len() as f64;
        let mean = buf.px.iter().map(|p| f64::from(p[0])).sum::<f64>() / n;
        let centered = |p: &[f32; 4]| f64::from(p[0]) - mean;
        let variance = buf.px.iter().map(|p| centered(p).powi(2)).sum::<f64>() / n;
        let pairs = buf.px.chunks_exact(width as usize).flat_map(|row| row.windows(2));
        let covariance = pairs.map(|pair| centered(&pair[0]) * centered(&pair[1])).sum::<f64>() / (n - f64::from(height));
        (variance.sqrt() * 255.0, covariance / variance)
    };
    let (pixel, _) = measure(400, 300, 0.0);
    let (default, _) = measure(400, 300, 25.0);
    let (small, small_corr) = measure(400, 300, 100.0);
    let (large, large_corr) = measure(1600, 1200, 100.0);
    assert!((0.9..1.1).contains(&(pixel / default)), "pixel spread {pixel}, default {default}");
    assert!((0.9..1.1).contains(&(small / default)), "full Size spread {small}, default {default}");
    assert!((0.35..0.45).contains(&(large / small)), "large canvas spread {large}, small {small}");
    assert!(large_corr > small_corr && (0.45..0.6).contains(&large_corr), "neighbour correlations {small_corr} to {large_corr}");
}

/// A cell just wider than a pixel drifts slowly over the pixel grid. Pixels near its corners and near its centre must get
/// the same spread, or the grain pulses in a regular grid.
#[test]
fn grain_strength_does_not_depend_on_the_position_in_a_cell() {
    let canvas = Rect::from_xywh(0, 0, 400, 300);
    let g = GrainParams::new(50.0, 25.0, 50.0, 3, canvas);
    let (mut corner, mut centre) = (Vec::new(), Vec::new());
    for y in 0..300 {
        for x in 0..400 {
            // Distance to the nearest lattice line on each axis, in cells: 0 on it, 0.5 half way.
            let [dx, dy] = [x, y].map(|v| (v as f32 * g.inv_cell - (v as f32 * g.inv_cell).round()).abs());
            let v = f64::from(grain_px(&g, [0.5; 3], x, y, false)[0]);
            if dx < 0.12 && dy < 0.12 {
                corner.push(v);
            } else if dx > 0.38 && dy > 0.38 {
                centre.push(v);
            }
        }
    }
    let spread = |v: &[f64]| {
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        (v.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
    };
    assert!(corner.len() > 1000 && centre.len() > 1000);
    let ratio = spread(&corner) / spread(&centre);
    assert!((0.9..1.1).contains(&ratio), "corner spread is {ratio} of the centre's");
}
