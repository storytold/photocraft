//! Dab rasterisation and stroke compositing.
//!
//! A stroke paints into a sparse, tiled *stroke buffer* (coverage plus, with Color Dynamics, a
//! premultiplied colour), exactly like a private stroke layer: dabs build up with flow up to their
//! opacity ceiling, stroke-level masks (Dual Brush, Texture) apply when the buffer is composited,
//! and the whole buffer composites onto the pre-stroke pixels at the stroke opacity. Because the
//! buffer is sparse and compositing always starts from the pre-stroke pixels, strokes can be fed in
//! chunks and re-composited incrementally for interactive painting (see [`StrokeRenderer`]).

use std::collections::HashSet;
use std::sync::Arc;

use rustc_hash::FxHashMap;

use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba_into, to_rgba};

use crate::brush::{BrushSettings, MaskMode, Pattern, TipShape};
use crate::dynamics::{DabGenerator, grid_cell};
use crate::retouch::{Footprint, alpha_index, over_native};
use crate::rng::hash2;
use crate::tile::{Mips, PatternImage};
use crate::{Dab, StrokePoint, TipProfile};

/// Salt of the 8-bit dither's per-pixel noise.
const DITHER_SALT: u64 = 0x0000_6469_7468_6572;

/// Before a stroke's result is quantised to 8 bits, offset every channel of the pixel by the same
/// deterministic noise of under half a level, so fractional values round up or down in proportion
/// (a soft, low-flow stroke's fine gradient survives as grain instead of bands). A value already on
/// an 8-bit level still rounds back to itself, and because the noise depends only on the pixel's
/// position, the live preview, the commit and a replay all agree.
#[inline]
fn dither8(px: &mut [f32], x: i32, y: i32) {
    let d = (hash2(x, y, DITHER_SALT) - 0.5) / 255.0;
    for v in px.iter_mut() {
        *v += d;
    }
}

/// Edge of a stroke-buffer tile.
pub const COV_TILE: i32 = 64;

/// Work on at least this many pixels runs in parallel (rows of a dab, tiles of a stroke): below
/// it the threads cost more than they save. A large soft tip is tens of megapixels per dab, and
/// every stage of it is independent per row or tile, so the pixels come out the same.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const DEFAULT_PARALLEL_MIN_PIXELS: usize = 256 * 256;

/// The general loop (sampled tips, noise, textures, wet edges) reaches the thread pool at a quarter
/// of the pixels: at about 9-12 ns a pixel, threads already halve a dab of 16,000 pixels or more.
#[cfg(not(target_arch = "wasm32"))]
const GENERAL_LOOP_COST: usize = 4;

/// The threshold in use: [`DEFAULT_PARALLEL_MIN_PIXELS`] (tests move it).
#[cfg(not(target_arch = "wasm32"))]
static PARALLEL_MIN_PIXELS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(DEFAULT_PARALLEL_MIN_PIXELS);

/// Whether `pixels` of independent work are worth the thread pool (the web has none: there every
/// stage takes its serial path).
#[cfg(not(target_arch = "wasm32"))]
fn parallel(pixels: usize) -> bool {
    pixels >= PARALLEL_MIN_PIXELS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Tests: the pixel count from which work runs in parallel (`usize::MAX` keeps everything serial).
/// The static is process-wide, so brush tests on other threads see the change too; that is
/// harmless, because every stage gives the same pixels serially and in parallel (the point of
/// the test that uses this), so no test can tell which way it ran.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn set_parallel_min_pixels(n: usize) {
    PARALLEL_MIN_PIXELS.store(n, std::sync::atomic::Ordering::Relaxed);
}

