//! Seeded monochrome noise over the document pixel grid. Size scales the cells of two value-noise
//! octaves with the canvas, and Roughness mixes the octaves. The GPU kernel in `compose.wgsl`
//! uses the same resolved scale and seed, including when either compositor renders a tile.

use photocraft_color::SampleType;
use photocraft_geom::Rect;

use crate::Buffer;

/// Hash constants (those of the RAW Develop grain); `compose.wgsl` `grain_hash` repeats them.
const HASH: [u32; 4] = [0x8da6_b343, 0xd816_3841, 0xcb1a_b31f, 0x5bd1_e995];
/// The ratio between the octaves' increases in cell width above one pixel.
const OCTAVE: f32 = 2.3;
/// Seed step between the octaves.
const SEED_STEP: u32 = 7;

/// A Grain layer's settings, resolved for evaluation (shared with the GPU plan).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrainParams {
    /// Strength at mid grey, in encoded values.
    pub amount: f32,
    /// One over the noise cell's width in pixels: positions are multiplied by it (a product
    /// rounds the same on the GPU; a quotient need not).
    pub inv_cell: f32,
    /// Reciprocal width of the finer octave's cell.
    pub inv_fine_cell: f32,
    /// Weight of the finer octave, 0..=1.
    pub roughness: f32,
    pub seed: u32,
}

impl GrainParams {
    /// Resolves percent settings against the full canvas so that tiles use the same noise scale.
    pub fn new(amount: f32, size: f32, roughness: f32, seed: u32, canvas: Rect) -> Self {
        let pct = |v: f32| if v.is_finite() { v.clamp(0.0, 100.0) / 100.0 } else { 0.0 };
        let edge = canvas.width().min(canvas.height()) as f32;
        // Calibrate cell width against the neighbour correlation at full Size on a
        // 1200 px short edge. Resolve strength separately so both renderers share it.
        let scale = pct(size) * edge;
        let growth = scale / 1900.0;
        // Keep the small-canvas spread, then taper to 40% at scale 1200.
        let gain = 1.0 / (1.0 + (scale - 300.0).max(0.0) / 600.0);
        GrainParams {
            amount: pct(amount) * 0.557 * gain,
            inv_cell: 1.0 / (1.0 + growth),
            inv_fine_cell: 1.0 / (1.0 + growth / OCTAVE),
            roughness: pct(roughness),
            seed,
        }
    }
}

/// `[0, 1)` from a lattice point and a seed: integer mixing only, kept to 24 bits so the float is exact.
#[inline]
fn hash01(i: i32, j: i32, seed: u32) -> f32 {
    let mut v = (i as u32).wrapping_mul(HASH[0]) ^ (j as u32).wrapping_mul(HASH[1]) ^ seed.wrapping_mul(HASH[2]);
    v ^= v >> 13;
    v = v.wrapping_mul(HASH[3]);
    v ^= v >> 15;
    (v >> 8) as f32 / 16_777_216.0
}

/// Smooth value noise around 0 at (`x`, `y`) lattice units, with the spread of one raw hash everywhere: blending four
/// lattice values narrows the spread towards a cell's centre, which would show as a regular grid of weaker grain.
#[inline]
fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let (x0, y0) = (x.floor(), y.floor());
    let (tx, ty) = (x - x0, y - y0);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let (i, j) = (x0 as i32, y0 as i32);
    let top = hash01(i, j, seed) + (hash01(i + 1, j, seed) - hash01(i, j, seed)) * sx;
    let bottom = hash01(i, j + 1, seed) + (hash01(i + 1, j + 1, seed) - hash01(i, j + 1, seed)) * sx;
    let axis = |s: f32| (1.0 - s) * (1.0 - s) + s * s;
    (top + (bottom - top) * sy - 0.5) / (axis(sx) * axis(sy)).sqrt()
}

/// Noise around 0. A one-pixel cell needs no interpolation or conversion of the pixel position to float.
#[inline]
fn octave_sample(x: i32, y: i32, inv_cell: f32, seed: u32) -> f32 {
    if inv_cell == 1.0 { hash01(x, y, seed) - 0.5 } else { value_noise(x as f32 * inv_cell, y as f32 * inv_cell, seed) }
}

#[inline]
fn grain_noise(g: &GrainParams, x: i32, y: i32) -> f32 {
    let coarse = octave_sample(x, y, g.inv_cell, g.seed) * 2.0;
    let fine = octave_sample(x, y, g.inv_fine_cell, g.seed.wrapping_add(SEED_STEP));
    coarse + (fine - coarse) * g.roughness
}

/// Full strength through the encoded midtones, fading linearly toward black and white.
#[inline]
fn tone_weight(l: f32) -> f32 {
    (21.0 * l.abs().min((1.0 - l).abs())).clamp(0.0, 1.0)
}

/// One colour with grain at document pixel (`x`, `y`). `hdr`: a 32-bit document's linear samples,
/// given the grain on a 2.2-power encoding (signed, so negatives stay negative) and left unclipped;
/// other depths add it to the encoded values and clip to 0..1.
pub fn grain_px(g: &GrainParams, c: [f32; 3], x: i32, y: i32, hdr: bool) -> [f32; 3] {
    if g.amount <= 0.0 || c == [0.0; 3] || c == [1.0; 3] {
        return c;
    }
    let enc = if hdr { c.map(|v| v.signum() * v.abs().powf(1.0 / 2.2)) } else { c };
    let k = g.amount * tone_weight(photocraft_color::blend::lum(enc));
    let delta = grain_noise(g, x, y) * k;
    let out = enc.map(|v| v + delta);
    if hdr { out.map(|v| v.signum() * v.abs().powf(2.2)) } else { out.map(|v| v.clamp(0.0, 1.0)) }
}