/// `f` over `items`, in parallel when `pixels` are worth it.
fn for_each_item<T: Send>(items: &mut [T], pixels: usize, f: impl Fn(&mut T) + Sync) {
    #[cfg(not(target_arch = "wasm32"))]
    if parallel(pixels) {
        use rayon::prelude::*;
        items.par_iter_mut().for_each(&f);
        return;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = pixels;
    items.iter_mut().for_each(&f);
}

/// `f` over `items`, collecting its results in order, in parallel when `pixels` are worth it.
fn map_items<T: Sync, R: Send>(items: &[T], pixels: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    #[cfg(not(target_arch = "wasm32"))]
    if parallel(pixels) {
        use rayon::prelude::*;
        return items.par_iter().map(&f).collect();
    }
    #[cfg(target_arch = "wasm32")]
    let _ = pixels;
    items.iter().map(&f).collect()
}
// Tests: scan every pixel of a sampled dab's square on this thread, as before rows were cut to
// the tip's run (`GeneralTip::sampled_run`).
#[cfg(test)]
thread_local! {
    pub(crate) static FULL_SCAN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Computed tips with a smaller radius (in pixels) are rasterised by area, not at pixel centres.
const SMALL_TIP_RADIUS: f32 = 3.0;
/// Sub-pixel sample offsets (a 4×4 grid) for the area coverage of small tips.
const SUBPIXEL: [f32; 4] = [-0.375, -0.125, 0.125, 0.375];
const NOISE_SALT: u64 = 0x006E_6F69_7365;

#[inline]
/// Where an aliased (Pencil) dab of `diameter` pixels centred near (`x`, `y`) lands on the pixel
/// grid: the centre of the pixel holding the point for odd diameters, the nearest pixel corner
/// for even ones. Its footprint is then a whole-pixel block around that point, the same square
/// the Pencil cursor shows ([`grid_square`]).
pub fn grid_center(x: f64, y: f64, diameter: f32) -> (f32, f32) {
    let n = if diameter.is_finite() { diameter.round().max(1.0) as i64 } else { 1 };
    let snap = |v: f64| if n % 2 == 1 { grid_cell(v, 0.5) } else { v.round() };
    (snap(x) as f32, snap(y) as f32)
}

/// The whole-pixel square `[x0, y0, x1, y1]` an aliased dab of `diameter` pixels at (`x`, `y`)
/// can touch (see [`grid_center`]): the Pencil's cursor.
pub fn grid_square(x: f64, y: f64, diameter: f32) -> [f64; 4] {
    let n = if diameter.is_finite() { f64::from(diameter.round().clamp(1.0, 100_000.0)) } else { 1.0 };
    let (cx, cy) = grid_center(x, y, n as f32);
    let h = n / 2.0;
    [f64::from(cx) - h, f64::from(cy) - h, f64::from(cx) + h, f64::from(cy) + h]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Wet Edges: how much paint stays at a pixel whose nearest dab reaches it at `rn` (0 at a dab's
/// centre, 1 at its rim). The interior keeps half the paint, the rim all of it.
#[inline]
fn wet_factor(rn: f32) -> f32 {
    0.5 + 0.5 * smoothstep(0.5, 1.0, rn)
}

/// Combine brush coverage `v` with a mask value `t` (texture/dual tip) at `depth`.
/// Every mode maps `v = 0` to 0 (a mask never adds paint where the brush has none).
pub fn mask_combine(mode: MaskMode, v: f32, t: f32, d: f32) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    let lerp = |a: f32, b: f32| a + (b - a) * d;
    let r = match mode {
        MaskMode::Multiply => v * (1.0 - d + d * t),
        MaskMode::Subtract => (v - d * (1.0 - t)).max(0.0),
        MaskMode::Darken => v.min(1.0 - d + d * t),
        MaskMode::Overlay => {
            let o = if v < 0.5 { 2.0 * v * t } else { 1.0 - 2.0 * (1.0 - v) * (1.0 - t) };
            lerp(v, o)
        }
        MaskMode::ColorDodge => lerp(v, (v / (1.0 - t).max(1e-3)).min(1.0)),
        MaskMode::ColorBurn => lerp(v, 1.0 - ((1.0 - v) / t.max(1e-3)).min(1.0)),
        MaskMode::LinearBurn => lerp(v, (v + t - 1.0).max(0.0)),
        MaskMode::HardMix => lerp(v, if v + t > 1.0 { 1.0 } else { 0.0 }),
        MaskMode::LinearHeight => v * ((t - (1.0 - d * v)) * 4.0 + 0.5).clamp(0.0, 1.0),
        MaskMode::Height => {
            if t >= 1.0 - d * v {
                v
            } else {
                0.0
            }
        }
    };
    r.clamp(0.0, 1.0)
}

/// How far a Height-mode dab at full depth and coverage reaches into the pattern, in pattern
/// ranges (measured against Photoshop, #3340).
const HEIGHT_REACH: f32 = 12.0;

/// Combine brush coverage `v` with a Texture pattern value `t` at `depth` (Brush Settings ›
/// Texture). Where it differs from [`mask_combine`] (still used for the Dual Brush) it follows
/// Photoshop as measured with single dabs over a grey ramp (#3340):
/// - Subtract takes `depth × t` away, so a white pattern removes the most paint.
/// - Color Dodge and Color Burn move the pattern toward their neutral colour as depth falls.
/// - Height treats the pattern as a height field the brush presses into: the paint reaches
///   `12 × depth × v` and fills whatever lies below that, so a low depth paints only the dark
///   valleys, from about 17 % the whole pattern is under the paint, and a brighter pattern
///   takes paint away.
/// - Linear Height is Height, but where the reach stays below the top of the pattern the paint
///   fades with the pattern instead of being cut off.
pub fn texture_combine(mode: MaskMode, v: f32, t: f32, d: f32) -> f32 {
    texture_combine_for_tip(mode, v, t, d, false)
}

// Hard, sampled and aliased tips keep their existing arithmetic; the latter two ignore hardness.
// Coverage alone cannot identify their provenance. The public four-argument API is unchanged.
fn texture_combine_for_tip(mode: MaskMode, v: f32, t: f32, d: f32, legacy_tip: bool) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    let r = match mode {
        MaskMode::Subtract => v - d * t,
        MaskMode::ColorDodge => {
            // A small soft-coverage headroom matches the measured shoulder without changing solid tips.
            let texture = if legacy_tip { t } else { t * (1.0 - (1.0 - v) / 32.0) };
            v / (1.0 - d * texture).max(1e-3)
        }
        MaskMode::ColorBurn => 1.0 - (1.0 - v) / (1.0 - d + d * t).max(1e-3),
        // Photoshop steps the depth in 1/255ths here, which shows at the lowest depths.
        MaskMode::Height => HEIGHT_REACH * (d * 255.0).round() / 255.0 * v - t,
        MaskMode::LinearHeight => {
            let reach = HEIGHT_REACH * (d * 255.0).round() / 255.0 * v;
            if reach < 1.0 { reach * (1.0 - t) } else { reach - t }
        }
        MaskMode::HardMix => {
            const NEAR_BLACK: f32 = 1.0 / 255.0;
            const DARKEST_MEASURED: f32 = 64.0 / 255.0;
            if legacy_tip || v >= 1.0 || t <= NEAR_BLACK {
                // Preserve the hard-tip endpoints and the legacy threshold for near-black textures.
                mask_combine(mode, v, t, d)
            } else {
                let mixed = if t < DARKEST_MEASURED {
                    // Narrow the measured ramp around the legacy threshold as the pattern approaches black.
                    let width = (t - NEAR_BLACK) / (DARKEST_MEASURED - NEAR_BLACK);
                    let threshold = 1.0 - t;
                    threshold + 4.0 * (v - threshold) / width
                } else {
                    4.0 * v - 3.0 * (1.0 - t)
                };
                let mixed = mixed.clamp(0.0, 1.0);
                v + (mixed - v) * d
            }
        }
        _ => mask_combine(mode, v, t, d),
    };
    if r.is_finite() { r.clamp(0.0, 1.0) } else { 0.0 }
}

/// A plain computed dab as a GPU evaluates it (see [`BrushContext::tip_geometry`]): the numbers
/// [`BrushContext::rasterize_into`] derives from the dab and the brush, once per dab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TipGeometry {
    /// The pixels the dab can touch (`dab_rect`).
    pub rect: Rect,
    /// Dab centre in document pixels.
    pub cx: f32,
    pub cy: f32,
    /// Roundness clamped as the rasteriser clamps it, and the minor radius `max(r·ro, 0.5)` the
    /// tip profile is built for.
    pub ro: f32,
    pub rm: f32,
    /// The tip profile: full inside `core`, then a falling edge of width `shoulder`.
    pub core: f32,
    pub shoulder: f32,
    /// Squared distances (in the tip's space) at which the value is cut to 0.
    pub reach2: f32,
    pub small_reach2: f32,
    /// Cosine and sine of the dab angle, and the flips as ±1.
    pub cs: f32,
    pub sn: f32,
    pub fx: f32,
    pub fy: f32,
    /// Brush Projection: direction cosine and sine and the stretch `k`; `k` is 0 without it.
    pub proj: [f32; 3],
    /// A tip a few pixels across takes each pixel's covered area (a 4×4 grid).
    pub small: bool,
    /// Per-dab build-up (flow) and the opacity ceiling it builds towards.
    pub flow: f32,
    pub ceil: f32,
}

impl TipGeometry {
    /// A pixel offset from the dab centre (`dx`, `dy`, y down) in tip space, as `rasterize_into`
    /// maps it: to y-up, project, rotate by minus the angle, flip.
    pub fn to_tip(&self, dx: f32, dy: f32) -> (f32, f32) {
        let (mut ux, mut uy) = (dx, -dy);
        let [ax, ay, k] = self.proj;
        let t = (ux * ax + uy * ay) * k;
        ux += t * ax;
        uy += t * ay;
        ((ux * self.cs + uy * self.sn) * self.fx, (-ux * self.sn + uy * self.cs) * self.fy)
    }

    /// The tip profile at distance `d` from the centre.
    pub fn falloff(&self, d: f32) -> f32 {
        TipProfile { core: self.core, shoulder: self.shoulder, reach: 0.0 }.falloff(d)
    }

    /// The dab's value (before flow) at the pixel whose centre is `(dx, dy)` from the dab's.
    pub fn value(&self, dx: f32, dy: f32) -> f32 {
        let dist2 = |dx: f32, dy: f32| {
            let (u, v) = self.to_tip(dx, dy);
            (u * self.ro).powi(2) + v * v
        };
        if self.small {
            if dist2(dx, dy) >= self.small_reach2 {
                return 0.0;
            }
            let mut sum = 0.0;
            for sy in SUBPIXEL {
                for sx in SUBPIXEL {
                    sum += self.falloff(dist2(dx + sx, dy + sy).sqrt());
                }
            }
            sum / (SUBPIXEL.len() * SUBPIXEL.len()) as f32
        } else {
            let d2 = dist2(dx, dy);
            if d2 >= self.reach2 { 0.0 } else { self.falloff(d2.sqrt()) }
        }
    }
}

/// A stroke-ready brush: the settings plus prepared tip mips and texture.
#[derive(Clone, Debug)]
pub struct BrushContext {
    pub brush: BrushSettings,
    tip: Option<Arc<Mips>>,
    dual_tip: Option<Arc<Mips>>,
    texture: Option<Arc<PatternImage>>,
}

fn prepare_pattern(b: &BrushSettings) -> Option<Arc<PatternImage>> {
    let t = &b.texture;
    if !t.enabled {
        return None;
    }
    if let Pattern::Procedural { style, size, seed } = &t.pattern {
        return Some(crate::pattern_cache::procedural_pattern(*style, *size, *seed, t));
    }
    let mut img = match t.pattern.bitmap() {
        Some(g) if g.is_valid() => PatternImage { width: g.width as usize, height: g.height as usize, data: g.to_f32() },
        _ => return None,
    };
    for v in &mut img.data {
        *v = t.level(*v);
    }
    Some(Arc::new(img))
}

/// The pixel rectangle `reach` (plus 1 px of anti-aliasing slack) around a dab's centre. The casts
/// saturate and the arithmetic saturates, so a far or non-finite centre or reach from a direct
/// caller gives a (possibly empty) rectangle instead of an `i32` overflow (#977).
pub(crate) fn rect_around(d: &Dab, reach: f32) -> Rect {
    let rr = (reach.ceil() as i32).saturating_add(1);
    let (cx, cy) = (d.center.x.floor() as i32, d.center.y.floor() as i32);
    Rect::new(cx.saturating_sub(rr), cy.saturating_sub(rr), cx.saturating_add(rr).saturating_add(1), cy.saturating_add(rr).saturating_add(1))
}

impl BrushContext {
    pub fn new(brush: &BrushSettings) -> Self {
        let brush = brush.bounded_for_render();
        let mips = |t: &TipShape| match t.bitmap() {
            Some(g) if g.is_valid() => Some(crate::mip_cache::tip_mips(g)),
            _ => None,
        };
        Self {
            tip: mips(&brush.tip),
            dual_tip: if brush.dual_brush.enabled { mips(&brush.dual_brush.tip) } else { None },
            texture: prepare_pattern(&brush),
            brush,
        }
    }

    /// Texture value at a document pixel (bilinear, tiled).
    #[inline]
    pub fn texture_at(&self, x: i32, y: i32) -> f32 {
        let Some(p) = &self.texture else { return 1.0 };
        let s = self.brush.texture.scale.max(0.01);
        if s == 1.0 {
            // Pixel centres land exactly on texels at 100 %.
            return p.data[y.rem_euclid(p.height as i32) as usize * p.width + x.rem_euclid(p.width as i32) as usize];
        }
        let (fx, fy) = ((x as f32 + 0.5) / s - 0.5, (y as f32 + 0.5) / s - 0.5);
        let (x0, y0) = (crate::tile::fast_floor(fx), crate::tile::fast_floor(fy));
        let (tx, ty) = (fx - x0, fy - y0);
        p.sample_bilinear_wrap(x0, y0, tx, ty)
    }

    /// Bounding rectangle of a dab (rotated sampled tips need the corner reach).
    pub fn dab_rect(&self, d: &Dab, dual: bool) -> Rect {
        let sampled = if dual { self.dual_tip.is_some() } else { self.tip.is_some() };
        let hardness = if dual { self.brush.dual_brush.hardness } else { self.brush.hardness };
        // A computed soft tip paints past its nominal radius (see `tip_shape`).
        let aliased = self.brush.aliased && !dual;
        let reach = if sampled {
            d.radius * std::f32::consts::SQRT_2
        } else if aliased {
            d.radius
        } else {
            crate::tip_reach(d.radius, hardness).max(d.radius)
        };
        let square = rect_around(d, reach);
        let mips = if dual { self.dual_tip.as_deref() } else { self.tip.as_deref() };
        match mips.and_then(|m| self.sampled_extent(m, d, dual)) {
            // The square fits the tip at any angle; the rotated tip's own box is often far smaller
            // (a long or squashed tip, an angle near a right angle). Every pixel outside it
            // rasterises to 0, so it only trims the empty part of the square.
            Some((rx, ry)) => {
                let (rx, ry) = ((rx.ceil() as i32).saturating_add(2), (ry.ceil() as i32).saturating_add(2));
                let (cx, cy) = (d.center.x.floor() as i32, d.center.y.floor() as i32);
                Rect::new(cx.saturating_sub(rx), cy.saturating_sub(ry), cx.saturating_add(rx).saturating_add(1), cy.saturating_add(ry).saturating_add(1))
                    .intersect(&square)
            }
            None => square,
        }
    }

    /// Why a GPU preview cannot stamp this brush's dabs as [`tip_geometry`](Self::tip_geometry)
    /// describes them, or `Ok` when it can. Only a plain computed round tip qualifies: nothing
    /// that changes a dab's value per pixel beyond its tip profile (a sampled tip, Dual Brush,
    /// texture, noise, Wet Edges), nothing that makes a pixel's colour or its ceiling vary (colour
    /// dynamics, Transfer, pressure opacity), no mode but Normal over the target, no
    /// airbrush build-up (not a dab list a push ends with). Smoothing is stampable: its catch-up
    /// tail is [`StrokeRenderer::gpu_tail_dabs`].
    pub fn gpu_stampable(brush: &BrushSettings) -> Result<(), &'static str> {
        if !matches!(*brush.tip, TipShape::Round) {
            return Err("a sampled tip");
        }
        let checks = [
            (brush.dual_brush.enabled, "Dual Brush"),
            (brush.texture.enabled, "Texture"),
            (brush.noise, "Noise"),
            (brush.wet_edges, "Wet Edges"),
            (brush.scattering.enabled, "Scattering"),
            (brush.color_dynamics.enabled, "Color Dynamics"),
            (brush.transfer.enabled, "Transfer"),
            (brush.pressure_opacity, "pressure opacity"),
            (brush.aliased, "an aliased tip"),
            (brush.erase, "the eraser"),
            (brush.behind, "Behind mode"),
            (brush.mode != BlendMode::Normal, "a blend mode other than Normal"),
            (brush.build_up, "Build-up"),
        ];
        match checks.iter().find(|(on, _)| *on) {
            Some((_, what)) => Err(what),
            None => Ok(()),
        }
    }

    /// What a GPU needs to evaluate `d` as [`rasterize_into`](Self::rasterize_into) does for a
    /// plain computed tip (see [`gpu_stampable`](Self::gpu_stampable)): the pixel at (x, y) takes
    /// `value × flow`, where `value` is
    ///
    /// - with `small` clear: [`TipGeometry::falloff`] at `sqrt((u·ro)² + v²)` where `(u, v)` is
    ///   [`TipGeometry::to_tip`] of `(x + 0.5 − cx, y + 0.5 − cy)`, and 0 once that squared
    ///   distance reaches `reach2`;
    /// - with `small` set (a tip a few pixels across): the mean of that falloff over a 4×4 grid of
    ///   offsets of ±0.125 and ±0.375 pixel around the pixel centre, and 0 when the squared
    ///   distance at the centre reaches `small_reach2`.
    ///
    /// `None` when the brush is not stampable or the dab has a value the maths does not hold
    /// (non-finite).
    pub fn tip_geometry(&self, d: &Dab) -> Option<TipGeometry> {
        let b = &self.brush;
        if Self::gpu_stampable(b).is_err() || !(d.radius.is_finite() && d.radius > 0.0 && d.roundness.is_finite() && d.angle.is_finite()) {
            return None;
        }
        if !(d.center.x.is_finite() && d.center.y.is_finite() && d.alpha.is_finite() && d.opacity.is_finite() && d.proj_scale.is_finite()) {
            return None;
        }
        let r = d.radius;
        let ro = d.roundness.max(0.5 / r).min(1.0);
        let rm = (r * ro).max(0.5);
        let profile = TipProfile::new(rm, b.hardness);
        let reach = profile.reach().max(rm);
        let (sn, cs) = d.angle.sin_cos();
        let proj = if d.proj_scale < 0.999 {
            if !d.proj_angle.is_finite() {
                return None;
            }
            let (ps, pc) = d.proj_angle.sin_cos();
            [pc, ps, 1.0 / d.proj_scale.max(0.05) - 1.0]
        } else {
            [0.0; 3]
        };
        Some(TipGeometry {
            rect: self.dab_rect(d, false),
            cx: d.center.x as f32,
            cy: d.center.y as f32,
            ro,
            rm,
            core: profile.core,
            shoulder: profile.shoulder,
            reach2: (reach + 0.5) * (reach + 0.5),
            small_reach2: (reach + 0.75) * (reach + 0.75),
            cs,
            sn,
            fx: if d.flip_x { -1.0 } else { 1.0 },
            fy: if d.flip_y { -1.0 } else { 1.0 },
            proj,
            small: rm < SMALL_TIP_RADIUS,
            flow: d.alpha,
            ceil: d.opacity,
        })
    }

    /// Half the width and height of the pixels a sampled dab can paint: the tip's sampled area
    /// (its texels and one more each side, see `rasterize_into`) rotated and flipped as the dab is.
    /// `None` with Brush Projection or values that aren't finite (the dab keeps its square).
    fn sampled_extent(&self, m: &Mips, d: &Dab, dual: bool) -> Option<(f32, f32)> {
        if !dual && d.proj_scale < 0.999 {
            return None;
        }
        let (w0, h0, _) = &m.levels[0];
        let (tw, th) = (*w0 as f32, *h0 as f32);
        let r = d.radius;
        let ro = d.roundness.max(0.5 / r).min(1.0);
        let inv_scale = tw.max(th) / (2.0 * r);
        // |u| and |v| in the dab's pixels (`px`, `py` of `rasterize_into` within [-1, size + 1]).
        let (u, v) = ((tw / 2.0 + 1.0) / inv_scale, (th / 2.0 + 1.0) * ro / inv_scale);
        let (sn, cs) = d.angle.sin_cos();
        let (rx, ry) = (u * cs.abs() + v * sn.abs(), u * sn.abs() + v * cs.abs());
        (rx.is_finite() && ry.is_finite()).then_some((rx, ry))
    }

    /// Rasterise a dab over `rect` into `out` (tip shape × noise × per-tip texture × wet edges × flow).
    /// Wet Edges shapes this one dab; a stroke applies it to its accumulated coverage instead.
    pub fn rasterize(&self, d: &Dab, dual: bool, rect: Rect, out: &mut Vec<f32>) {
        self.rasterize_into(d, dual, rect, out, None);
    }

    /// [`rasterize`](Self::rasterize); with `depth`, Wet Edges is left out of `out` and each
    /// painted pixel's depth inside the dab (`1 − rn`) goes to `depth`, for the stroke to apply it.
    pub fn rasterize_into(&self, d: &Dab, dual: bool, rect: Rect, out: &mut Vec<f32>, mut depth: Option<&mut Vec<f32>>) {
        let (w, h) = (rect.width() as usize, rect.height() as usize);
        out.clear();
        out.resize(w * h, 0.0);
        if let Some(dp) = depth.as_deref_mut() {
            dp.clear();
            dp.resize(w * h, 0.0);
        }
        let b = &self.brush;
        let (hardness, mips) = if dual { (b.dual_brush.hardness, self.dual_tip.as_deref()) } else { (b.hardness, self.tip.as_deref()) };
        let aliased = b.aliased && !dual;
        let wet = b.wet_edges && !dual && depth.is_none();
        let noise = b.noise && !dual;
        let tex_tip = !dual && b.texture.enabled && b.texture.each_tip && self.texture.is_some();
        let (cx, cy) = if aliased { grid_center(d.center.x, d.center.y, 2.0 * d.radius) } else { (d.center.x as f32, d.center.y as f32) };
        let (sn, cs) = d.angle.sin_cos();
        let (fx, fy) = (if d.flip_x { -1.0 } else { 1.0 }, if d.flip_y { -1.0 } else { 1.0 });
        // Brush Projection: stretch the sampling coordinates along the tilt direction, which
        // foreshortens the tip there by `proj_scale`.
        let proj = (!dual && d.proj_scale < 0.999).then(|| {
            let (ps, pc) = d.proj_angle.sin_cos();
            (pc, ps, 1.0 / d.proj_scale.max(0.05) - 1.0)
        });
        let r = d.radius;
        let ro = d.roundness.max(0.5 / r).min(1.0);
        let rm = (r * ro).max(0.5);
        let profile = TipProfile::new(rm, hardness);
        let reach = if aliased || mips.is_some() { rm } else { profile.reach().max(rm) };
        let reach2 = (reach + 0.5) * (reach + 0.5);
        // Sampled-tip mapping.
        let (level, inv_scale, tw, th) = match mips {
            Some(m) => {
                let (w0, h0, _) = &m.levels[0];
                let big = *w0.max(h0) as f32;
                (m.level_for(2.0 * r * ro.max(0.25)), big / (2.0 * r), *w0 as f32, *h0 as f32)
            }
            None => (0, 1.0, 1.0, 1.0),
        };
        // A tip a few pixels across takes each pixel's covered area (a 4×4 grid inside it):
        // sampling only the pixel centre made a tiny dab's total coverage swing with its sub-pixel
        // position, and thin lines beaded.
        let small = mips.is_none() && !aliased && rm < SMALL_TIP_RADIUS;
        let small_reach2 = (reach + 0.75) * (reach + 0.75);
        // Keep ordinary computed tips separate from the feature loop, so their dense rows
        // can be vectorised without the per-pixel sampled-mask and stroke-depth branches.
        if !(mips.is_some() || small || (aliased && b.square) || noise || tex_tip || wet)
            && depth.is_none()
            && proj.is_none()
            // Rotation preserves a circle's distance; ellipses still need the transform.
            && (d.angle == 0.0 || ro == 1.0)
            && d.angle.is_finite()
            && d.radius.is_finite()
            && d.roundness.is_finite()
            && rm.is_finite()
            && cx.is_finite()
            && cy.is_finite()
            && hardness.is_finite()
            && d.alpha.is_finite()
            && w > 0
        {
            rasterize_round(d, rect, out, profile, aliased);
            return;
        }
        if w == 0 {
            return;
        }
        let tip = GeneralTip {
            ctx: self,
            d,
            mips,
            x0: rect.x0,
            y0: rect.y0,
            aliased,
            small,
            noise,
            tex_tip,
            wet,
            cx,
            cy,
            sn,
            cs,
            fx,
            fy,
            proj,
            r,
            ro,
            rm,
            profile,
            reach2,
            small_reach2,
            level,
            inv_scale,
            tw,
            th,
            full_scan: full_scan(),
        };
        // Rows are independent (noise is a pure hash of position, everything else is read-only),
        // so the pixels are the same whether they run in parallel or not. The serial path stays a
        // plain loop over an inlined row (a closure called from several sites cost a small dab a
        // tenth of its time).
        #[cfg(not(target_arch = "wasm32"))]
        if parallel(out.len().saturating_mul(GENERAL_LOOP_COST)) {
            use rayon::prelude::*;
            if let Some(dp) = depth.as_deref_mut() {
                out.par_chunks_exact_mut(w).zip(dp.par_chunks_exact_mut(w)).enumerate().for_each(|(yy, (row, drow))| tip.row(yy, row, Some(drow)));
            } else {
                out.par_chunks_exact_mut(w).enumerate().for_each(|(yy, row)| tip.row(yy, row, None));
            }
            return;
        }
        if let Some(dp) = depth {
            for (yy, (row, drow)) in out.chunks_exact_mut(w).zip(dp.chunks_exact_mut(w)).enumerate() {
                tip.row(yy, row, Some(drow));
            }
        } else {
            for (yy, row) in out.chunks_exact_mut(w).enumerate() {
                tip.row(yy, row, None);
            }
        }
    }

    /// One dab's dense footprint (for the sequential retouch tools). It carries no modulation map
    /// ([`Footprint::mods`] is `None`): only a tool that hardens the tip's edge asks for one.
    pub fn footprint(&self, d: &Dab, index: usize) -> Footprint {
        let rect = self.dab_rect(d, false);
        let mut cov = Vec::new();
        self.rasterize(d, false, rect, &mut cov);
        Footprint { dab: *d, index, rect, cov, mods: None }
    }

    /// [`footprint`](Self::footprint), additionally building the dab's [`Footprint::mods`] map for
    /// an effect that hardens the tip's edge and must keep the rest of the dab's strength
    /// (Color Replacement with Anti-alias off, #13160). That is a second rasterising pass, so it is
    /// asked for only where it is read; the map stays `None` for a brush without Wet Edges or
    /// per-tip Texture, whose fully covered pixels take exactly the dab's alpha.
    pub fn footprint_with_mods(&self, d: &Dab, index: usize) -> Footprint {
        let rect = self.dab_rect(d, false);
        let mut cov = Vec::new();
        self.rasterize(d, false, rect, &mut cov);
        let mods = self.dab_modulations(d, rect);
        Footprint { dab: *d, index, rect, cov, mods }
    }

    /// The dab's strength at each pixel it covers once its own tip edge is forced to full coverage
    /// (the `mods` map of [`Footprint`], #13160): the per-tip Texture combine and the Wet Edges
    /// factor at the dab's depth, times the dab's alpha. `None` when the brush carries neither
    /// modulation — then the value the dab leaves at a fully covered pixel is just its alpha.
    fn dab_modulations(&self, d: &Dab, rect: Rect) -> Option<Vec<f32>> {
        let b = &self.brush;
        let wet = b.wet_edges;
        let tex_tip = b.texture.enabled && b.texture.each_tip && self.texture.is_some();
        if !wet && !tex_tip {
            return None;
        }
        // With `depth` the rasteriser leaves Wet Edges out of the coverage and reports each painted
        // pixel's depth (1 − rn) inside the dab, which is exactly the rn the wet factor takes. A
        // brush carrying one of the modulations takes the general loop either way. Both maps are
        // w × h dense: rasterize_into sizes every output it is given from `rect`.
        let mut scratch = Vec::new();
        let mut depth = Vec::new();
        self.rasterize_into(d, false, rect, &mut scratch, Some(&mut depth));
        let w = rect.width() as usize;
        let mut mods = vec![0.0f32; scratch.len()];
        for (i, (sc, dp)) in scratch.iter().zip(depth.iter()).enumerate() {
            if *sc <= 0.0 {
                continue;
            }
            let mut val = 1.0f32;
            if tex_tip {
                // The same combine the row applies, at full tip coverage; `d.depth` is the dab's
                // own texture depth, what the combine takes there too.
                val = texture_combine(b.texture.mode, 1.0, self.texture_at(rect.x0 + (i % w) as i32, rect.y0 + (i / w) as i32), d.depth);
            }
            if wet {
                val *= wet_factor(1.0 - *dp);
            }
            mods[i] = val * d.alpha;
        }
        Some(mods)
    }

    /// Stroke-level masks applied to accumulated coverage `c` at a pixel.
    #[inline]
    pub fn stroke_mask(&self, c: f32, dual: Option<f32>, x: i32, y: i32) -> f32 {
        self.stroke_mask_wet(c, None, dual, x, y)
    }

    /// [`stroke_mask`](Self::stroke_mask) with Wet Edges from the stroke's depth at the pixel
    /// (the deepest any dab reaches it, see [`CoverageMap::depth`]).
    #[inline]
    pub fn stroke_mask_wet(&self, c: f32, depth: Option<f32>, dual: Option<f32>, x: i32, y: i32) -> f32 {
        let b = &self.brush;
        let mut m = match depth {
            Some(dp) => c * wet_factor(1.0 - dp),
            None => c,
        };
        if let Some(dv) = dual {
            m = mask_combine(b.dual_brush.mode, m, dv, 1.0);
        }
        if self.texture.is_some() && !b.texture.each_tip {
            m = texture_combine_for_tip(
                b.texture.mode,
                m,
                self.texture_at(x, y),
                b.texture.depth.clamp(0.0, 1.0),
                self.tip.is_some() || b.aliased || b.hardness >= 1.0,
            );
        }
        m
    }
}

// ---------------------------------------------------------------------------
// Sparse stroke buffer
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct CovTile {
    cov: Vec<f32>,
    /// Wet Edges: the deepest any dab reaches each pixel (`1 − rn` of the nearest dab), empty
    /// without Wet Edges. The stroke's interior is deep, its rim shallow, whatever the dabs' overlap.
    depth: Vec<f32>,
    /// Premultiplied native colour channels (`nc` per pixel), empty without per-dab colour.
    col: Vec<f32>,
}

impl CovTile {
    fn new() -> Self {
        Self { cov: vec![0.0; (COV_TILE * COV_TILE) as usize], depth: Vec::new(), col: Vec::new() }
    }
}

/// Preserve both signed coordinates without collisions. FxHash mixes the packed word so
/// horizontal and vertical runs both distribute across the table's buckets.
#[inline]
fn tile_key((tx, ty): (i32, i32)) -> u64 {
    (u64::from(tx as u32) << 32) | u64::from(ty as u32)
}

#[inline]
fn tile_coords(key: u64) -> (i32, i32) {
    ((key >> 32) as i32, key as i32)
}

/// A sparse tiled coverage (+ optional colour) buffer.
#[derive(Clone, Debug, Default)]
pub struct CoverageMap {
    tiles: FxHashMap<u64, CovTile>,
    nc: usize,
    bounds: Rect,
    dirty: HashSet<(i32, i32)>,
}

impl CoverageMap {
    pub fn new(color_channels: usize) -> Self {
        Self { nc: color_channels, ..Default::default() }
    }
    pub fn bounds(&self) -> Rect {
        self.bounds
    }
    #[inline]
    pub fn get(&self, x: i32, y: i32) -> f32 {
        let (tx, ty) = (x.div_euclid(COV_TILE), y.div_euclid(COV_TILE));
        self.tiles.get(&tile_key((tx, ty))).map_or(0.0, |t| t.cov[((y - ty * COV_TILE) * COV_TILE + (x - tx * COV_TILE)) as usize])
    }

    /// Wet Edges depth at a pixel (see [`CovTile::depth`]); `None` when the stroke has none.
    #[inline]
    pub fn depth(&self, x: i32, y: i32) -> Option<f32> {
        let (tx, ty) = (x.div_euclid(COV_TILE), y.div_euclid(COV_TILE));
        self.tiles.get(&tile_key((tx, ty))).and_then(|t| t.depth.get(((y - ty * COV_TILE) * COV_TILE + (x - tx * COV_TILE)) as usize).copied())
    }