/// Grain over `buf` (transparent pixels untouched).
pub(crate) fn apply(g: &GrainParams, buf: &mut Buffer, depth: Option<SampleType>) {
    if g.amount <= 0.0 {
        return;
    }
    let hdr = depth == Some(SampleType::F32);
    let (w, x0, y0) = (buf.rect.width().max(1) as usize, buf.rect.x0, buf.rect.y0);
    for (i, p) in buf.px.iter_mut().enumerate() {
        if p[3] <= 0.0 {
            continue;
        }
        let o = grain_px(g, [p[0], p[1], p[2]], x0 + (i % w) as i32, y0 + (i / w) as i32, hdr);
        p[..3].copy_from_slice(&o);
    }
}

#[cfg(test)]
#[path = "grain_look_tests.rs"]
mod grain_look_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 2048, y1: 1024 };

    fn grey_buffer(rect: Rect, v: f32) -> Buffer {
        Buffer { rect, px: vec![[v, v, v, 1.0]; (rect.width() * rect.height()) as usize] }
    }

    fn spread(px: &[[f32; 4]]) -> f32 {
        let (lo, hi) = px.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
        hi - lo
    }

    /// A tile evaluated on its own gets the grain the whole image gets there.
    #[test]
    fn grain_depends_on_the_document_position_only() {
        let g = GrainParams::new(80.0, 40.0, 60.0, 0, CANVAS);
        let whole_rect = Rect { x0: -8, y0: -8, x1: 40, y1: 40 };
        let mut whole = grey_buffer(whole_rect, 0.5);
        apply(&g, &mut whole, Some(SampleType::U8));
        let tile_rect = Rect { x0: 13, y0: 5, x1: 29, y1: 21 };
        let mut tile = grey_buffer(tile_rect, 0.5);
        apply(&g, &mut tile, Some(SampleType::U8));
        let w = whole_rect.width() as usize;
        for (i, p) in tile.px.iter().enumerate() {
            let (x, y) = (tile_rect.x0 + (i % 16) as i32, tile_rect.y0 + (i / 16) as i32);
            let q = whole.px[(y - whole_rect.y0) as usize * w + (x - whole_rect.x0) as usize];
            assert_eq!(*p, q, "pixel ({x}, {y})");
        }
    }

    #[test]
    fn amount_and_size_change_the_grain() {
        let rect = Rect { x0: 0, y0: 0, x1: 64, y1: 64 };
        let run = |g: GrainParams| {
            let mut b = grey_buffer(rect, 0.5);
            apply(&g, &mut b, Some(SampleType::U16));
            b
        };
        let none = run(GrainParams::new(0.0, 25.0, 50.0, 0, CANVAS));
        assert_eq!(spread(&none.px), 0.0, "Amount 0 leaves the pixels alone");
        let light = run(GrainParams::new(20.0, 25.0, 50.0, 0, CANVAS));
        let strong = run(GrainParams::new(100.0, 25.0, 50.0, 0, CANVAS));
        assert!(spread(&strong.px) > spread(&light.px) * 2.0, "more Amount, more grain");
        assert!(strong.px.iter().all(|p| p[0] == p[1] && p[1] == p[2]), "monochrome grain keeps greys grey");

        // Neighbours differ less with bigger grain.
        let step = |b: &Buffer| b.px.windows(2).map(|w| (w[0][0] - w[1][0]).abs()).sum::<f32>() / spread(&b.px);
        let fine = run(GrainParams::new(100.0, 0.0, 50.0, 0, CANVAS));
        let coarse = run(GrainParams::new(100.0, 100.0, 50.0, 0, CANVAS));
        assert!(step(&coarse) < step(&fine), "Size makes smoother clumps");
    }

    #[test]
    fn grain_is_strongest_in_the_midtones_and_keeps_hdr_unclipped() {
        let rect = Rect { x0: 0, y0: 0, x1: 48, y1: 48 };
        let g = GrainParams::new(100.0, 25.0, 50.0, 0, CANVAS);
        let at = |v: f32, depth| {
            let mut b = grey_buffer(rect, v);
            apply(&g, &mut b, Some(depth));
            b
        };
        assert!(spread(&at(0.5, SampleType::U8).px) > spread(&at(0.97, SampleType::U8).px));
        assert!(at(1.0, SampleType::U8).px.iter().all(|p| p[0] <= 1.0), "integer depths clip");
        let hdr = at(4.0, SampleType::F32);
        assert!(hdr.px.iter().any(|p| p[0] > 4.0), "32-bit superwhites aren't clipped");
        assert!(at(-0.25, SampleType::F32).px.iter().all(|p| p[0] < 0.0), "negative samples stay negative");
    }

    #[test]
    fn non_finite_settings_add_no_grain() {
        let g = GrainParams::new(f32::NAN, f32::INFINITY, f32::NAN, 0, CANVAS);
        assert_eq!(grain_px(&g, [0.3, 0.4, 0.5], 3, 4, false), [0.3, 0.4, 0.5]);
        assert!(GrainParams::new(50.0, f32::NAN, 50.0, 0, CANVAS).inv_cell.is_finite());
    }
}