    /// Accumulate dab values over `rect`: flow builds up towards the dab's opacity ceiling
    /// (`c ← c + v·(ceil − c)`). `color` = native colour for per-dab colour. `depth` (Wet Edges, one
    /// value per pixel of `rect`) keeps the deepest any dab reaches each pixel.
    pub fn accumulate(&mut self, rect: Rect, vals: &[f32], ceil: f32, color: Option<&[f32]>, depth: Option<&[f32]>) {
        if rect.is_empty() {
            return;
        }
        self.bounds = self.bounds.union(&rect);
        let w = rect.width() as usize;
        let nc = self.nc;
        let (t0x, t0y) = (rect.x0.div_euclid(COV_TILE), rect.y0.div_euclid(COV_TILE));
        let (t1x, t1y) = ((rect.x1 - 1).div_euclid(COV_TILE), (rect.y1 - 1).div_euclid(COV_TILE));
        let want_col = color.is_some() && nc > 0;
        let dab = DabValues { vals, rect, w, ceil, color: if want_col { color } else { None }, depth, nc };
        // Iterate directly for small dabs: no work-list allocations or removing existing tiles.
        let keys = (t0y..=t1y).flat_map(|ty| {
            (t0x..=t1x).map(move |tx| {
                let tr = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE).intersect(&rect);
                ((tx, ty), tr)
            })
        });
        #[cfg(not(target_arch = "wasm32"))]
        {
            let n = (COV_TILE * COV_TILE) as usize;
            let count = (i64::from(t1x) - i64::from(t0x) + 1) as usize;
            let count = count.saturating_mul((i64::from(t1y) - i64::from(t0y) + 1) as usize);
            if parallel(count.saturating_mul(n)) {
                let keys: Vec<_> = keys.collect();
                let touched = map_items(&keys, count.saturating_mul(n), |(_, tr)| dab.touches(*tr));
                let keys: Vec<_> = keys.into_iter().zip(touched).filter_map(|(key, touched)| touched.then_some(key)).collect();
                if parallel(keys.len().saturating_mul(n)) {
                    use rayon::prelude::*;
                    // Only genuinely parallel work takes ownership of tiles out of the map. A new tile's
                    // zeroing is the expensive part of a large dab, so it happens on the workers.
                    let mut tiles: Vec<_> = keys
                        .into_iter()
                        .map(|(key, tr)| {
                            self.dirty.insert(key);
                            (key, tr, self.tiles.remove(&tile_key(key)))
                        })
                        .collect();
                    tiles.par_iter_mut().for_each(|(key, tr, slot)| {
                        let tile = slot.get_or_insert_with(CovTile::new);
                        dab.prepare(tile);
                        dab.tile(*tr, *key, tile);
                    });
                    for (key, _, tile) in tiles {
                        if let Some(tile) = tile {
                            self.tiles.insert(tile_key(key), tile);
                        }
                    }
                } else {
                    self.accumulate_serial(keys.into_iter(), dab);
                }
                return;
            }
        }
        self.accumulate_serial(keys.filter(|(_, tr)| dab.touches(*tr)), dab);
    }

    fn accumulate_serial(&mut self, keys: impl Iterator<Item = ((i32, i32), Rect)>, dab: DabValues<'_>) {
        for (key, tr) in keys {
            let tile = self.tiles.entry(tile_key(key)).or_insert_with(CovTile::new);
            dab.prepare(tile);
            dab.tile(tr, key, tile);
            self.dirty.insert(key);
        }
    }

    fn take_dirty(&mut self) -> Vec<(i32, i32)> {
        let mut v: Vec<_> = self.dirty.drain().collect();
        v.sort_unstable();
        v
    }

    /// The finished coverage over the tiles `keys`: `tail`'s copy of a tile where finishing the
    /// stroke changes it (see [`StrokeRenderer::tail_preview`]), else this map's own.
    fn finished_subset(&self, tail: Option<&Self>, keys: &HashSet<(i32, i32)>) -> Self {
        let tile = |k: &(i32, i32)| tail.and_then(|t| t.tiles.get(&tile_key(*k))).or_else(|| self.tiles.get(&tile_key(*k))).map(|t| (tile_key(*k), t.clone()));
        Self { tiles: keys.iter().filter_map(tile).collect(), nc: self.nc, bounds: tail.map_or(self.bounds, |t| t.bounds), dirty: HashSet::new() }
    }

    /// Union two passes of the same brush stroke without applying opacity twice where they
    /// overlap. The stronger coverage wins, including its per-dab colour when present.
    fn union_max(&mut self, other: &Self) {
        self.bounds = self.bounds.union(&other.bounds);
        for (&key, source) in &other.tiles {
            let Some(target) = self.tiles.get_mut(&key) else {
                self.tiles.insert(key, source.clone());
                self.dirty.insert(tile_coords(key));
                continue;
            };
            if target.depth.is_empty() {
                target.depth.clone_from(&source.depth);
            } else {
                for (dst, src) in target.depth.iter_mut().zip(&source.depth) {
                    *dst = dst.max(*src);
                }
            }
            for (index, (dst, src)) in target.cov.iter_mut().zip(&source.cov).enumerate() {
                if *src > *dst {
                    *dst = *src;
                    let start = index.saturating_mul(self.nc);
                    let end = start.saturating_add(self.nc);
                    if let (Some(dst_color), Some(src_color)) = (target.col.get_mut(start..end), source.col.get(start..end)) {
                        dst_color.copy_from_slice(src_color);
                    }
                }
            }
            self.dirty.insert(tile_coords(key));
        }
    }
}

// ---------------------------------------------------------------------------
// Stroke renderer
// ---------------------------------------------------------------------------

/// What [`StrokeRenderer::composite_union_live`] drew last: the coverage tiles of the passes'
/// smoothing tails (redrawn without them next time) and the merged bounds.
#[derive(Clone, Debug, Default)]
pub struct UnionLive {
    tail_keys: HashSet<(i32, i32)>,
    bounds: Rect,
}

impl UnionLive {
    /// The merged bounds of the finished passes, as last drawn.
    pub fn bounds(&self) -> Rect {
        self.bounds
    }
}

/// One dab's coverage (`vals` over `rect`, `w` wide) as [`CoverageMap::accumulate`] adds it to
/// a tile: the dab's opacity ceiling, its colour when the stroke has per-dab colour (`nc` channels),
/// its Wet Edges depth.
#[derive(Clone, Copy)]
struct DabValues<'a> {
    vals: &'a [f32],
    rect: Rect,
    w: usize,
    ceil: f32,
    color: Option<&'a [f32]>,
    depth: Option<&'a [f32]>,
    nc: usize,
}

impl DabValues<'_> {
    fn touches(self, tr: Rect) -> bool {
        (tr.y0..tr.y1).any(|y| {
            let row = (y - self.rect.y0) as usize * self.w;
            self.vals[row + (tr.x0 - self.rect.x0) as usize..row + (tr.x1 - self.rect.x0) as usize].iter().any(|&v| v > 0.0)
        })
    }

    fn prepare(self, tile: &mut CovTile) {
        let n = (COV_TILE * COV_TILE) as usize;
        if self.color.is_some() && tile.col.is_empty() {
            tile.col = vec![0.0; n * self.nc];
        }
        if self.depth.is_some() && tile.depth.is_empty() {
            tile.depth = vec![0.0; n];
        }
    }

    /// Adds the dab over `tr` (within tile `(tx, ty)`) to `tile`.
    #[inline(always)]
    fn tile(self, tr: Rect, (tx, ty): (i32, i32), tile: &mut CovTile) {
        let DabValues { vals, rect, w, ceil, color, depth, nc } = self;
        for y in tr.y0..tr.y1 {
            let row = (y - rect.y0) as usize * w;
            let trow = ((y - ty * COV_TILE) * COV_TILE) as usize;
            for x in tr.x0..tr.x1 {
                let v = vals[row + (x - rect.x0) as usize];
                if v <= 0.0 {
                    continue;
                }
                let ti = trow + (x - tx * COV_TILE) as usize;
                if let (Some(dv), Some(slot)) = (depth.and_then(|dp| dp.get(row + (x - rect.x0) as usize)), tile.depth.get_mut(ti)) {
                    *slot = slot.max(*dv);
                }
                let c = tile.cov[ti];
                let nv = if ceil > c { c + v * (ceil - c) } else { c };
                if nv <= c {
                    continue;
                }
                if let Some(col) = color {
                    let k = if c < 1.0 { (nv - c) / (1.0 - c) } else { 0.0 };
                    let p = &mut tile.col[ti * nc..(ti + 1) * nc];
                    for i in 0..nc {
                        p[i] = col[i] * k + p[i] * (1.0 - k);
                    }
                }
                tile.cov[ti] = nv;
            }
        }
    }
}

/// What every tile of one [`StrokeRenderer::composite`] shares.
#[derive(Clone, Copy)]
struct TilePaint<'a> {
    pre: &'a Surface,
    selection: Option<&'a Surface>,
    lock_transparency: bool,
    bounds: Rect,
    fmt: PixelFormat,
    n: usize,
    a_idx: Option<usize>,
    nc: usize,
    opacity: f32,
    src: [f32; 8],
    dither: bool,
}

/// Incremental stroke rendering: feed points, composite dirty tiles from the pre-stroke pixels.
#[derive(Clone, Debug)]
pub struct StrokeRenderer {
    pub ctx: BrushContext,
    generator: DabGenerator,
    cov: CoverageMap,
    dual: Option<CoverageMap>,
    fmt: Option<PixelFormat>,
    per_dab_color: bool,
    dabs_done: usize,
    scratch: Vec<f32>,
    /// Wet Edges depth of the dab being accumulated (see [`CovTile::depth`]).
    depth_scratch: Vec<f32>,
    dab_buf: Vec<Dab>,
    dual_buf: Vec<Dab>,
    all_dabs: Option<Vec<Dab>>,
    regions: RegionPool,
    /// Dabs whose rectangle misses this one are not rasterized (see [`with_clip`](Self::with_clip)).
    clip: Option<Rect>,
    /// Dab-rectangle pixels the stroke may still rasterize (see [`MAX_STROKE_DAB_AREA`]).
    area_left: u64,
    /// The same budget for the Dual Brush's dabs, so primary and dual dabs are charged apart and
    /// the result does not depend on how the input was chunked.
    dual_area_left: u64,
    /// A dab was left out for want of budget.
    refused: bool,
    /// GPU coverage mode ([`gpu_coverage`](StrokeRenderer::gpu_coverage)): the coverage tiles the
    /// dabs touched, and those whose coverage the GPU has handed back.
    gpu: Option<GpuTiles>,
}

/// The coverage tiles of a stroke whose coverage a GPU draws, and what is known of reading each
/// back. Time is counted in pushes (`epoch`, the push or finish that last ran): a tile was touched
/// at an epoch, and a read-back asked for at an epoch reflects every stamp up to it.
#[derive(Clone, Debug, Default)]
struct GpuTiles {
    epoch: u64,
    tiles: FxHashMap<(i32, i32), GpuTile>,
}

#[derive(Clone, Copy, Debug)]
struct GpuTile {
    /// The epoch a dab last touched the tile.
    touched: u64,
    /// The epoch of the latest read-back asked for.
    requested: Option<u64>,
    /// The epoch the tile's stored coverage reflects, if any was fed.
    have: Option<u64>,
}

impl GpuTile {
    /// Whether the stored coverage includes every dab that touched the tile.
    fn current(&self) -> bool {
        self.have.is_some_and(|h| h >= self.touched)
    }
}

/// Most dab-rectangle pixels one stroke rasterizes: past it the stroke stops painting, so a very
/// large brush at the finest spacing over a very long path costs bounded time and memory instead
/// of growing with path length times brush area. A soft round dab costs about 1.2 ns per pixel on
/// an idle four-thread machine, so the limit is a few seconds of work. 2^31 pixels is, for
/// example, 8 000 dabs of a 500 px brush (about a 40 000 px path at 1 % spacing) or 50 000 dabs of a
/// 200 px brush; a 20 000 px scribble with a 500 px brush at 5 % spacing uses a fifth of it.
pub const MAX_STROKE_DAB_AREA: u64 = 1 << 31;

/// Whether a dab with rectangle `rect` is painted: it reaches `clip` and fits `area_left`, which
/// it is charged against.
fn admit(clip: Option<Rect>, area_left: &mut u64, refused: &mut bool, rect: Rect) -> bool {
    if rect.is_empty() || clip.is_some_and(|c| c.intersect(&rect).is_empty()) {
        return false;
    }
    let area = u64::from(rect.width()) * u64::from(rect.height());
    // A dab that does not fit is skipped; a smaller later one (pressure) may still fit.
    if area > *area_left {
        *refused = true;
        return false;
    }
    *area_left -= area;
    true
}

/// The tile buffers [`StrokeRenderer::composite`] works in, kept from one composite to the next:
/// a small stroke's few tiles reuse theirs instead of growing and trimming the heap every frame
/// (that cost a 50 px stroke a third of its time). A clone starts with none.
#[derive(Debug, Default)]
struct RegionPool(Vec<Vec<f32>>);

impl Clone for RegionPool {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl StrokeRenderer {
    /// Composite the union of this stroke and a mirrored pass as one stroke. This keeps
    /// overlapping dabs on a symmetry axis under one opacity ceiling at every bit depth.
    pub fn composite_union(&self, other: &Self, pre: &Surface, target: &mut Surface, selection: Option<&Surface>, lock_transparency: bool) -> Rect {
        self.composite_union_many(std::iter::once(other), pre, target, selection, lock_transparency)
    }

    /// Combine all symmetry passes before applying brush opacity and selection once.
    pub fn composite_union_many<'a>(
        &self,
        others: impl IntoIterator<Item = &'a Self>,
        pre: &Surface,
        target: &mut Surface,
        selection: Option<&Surface>,
        lock_transparency: bool,
    ) -> Rect {
        let mut merged = self.clone();
        for other in others {
            merged.cov.union_max(&other.cov);
            if let (Some(to), Some(from)) = (&mut merged.dual, &other.dual) {
                to.union_max(from);
            }
        }
        merged.composite(pre, target, selection, lock_transparency, true)
    }

    /// Coverage tiles (stroke and Dual Brush) changed since the last call or composite, into
    /// `keys`; forgets them.
    fn drain_dirty_into(&mut self, keys: &mut HashSet<(i32, i32)>) {
        keys.extend(self.cov.dirty.drain());
        if let Some(d) = self.dual.as_mut() {
            keys.extend(d.dirty.drain());
        }
    }

    /// The tiles whose pixels a redraw must write: the stroke's changed tiles, sorted, and the Dual
    /// Brush's changed tiles that have stroke coverage (a Dual Brush tile only shows there, and a
    /// push can change just that); forgets both.
    fn take_dirty_keys(&mut self) -> Vec<(i32, i32)> {
        let mut keys = self.cov.take_dirty();
        if let Some(d) = self.dual.as_mut() {
            let cov = &self.cov;
            keys.extend(d.dirty.drain().filter(|k| cov.tiles.contains_key(&tile_key(*k))));
            keys.sort_unstable();
            keys.dedup();
        }
        keys
    }

    /// Forgets the changed tiles in `redrawn` (keys of coverage tiles), which a redraw that follows
    /// writes anyway.
    fn forget_dirty_in(&mut self, redrawn: &HashSet<u64>) {
        self.cov.dirty.retain(|k| !redrawn.contains(&tile_key(*k)));
        if let Some(d) = self.dual.as_mut() {
            d.dirty.retain(|k| !redrawn.contains(&tile_key(*k)));
        }
    }

    /// Every coverage tile (stroke and Dual Brush), into `keys`.
    fn keys_into(&self, keys: &mut HashSet<(i32, i32)>) {
        keys.extend(self.cov.tiles.keys().copied().map(tile_coords));
        if let Some(d) = &self.dual {
            keys.extend(d.tiles.keys().copied().map(tile_coords));
        }
    }

    /// Live preview of a stroke painted as several passes (the stroke, then its symmetry
    /// mirrors): leaves `target` as finishing every pass now and compositing them with
    /// [`composite_union_many`](Self::composite_union_many) over `pre` would, but redraws only the
    /// coverage tiles that changed since the previous call (new dabs, and the smoothing tail now
    /// and before). `full` redraws every tile: on the first call, or when a pass joins. Returns
    /// the damaged rectangle.
    pub fn composite_union_live(
        passes: &mut [&mut Self],
        live: &mut UnionLive,
        full: bool,
        pre: &Surface,
        target: &mut Surface,
        selection: Option<&Surface>,
        lock_transparency: bool,
    ) -> Rect {
        let mut keys = std::mem::take(&mut live.tail_keys);
        for p in passes.iter_mut() {
            p.drain_dirty_into(&mut keys);
            if full {
                p.keys_into(&mut keys);
            }
        }
        let tails: Vec<_> = passes.iter().map(|p| p.tail_preview()).collect();
        let mut tail_keys = HashSet::new();
        for t in tails.iter().flatten() {
            t.keys_into(&mut tail_keys);
        }
        keys.extend(&tail_keys);
        let mut merged: Option<Self> = None;
        for (p, t) in passes.iter().zip(&tails) {
            let cov = p.cov.finished_subset(t.as_ref().map(|t| &t.cov), &keys);
            let dual = p.dual.as_ref().map(|d| d.finished_subset(t.as_ref().and_then(|t| t.dual.as_ref()), &keys));
            match merged.as_mut() {
                None => {
                    merged = Some(Self {
                        ctx: p.ctx.clone(),
                        generator: p.generator.clone(),
                        cov,
                        dual,
                        fmt: p.fmt,
                        per_dab_color: p.per_dab_color,
                        dabs_done: p.dabs_done,
                        scratch: Vec::new(),
                        depth_scratch: Vec::new(),
                        dab_buf: Vec::new(),
                        dual_buf: Vec::new(),
                        all_dabs: None,
                        regions: RegionPool::default(),
                        clip: p.clip,
                        area_left: p.area_left,
                        dual_area_left: p.dual_area_left,
                        refused: p.refused,
                        gpu: None,
                    })
                }
                Some(m) => {
                    m.cov.union_max(&cov);
                    if let (Some(to), Some(from)) = (&mut m.dual, &dual) {
                        to.union_max(from);
                    }
                }
            }
        }
        let Some(mut merged) = merged else { return Rect::EMPTY };
        let (before, after) = (live.bounds, merged.bounds());
        // Back to the pre-stroke pixels where the previous call drew and nothing covers now.
        let mut keys: Vec<_> = keys.into_iter().collect();
        keys.sort_unstable();
        let mut dmg = Rect::EMPTY;
        let mut region = Vec::new();
        for &(tx, ty) in &keys {
            let tile = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE);
            let old = tile.intersect(&before);
            if !old.is_empty() {
                pre.read_region_into(old, &mut region);
                target.write_region(old, &region);
                dmg = dmg.union(&old);
            }
            if merged.cov.tiles.contains_key(&tile_key((tx, ty))) {
                dmg = dmg.union(&tile.intersect(&after));
            }
        }
        merged.composite(pre, target, selection, lock_transparency, true);
        live.tail_keys = tail_keys;
        live.bounds = after;
        dmg
    }
    /// `fmt` = target pixel format (needed for per-dab colour); `zoom` for smoothing.
    pub fn new(brush: &BrushSettings, fmt: Option<PixelFormat>, zoom: f32) -> Self {
        let per_dab_color = brush.color_dynamics.enabled && !brush.erase && fmt.is_some();
        let nc = if per_dab_color { fmt.map_or(0, |f| f.mode.color_channels()) } else { 0 };
        Self {
            ctx: BrushContext::new(brush),
            generator: DabGenerator::new(brush, zoom),
            cov: CoverageMap::new(nc),
            dual: brush.dual_brush.enabled.then(|| CoverageMap::new(0)),
            fmt,
            per_dab_color,
            dabs_done: 0,
            scratch: Vec::new(),
            depth_scratch: Vec::new(),
            dab_buf: Vec::new(),
            dual_buf: Vec::new(),
            all_dabs: None,
            regions: RegionPool::default(),
            clip: None,
            area_left: MAX_STROKE_DAB_AREA,
            dual_area_left: MAX_STROKE_DAB_AREA,
            refused: false,
            gpu: None,
        }
    }

    /// Only paint where a dab can reach inside `clip` (the target's paintable area): a dab whose
    /// rectangle misses it is counted but not rasterized, and allocates no coverage tiles. Pixels
    /// inside `clip` come out exactly as without it.
    pub fn with_clip(mut self, clip: Rect) -> Self {
        self.clip = Some(clip);
        self
    }

    /// Override the dab-area budget ([`MAX_STROKE_DAB_AREA`]) for this stroke. Set it before the first
    /// dab: it replaces what is left, so pixels already charged are not carried over.
    pub fn with_dab_area_budget(mut self, pixels: u64) -> Self {
        self.area_left = pixels;
        self.dual_area_left = pixels;
        self
    }

    /// Whether a dab was left out because the stroke used up its dab-area budget.
    pub fn budget_exhausted(&self) -> bool {
        self.refused
    }

    /// Keep a copy of every primary dab (for tests and sequential tools).
    pub fn record_dabs(mut self) -> Self {
        self.all_dabs = Some(Vec::new());
        self
    }
    pub fn dabs(&self) -> &[Dab] {
        self.all_dabs.as_deref().unwrap_or(&[])
    }
    pub fn dab_count(&self) -> usize {
        self.dabs_done
    }
    /// Union of the dab rectangles so far.
    pub fn bounds(&self) -> Rect {
        self.cov.bounds
    }

    fn raster_pending(&mut self) {
        let mut dabs = std::mem::take(&mut self.dab_buf);
        let mut duals = std::mem::take(&mut self.dual_buf);
        let wet = self.ctx.brush.wet_edges;
        let mut native = [0.0f32; 8];
        for d in &dabs {
            let rect = self.ctx.dab_rect(d, false);
            if !admit(self.clip, &mut self.area_left, &mut self.refused, rect) {
                continue;
            }
            // Wet Edges acts on the whole stroke (#2088): the dab records how deep it reaches each
            // pixel and the stroke darkens its own rim when composited, not every dab's.
            self.ctx.rasterize_into(d, false, rect, &mut self.scratch, wet.then_some(&mut self.depth_scratch));
            let col = match (self.per_dab_color, self.fmt) {
                (true, Some(f)) => {
                    from_rgba_into(&f, d.color, &mut native);
                    Some(&native[..f.mode.color_channels()])
                }
                _ => None,
            };
            self.cov.accumulate(rect, &self.scratch, d.opacity, col, wet.then_some(&self.depth_scratch[..]));
            // Bounds track the full dab rectangle (even fully transparent parts), like the damage.
            self.cov.bounds = self.cov.bounds.union(&rect);
        }
        if let Some(dm) = self.dual.as_mut() {
            for d in &duals {
                let rect = self.ctx.dab_rect(d, true);
                if !admit(self.clip, &mut self.dual_area_left, &mut self.refused, rect) {
                    continue;
                }
                self.ctx.rasterize(d, true, rect, &mut self.scratch);
                dm.accumulate(rect, &self.scratch, 1.0, None, None);
            }
        }
        self.dabs_done += dabs.len();
        if let Some(all) = self.all_dabs.as_mut() {
            all.extend_from_slice(&dabs);
        }
        dabs.clear();
        duals.clear();
        self.dab_buf = dabs;
        self.dual_buf = duals;
    }

    /// Take the coverage from a GPU: the renderer only generates dabs
    /// ([`push_dabs`](Self::push_dabs), [`finish_dabs`](Self::finish_dabs)) and never rasterises
    /// them. The tiles they touch ([`touched_keys`](Self::touched_keys)) come back from the GPU
    /// ([`feed_coverage`](Self::feed_coverage)), and [`composite`](Self::composite) then writes
    /// the stroke's pixels as it does for a CPU-drawn stroke's. Do not mix with
    /// [`push`](Self::push).
    pub fn gpu_coverage(mut self) -> Self {
        self.gpu = Some(GpuTiles::default());
        self
    }

    /// [`push`](Self::push) without rasterising: the dabs `pts` make that the stroke paints (the
    /// ones [`push`](Self::push) would rasterise, after the clip and the area budget), for the GPU
    /// to stamp. The coverage tiles they reach are noted as touched and the stroke's bounds grow
    /// by their rectangles.
    pub fn push_dabs(&mut self, pts: &[StrokePoint]) -> Vec<Dab> {
        self.next_gpu_epoch();
        self.generator.push(pts, &mut self.dab_buf, &mut self.dual_buf);
        self.take_gpu_dabs()
    }

    /// [`finish`](Self::finish) without rasterising: the dabs that ending the stroke makes (a lone
    /// first dab).
    pub fn finish_dabs(&mut self) -> Vec<Dab> {
        self.next_gpu_epoch();
        self.generator.finish(&mut self.dab_buf, &mut self.dual_buf);
        self.take_gpu_dabs()
    }

    fn take_gpu_dabs(&mut self) -> Vec<Dab> {
        let mut dabs = std::mem::take(&mut self.dab_buf);
        self.dual_buf.clear();
        let mut painted = Vec::with_capacity(dabs.len());
        for d in &dabs {
            let rect = self.ctx.dab_rect(d, false);
            if !admit(self.clip, &mut self.area_left, &mut self.refused, rect) {
                continue;
            }
            self.cov.bounds = self.cov.bounds.union(&rect);
            if let Some(gpu) = self.gpu.as_mut() {
                let epoch = gpu.epoch;
                for ty in rect.y0.div_euclid(COV_TILE)..=(rect.y1 - 1).div_euclid(COV_TILE) {
                    for tx in rect.x0.div_euclid(COV_TILE)..=(rect.x1 - 1).div_euclid(COV_TILE) {
                        // A touch makes whatever was fed before stale (`GpuTile::current`).
                        gpu.tiles.entry((tx, ty)).and_modify(|t| t.touched = epoch).or_insert(GpuTile { touched: epoch, requested: None, have: None });
                    }
                }
            }
            painted.push(*d);
        }
        self.dabs_done += dabs.len();
        if let Some(all) = self.all_dabs.as_mut() {
            all.extend_from_slice(&painted);
        }
        dabs.clear();
        self.dab_buf = dabs;
        painted
    }

    fn next_gpu_epoch(&mut self) {
        if let Some(g) = self.gpu.as_mut() {
            g.epoch += 1;
        }
    }

    /// Every coverage tile (keys `(x / COV_TILE, y / COV_TILE)`) a dab touched, sorted.
    pub fn touched_keys(&self) -> Vec<(i32, i32)> {
        let mut keys: Vec<_> = self.gpu.iter().flat_map(|g| g.tiles.keys().copied()).collect();
        keys.sort_unstable();
        keys
    }

    /// How many touched coverage tiles lack coverage that includes every dab that touched them.
    pub fn unfed_count(&self) -> usize {
        self.gpu.as_ref().map_or(0, |g| g.tiles.values().filter(|t| !t.current()).count())
    }

    /// The coverage tiles to read back now, and the epoch to give [`feed_coverage`]
    /// (Self::feed_coverage) with them: tiles whose coverage is not current, not already asked
    /// for since their last touch, and untouched by the last `calm` pushes (the stroke's head is
    /// still changing). The read-back must be recorded after the stamps of every dab pushed so
    /// far. The tiles count as asked for from here on.
    pub fn calm_keys(&mut self, calm: u64) -> (Vec<(i32, i32)>, u64) {
        let Some(g) = self.gpu.as_mut() else { return (Vec::new(), 0) };
        let epoch = g.epoch;
        let mut out = Vec::new();
        for (key, t) in g.tiles.iter_mut() {
            if !t.current() && t.requested.is_none_or(|r| r < t.touched) && t.touched.saturating_add(calm) <= epoch {
                t.requested = Some(epoch);
                out.push(*key);
            }
        }
        out.sort_unstable();
        (out, epoch)
    }

    /// Every coverage tile whose coverage is not current, and the epoch to feed them as of: what
    /// the end of the stroke (after [`finish_dabs`](Self::finish_dabs) and its stamps) reads back.
    /// They count as asked for.
    pub fn unfed_keys(&mut self) -> (Vec<(i32, i32)>, u64) {
        let Some(g) = self.gpu.as_mut() else { return (Vec::new(), 0) };
        let epoch = g.epoch;
        let mut out = Vec::new();
        for (key, t) in g.tiles.iter_mut() {
            if !t.current() {
                t.requested = Some(epoch);
                out.push(*key);
            }
        }
        out.sort_unstable();
        (out, epoch)
    }

    /// Put the GPU's coverage of tile `key` (`COV_TILE`² values, row-major) in the stroke, to be
    /// composited with the rest. `as_of` is the epoch the read-back was asked for at (from
    /// [`calm_keys`](Self::calm_keys) or [`unfed_keys`](Self::unfed_keys)): the values reflect
    /// the dabs up to it, so they count as the tile's coverage only if no later dab touched the
    /// tile; otherwise the tile stays unfed and is read again once it is calm. Coverage older than
    /// what the tile already holds is ignored.
    pub fn feed_coverage(&mut self, key: (i32, i32), values: &[f32], as_of: u64) {
        if values.len() != (COV_TILE * COV_TILE) as usize {
            return;
        }
        if let Some(t) = self.gpu.as_mut().and_then(|g| g.tiles.get_mut(&key)) {
            if t.have.is_some_and(|h| h > as_of) {
                return;
            }
            t.have = Some(as_of);
        }
        let mut tile = CovTile::new();
        tile.cov.copy_from_slice(values);
        self.cov.tiles.insert(tile_key(key), tile);
        self.cov.dirty.insert(key);
    }

    /// See [`DabGenerator::wants_time`].
    pub fn wants_time(&self) -> bool {
        self.generator.wants_time()
    }

    /// The string between the brush and the pointer while smoothing lags (see
    /// [`Smoother::string`](crate::dynamics::Smoother::string)).
    pub fn smoothing_string(&self) -> Option<([f64; 2], [f64; 2])> {
        self.generator.smoothing_string()
    }

    /// Feed input points (any chunking gives the same result).
    pub fn push(&mut self, pts: &[StrokePoint]) {
        self.generator.push(pts, &mut self.dab_buf, &mut self.dual_buf);
        self.raster_pending();
    }

    /// End of stroke (smoothing catch-up, a lone first point).
    pub fn finish(&mut self) {
        self.generator.finish(&mut self.dab_buf, &mut self.dual_buf);
        self.raster_pending();
    }

    /// The primary dabs finishing the stroke now would add, without finishing it: for live
    /// previews of sequential-dab tools, which run each dab themselves (see [`tail_preview`](Self::tail_preview)).
    pub fn tail_dabs(&self) -> Vec<Dab> {
        let mut generator = self.generator.clone();
        let (mut dabs, mut duals) = (Vec::new(), Vec::new());
        generator.finish(&mut dabs, &mut duals);
        dabs
    }

    /// The dabs finishing the stroke now would add, as [`finish_dabs`](Self::finish_dabs) would
    /// return them (the ones that reach the clip and fit the area budget), for a GPU to stamp as
    /// a preview on top of the settled coverage. Touches no tile and grows no bounds: the stroke
    /// is as it was.
    pub fn gpu_tail_dabs(&self) -> Vec<Dab> {
        let (mut left, mut refused) = (self.area_left, self.refused);
        let mut dabs = self.tail_dabs();
        dabs.retain(|d| admit(self.clip, &mut left, &mut refused, self.ctx.dab_rect(d, false)));
        dabs
    }

    /// What finishing the stroke now would add (the smoothing catch-up tail to the last point, or
    /// a lone first dab), for live previews: a renderer holding copies of the coverage tiles the
    /// tail touches with the tail rendered in, so its `composite` draws exactly those tiles as
    /// [`finish`](Self::finish) would leave them. `None` when finishing adds nothing.
    pub fn tail_preview(&self) -> Option<StrokeRenderer> {
        let mut generator = self.generator.clone();
        let (mut dabs, mut duals) = (Vec::new(), Vec::new());
        generator.finish(&mut dabs, &mut duals);
        if dabs.is_empty() && duals.is_empty() {
            return None;
        }
        let mut keys = HashSet::new();
        for r in dabs.iter().map(|d| self.ctx.dab_rect(d, false)).chain(duals.iter().map(|d| self.ctx.dab_rect(d, true))) {
            if r.is_empty() {
                continue;
            }
            for ty in r.y0.div_euclid(COV_TILE)..=(r.y1 - 1).div_euclid(COV_TILE) {
                for tx in r.x0.div_euclid(COV_TILE)..=(r.x1 - 1).div_euclid(COV_TILE) {
                    keys.insert((tx, ty));
                }
            }
        }
        let subset = |m: &CoverageMap| CoverageMap {
            tiles: keys.iter().filter_map(|k| m.tiles.get(&tile_key(*k)).map(|t| (tile_key(*k), t.clone()))).collect(),
            nc: m.nc,
            bounds: m.bounds,
            dirty: HashSet::new(),
        };
        let mut t = StrokeRenderer {
            ctx: self.ctx.clone(),
            generator,
            cov: subset(&self.cov),
            dual: self.dual.as_ref().map(subset),
            fmt: self.fmt,
            per_dab_color: self.per_dab_color,
            dabs_done: self.dabs_done,
            scratch: Vec::new(),
            depth_scratch: Vec::new(),
            dab_buf: dabs,
            dual_buf: duals,
            all_dabs: None,
            regions: RegionPool::default(),
            clip: self.clip,
            area_left: self.area_left,
            dual_area_left: self.dual_area_left,
            refused: self.refused,
            gpu: None,
        };
        t.raster_pending();
        // Tiles whose coverage the tail doesn't change still composite the same: redraw them all.
        t.cov.dirty.extend(t.cov.tiles.keys().copied().map(tile_coords));
        Some(t)
    }

    /// One step of a live preview that shows the stroke as finishing it now would (see
    /// [`tail_preview`](Self::tail_preview)): takes back the previous step's tail `old`, composites
    /// the tiles that changed, then the new tail. Returns the damage and the new tail's rectangle
    /// (the next step's `old`).
    ///
    /// A tile the tail redraws is composited once, by the tail: it starts from `pre` and covers
    /// at least what the stroke's own composite would write there. And `old` is copied back from
    /// `pre` only where no tile composite rewrites it anyway. Big brushes' tails span hundreds
    /// of tiles, so doing both twice cost as much as the rest of the frame.
    pub fn composite_live(&mut self, old: Rect, pre: &Surface, target: &mut Surface, selection: Option<&Surface>, lock_transparency: bool) -> (Rect, Rect) {
        let mut tail = self.tail_preview();
        let redrawn_by_tail: HashSet<u64> = tail.as_ref().map(|t| t.cov.tiles.keys().copied().collect()).unwrap_or_default();
        if !old.is_empty() {
            self.mark_dirty(old);
            let bounds = self.bounds();
            let tail_bounds = tail.as_ref().map_or(Rect::EMPTY, |t| t.bounds());
            let mut region = Vec::new();
            for ty in old.y0.div_euclid(COV_TILE)..=(old.y1 - 1).div_euclid(COV_TILE) {
                for tx in old.x0.div_euclid(COV_TILE)..=(old.x1 - 1).div_euclid(COV_TILE) {
                    let tile = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE);
                    let part = tile.intersect(&old);
                    let written = if redrawn_by_tail.contains(&tile_key((tx, ty))) {
                        tile.intersect(&tail_bounds)
                    } else if self.cov.tiles.contains_key(&tile_key((tx, ty))) {
                        tile.intersect(&bounds)
                    } else {
                        Rect::EMPTY
                    };
                    if part.is_empty() || written.contains_rect(&part) {
                        continue;
                    }
                    pre.read_region_into(part, &mut region);
                    target.write_region(part, &region);
                }
            }
        }
        self.forget_dirty_in(&redrawn_by_tail);
        let mut dmg = old.union(&self.composite(pre, target, selection, lock_transparency, false));
        let tail_rect = tail.as_mut().map_or(Rect::EMPTY, |t| t.composite(pre, target, selection, lock_transparency, false));
        dmg = dmg.union(&tail_rect);
        (dmg, tail_rect)
    }

    /// [`composite_live`](Self::composite_live) for a preview that shows the stroke as a masked
    /// layer: instead of blending paint into pixels, writes the stroke's strength into the
    /// single-channel `mask`, which starts as the "no stroke" value (0, or 1 with `invert`) and
    /// holds `min(coverage × opacity × selection, 1)` where the stroke paints (or 1 minus that
    /// with `invert`, for an eraser that scales the layer's own alpha). Only the tiles that
    /// changed, plus the smoothing tail, are written, so the cost does not depend on the layer's
    /// size or on the paint's blend. Takes back the previous tail `old`, as `composite_live` does,
    /// and returns the damage and the new tail's rectangle.
    ///
    /// The strength is what [`composite`](Self::composite) feeds its blend for a Normal-mode,
    /// non-Dissolve stroke, so painting the colour through this mask over the pre-stroke pixels
    /// gives that composite's pixels (up to the 8-bit dither).
    pub fn composite_live_mask(&mut self, old: Rect, selection: Option<&Surface>, mask: &mut Surface, invert: bool) -> (Rect, Rect) {
        let base = if invert { 1.0 } else { 0.0 };
        let mut tail = self.tail_preview();
        let redrawn_by_tail: HashSet<u64> = tail.as_ref().map(|t| t.cov.tiles.keys().copied().collect()).unwrap_or_default();
        if !old.is_empty() {
            self.mark_dirty(old);
            let bounds = self.bounds();
            let tail_bounds = tail.as_ref().map_or(Rect::EMPTY, |t| t.bounds());
            for ty in old.y0.div_euclid(COV_TILE)..=(old.y1 - 1).div_euclid(COV_TILE) {
                for tx in old.x0.div_euclid(COV_TILE)..=(old.x1 - 1).div_euclid(COV_TILE) {
                    let tile = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE);
                    let part = tile.intersect(&old);
                    let written = if redrawn_by_tail.contains(&tile_key((tx, ty))) {
                        tile.intersect(&tail_bounds)
                    } else if self.cov.tiles.contains_key(&tile_key((tx, ty))) {
                        tile.intersect(&bounds)
                    } else {
                        Rect::EMPTY
                    };
                    if part.is_empty() || written.contains_rect(&part) {
                        continue;
                    }
                    mask.fill_rect(part, &[base]);
                }
            }
        }
        self.forget_dirty_in(&redrawn_by_tail);
        let mut dmg = old.union(&self.composite_mask(selection, mask, invert, false));
        let tail_rect = tail.as_mut().map_or(Rect::EMPTY, |t| t.composite_mask(selection, mask, invert, false));
        dmg = dmg.union(&tail_rect);
        (dmg, tail_rect)
    }

    /// Mark the coverage tiles over `r` for the next `composite` (e.g. to redraw over a preview).
    pub fn mark_dirty(&mut self, r: Rect) {
        if r.is_empty() {
            return;
        }
        for ty in r.y0.div_euclid(COV_TILE)..=(r.y1 - 1).div_euclid(COV_TILE) {
            for tx in r.x0.div_euclid(COV_TILE)..=(r.x1 - 1).div_euclid(COV_TILE) {
                if self.cov.tiles.contains_key(&tile_key((tx, ty))) {
                    self.cov.dirty.insert((tx, ty));
                }
            }
        }
    }

    /// The coverage tiles touched since the last call (or `composite`), as one rectangle clipped to
    /// the stroke bounds, and forget them: what a live preview that composites its own paint has
    /// to redraw.
    pub fn take_dirty_rect(&mut self) -> Rect {
        let r = self
            .take_dirty_keys()
            .into_iter()
            .fold(Rect::EMPTY, |acc, (tx, ty)| acc.union(&Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE)));
        r.intersect(&self.bounds())
    }

    /// Final coverage over `r`, one value per pixel in rows (as [`dense_coverage`](Self::dense_coverage)
    /// over its bounds).
    pub fn coverage_in(&self, r: Rect) -> Vec<f32> {
        (r.y0..r.y1).flat_map(|y| (r.x0..r.x1).map(move |x| (x, y))).map(|(x, y)| self.coverage_at(x, y)).collect()
    }

    /// Final stroke coverage at a pixel (stroke-level masks applied, before opacity/selection).
    pub fn coverage_at(&self, x: i32, y: i32) -> f32 {
        let c = self.cov.get(x, y);
        if c <= 0.0 {
            return 0.0;
        }
        self.ctx.stroke_mask_wet(c, self.cov.depth(x, y), self.dual.as_ref().map(|d| d.get(x, y)), x, y)
    }

    /// Whether any coverage tile overlaps `r`: outside them [`coverage_at`](Self::coverage_at) is
    /// 0, so a caller scanning a big area can skip it.
    pub fn touches(&self, r: Rect) -> bool {
        if r.is_empty() {
            return false;
        }
        let (t0x, t0y) = (r.x0.div_euclid(COV_TILE), r.y0.div_euclid(COV_TILE));
        let (t1x, t1y) = ((r.x1 - 1).div_euclid(COV_TILE), (r.y1 - 1).div_euclid(COV_TILE));
        let span = (i64::from(t1x) - i64::from(t0x) + 1).saturating_mul(i64::from(t1y) - i64::from(t0y) + 1);
        if span > self.cov.tiles.len() as i64 {
            return self.cov.tiles.keys().copied().map(tile_coords).any(|(tx, ty)| (t0x..=t1x).contains(&tx) && (t0y..=t1y).contains(&ty));
        }
        (t0y..=t1y).any(|ty| (t0x..=t1x).any(|tx| self.cov.tiles.contains_key(&tile_key((tx, ty)))))
    }

    /// Dense final coverage over the stroke bounds.
    pub fn dense_coverage(&self) -> (Rect, Vec<f32>) {
        let b = self.bounds();
        let w = b.width() as usize;
        let mut out = vec![0.0f32; w * b.height() as usize];
        for (&key, t) in &self.cov.tiles {
            let (tx, ty) = tile_coords(key);
            let tr = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE).intersect(&b);
            for y in tr.y0..tr.y1 {
                for x in tr.x0..tr.x1 {
                    let ti = ((y - ty * COV_TILE) * COV_TILE + (x - tx * COV_TILE)) as usize;
                    let c = t.cov[ti];
                    if c > 0.0 {
                        out[(y - b.y0) as usize * w + (x - b.x0) as usize] =
                            self.ctx.stroke_mask_wet(c, t.depth.get(ti).copied(), self.dual.as_ref().map(|d| d.get(x, y)), x, y);
                    }
                }
            }
        }
        (b, out)
    }

    /// Composite the stroke buffer onto `target`, reading original pixels from `pre` (the
    /// pre-stroke surface; pass a clone of the target taken before the first `push`). With
    /// `all = false` only tiles touched since the last composite are processed (interactive use).
    /// Returns the damaged rectangle.
    pub fn composite(&mut self, pre: &Surface, target: &mut Surface, selection: Option<&Surface>, lock_transparency: bool, all: bool) -> Rect {
        let keys: Vec<(i32, i32)> = if all {
            self.cov.dirty.clear();
            if let Some(d) = self.dual.as_mut() {
                d.dirty.clear();
            }
            let mut k: Vec<_> = self.cov.tiles.keys().copied().map(tile_coords).collect();
            k.sort_unstable();
            k
        } else {
            self.take_dirty_keys()
        };
        let dmg = self.composite_keys(&keys, pre, target, selection, lock_transparency);
        if all { self.bounds() } else { dmg }
    }

    /// Composite the coverage tiles over `keys` onto `target`, each one from the pre-stroke
    /// `pre` with its coverage as it is now: a tile's pixels depend on nothing but its own
    /// coverage, so the tiles can be composited in any order, and again, to the same pixels.
    /// Returns the damaged rectangle.
    fn composite_keys(&mut self, keys: &[(i32, i32)], pre: &Surface, target: &mut Surface, selection: Option<&Surface>, lock_transparency: bool) -> Rect {
        let paint = self.tile_paint(pre, target.format(), selection, lock_transparency);
        let mut dmg = Rect::EMPTY;
        // Each tile composites into a buffer of its own (a large stroke's tiles in parallel, to
        // the same pixels); the writes to the target go one by one, in order. Batches keep the
        // pending buffers few, and the pool keeps them from one composite to the next.
        const BATCH: usize = 256;
        let mut pool = std::mem::take(&mut self.regions.0);
        // The document's CMYK profile is active per thread: the workers enter the caller's, or a
        // blend mode other than Normal would convert their tiles through the built-in coated CMYK.
        let cmyk = photocraft_color::convert::active_cmyk_space();
        for batch in keys.chunks(BATCH) {
            let mut items: Vec<((i32, i32), Rect, Vec<f32>)> = batch.iter().map(|&key| (key, Rect::EMPTY, pool.pop().unwrap_or_default())).collect();
            for_each_item(&mut items, batch.len() * (COV_TILE * COV_TILE) as usize, |item| {
                photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || self.composite_tile(&paint, item))
            });
            for (_, tr, region) in items {
                if !tr.is_empty() {
                    target.write_region(tr, &region);
                    dmg = dmg.union(&tr);
                }
                pool.push(region);
            }
        }
        self.regions.0 = pool;
        dmg
    }

    /// What every tile of one composite shares.
    fn tile_paint<'a>(&self, pre: &'a Surface, fmt: PixelFormat, selection: Option<&'a Surface>, lock_transparency: bool) -> TilePaint<'a> {
        let b = &self.ctx.brush;
        let mut src = [0.0f32; 8];
        from_rgba_into(&fmt, b.color, &mut src);
        // A colour picked as CMYK paints its inks as they are in a CMYK target (#4344).
        if let (ColorMode::Cmyk, Some((rgb, inks))) = (fmt.mode, b.color_cmyk)
            && rgb == [b.color[0], b.color[1], b.color[2]]
        {
            src[..4].copy_from_slice(&inks);
        }
        let a_idx = alpha_index(&fmt);
        if let Some(a) = a_idx {
            src[a] = b.color[3];
        }
        TilePaint {
            pre,
            selection,
            lock_transparency,
            bounds: self.bounds(),
            fmt,
            n: fmt.channels(),
            a_idx,
            nc: fmt.mode.color_channels(),
            opacity: b.opacity.clamp(0.0, 1.0),
            src,
            // 8-bit targets: the pixels the stroke changes are dithered as they are quantised, so
            // soft, low-flow strokes don't band (see `dither8`). Aliased strokes (the Pencil, the
            // Eraser's Pencil and Block modes) paint every pixel by the same amount, so they have no
            // gradient to band and are not dithered: a Pencil line at partial opacity is one flat
            // colour, as in the reference editor, not grain that a tolerance-0 Magic Wand or Paint
            // Bucket trips on.
            dither: fmt.sample == SampleType::U8 && !b.aliased,
        }
    }

    /// Composite one coverage tile into `region` (read from `pre`), and note in `done` the
    /// rectangle it covers; nothing when the stroke has no tile there.
    fn composite_tile(&self, paint: &TilePaint<'_>, (key, done, region): &mut ((i32, i32), Rect, Vec<f32>)) {
        let TilePaint { pre, selection, lock_transparency, bounds, fmt, n, a_idx, nc, opacity, src, dither } = *paint;
        let b = &self.ctx.brush;
        let (tx, ty) = *key;
        let Some(tile) = self.cov.tiles.get(&tile_key((tx, ty))) else { return };
        let tr = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE).intersect(&bounds);
        if tr.is_empty() {
            return;
        }
        pre.read_region_into(tr, region);
        let sel = selection.map(|s| (s.channels(), s.read_region(tr)));
        // The Dual Brush's coverage lies on the same tile grid: one lookup per tile, not
        // one per pixel (`CoverageMap::get` reads 0 where it has no tile).
        let dual = self.dual.as_ref().map(|d| d.tiles.get(&tile_key((tx, ty))));
        // Per-dab colour rewrites the source per pixel, so each tile works on its own copy
        // that starts from the brush colour. (Before the tiles ran in parallel, one `src`
        // carried over from tile to tile; a tile without per-dab colour then painted with
        // whatever colour the previous tile's last pixel had left in it. Such a tile only
        // occurs when the stroke has no per-dab colour at all, and then `src` is never
        // rewritten, so the pixels are the same either way; the copy per tile is the
        // intended reading.)
        let mut src = src;
        let w = tr.width() as usize;
        for y in tr.y0..tr.y1 {
            for x in tr.x0..tr.x1 {
                let ti = ((y - ty * COV_TILE) * COV_TILE + (x - tx * COV_TILE)) as usize;
                let c = tile.cov[ti];
                if c <= 0.0 {
                    continue;
                }
                let i = (y - tr.y0) as usize * w + (x - tr.x0) as usize;
                let m = self.ctx.stroke_mask_wet(c, tile.depth.get(ti).copied(), dual.map(|t| t.map_or(0.0, |t| t.cov[ti])), x, y);
                let s = sel.as_ref().map_or(1.0, |(sc, v)| v[i * sc]);
                let mut k = (m * opacity * s).min(1.0);
                if k <= 0.0 {
                    continue;
                }
                if b.mode == BlendMode::Dissolve {
                    k = if hash2(x, y, b.seed) < k { 1.0 } else { 0.0 };
                    if k == 0.0 {
                        continue;
                    }
                }
                let px = &mut region[i * n..(i + 1) * n];
                if b.erase {
                    if let (Some(a), false) = (a_idx, lock_transparency) {
                        px[a] *= 1.0 - k;
                    }
                    if dither {
                        dither8(px, x, y);
                    }
                    continue;
                }
                if lock_transparency && a_idx.is_some_and(|a| px[a] <= 0.0) {
                    continue;
                }
                if self.per_dab_color && !tile.col.is_empty() {
                    let p = &tile.col[ti * nc..(ti + 1) * nc];
                    for ch in 0..nc {
                        src[ch] = p[ch] / c;
                    }
                }
                if b.behind {
                    let Some(a) = a_idx else { continue };
                    let da = px[a];
                    if lock_transparency || da >= 1.0 {
                        continue;
                    }
                    let underneath = src[a] * k * (1.0 - da);
                    let alpha = da + underneath;
                    if alpha > 0.0 {
                        for channel in 0..a {
                            px[channel] = (px[channel] * da + src[channel] * underneath) / alpha;
                        }
                        px[a] = alpha;
                    }
                } else if matches!(b.mode, BlendMode::Normal | BlendMode::Dissolve) {
                    over_native(&fmt, px, &src[..n], k, lock_transparency);
                } else {
                    let d = to_rgba(&fmt, px);
                    let sr = to_rgba(&fmt, &src[..n]);
                    let o = if lock_transparency {
                        photocraft_color::blend::composite_atop(b.mode, d, sr, k)
                    } else {
                        photocraft_color::blend::composite(b.mode, d, sr, k)
                    };
                    let mut enc = [0.0f32; 8];
                    from_rgba_into(&fmt, o, &mut enc);
                    px.copy_from_slice(&enc[..n]);
                }
                if dither {
                    dither8(px, x, y);
                }
            }
        }
        *done = tr;
    }

    /// The per-pixel strength [`composite`](Self::composite) would blend with (before Dissolve),
    /// written over the tiles it processes into the single-channel `mask` (see
    /// [`composite_live_mask`](Self::composite_live_mask)); pixels the stroke does not reach in
    /// those tiles get the "no stroke" value. Returns the damaged rectangle.
    fn composite_mask(&mut self, selection: Option<&Surface>, mask: &mut Surface, invert: bool, all: bool) -> Rect {
        let keys: Vec<(i32, i32)> = if all {
            self.cov.dirty.clear();
            if let Some(d) = self.dual.as_mut() {
                d.dirty.clear();
            }
            let mut k: Vec<_> = self.cov.tiles.keys().copied().map(tile_coords).collect();
            k.sort_unstable();
            k
        } else {
            self.take_dirty_keys()
        };
        let bounds = self.bounds();
        let opacity = self.ctx.brush.opacity.clamp(0.0, 1.0);
        let base = if invert { 1.0 } else { 0.0 };
        let mut dmg = Rect::EMPTY;
        const BATCH: usize = 256;
        let mut pool = std::mem::take(&mut self.regions.0);
        for batch in keys.chunks(BATCH) {
            let mut items: Vec<((i32, i32), Rect, Vec<f32>)> = batch.iter().map(|&key| (key, Rect::EMPTY, pool.pop().unwrap_or_default())).collect();
            let strength_tile = |(key, done, region): &mut ((i32, i32), Rect, Vec<f32>)| {
                let (tx, ty) = *key;
                let Some(tile) = self.cov.tiles.get(&tile_key((tx, ty))) else { return };
                let tr = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE).intersect(&bounds);
                if tr.is_empty() {
                    return;
                }
                let sel = selection.map(|s| (s.channels(), s.read_region(tr)));
                let dual = self.dual.as_ref().map(|d| d.tiles.get(&tile_key((tx, ty))));
                let w = tr.width() as usize;
                region.clear();
                region.resize(w * tr.height() as usize, base);
                for y in tr.y0..tr.y1 {
                    for x in tr.x0..tr.x1 {
                        let ti = ((y - ty * COV_TILE) * COV_TILE + (x - tx * COV_TILE)) as usize;
                        let c = tile.cov[ti];
                        if c <= 0.0 {
                            continue;
                        }
                        let i = (y - tr.y0) as usize * w + (x - tr.x0) as usize;
                        let m = self.ctx.stroke_mask_wet(c, tile.depth.get(ti).copied(), dual.map(|t| t.map_or(0.0, |t| t.cov[ti])), x, y);
                        let s = sel.as_ref().map_or(1.0, |(sc, v)| v[i * sc]);
                        let k = (m * opacity * s).min(1.0);
                        region[i] = if invert { 1.0 - k } else { k };
                    }
                }
                *done = tr;
            };
            for_each_item(&mut items, batch.len() * (COV_TILE * COV_TILE) as usize, strength_tile);
            for (_, tr, region) in items {
                if !tr.is_empty() {
                    mask.write_region(tr, &region);
                    dmg = dmg.union(&tr);
                }
                pool.push(region);
            }
        }
        self.regions.0 = pool;
        if all { bounds } else { dmg }
    }
}

/// Render a whole stroke onto `target` (one-shot). Returns the damaged rectangle.
pub fn render_stroke(
    target: &mut Surface,
    brush: &BrushSettings,
    points: &[StrokePoint],
    selection: Option<&Surface>,
    lock_transparency: bool,
    zoom: f32,
) -> Rect {
    render_stroke_clipped(target, brush, points, selection, lock_transparency, zoom, None)
}

/// [`render_stroke`] that only rasterizes dabs reaching `clip` (see [`StrokeRenderer::with_clip`]).
pub fn render_stroke_clipped(
    target: &mut Surface,
    brush: &BrushSettings,
    points: &[StrokePoint],
    selection: Option<&Surface>,
    lock_transparency: bool,
    zoom: f32,
    clip: Option<Rect>,
) -> Rect {
    if points.is_empty() {
        return Rect::EMPTY;
    }
    let pre = target.clone();
    let mut r = StrokeRenderer::new(brush, Some(target.format()), zoom);
    if let Some(c) = clip {
        r = r.with_clip(c);
    }
    r.push(points);
    r.finish();
    r.composite(&pre, target, selection, lock_transparency, true)
}

// With zero angle, the transform only changes signs. For circles, any rotation preserves
// radial distance. Both cases can omit the transform (projection is excluded by the caller).
#[inline(never)]
fn rasterize_round(d: &Dab, rect: Rect, out: &mut [f32], profile: TipProfile, aliased: bool) {
    let (cx, cy) = if aliased { grid_center(d.center.x, d.center.y, 2.0 * d.radius) } else { (d.center.x as f32, d.center.y as f32) };
    let ro = d.roundness.max(0.5 / d.radius).min(1.0);
    let rm = (d.radius * ro).max(0.5);
    let w = rect.width() as usize;
    if w == 0 {
        return;
    }
    let reach = if aliased { rm } else { profile.reach().max(rm) };
    let tip = RoundTip { cx, cy, ro, rm, reach2: (reach + 0.5) * (reach + 0.5), profile, alpha: d.alpha, aliased, x0: rect.x0, y0: rect.y0 };
    // Rows are independent: a large tip's rows run in parallel, to the same values. The serial
    // path stays a plain loop over an inlined row: the same code as before the threads (a closure
    // passed to a helper cost a small tip half its rasterization time).
    #[cfg(not(target_arch = "wasm32"))]
    if parallel(out.len()) {
        use rayon::prelude::*;
        out.par_chunks_exact_mut(w).enumerate().for_each(|(yy, row)| tip.row(yy, row));
        return;
    }
    for (yy, row) in out.chunks_exact_mut(w).enumerate() {
        tip.row(yy, row);
    }
}

/// A round tip's coverage, computed row by row (see [`rasterize_round`]).
#[derive(Clone, Copy)]
struct RoundTip {
    cx: f32,
    cy: f32,
    ro: f32,
    rm: f32,
    reach2: f32,
    profile: TipProfile,
    alpha: f32,
    aliased: bool,
    x0: i32,
    y0: i32,
}

impl RoundTip {
    /// Row `yy` of the tip's rectangle into `row`.
    #[inline(always)]
    fn row(self, yy: usize, row: &mut [f32]) {
        let dy = (self.y0 + yy as i32) as f32 + 0.5 - self.cy;
        if self.aliased {
            for (xx, dst) in row.iter_mut().enumerate() {
                let dx = (self.x0 + xx as i32) as f32 + 0.5 - self.cx;
                let d2 = (dx * self.ro).powi(2) + dy * dy;
                *dst = if d2 < self.reach2 && d2.sqrt() <= self.rm { self.alpha } else { 0.0 };
            }
        } else {
            for (xx, dst) in row.iter_mut().enumerate() {
                let dx = (self.x0 + xx as i32) as f32 + 0.5 - self.cx;
                let d2 = (dx * self.ro).powi(2) + dy * dy;
                let val = if d2 >= self.reach2 { 0.0 } else { self.profile.falloff(d2.sqrt()) };
                *dst = if val <= 0.0 { 0.0 } else { val * self.alpha };
            }
        }
    }
}

/// The general rasterizer's per-dab state, one row at a time (see [`BrushContext::rasterize_into`]).
#[derive(Clone, Copy)]
struct GeneralTip<'a> {
    ctx: &'a BrushContext,
    d: &'a Dab,
    mips: Option<&'a Mips>,
    x0: i32,
    y0: i32,
    aliased: bool,
    small: bool,
    noise: bool,
    tex_tip: bool,
    wet: bool,
    cx: f32,
    cy: f32,
    sn: f32,
    cs: f32,
    fx: f32,
    fy: f32,
    proj: Option<(f32, f32, f32)>,
    r: f32,
    ro: f32,
    rm: f32,
    profile: TipProfile,
    reach2: f32,
    small_reach2: f32,
    level: usize,
    inv_scale: f32,
    tw: f32,
    th: f32,
    /// Tests: scan every pixel of the row (read on the calling thread, see [`FULL_SCAN`]).
    full_scan: bool,
}

#[cfg(test)]
fn full_scan() -> bool {
    FULL_SCAN.with(std::cell::Cell::get)
}
#[cfg(not(test))]
fn full_scan() -> bool {
    false
}

impl GeneralTip<'_> {
    /// The pixels `first..end` of a row `w` wide (at `dy` from the centre) that a sampled tip can
    /// cover. The tip covers only part of its dab's square (the square fits any rotation), and
    /// pixel to tip is affine, so they are one run, solved from two points of the row. The run is
    /// solved for a tip grown by `SLACK` texels and two more pixels each side (rounding, at any
    /// angle), and every pixel in it still takes the exact per-pixel test in [`row`](Self::row).
    #[inline(always)]
    fn sampled_run(self, dy: f32, w: usize) -> (usize, usize) {
        const SLACK: f64 = 0.05;
        if self.full_scan || self.mips.is_none() || (self.aliased && self.ctx.brush.square) {
            return (0, w);
        }
        let at = |dx: f32| {
            let (u, v) = self.to_tip(dx, dy);
            (f64::from(u * self.inv_scale + self.tw / 2.0), f64::from(-(v / self.ro) * self.inv_scale + self.th / 2.0))
        };
        let ((p0, q0), (p1, q1)) = (at(0.0), at(1.0));
        let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
        let (min, maxs) = (-1.0 - SLACK, [f64::from(self.tw) + 1.0 + SLACK, f64::from(self.th) + 1.0 + SLACK]);
        for ((a, slope), max) in [(p0, p1 - p0), (q0, q1 - q0)].into_iter().zip(maxs) {
            if !(a.is_finite() && slope.is_finite()) {
                return (0, w);
            }
            if slope == 0.0 {
                if a < min || a > max {
                    return (0, 0);
                }
            } else {
                let (t0, t1) = ((min - a) / slope, (max - a) / slope);
                lo = lo.max(t0.min(t1));
                hi = hi.min(t0.max(t1));
            }
        }
        if lo > hi {
            return (0, 0);
        }
        // dx = x + 0.5 − cx with x = x0 + xx.
        let off = f64::from(self.cx) - 0.5 - f64::from(self.x0);
        let first = (lo + off).floor() - 2.0;
        let end = (hi + off).ceil() + 3.0;
        (first.clamp(0.0, w as f64) as usize, end.clamp(0.0, w as f64) as usize)
    }

    /// A pixel offset from the dab centre in tip space: to y-up, project, rotate by -angle, flip.
    #[inline(always)]
    fn to_tip(self, dx: f32, dy: f32) -> (f32, f32) {
        let (mut ux, mut uy) = (dx, -dy);
        if let Some((ax, ay, k)) = self.proj {
            let t = (ux * ax + uy * ay) * k;
            ux += t * ax;
            uy += t * ay;
        }
        ((ux * self.cs + uy * self.sn) * self.fx, (-ux * self.sn + uy * self.cs) * self.fy)
    }

    /// Row `yy` of the dab's rectangle into `row` (and its depth into `depth_row`).
    #[inline(always)]
    fn row(self, yy: usize, row: &mut [f32], mut depth_row: Option<&mut [f32]>) {
        let Self {
            ctx, d, mips, x0, y0, aliased, small, noise, tex_tip, wet, cx, cy, r, ro, rm, profile, reach2, small_reach2, level, inv_scale, tw, th, ..
        } = self;
        let b = &ctx.brush;
        let y = y0 + yy as i32;
        let dy = y as f32 + 0.5 - cy;
        let (first, end) = self.sampled_run(dy, row.len());
        for (xx, dst) in row.iter_mut().enumerate().take(end).skip(first) {
            let x = x0 + xx as i32;
            let dx = x as f32 + 0.5 - cx;
            let (u, v) = self.to_tip(dx, dy);
            let (mut val, rn) = match mips {
                // Block: the whole-pixel square, hard (the Eraser's Block mode).
                _ if aliased && b.square => {
                    if dx.abs() >= r || dy.abs() >= r {
                        continue;
                    }
                    (1.0, 0.0)
                }
                None if small => {
                    let d2 = (u * ro).powi(2) + v * v;
                    if d2 >= small_reach2 {
                        continue;
                    }
                    let mut sum = 0.0;
                    for sy in SUBPIXEL {
                        for sx in SUBPIXEL {
                            let (su, sv) = self.to_tip(dx + sx, dy + sy);
                            let sd = ((su * ro).powi(2) + sv * sv).sqrt();
                            // Each sample takes the tip's own edge, so the covered area
                            // changes smoothly with the dab's position.
                            sum += profile.falloff(sd);
                        }
                    }
                    (sum / (SUBPIXEL.len() * SUBPIXEL.len()) as f32, d2.sqrt() / rm)
                }
                None => {
                    let d2 = (u * ro).powi(2) + v * v;
                    if d2 >= reach2 {
                        continue;
                    }
                    let dd = d2.sqrt();
                    let val = if aliased { if dd <= rm { 1.0 } else { 0.0 } } else { profile.coverage(dd) };
                    (val, dd / rm)
                }
                Some(m) => {
                    let (px, py) = (u * inv_scale + tw / 2.0, -(v / ro) * inv_scale + th / 2.0);
                    if px < -1.0 || py < -1.0 || px > tw + 1.0 || py > th + 1.0 {
                        continue;
                    }
                    let s = m.sample_clamped(level, px / tw, py / th);
                    let val = if aliased { if s >= 0.5 { 1.0 } else { 0.0 } } else { s };
                    (val, 1.0 - s)
                }
            };
            if val <= 0.0 {
                continue;
            }
            if noise && val < 1.0 {
                let n = hash2(x, y, NOISE_SALT ^ b.seed);
                let hard = if n < val { 1.0 } else { 0.0 };
                // A light unbiased grain, rather than near-binary dither. Solid pixels skip this.
                val += (hard - val) * 0.15;
            }
            if tex_tip {
                val = texture_combine_for_tip(b.texture.mode, val, ctx.texture_at(x, y), d.depth, mips.is_some() || aliased || b.hardness >= 1.0);
            }
            if wet {
                val *= wet_factor(rn);
            }
            if let Some(slot) = depth_row.as_deref_mut().and_then(|dp| dp.get_mut(xx)) {
                *slot = (1.0 - rn).clamp(0.0, 1.0);
            }
            *dst = val * d.alpha;
        }
    }
}

#[cfg(test)]
mod reference;

#[cfg(test)]
mod coverage_tests;

#[cfg(test)]
mod budget_tests;

#[cfg(test)]
mod mask_tests;

#[cfg(test)]
#[path = "mip_cache_render_tests.rs"]
mod mip_cache_tests;
