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

use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType, blend};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba_into, to_rgba};

use crate::brush::{BrushSettings, MaskMode, Pattern, TipShape};
use crate::dynamics::{DabGenerator, grid_cell, pencil_pressure_floor_applies, pencil_pressure_minimum};
use crate::reduced_tip::ReducedTip;
use crate::retouch::{Footprint, alpha_index, over_native};
use crate::rng::hash2;
use crate::tile::{Mips, PatternImage};
use crate::{Dab, StrokePoint, TipProfile};

mod pencil_rim;
#[cfg(not(target_arch = "wasm32"))]
mod round_batches;

use pencil_rim::{RimBand, RimDepth, measured_rim};

/// Salt of the 8-bit dither's per-pixel noise.
const DITHER_SALT: u64 = 0x0000_6469_7468_6572;

/// Before a stroke's result is quantised to 8 bits, offset every channel of the pixel by the same
/// deterministic noise of under half a level, so fractional values round up or down in proportion
/// (a soft, low-flow stroke's fine gradient survives as grain instead of bands). A value already on
/// an 8-bit level still rounds back to itself. The noise depends on the pixel's position and the
/// stroke's `seed`, so the live preview, the commit and a replay all agree, while each stroke
/// rounds differently: with one pattern for every stroke, overlapping soft strokes rounded the
/// same pixels up every time and built up a fixed grain (#9156).
#[inline]
fn dither8(px: &mut [f32], x: i32, y: i32, seed: u64) {
    let d = (hash2(x, y, DITHER_SALT ^ seed) - 0.5) / 255.0;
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

/// Whether writing `pixels` back to a surface is worth the thread pool (never on the web).
fn parallel_write(pixels: usize) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return parallel(pixels);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = pixels;
        false
    }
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

/// Whether a computed, anti-aliased tip is one pixel wide. Measured in the reference (#31954): at
/// any hardness such a dab is a 1 x 1 px square, shared out by area over the pixels it overlaps,
/// so on a pixel's centre it fills that pixel and leaves the others alone. The set size decides,
/// not the dab's: larger tips that pressure or a control thins out keep their round tip, and so
/// do Brush Projection and a tip that Tilt Scale stretches (not measured; the callers check the
/// stretch, which is the dab's own).
pub(crate) fn one_pixel_tip(b: &BrushSettings) -> bool {
    let projected = b.shape_dynamics.enabled && b.shape_dynamics.brush_projection;
    b.size <= 1.0 && !b.aliased && !projected && matches!(&*b.tip, TipShape::Round)
}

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

/// An enlarged thin ellipse can have an even major diameter but an odd minor one. Snap each
/// rotated extent independently so the old circular anchoring cannot leave every pixel outside.
/// A tip foreshortened by Brush Projection retains its existing center: these extents do not include it.
/// A tip stretched in height ([`Dab::height`]) snaps each of its own extents too.
fn aliased_dab_center(d: &Dab, enlarged: bool, sampled: bool) -> (f32, f32) {
    let height_factor = d.height_factor();
    let round = height_factor == 1.0 && (!enlarged || d.roundness >= 1.0);
    if round || d.radius <= 0.0 || d.proj_scale < 0.999 {
        return grid_center(d.center.x, d.center.y, 2.0 * d.radius);
    }
    let ro = if height_factor == 1.0 { d.roundness.max(0.5 / d.radius).min(1.0) } else { dab_axes(d, true, sampled).0 };
    let (sn, cs) = d.angle.sin_cos();
    let width = 2.0 * d.radius * cs.hypot(ro * sn);
    let height = 2.0 * d.radius * sn.hypot(ro * cs);
    (grid_center(d.center.x, d.center.y, width).0, grid_center(d.center.x, d.center.y, height).1)
}

/// The measured F32 shrink must not remove a qualifying low-pressure minimum at or just
/// above the floor. Half/full pressure retains the existing measured float-tip behavior.
fn float_radius_with_pencil_minimum(b: &BrushSettings, d: &Dab) -> Option<f32> {
    let adjusted = float_aliased_radius(d.radius)?;
    let loses_minimum = d.pressure < 0.5 && pencil_pressure_minimum(b).is_some_and(|minimum| d.radius >= minimum * 0.5 && adjusted < minimum * 0.5);
    (!loses_minimum).then_some(adjusted)
}

/// The whole-pixel square `[x0, y0, x1, y1]` an aliased dab of `diameter` pixels at (`x`, `y`)
/// can touch (see [`grid_center`]): the Pencil's cursor.
pub fn grid_square(x: f64, y: f64, diameter: f32) -> [f64; 4] {
    let n = if diameter.is_finite() { f64::from(diameter.round().clamp(1.0, 100_000.0)) } else { 1.0 };
    let (cx, cy) = grid_center(x, y, n as f32);
    let h = n / 2.0;
    [f64::from(cx) - h, f64::from(cy) - h, f64::from(cx) + h, f64::from(cy) + h]
}

/// The Eraser's Block edge at 33.33 % zoom as the reference measures it: 47 document pixels, not 16 / zoom = 48 (#21054).
/// The fraction, too small to change a pixel, marks the measured case: [`block_square`] places this edge in its own way,
/// and an ordinary edge of 47 pixels must not match it.
pub const BLOCK_EDGE_AT_ONE_THIRD: f32 = 47.0 + 1.0 / 1024.0;

/// The Eraser's Block edge at 66.67 % zoom: half a pixel under 16 / zoom = 24, so that rounding each edge gives 23 or 24
/// pixels by the pointer's sub-pixel position, as the reference measures (#21054).
pub const BLOCK_EDGE_AT_TWO_THIRDS: f32 = 23.5;

/// The smallest Block edge, in document pixels, that is rendered: 16 screen pixels at 25,600 %. It bounds the work
/// for an absurd zoom.
pub const MIN_BLOCK_EDGE: f32 = 1.0 / 16.0;

/// The whole-pixel square `[x0, y0, x1, y1]` the Eraser's Block covers with the pointer at
/// (`x`, `y`), for a block `edge` of 16 screen pixels in document pixels (`16 / zoom`, not
/// rounded): the 16 screen pixels from 7 before the pointer's to 8 after it, so its edges lie
/// `7 / 16` of the edge before the pointer and `9 / 16` after it, each rounded to the nearest
/// pixel edge on its own (#17667). Its width then follows the pointer's sub-pixel position where
/// `edge` is not whole (5 or 6 pixels at 300 %). An `edge` of a pixel or more covers at least one pixel; a smaller one
/// (above 1600 %) covers one only where its two edges round apart, else the span is empty (#28498).
///
/// [`BLOCK_EDGE_AT_ONE_THIRD`] has its own measured place: 23 pixels on each side of the pixel under the middle of
/// the pointer's screen pixel, which is 1.5 document pixels after (`x`, `y`) (#21054).
pub fn block_square(x: f64, y: f64, edge: f32) -> [f64; 4] {
    let e = if edge.is_finite() { f64::from(edge).clamp(0.0, 100_000.0) } else { 1.0 };
    let least = if e < 1.0 { 0.0 } else { 1.0 };
    let (before, after) = if edge == BLOCK_EDGE_AT_ONE_THIRD { (22.0, 25.0) } else { (e * 7.0 / 16.0, e * 9.0 / 16.0) };
    let span = |v: f64| {
        let lo = grid_cell(v - before, 0.0);
        (lo, grid_cell(v + after, 0.0).max(lo + least))
    };
    let ((x0, x1), (y0, y1)) = (span(x), span(y));
    [x0, y0, x1, y1]
}

/// The tip sizes (diameters) the reference's 32-bit aliased round tip was measured at (#17560).
const FLOAT_ALIASED_MEASURED: [f32; 8] = [1.0, 2.0, 3.0, 4.0, 9.0, 13.0, 21.0, 50.0];

/// The radius of the aliased (Pencil) round tip of `radius` in a 32-bit RGB or Grayscale
/// document: two and a half pixels less, never below 0. A pixel is painted when its centre lies
/// within it of the dab's [`grid_center`], so sizes 2 and 4 paint nothing, 1 and 3 one pixel,
/// 9 a 5 px disc and 50 a 44 px one, as the reference measures (#17560). Only the measured sizes
/// get it: any other size returns `None` and keeps the 8 and 16-bit radius.
pub fn float_aliased_radius(radius: f32) -> Option<f32> {
    let measured = radius.is_finite() && FLOAT_ALIASED_MEASURED.iter().any(|s| (2.0 * radius - s).abs() < 1e-3);
    measured.then(|| (radius - 2.5).max(0.0))
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Apply Wet Edges. `measured` brushes ([`BrushContext::wet_hardness`]) follow a tone curve on the dry coverage
/// (#17439): one and a half times the paint up to half coverage, then easing down to 59 % where the tip covers
/// fully. The dark rim is where the coverage passes one half, so size and hardness shape it through the dry
/// stroke alone. The other brushes keep their gain by the nearest-dab radius `rn` (0 at the centre, 1 at the rim).
#[inline]
fn wet_coverage(coverage: f32, rn: f32, measured: bool) -> f32 {
    if !measured {
        return wet_depth_gain(coverage, rn);
    }
    if coverage <= 0.5 {
        return 1.5 * coverage;
    }
    let t = 2.0 * coverage.min(1.0) - 1.0;
    0.75 - 0.16 * t * t
}

/// The Wet Edges gain by the radius of the dab, for the brushes whose Wet Edges were not measured (and for Color
/// Replacement with Anti-alias off on those, whose tip coverage is forced to full, #13160).
fn wet_depth_gain(coverage: f32, rn: f32) -> f32 {
    coverage * (0.5 + 0.5 * smoothstep(0.5, 1.0, rn))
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

/// Combine stroke coverage `v` with the Dual Brush tip's coverage `t` (Brush Settings › Dual
/// Brush). Where it differs from [`mask_combine`] it follows the reference application as measured
/// on a stroke through a soft dual tip (#17315):
/// - Hard Mix keeps a fully covered pixel even where the dual tip is absent, so a hard main dab
///   stays solid.
/// - Linear Height shows the main tip at twice its coverage, less a small dip where the dual tip's
///   edge crosses a soft main tip; a hard main dab stays solid.
fn dual_combine(mode: MaskMode, v: f32, t: f32) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    match mode {
        MaskMode::HardMix => {
            if v + t >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        MaskMode::LinearHeight => ((2.0 * v).min(1.0) - t * (1.0 - t) * (1.0 - v).max(0.0).sqrt()).clamp(0.0, 1.0),
        _ => mask_combine(mode, v, t, 1.0),
    }
}

/// How far a Height-mode dab at full depth and coverage reaches into the pattern, in pattern
/// ranges (measured against Photoshop, #3340).
const HEIGHT_REACH: f32 = 12.0;

/// Combine brush coverage `v` with a Texture pattern value `t` at `depth` (Brush Settings ›
/// Texture). Where it differs from [`mask_combine`] it follows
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
    /// Minor radius for the hard ellipse edge, or zero for the Gaussian profile.
    pub hard_ellipse_radius: f32,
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

    /// The Gaussian tip profile at distance `d` from the centre, as evaluated by the stamp shader.
    pub fn falloff(&self, d: f32) -> f32 {
        TipProfile { core: self.core, shoulder: self.shoulder, reach: 0.0, power: 2.0 }.falloff(d)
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
            let (u, v) = self.to_tip(dx, dy);
            let d2 = (u * self.ro).powi(2) + v * v;
            if d2 >= self.reach2 {
                0.0
            } else if self.hard_ellipse_radius > 0.0 {
                hard_ellipse_coverage(u, v, (self.ro, 1.0), self.hard_ellipse_radius, d2.sqrt())
            } else {
                self.falloff(d2.sqrt())
            }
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
    pixel_hotspot: bool,
    /// The target is a 32-bit RGB or Grayscale document, where the reference's aliased round tip
    /// is smaller ([`float_aliased_radius`]).
    float_target: bool,
    /// The target stores 8-bit samples, the only depth the Eraser's soft build-up falloff is measured at (#17663).
    u8_target: bool,
    /// The target is an 8 or 16-bit RGB document, where the aliased round tip takes the reference's
    /// measured rim ([`pencil_rim`], #17698, #17699).
    rim_depth: Option<RimDepth>,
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

/// Whether a dab at the tip's defined size or above takes the measured hot spot. Below that size
/// [`ReducedTip`] does; the cursor covers both through [`sampled_dab_measured`].
pub(crate) fn sampled_pixel_hotspot_applies(
    b: &BrushSettings,
    binary: bool,
    dimensions: Option<(usize, usize)>,
    d: &Dab,
    dual: bool,
    pixel_hotspot: bool,
) -> bool {
    // Only binary, static native/enlarged primary tips were measured. Pressure and effectful
    // Shape Dynamics keep the legacy mapping as size or pose changes; an enabled but inert
    // section remains static.
    sampled_dab_measured(b, binary, d, dual, pixel_hotspot) && dimensions.is_some_and(|(w, h)| 2.0 * d.radius >= w.max(h) as f32)
}

/// The tip and dab conditions the reference's sampled-tip mapping was measured under, whatever
/// the dab's size against the tip: [`sampled_pixel_hotspot_applies`] for native and enlarged
/// sizes, [`ReducedTip`] (#18235, #19087) below.
pub(crate) fn sampled_dab_measured(b: &BrushSettings, binary: bool, d: &Dab, dual: bool, pixel_hotspot: bool) -> bool {
    pixel_hotspot
        && binary
        && !dual
        && !b.dual_brush.enabled
        && !b.aliased
        && d.angle == 0.0
        && d.roundness == 1.0
        && d.height_factor() == 1.0
        && !d.flip_x
        && !d.flip_y
        && d.proj_scale >= 0.999
        && !b.pressure_size
        && !b.shape_dynamics.is_active()
}

/// Source edge-space coordinates of the centre texel, independently on each axis.
pub(crate) fn sampled_pixel_hotspot(width: f32, height: f32) -> (f32, f32) {
    ((width * 0.5).floor() + 0.5, (height * 0.5).floor() + 0.5)
}

impl BrushContext {
    /// This context for a target of `fmt`: a 32-bit RGB or Grayscale target gets the smaller
    /// aliased round tip the reference paints there (#17560). Only measured 8/16-bit painting
    /// opts into the sampled-tip pixel hotspot; formatless coverage and float keep their mapping.
    pub fn for_format(mut self, fmt: Option<PixelFormat>) -> Self {
        self.pixel_hotspot = fmt.is_some_and(|f| matches!(f.sample, SampleType::U8 | SampleType::U16));
        self.u8_target = fmt.is_some_and(|f| f.sample == SampleType::U8);
        self.rim_depth = fmt.filter(|f| f.mode == ColorMode::Rgb).and_then(|f| match f.sample {
            SampleType::U8 => Some(RimDepth::Rgb8),
            SampleType::U16 => Some(RimDepth::Rgb16),
            _ => None,
        });
        self.float_target = fmt.is_some_and(|f| f.sample == SampleType::F32 && matches!(f.mode, ColorMode::Rgb | ColorMode::Grayscale));
        self
    }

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
            pixel_hotspot: false,
            brush,
            float_target: false,
            u8_target: false,
            rim_depth: None,
        }
    }

    fn uses_pixel_hotspot(&self, m: &Mips, d: &Dab, dual: bool) -> bool {
        sampled_pixel_hotspot_applies(&self.brush, m.binary, m.levels.first().map(|(w, h, _)| (*w, *h)), d, dual, self.pixel_hotspot)
    }

    /// The measured mapping of a binary tip drawn below its defined size (#18235, #19087), under
    /// the same conditions as the pixel hotspot. Other tips and poses keep the mip pyramid.
    fn reduced_tip(&self, m: &Mips, d: &Dab, dual: bool) -> Option<ReducedTip> {
        if !sampled_dab_measured(&self.brush, m.binary, d, dual, self.pixel_hotspot) {
            return None;
        }
        ReducedTip::new(m, 2.0 * d.radius)
    }

    /// The tip-to-texel mapping of a sampled dab: `(tw, th, inv_scale, hot_x, hot_y)`, the tip's
    /// size, texels per document pixel and the hotspot in texels.
    fn sampled_mapping(&self, m: &Mips, d: &Dab, dual: bool) -> (f32, f32, f32, f32, f32) {
        let (w0, h0, _) = &m.levels[0];
        let (tw, th) = (*w0 as f32, *h0 as f32);
        let (hot_x, hot_y) = self.sampled_hotspot(m, d, dual);
        (tw, th, tw.max(th) / (2.0 * d.radius), hot_x, hot_y)
    }

    fn sampled_hotspot(&self, m: &Mips, d: &Dab, dual: bool) -> (f32, f32) {
        let (w, h, _) = &m.levels[0];
        let (x, y) = (*w as f32 * 0.5, *h as f32 * 0.5);
        if self.uses_pixel_hotspot(m, d, dual) { sampled_pixel_hotspot(*w as f32, *h as f32) } else { (x, y) }
    }

    /// The tip's hardness for a brush whose Wet Edges were measured: a plain round brush at full flow and opacity,
    /// with no size dynamics, at 30 and 60 px (#17316, #17439). `None` for any other brush.
    #[inline]
    fn wet_hardness(&self) -> Option<f32> {
        let b = &self.brush;
        // Like the stroke smoother, treat zero strength as off even when the toggle is on.
        let smoothing_active = b.smoothing.enabled && b.smoothing.amount > 0.0;
        (matches!(&*b.tip, TipShape::Round)
            && !b.aliased
            && b.roundness == 1.0
            && b.opacity == 1.0
            && b.flow == 1.0
            && b.mode == BlendMode::Normal
            && !b.erase
            && !b.behind
            && !b.pressure_size
            && !b.pressure_opacity
            && !b.shape_dynamics.enabled
            && !b.scattering.enabled
            && !b.texture.enabled
            && !b.dual_brush.enabled
            && !b.color_dynamics.enabled
            && !b.transfer.enabled
            && !b.pose.enabled
            && !b.noise
            && !b.build_up
            && !smoothing_active)
            .then_some(b.hardness.clamp(0.0, 1.0))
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
        let drawn = if dual { *d } else { d.drawn() };
        let d = &drawn;
        let sampled = if dual { self.dual_tip.is_some() } else { self.tip.is_some() };
        let hardness = if dual { self.brush.dual_brush.hardness } else { self.brush.hardness };
        // A computed soft tip paints past its nominal radius (see `tip_shape`).
        let aliased = self.brush.aliased && !dual;
        if aliased && self.brush.square {
            // The Block fills its square whatever the tip is, so a sampled tip's extent must not
            // trim it (#17667).
            let [x0, y0, x1, y1] = block_square(d.center.x, d.center.y, 2.0 * d.radius).map(|v| v as i32);
            return Rect::new(x0, y0, x1, y1);
        }
        let reach = if sampled {
            d.radius * std::f32::consts::SQRT_2
        } else if aliased {
            d.radius
        } else {
            crate::tip_reach(d.radius, hardness).max(d.radius)
        };
        let mips = if dual { self.dual_tip.as_deref() } else { self.tip.as_deref() };
        if let Some(tip) = mips.and_then(|m| self.reduced_tip(m, d, dual)) {
            let [x0, y0, x1, y1] = tip.bounds((d.center.x, d.center.y));
            return Rect::new(x0, y0, x1, y1);
        }
        let reach = if let Some(m) = mips.filter(|m| self.uses_pixel_hotspot(m, d, dual)) {
            // Bilinear sampling reaches half a source texel beyond the tile. With an enlarged
            // small source, that fringe plus the pixel hotspot can exceed the centered square.
            // This path is axis-aligned and unprojected; all other tips keep their old bound.
            let (w, h, _) = &m.levels[0];
            let (w, h) = (*w as f32, *h as f32);
            let (hx, hy) = self.sampled_hotspot(m, d, dual);
            if hx != w * 0.5 || hy != h * 0.5 {
                let source_reach = hx.max(w - hx).max(hy.max(h - hy)) + 0.5;
                reach.max(source_reach * (2.0 * d.radius / w.max(h)))
            } else {
                // Odd axes keep the geometric anchor. Expanding their old bounds would
                // expose previously clipped bilinear support (notably an enlarged 1×1 tip).
                reach
            }
        } else {
            reach
        };
        let height_factor = d.height_factor();
        let square = rect_around(d, reach * height_factor);
        let extent = match mips {
            Some(m) => self.sampled_extent(m, d, dual),
            None => tall_extent(d, reach),
        };
        match extent {
            // The square contains the sampled support; the rotated tip's own box can trim its
            // empty parts (a long or squashed tip, or an angle near a right angle).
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
    /// - with `small` clear: the Gaussian falloff or hard ellipse edge at `sqrt((u·ro)² + v²)`,
    ///   where `(u, v)` is [`TipGeometry::to_tip`] of `(x + 0.5 − cx, y + 0.5 − cy)`, and 0 once
    ///   that squared distance reaches `reach2`;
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
        let small = rm < SMALL_TIP_RADIUS;
        // The large unprojected hard ellipse uses the CPU rasterizer's geometric edge.
        let hard_ellipse = b.hardness >= 1.0 && ro != 1.0 && !small && d.proj_scale >= 0.999;
        Some(TipGeometry {
            rect: self.dab_rect(d, false),
            cx: d.center.x as f32,
            cy: d.center.y as f32,
            ro,
            rm,
            hard_ellipse_radius: if hard_ellipse { rm } else { 0.0 },
            core: profile.core,
            shoulder: profile.shoulder,
            reach2: (reach + 0.5) * (reach + 0.5),
            small_reach2: (reach + 0.75) * (reach + 0.75),
            cs,
            sn,
            fx: if d.flip_x { -1.0 } else { 1.0 },
            fy: if d.flip_y { -1.0 } else { 1.0 },
            proj,
            small,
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
        let r = d.radius;
        let ro = d.roundness.max(0.5 / r).min(1.0);
        // |u| and |v| in the dab's pixels (`px`, `py` of `rasterize_into` within [-1, size + 1]).
        let (tw, th, inv_scale, hx, hy) = self.sampled_mapping(m, d, dual);
        let (u, v) = ((hx.max(tw - hx) + 1.0) / inv_scale, (hy.max(th - hy) + 1.0) * ro * d.height_factor() / inv_scale);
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
        if let Some(fine) = d.fine.filter(|_| !dual && w > 0) {
            for (yy, row) in out.chunks_exact_mut(w).enumerate() {
                let dy = f64::from(rect.y0) + yy as f64 + 0.5 - d.center.y;
                for (xx, dst) in row.iter_mut().enumerate() {
                    let dx = f64::from(rect.x0) + xx as f64 + 0.5 - d.center.x;
                    *dst = fine.falloff(dx.hypot(dy) as f32) * d.alpha;
                }
            }
            return;
        }
        let drawn = if dual { *d } else { d.drawn() };
        let d = &drawn;
        let b = &self.brush;
        let (hardness, mips) = if dual { (b.dual_brush.hardness, self.dual_tip.as_deref()) } else { (b.hardness, self.tip.as_deref()) };
        let aliased = b.aliased && !dual;
        let wet = b.wet_edges && !dual && depth.is_none();
        let noise = b.noise && !dual;
        let tex_tip = !dual && b.texture.enabled && b.texture.each_tip && self.texture.is_some();
        let (cx, cy) =
            if aliased { aliased_dab_center(d, pencil_pressure_floor_applies(b, d.pressure), mips.is_some()) } else { (d.center.x as f32, d.center.y as f32) };
        // The Block's square is anchored on the pointer, not centred on the grid (#17667).
        let block = if aliased && b.square { block_square(d.center.x, d.center.y, 2.0 * d.radius).map(|v| v as i32) } else { [0; 4] };
        let (sn, cs) = d.angle.sin_cos();
        let (fx, fy) = (if d.flip_x { -1.0 } else { 1.0 }, if d.flip_y { -1.0 } else { 1.0 });
        // Brush Projection: stretch the sampling coordinates along the tilt direction, which
        // foreshortens the tip there by `proj_scale`.
        let proj = (!dual && d.proj_scale < 0.999).then(|| {
            let (ps, pc) = d.proj_angle.sin_cos();
            (pc, ps, 1.0 / d.proj_scale.max(0.05) - 1.0)
        });
        let r = d.radius;
        let (ro, axis_rm) = dab_axes(d, aliased, mips.is_some());
        let float_round = aliased
            && self.float_target
            && mips.is_none()
            && !b.square
            && d.roundness.max(0.5 / r).min(1.0) >= 1.0
            && d.angle == 0.0
            && d.height_factor() == 1.0
            && !pencil_pressure_floor_applies(b, d.pressure);
        let rm = float_round.then(|| float_radius_with_pencil_minimum(b, d)).flatten().unwrap_or(axis_rm);
        // The plain round Pencil tip at a measured size takes the reference's measured rim
        // (#17698, #17699); other tips, sizes and poses keep the disc of radius `rm`. A dab
        // whose size pen pressure lowered was not measured; full pressure is the measured click.
        let pressure_sized =
            d.pressure < 1.0 && (b.pressure_size || (b.shape_dynamics.enabled && b.shape_dynamics.size.control == crate::brush::Control::PenPressure));
        let rim = (aliased
            && mips.is_none()
            && !b.square
            && d.roundness >= 1.0
            && d.height_factor() == 1.0
            && d.angle == 0.0
            && d.proj_scale >= 0.999
            && !pressure_sized
            && !pencil_pressure_floor_applies(b, d.pressure))
        .then(|| self.rim_depth.and_then(|depth| measured_rim(depth, 2.0 * d.radius, b.pencil_rim_hardness.unwrap_or(hardness))))
        .flatten();
        let profile = if b.erase && b.build_up && !dual && self.u8_target {
            TipProfile::eraser_build_up(rm.max(0.5), hardness)
        } else {
            TipProfile::new(rm.max(0.5), hardness)
        };
        let reach = if aliased || mips.is_some() { rm } else { profile.reach().max(rm) };
        let reach2 = (reach + 0.5) * (reach + 0.5);
        // Sampled-tip mapping.
        let reduced = mips.and_then(|m| self.reduced_tip(m, d, dual));
        let (level, inv_scale, tw, th, hot_x, hot_y) = match mips {
            Some(m) => {
                let (tw, th, inv_scale, hot_x, hot_y) = self.sampled_mapping(m, d, dual);
                (m.level_for(2.0 * r * ro.clamp(0.25, 1.0)), inv_scale, tw, th, hot_x, hot_y)
            }
            None => (0, 1.0, 1.0, 1.0, 0.5, 0.5),
        };
        // A tip a few pixels across takes each pixel's covered area (a 4×4 grid inside it):
        // sampling only the pixel centre made a tiny dab's total coverage swing with its sub-pixel
        // position, and thin lines beaded.
        let small = mips.is_none() && !aliased && rm < SMALL_TIP_RADIUS;
        let unit = small && !dual && proj.is_none() && d.height_factor() == 1.0 && one_pixel_tip(b);
        // Only ordinary hard ellipses use the geometric edge. Small tips retain their measured
        // supersampling, and sampled, aliased, projected and dual tips keep their own coverage.
        let hard_ellipse = !dual && hardness >= 1.0 && ro != 1.0 && mips.is_none() && !aliased && !small && proj.is_none();
        let small_reach2 = (reach + 0.75) * (reach + 0.75);
        // Keep ordinary computed tips separate from the feature loop, so their dense rows
        // can be vectorised without the per-pixel sampled-mask and stroke-depth branches.
        if !(mips.is_some() || small || (aliased && b.square) || noise || tex_tip || wet)
            && depth.is_none()
            && proj.is_none()
            // Rotation preserves a circle's distance; ellipses still need the transform.
            && (d.angle == 0.0 || ro == 1.0)
            && d.height_factor() == 1.0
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
            rasterize_round(d.alpha, rect, out, profile, (ro, rm), (cx, cy), (aliased, hard_ellipse, rim));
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
            unit,
            hard_ellipse,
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
            ro,
            rm,
            profile,
            reach2,
            small_reach2,
            level,
            reduced,
            inv_scale,
            tw,
            th,
            hot_x,
            hot_y,
            block,
            full_scan: full_scan(),
            rim,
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
    /// factor at the dab's depth, times the dab's alpha. A brush with measured Wet Edges
    /// ([`wet_hardness`](Self::wet_hardness)) takes the coverage curve of [`wet_coverage`] on the dab's own
    /// coverage, never below one half: the strength of Anti-alias on inside the tip, and the ring's peak on
    /// every pixel further out, so the edge stays hard. `None` when the brush carries neither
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
        let measured = self.wet_hardness().is_some();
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
                // A measured brush takes the same coverage curve as with Anti-alias on (the scratch holds the
                // coverage times the alpha, which `mods` applies below). Below half coverage the curve fades
                // with the tip's edge, which is forced here, so it stays at the ring's peak.
                // The other brushes keep the gain by the radius at full coverage.
                let coverage = if measured { (*sc / d.alpha).clamp(0.5, 1.0) } else { val };
                val = wet_coverage(coverage, 1.0 - *dp, measured);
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
            Some(dp) => wet_coverage(c, 1.0 - dp, self.wet_hardness().is_some()),
            None => c,
        };
        if let Some(dv) = dual {
            let db = &b.dual_brush;
            // Only a plain round dual tip was measured (#17315); Flip, Count with Both Axes and other
            // tip shapes keep the previous combine.
            let measured = matches!(db.tip, TipShape::Round) && db.roundness >= 1.0 && !db.flip && !(db.both_axes && db.count > 1);
            let combine = |v: f32| if measured { dual_combine(db.mode, v, dv) } else { mask_combine(db.mode, v, dv, 1.0) };
            m = if b.aliased {
                // The Pencil paints a pixel or leaves it (#33045): the two tips' shapes are cut together at
                // half coverage. `m` holds only the stroke's strength here, which a painted pixel keeps.
                if combine(1.0) >= 0.5 { m } else { 0.0 }
            } else {
                combine(m)
            };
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
    /// Tiles whose coverage changed since the last composite.
    dirty: HashSet<(i32, i32)>,
    /// Also count a tile as dirty when a dab over it changed nothing: with a Dual Brush the pixels
    /// can change there all the same.
    mark_touched: bool,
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
                    let mut tiles: Vec<_> = keys.into_iter().map(|(key, tr)| (key, tr, self.tiles.remove(&tile_key(key)), false)).collect();
                    tiles.par_iter_mut().for_each(|(key, tr, slot, changed)| {
                        let tile = slot.get_or_insert_with(CovTile::new);
                        dab.prepare(tile);
                        *changed = dab.tile(*tr, *key, tile);
                    });
                    for (key, _, tile, changed) in tiles {
                        if changed || self.mark_touched {
                            self.dirty.insert(key);
                        }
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
            if dab.tile(tr, key, tile) || self.mark_touched {
                self.dirty.insert(key);
            }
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
        Self { tiles: keys.iter().filter_map(tile).collect(), nc: self.nc, bounds: tail.map_or(self.bounds, |t| t.bounds), ..Self::default() }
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

    /// Adds the dab over `tr` (within tile `(tx, ty)`) to `tile`. Returns whether that changed the tile.
    #[inline(always)]
    fn tile(self, tr: Rect, (tx, ty): (i32, i32), tile: &mut CovTile) -> bool {
        let mut changed = false;
        let DabValues { vals, rect, w, ceil, color, depth, nc } = self;
        if color.is_none() && depth.is_none() {
            // A plain dab can update contiguous coverage spans without per-pixel channel checks.
            let width = tr.width() as usize;
            let x = (tr.x0 - rect.x0) as usize;
            let tile_x = (tr.x0 - tx * COV_TILE) as usize;
            for y in tr.y0..tr.y1 {
                let start = (y - rect.y0) as usize * w + x;
                let tile_start = (y - ty * COV_TILE) as usize * COV_TILE as usize + tile_x;
                let row = &vals[start..start + width];
                let coverage = &mut tile.cov[tile_start..tile_start + width];
                for (&value, dst) in row.iter().zip(coverage) {
                    let old = *dst;
                    let next = old + value * (ceil - old);
                    let unchanged = (value <= 0.0) | (next <= old);
                    changed |= (ceil > old) & !unchanged;
                    *dst = if (ceil > old) & !unchanged { next } else { old };
                }
            }
            return changed;
        }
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
                    changed |= *dv > *slot;
                    *slot = slot.max(*dv);
                }
                let c = tile.cov[ti];
                let nv = if ceil > c { c + v * (ceil - c) } else { c };
                if let Some(col) = color {
                    // The dab lies over the stroke's earlier dabs with its own strength `v`, also
                    // where coverage is already at the ceiling: a later colour paints on top. The
                    // earlier dabs' strength is the coverage before the ceiling (`c / ceil`), so the
                    // mix does not depend on the opacity and does not jump at the ceiling. A dab whose
                    // ceiling is below the coverage counts only by that part (none at 0 %).
                    let (under_a, w) = if ceil > c { (c / ceil, v) } else { (1.0, if c > 0.0 { v * ceil.max(0.0) / c } else { 0.0 }) };
                    let k = if c > 0.0 { w / (w + under_a * (1.0 - w)) } else { 1.0 };
                    let p = &mut tile.col[ti * nc..(ti + 1) * nc];
                    for i in 0..nc {
                        let under = if c > 0.0 { p[i] / c } else { 0.0 };
                        p[i] = (under + (col[i] - under) * k) * nv;
                    }
                } else if nv <= c {
                    continue;
                }
                changed = true;
                tile.cov[ti] = nv;
            }
        }
        changed
    }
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
    /// The tiles the tail of the last [`composite_live`](Self::composite_live) changed (with a
    /// Dual Brush: touched).
    tail_keys: HashSet<(i32, i32)>,
    /// Dabs whose rectangle misses this one are not rasterized (see [`with_clip`](Self::with_clip)).
    clip: Option<Rect>,
    /// Dab-rectangle pixels the stroke may still rasterize (see [`MAX_STROKE_DAB_AREA`]).
    area_left: u64,
    /// The same budget for the Dual Brush's dabs, so primary and dual dabs are charged apart and
    /// the result does not depend on how the input was chunked.
    dual_area_left: u64,
    /// A dab was left out for want of budget.
    refused: bool,
    /// Bitmap-mode 50 % `opacity × selection` switch: every pixel covered by the stroke turns
    /// fully painted when `opacity × selection >= 0.5` and stays untouched otherwise (#17703).
    bitmap_threshold: bool,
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

/// Multiply `src` into `px` on the stored values of a CMYK or Lab pixel (#28564) with coverage `k`. A format
/// without alpha (`a_idx` is `None`) ignores the colour's alpha, as `over_native` does.
fn multiply_native(fmt: &PixelFormat, px: &mut [f32], src: &[f32; 8], a_idx: Option<usize>, k: f32, atop: bool) {
    let (da, sa) = a_idx.map_or((1.0, k), |a| (px[a], src[a] * k));
    let alpha = if fmt.mode == ColorMode::Cmyk {
        let (out, alpha) = blend::composite_inks(BlendMode::Multiply, [px[0], px[1], px[2], px[3]], da, [src[0], src[1], src[2], src[3]], sa, atop);
        px[..4].copy_from_slice(&out);
        alpha
    } else {
        let (out, alpha) = blend::composite_lab_multiply([px[0], px[1], px[2]], da, [src[0], src[1], src[2]], sa, atop);
        px[..3].copy_from_slice(&out);
        alpha
    };
    if let Some(a) = a_idx {
        px[a] = alpha;
    }
}

impl StrokeRenderer {
    /// Brush/Pencil Clear uses erasing compositing with the ordinary tool response,
    /// without the Eraser-specific light-pressure accumulation ceiling.
    pub fn with_brush_clear(mut self, clear: bool) -> Self {
        self.generator = self.generator.with_brush_clear(clear);
        self
    }

    /// History Brush coverage, including its measured very-light hard pressure-size drop-off.
    /// Keep this opt-in separate from Brush, Eraser, and other retouching tools.
    pub fn for_history_brush(brush: &BrushSettings) -> Self {
        let mut renderer = Self::new(brush, None, 1.0);
        renderer.generator = renderer.generator.for_history_brush();
        renderer
    }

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
                        tail_keys: HashSet::new(),
                        clip: p.clip,
                        area_left: p.area_left,
                        dual_area_left: p.dual_area_left,
                        refused: p.refused,
                        gpu: None,
                        bitmap_threshold: p.bitmap_threshold,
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
    /// `fmt` supplies the target's tip geometry and colour format. `zoom` is used for smoothing.
    pub fn new(brush: &BrushSettings, fmt: Option<PixelFormat>, zoom: f32) -> Self {
        let per_dab_color = brush.color_dynamics.enabled && !brush.erase && fmt.is_some();
        Self::new_with_dab_color(brush, fmt, zoom, per_dab_color)
    }

    /// Build a coverage-only renderer with the target's tip geometry.
    pub fn for_coverage(brush: &BrushSettings, fmt: Option<PixelFormat>, zoom: f32) -> Self {
        Self::new_with_dab_color(brush, fmt, zoom, false)
    }

    fn new_with_dab_color(brush: &BrushSettings, fmt: Option<PixelFormat>, zoom: f32, per_dab_color: bool) -> Self {
        let nc = if per_dab_color { fmt.map_or(0, |f| f.mode.color_channels()) } else { 0 };
        Self {
            ctx: BrushContext::new(brush).for_format(fmt),
            generator: DabGenerator::new(brush, zoom),
            cov: CoverageMap { mark_touched: brush.dual_brush.enabled, ..CoverageMap::new(nc) },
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
            tail_keys: HashSet::new(),
            clip: None,
            area_left: MAX_STROKE_DAB_AREA,
            dual_area_left: MAX_STROKE_DAB_AREA,
            refused: false,
            gpu: None,
            bitmap_threshold: false,
        }
    }

    /// Keep the geometric sampled-tip anchor for a symmetry pass. Reflecting input points
    /// without reflecting the off-centre pixel hotspot would translate both passes in the same
    /// direction. All passes, including the original and an axis-coincident stroke, must agree.
    /// Set this before pushing any points; the ordinary measured single-tip mapping is unchanged.
    pub fn with_geometric_sampled_anchor(mut self) -> Self {
        self.ctx.pixel_hotspot = false;
        self
    }

    /// Only paint inside `clip` (the target's paintable area): a dab whose rectangle misses it is
    /// counted but not rasterized, and allocates no coverage tiles; one that reaches over its edge
    /// is composited up to that edge (#32204). Pixels inside `clip` come out exactly as without it.
    pub fn with_clip(mut self, clip: Rect) -> Self {
        self.clip = Some(clip);
        self
    }

    /// Enable the Bitmap 50 % `opacity × selection` switch for this stroke: every covered pixel
    /// is painted in full when `opacity × selection >= 0.5`, otherwise left unchanged (#17703).
    pub fn with_bitmap_threshold(mut self, enabled: bool) -> Self {
        self.bitmap_threshold = enabled;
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
    /// Union of the dab rectangles so far, inside the [clip](Self::with_clip).
    pub fn bounds(&self) -> Rect {
        self.clip.map_or(self.cov.bounds, |c| self.cov.bounds.intersect(&c))
    }

    fn raster_pending(&mut self) {
        let dabs = std::mem::take(&mut self.dab_buf);
        let duals = std::mem::take(&mut self.dual_buf);
        #[cfg(not(target_arch = "wasm32"))]
        let batched = self.raster_round_batches(&dabs);
        #[cfg(target_arch = "wasm32")]
        let batched = false;
        if !batched {
            for d in &dabs {
                self.raster_primary_dab(d, self.ctx.dab_rect(d, false));
            }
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
        self.dab_buf = dabs;
        self.dual_buf = duals;
        self.dab_buf.clear();
        self.dual_buf.clear();
    }

    fn raster_primary_dab(&mut self, dab: &Dab, rect: Rect) {
        if !admit(self.clip, &mut self.area_left, &mut self.refused, rect) {
            return;
        }
        // Wet Edges acts on the whole stroke (#2088): the dab records how deep it reaches each
        // pixel and the stroke darkens its own rim when composited, not every dab's.
        let wet = self.ctx.brush.wet_edges;
        self.ctx.rasterize_into(dab, false, rect, &mut self.scratch, wet.then_some(&mut self.depth_scratch));
        if dab.fine.is_some() && !rect.is_empty() {
            // `accumulate` adds `v · (ceiling − c)`: the share that lifts `c` to this dab's own
            // strength, so overlapping dabs leave the strongest one.
            for (row, y) in self.scratch.chunks_exact_mut(rect.width() as usize).zip(rect.y0..) {
                for (v, x) in row.iter_mut().zip(rect.x0..) {
                    let room = dab.opacity - self.cov.get(x, y);
                    *v = if room > 0.0 { (1.0 - (1.0 - *v) * dab.opacity / room).max(0.0) } else { 0.0 };
                }
            }
        }
        let mut native = [0.0f32; 8];
        let col = match (self.per_dab_color, self.fmt) {
            (true, Some(fmt)) => {
                from_rgba_into(&fmt, dab.color, &mut native);
                let colors = &mut native[..fmt.mode.color_channels()];
                if let Some(level) = self.ctx.brush.stored_level(dab.color) {
                    colors.fill(level);
                }
                Some(&*colors)
            }
            _ => None,
        };
        self.cov.accumulate(rect, &self.scratch, dab.opacity, col, wet.then_some(&self.depth_scratch[..]));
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
    /// what the tile already holds, or for a tile the GPU stroke never touched, is ignored.
    pub fn feed_coverage(&mut self, key: (i32, i32), values: &[f32], as_of: u64) {
        if values.len() != (COV_TILE * COV_TILE) as usize {
            return;
        }
        let Some(t) = self.gpu.as_mut().and_then(|g| g.tiles.get_mut(&key)) else { return };
        if t.have.is_some_and(|h| h > as_of) {
            return;
        }
        t.have = Some(as_of);
        let mut tile = CovTile::new();
        tile.cov.copy_from_slice(values);
        self.cov.tiles.insert(tile_key(key), tile);
        self.cov.dirty.insert(key);
    }

    /// See [`DabGenerator::wants_time`].
    pub fn wants_time(&self) -> bool {
        self.generator.wants_time()
    }

    /// Use the airbrush clock only while the pointer rests. Moving samples retain the untimed
    /// smoothing and distance spacing of an Erase to History drag.
    #[must_use]
    pub fn with_stationary_airbrush(mut self) -> Self {
        self.generator.use_stationary_airbrush();
        self
    }

    /// See [`DabGenerator::build_up_wants_time`].
    pub fn build_up_wants_time(&self) -> bool {
        self.generator.build_up_wants_time()
    }

    /// The string between the brush and the pointer while smoothing lags (see
    /// [`Smoother::string`](crate::dynamics::Smoother::string)).
    pub fn smoothing_string(&self) -> Option<([f64; 2], [f64; 2])> {
        self.generator.smoothing_string()
    }

    /// Finish with a primary dab at the endpoint if distance spacing stopped short.
    pub fn with_endpoint_dab(mut self) -> Self {
        self.generator = self.generator.with_endpoint_dab();
        self
    }

    /// Pulled String Mode's brush end and string length (see
    /// [`Smoother::pulled_string`](crate::dynamics::Smoother::pulled_string)).
    pub fn pulled_string(&self) -> Option<([f64; 2], f64)> {
        self.generator.pulled_string()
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
        let mut t = self.tail_changes()?;
        // Tiles whose coverage the tail doesn't change still composite the same: redraw them all.
        t.cov.dirty.extend(t.cov.tiles.keys().copied().map(tile_coords));
        Some(t)
    }

    /// [`tail_preview`](Self::tail_preview) that composites only the tiles the tail changes.
    fn tail_changes(&self) -> Option<StrokeRenderer> {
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
            mark_touched: m.mark_touched,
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
            tail_keys: HashSet::new(),
            clip: self.clip,
            area_left: self.area_left,
            dual_area_left: self.dual_area_left,
            refused: self.refused,
            gpu: None,
            bitmap_threshold: self.bitmap_threshold,
        };
        t.raster_pending();
        Some(t)
    }

    /// One step of a live preview that shows the stroke as finishing it now would (see
    /// [`tail_preview`](Self::tail_preview)): takes back the previous step's tail `old`, composites
    /// the tiles that changed, then the new tail. Returns the damage and the new tail's rectangle
    /// (the next step's `old`). `old` must be the tail rectangle the previous `composite_live` call
    /// on this renderer returned, or `Rect::EMPTY` on the first call: only the tiles that call
    /// saved are taken back, clipped to `old`.
    ///
    /// Only tiles whose coverage the new dabs, the previous tail or the new tail changed are
    /// composited: inside a big hard brush nearly all of them are full already. With a Dual Brush
    /// every tile the tails and dabs touch is redrawn, as its pixels can change without the
    /// stroke's coverage changing. A tile the tail changes is composited once, by the tail: it
    /// starts from `pre` and covers at least what the stroke's own composite would write there. And
    /// the previous tail is copied back from `pre` only where no tile composite rewrites it anyway.
    pub fn composite_live(&mut self, old: Rect, pre: &Surface, target: &mut Surface, selection: Option<&Surface>, lock_transparency: bool) -> (Rect, Rect) {
        let mut tail = if self.dual.is_some() { self.tail_preview() } else { self.tail_changes() };
        let tail_keys = tail.as_ref().map(|t| t.cov.dirty.clone()).unwrap_or_default();
        let before = std::mem::replace(&mut self.tail_keys, tail_keys);
        if self.dual.is_some() {
            self.mark_dirty(old);
        }
        let bounds = self.bounds();
        let tail_bounds = tail.as_ref().map_or(Rect::EMPTY, |t| t.bounds());
        let mut region = Vec::new();
        let mut dmg = Rect::EMPTY;
        for key in before {
            let (tx, ty) = key;
            let part = Rect::new(tx * COV_TILE, ty * COV_TILE, (tx + 1) * COV_TILE, (ty + 1) * COV_TILE).intersect(&old);
            let written = if self.tail_keys.contains(&key) {
                part.intersect(&tail_bounds)
            } else if self.cov.tiles.contains_key(&tile_key(key)) {
                self.cov.dirty.insert(key);
                part.intersect(&bounds)
            } else {
                Rect::EMPTY
            };
            if part.is_empty() || written == part {
                continue;
            }
            pre.read_region_into(part, &mut region);
            target.write_region(part, &region);
            dmg = dmg.union(&part);
        }
        self.cov.dirty.retain(|k| !self.tail_keys.contains(k));
        dmg = dmg.union(&self.composite(pre, target, selection, lock_transparency, false));
        let tail_rect = tail.as_mut().map_or(Rect::EMPTY, |t| t.composite(pre, target, selection, lock_transparency, false));
        (dmg.union(&tail_rect), tail_rect)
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

    /// The coverage tiles changed since the last call (or `composite`), as one rectangle clipped to
    /// the stroke bounds, and forget them: what a live preview that composites its own paint has
    /// to redraw. A Dual Brush stroke counts every tile a dab touched.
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
    /// `all = false` only tiles changed since the last composite are processed (interactive use);
    /// a Dual Brush stroke counts every tile a dab touched. Returns the damaged rectangle.
    pub fn composite(&mut self, pre: &Surface, target: &mut Surface, selection: Option<&Surface>, lock_transparency: bool, all: bool) -> Rect {
        let keys: Vec<(i32, i32)> = if all {
            self.cov.dirty.clear();
            let mut k: Vec<_> = self.cov.tiles.keys().copied().map(tile_coords).collect();
            k.sort_unstable();
            k
        } else {
            self.take_dirty_keys()
        };
        if let Some(d) = self.dual.as_mut() {
            d.dirty.clear();
        }
        let bounds = self.bounds();
        let fmt = target.format();
        let n = fmt.channels();
        let a_idx = alpha_index(&fmt);
        let nc = fmt.mode.color_channels();
        let b = &self.ctx.brush;
        let opacity = b.opacity.clamp(0.0, 1.0);
        let mut src = [0.0f32; 8];
        from_rgba_into(&fmt, b.color, &mut src);
        // A colour picked as CMYK paints its inks as they are in a CMYK target (#4344).
        if let (ColorMode::Cmyk, Some((rgb, inks))) = (fmt.mode, b.color_cmyk)
            && rgb == [b.color[0], b.color[1], b.color[2]]
        {
            src[..4].copy_from_slice(&inks);
        }
        // Likewise a colour picked as Lab in a Lab target, which sRGB would clip (#28551).
        if fmt.mode == ColorMode::Lab
            && let Some(lab) = b.picked_lab_samples([b.color[0], b.color[1], b.color[2]])
        {
            src[..3].copy_from_slice(&lab);
        }
        // One targeted component takes its level as it is stored (#28557).
        if let Some(level) = b.stored_level(b.color) {
            src[..nc].fill(level);
        }
        if let Some(a) = a_idx {
            src[a] = b.color[3];
        }
        // The brush colour as a fully covered pixel stores it, where that is not plain rounding (#28550).
        let covered = (b.lab8_levels
            && (fmt.mode, fmt.sample) == (ColorMode::Lab, SampleType::U8)
            && b.mode == BlendMode::Normal
            && b.color[3] >= 1.0
            && !self.per_dab_color)
            .then(|| {
                let mut covered = src;
                covered[..3].copy_from_slice(&photocraft_color::lab8::stored_samples([src[0], src[1], src[2]]));
                covered
            });
        // 8-bit targets: the pixels the stroke changes are dithered as they are quantised, so
        // soft, low-flow strokes don't band (see `dither8`). Aliased strokes (the Pencil, the
        // Eraser's Pencil and Block modes) paint every pixel by the same amount, so they have no
        // gradient to band and are not dithered: a Pencil line at partial opacity is one flat
        // colour, as in Photoshop, not grain that a tolerance-0 Magic Wand or Paint Bucket trips on.
        let dither = fmt.sample == SampleType::U8 && !b.aliased;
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
            let composite_tile = |(key, done, region): &mut ((i32, i32), Rect, Vec<f32>)| {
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
                        if self.bitmap_threshold {
                            if m <= 0.0 || opacity * s < 0.5 {
                                continue;
                            }
                            k = 1.0;
                        }
                        if let Some(opacity) = b.threshold_selection {
                            // The selection decides whether the pixel paints, never how much: a
                            // blend by its level would snap to another table colour (#27097).
                            if opacity * s < 0.5 {
                                continue;
                            }
                            k = m.min(1.0);
                        }
                        if k <= 0.0 {
                            continue;
                        }
                        if b.threshold_opacity {
                            // A 50 % switch (#17557) on coverage × opacity × selection: below 0.5
                            // the pixel is left alone, from 0.5 up it takes the full colour, never
                            // a blend.
                            if k < 0.5 {
                                continue;
                            }
                            k = 1.0;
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
                                dither8(px, x, y, b.seed);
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
                            let src = covered.as_ref().filter(|_| k >= 1.0).unwrap_or(&src);
                            over_native(&fmt, px, &src[..n], k, lock_transparency);
                        } else if b.native_multiply && b.mode == BlendMode::Multiply && matches!(fmt.mode, ColorMode::Cmyk | ColorMode::Lab) {
                            multiply_native(&fmt, px, &src, a_idx, k, lock_transparency);
                        } else {
                            let d = to_rgba(&fmt, px);
                            let sr = to_rgba(&fmt, &src[..n]);
                            // Below full strength the special eight scale the brush colour before
                            // the blend, as a layer's Fill (#31888). A 32-bit target fades the
                            // finished blend in these modes too, as measured.
                            let o = match (fmt.sample == SampleType::F32, lock_transparency) {
                                (false, false) => blend::composite_fill(b.mode, d, sr, k),
                                (false, true) => blend::composite_fill_atop(b.mode, d, sr, k),
                                (true, false) => blend::composite(b.mode, d, sr, k),
                                (true, true) => blend::composite_atop(b.mode, d, sr, k),
                            };
                            let mut enc = [0.0f32; 8];
                            from_rgba_into(&fmt, o, &mut enc);
                            px.copy_from_slice(&enc[..n]);
                        }
                        if dither {
                            dither8(px, x, y, b.seed);
                        }
                    }
                }
                *done = tr;
            };
            for_each_item(&mut items, batch.len() * (COV_TILE * COV_TILE) as usize, |item| {
                photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || composite_tile(item))
            });
            // The tiles' rectangles are disjoint, so their writes go to the target in parallel
            // too: one thread converting a big dab's pixels back took as long as compositing
            // them on all cores (#2619).
            let written: Vec<(Rect, &[f32])> = items.iter().filter(|(_, tr, _)| !tr.is_empty()).map(|(_, tr, region)| (*tr, &region[..])).collect();
            let written_pixels = written.iter().map(|(tr, _)| tr.width() as usize * tr.height() as usize).sum();
            if parallel_write(written_pixels) {
                target.write_regions_par(&written);
            } else {
                for (tr, region) in &written {
                    target.write_region(*tr, region);
                }
            }
            dmg = written.iter().fold(dmg, |d, (tr, _)| d.union(tr));
            drop(written);
            pool.extend(items.into_iter().map(|(_, _, region)| region));
        }
        self.regions.0 = pool;
        if all { bounds } else { dmg }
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
    let renderer = StrokeRenderer::new(brush, Some(target.format()), zoom);
    render_with_renderer(target, renderer, points, selection, lock_transparency, clip)
}

/// [`render_stroke_clipped`] for Brush/Pencil Clear mode rather than the Eraser.
pub fn render_brush_clear_stroke_clipped(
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
    let renderer = StrokeRenderer::new(brush, Some(target.format()), zoom).with_brush_clear(true);
    render_with_renderer(target, renderer, points, selection, lock_transparency, clip)
}

fn render_with_renderer(
    target: &mut Surface,
    mut r: StrokeRenderer,
    points: &[StrokePoint],
    selection: Option<&Surface>,
    lock_transparency: bool,
    clip: Option<Rect>,
) -> Rect {
    if points.is_empty() {
        return Rect::EMPTY;
    }
    let pre = target.clone();
    if let Some(c) = clip {
        r = r.with_clip(c);
    }
    r.push(points);
    r.finish();
    r.composite(&pre, target, selection, lock_transparency, true)
}

/// Half the width and height of the pixels a computed tip stretched in height can paint: `reach`
/// across and `reach × height` down, turned as the dab is. `None` for an unstretched tip (it
/// keeps its square), Brush Projection or values that aren't finite.
fn tall_extent(d: &Dab, reach: f32) -> Option<(f32, f32)> {
    let height_factor = d.height_factor();
    if height_factor == 1.0 || d.proj_scale < 0.999 {
        return None;
    }
    let (sn, cs) = d.angle.sin_cos();
    let (rx, ry) = (reach * (cs.abs() + height_factor * sn.abs()), reach * (sn.abs() + height_factor * cs.abs()));
    (rx.is_finite() && ry.is_finite()).then_some((rx, ry))
}

/// Effective height over width (roundness × [`Dab::height`], above 1 for a tall tip) and minor
/// semi-axis of `d` (#17758: a 2 or 3 px computed Pencil tip is always the full square).
fn dab_axes(d: &Dab, aliased: bool, sampled: bool) -> (f32, f32) {
    let small_pencil = aliased && !sampled && (2.0..=3.0).contains(&(2.0 * d.radius).round());
    let ro = if small_pencil { 1.0 } else { d.roundness.max(0.5 / d.radius).min(1.0) };
    let rm = if small_pencil { d.radius.max(0.5) } else { (d.radius * (ro * d.height_factor()).min(1.0)).max(0.5) };
    (ro * d.height_factor(), rm)
}

// With zero angle, the transform only changes signs. For circles, any rotation preserves
// radial distance. Both cases can omit the transform (projection is excluded by the caller).
#[inline(never)]
fn rasterize_round(
    alpha: f32,
    rect: Rect,
    out: &mut [f32],
    profile: TipProfile,
    axes: (f32, f32),
    center: (f32, f32),
    (aliased, hard_ellipse, rim): (bool, bool, Option<&'static RimBand>),
) {
    let (cx, cy) = center;
    let (ro, rm) = axes;
    let w = rect.width() as usize;
    if w == 0 {
        return;
    }
    let reach = if aliased { rm } else { profile.reach().max(rm) };
    let tip = RoundTip { cx, cy, ro, rm, reach2: (reach + 0.5) * (reach + 0.5), profile, alpha, aliased, hard_ellipse, rim, x0: rect.x0, y0: rect.y0 };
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
    hard_ellipse: bool,
    /// The measured rim of an aliased tip ([`pencil_rim`]), instead of the disc of radius `rm`.
    rim: Option<&'static RimBand>,
    x0: i32,
    y0: i32,
}

impl RoundTip {
    fn new(d: &Dab, rect: Rect, profile: TipProfile, aliased: bool, rm: f32, center: (f32, f32)) -> Self {
        let (cx, cy) = center;
        let (ro, _) = dab_axes(d, aliased, false);
        let reach = if aliased { rm } else { profile.reach().max(rm) };
        Self {
            cx,
            cy,
            ro,
            rm,
            reach2: (reach + 0.5) * (reach + 0.5),
            profile,
            alpha: d.alpha,
            aliased,
            hard_ellipse: false,
            rim: None,
            x0: rect.x0,
            y0: rect.y0,
        }
    }

    /// [`row`](Self::row) of a Gaussian tip, the same bits, without a branch per pixel. A function of its own, so that it is
    /// compiled for several pixels at a time wherever `row` is inlined.
    #[inline(never)]
    fn gaussian_row(self, dy: f32, row: &mut [f32]) {
        let Self { x0, cx, ro, reach2, profile, alpha, .. } = self;
        for (xx, dst) in row.iter_mut().enumerate() {
            let dx = (x0 + xx as i32) as f32 + 0.5 - cx;
            let d2 = (dx * ro).powi(2) + dy * dy;
            let val = if d2 >= reach2 { 0.0 } else { profile.gaussian(d2.sqrt()) };
            *dst = if val <= 0.0 { 0.0 } else { val * alpha };
        }
    }

    /// Row `yy` of the tip's rectangle into `row`.
    #[inline(always)]
    fn row(self, yy: usize, row: &mut [f32]) {
        let dy = (self.y0 + yy as i32) as f32 + 0.5 - self.cy;
        if let Some(rim) = self.rim {
            // The dab's centre is a pixel centre or corner, so the doubled offsets are whole.
            let b = (2.0 * dy).round() as i32;
            for (xx, dst) in row.iter_mut().enumerate() {
                let dx = (self.x0 + xx as i32) as f32 + 0.5 - self.cx;
                *dst = if rim.covers((2.0 * dx).round() as i32, b) { self.alpha } else { 0.0 };
            }
        } else if self.aliased {
            for (xx, dst) in row.iter_mut().enumerate() {
                let dx = (self.x0 + xx as i32) as f32 + 0.5 - self.cx;
                let d2 = (dx * self.ro).powi(2) + dy * dy;
                *dst = if d2 < self.reach2 && d2.sqrt() <= self.rm { self.alpha } else { 0.0 };
            }
        } else if self.profile.has_gaussian_rows() && !self.hard_ellipse {
            self.gaussian_row(dy, row);
        } else {
            for (xx, dst) in row.iter_mut().enumerate() {
                let dx = (self.x0 + xx as i32) as f32 + 0.5 - self.cx;
                let d2 = (dx * self.ro).powi(2) + dy * dy;
                let val = if d2 >= self.reach2 {
                    0.0
                } else if self.hard_ellipse {
                    hard_ellipse_coverage(dx, dy, (self.ro, 1.0), self.rm, d2.sqrt())
                } else {
                    self.profile.falloff(d2.sqrt())
                };
                *dst = if val <= 0.0 { 0.0 } else { val * self.alpha };
            }
        }
    }
}

/// The six Pencil tips measured in the reference for #17759: (size, angle in degrees, roundness) =
/// 4, 5, 6, 7 and 9 px at 30° / 25 %, and 5 px at 45° / 50 %. Other thin rotated tips were not
/// measured and keep the plain ellipse test.
fn measured_thin_tip(r: f32, ro: f32, angle: f32) -> bool {
    const SIZES_30_25: [f32; 5] = [4.0, 5.0, 6.0, 7.0, 9.0];
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let size = r * 2.0;
    let deg = angle.to_degrees();
    (near(deg, 30.0) && near(ro, 0.25) && SIZES_30_25.iter().any(|&n| near(size, n))) || (near(deg, 45.0) && near(ro, 0.5) && near(size, 5.0))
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
    /// The square of a [`one_pixel_tip`], instead of the round tip's samples.
    unit: bool,
    hard_ellipse: bool,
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
    ro: f32,
    rm: f32,
    profile: TipProfile,
    reach2: f32,
    small_reach2: f32,
    level: usize,
    /// The measured mapping below the tip's defined size, instead of `level`.
    reduced: Option<ReducedTip>,
    inv_scale: f32,
    tw: f32,
    th: f32,
    hot_x: f32,
    hot_y: f32,
    /// The Eraser's Block square `[x0, y0, x1, y1]` (see [`block_square`]), with a square tip.
    block: [i32; 4],
    /// Tests: scan every pixel of the row (read on the calling thread, see [`FULL_SCAN`]).
    full_scan: bool,
    /// The measured rim of an aliased tip ([`pencil_rim`]), instead of the disc of radius `rm`.
    rim: Option<&'static RimBand>,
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
        // A reduced dab's rectangle is already its footprint.
        if self.full_scan || self.reduced.is_some() || self.mips.is_none() || (self.aliased && self.ctx.brush.square) {
            return (0, w);
        }
        let at = |dx: f32| {
            let (u, v) = self.to_tip(dx, dy);
            (f64::from(u * self.inv_scale + self.hot_x), f64::from(-(v / self.ro) * self.inv_scale + self.hot_y))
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

    /// [`row`](Self::row) of a computed Gaussian tip, the same bits: the tip over the whole row first, without a branch
    /// per pixel, so that several pixels are computed at a time; then the Texture on the pixels it covers.
    fn gaussian_row(self, y: i32, dy: f32, row: &mut [f32], depth_row: Option<&mut [f32]>) {
        let Self { ctx, d, x0, cx, ro, rm, profile, reach2, .. } = self;
        let b = &ctx.brush;
        // The axis weights of `row`: a compressed tip (`ro` below 1) weighs its width by `ro`, a tall one weighs
        // its height by `1 / ro`, so the extra length is kept.
        let (ax, ay) = (ro.min(1.0), (1.0 / ro).min(1.0));
        let distance2 = |xx: usize| {
            let (u, v) = self.to_tip((x0 + xx as i32) as f32 + 0.5 - cx, dy);
            (u * ax).powi(2) + (v * ay).powi(2)
        };
        for (xx, val) in row.iter_mut().enumerate() {
            let d2 = distance2(xx);
            let dd = d2.sqrt();
            *val = if d2 >= reach2 || dd >= profile.reach() + 0.5 { 0.0 } else { profile.gaussian(dd) };
        }
        if let Some(depth_row) = depth_row {
            for (xx, (slot, val)) in depth_row.iter_mut().zip(row.iter()).enumerate() {
                let depth = (1.0 - distance2(xx).sqrt() / rm.max(0.5)).clamp(0.0, 1.0);
                *slot = if *val > 0.0 { depth } else { 0.0 };
            }
        }
        if let Some(p) = ctx.texture.as_ref().filter(|_| self.tex_tip) {
            // At 100 % the pattern's row is read along instead of wrapping both coordinates for every pixel.
            let mut texels = (b.texture.scale == 1.0).then(|| {
                let start = y.rem_euclid(p.height as i32) as usize * p.width;
                p.data[start..start + p.width].iter().cycle().skip(x0.rem_euclid(p.width as i32) as usize)
            });
            for (x, val) in (x0..).zip(row.iter_mut()) {
                let texel = texels.as_mut().and_then(Iterator::next);
                if *val > 0.0 {
                    let texel = texel.copied().unwrap_or_else(|| ctx.texture_at(x, y));
                    *val = texture_combine_for_tip(b.texture.mode, *val, texel, d.depth, b.hardness >= 1.0);
                }
            }
        }
        for val in row {
            *val = if *val > 0.0 { *val * d.alpha } else { 0.0 };
        }
    }

    /// Row `yy` of the dab's rectangle into `row` (and its depth into `depth_row`).
    #[inline(always)]
    fn row(self, yy: usize, row: &mut [f32], mut depth_row: Option<&mut [f32]>) {
        let Self {
            ctx,
            d,
            mips,
            x0,
            y0,
            aliased,
            small,
            unit,
            hard_ellipse,
            noise,
            tex_tip,
            wet,
            cx,
            cy,
            ro,
            rm,
            profile,
            reach2,
            small_reach2,
            level,
            reduced,
            inv_scale,
            tw,
            th,
            hot_x,
            hot_y,
            block,
            rim,
            ..
        } = self;
        let b = &ctx.brush;
        let wet_measured = wet && ctx.wet_hardness().is_some();
        let y = y0 + yy as i32;
        // Weights of the tip's two axes in the distance, in units of its minor semi-axis: `ro` is
        // the height over the width.
        let (ax, ay) = (ro.min(1.0), (1.0 / ro).min(1.0));
        let dy = y as f32 + 0.5 - cy;
        if mips.is_none() && !(small || aliased || hard_ellipse || noise || wet) && profile.has_gaussian_rows() {
            self.gaussian_row(y, dy, row, depth_row);
            return;
        }
        let (first, end) = self.sampled_run(dy, row.len());
        for (xx, dst) in row.iter_mut().enumerate().take(end).skip(first) {
            let x = x0 + xx as i32;
            let dx = x as f32 + 0.5 - cx;
            let (u, v) = self.to_tip(dx, dy);
            let (mut val, rn) = match mips {
                // Block: the whole-pixel square, hard (the Eraser's Block mode).
                _ if aliased && b.square => {
                    let [bx0, by0, bx1, by1] = block;
                    if x < bx0 || x >= bx1 || y < by0 || y >= by1 {
                        continue;
                    }
                    (1.0, 0.0)
                }
                None if unit => ((1.0 - dx.abs()).max(0.0) * (1.0 - dy.abs()).max(0.0), dx.hypot(dy) / rm),
                None if small => {
                    let d2 = (u * ax).powi(2) + (v * ay).powi(2);
                    if d2 >= small_reach2 {
                        continue;
                    }
                    let mut sum = 0.0;
                    for sy in SUBPIXEL {
                        for sx in SUBPIXEL {
                            let (su, sv) = self.to_tip(dx + sx, dy + sy);
                            let sd = ((su * ax).powi(2) + (sv * ay).powi(2)).sqrt();
                            // Each sample takes the tip's own edge, so the covered area
                            // changes smoothly with the dab's position.
                            sum += profile.falloff(sd);
                        }
                    }
                    (sum / (SUBPIXEL.len() * SUBPIXEL.len()) as f32, d2.sqrt() / rm)
                }
                // The reference's Pencil keeps a squashed tip at least 3 px across its short axis
                // (the long axis stays the tip's size), so a thin rotated tip isn't a broken line
                // (#17759). Only the six tips measured there take this; every other tip (sizes 2
                // and 3, tips already 3 px across, angle 0, and unmeasured thin tips) keeps the
                // test below. The tip is picked by its own roundness: `ro` is raised to 0.5 / radius,
                // which turns a 10 % tip of size 4 into 25 %.
                None if aliased
                    && ro < 1.0
                    && d.height_factor() == 1.0
                    && d.angle != 0.0
                    && d.radius > 1.5
                    && d.radius * ro < 1.5
                    && measured_thin_tip(d.radius, d.roundness, d.angle) =>
                {
                    let e2 = (u / d.radius).powi(2) + (v / 1.5).powi(2);
                    if e2.is_nan() || e2 > 1.0 {
                        continue;
                    }
                    (1.0, e2.sqrt())
                }
                None => {
                    let d2 = (u * ax).powi(2) + (v * ay).powi(2);
                    if d2 >= reach2 {
                        continue;
                    }
                    let dd = d2.sqrt();
                    let val = if let Some(rim) = rim {
                        if rim.covers((2.0 * u).round() as i32, (2.0 * v).round() as i32) { 1.0 } else { 0.0 }
                    } else if aliased {
                        if dd <= rm { 1.0 } else { 0.0 }
                    } else if hard_ellipse {
                        hard_ellipse_coverage(u, v, (ax, ay), rm, dd)
                    } else {
                        profile.coverage(dd)
                    };
                    // A 32-bit aliased tip can have radius 0 (one pixel or none).
                    (val, dd / rm.max(0.5))
                }
                Some(m) if reduced.is_some() => {
                    let Some(s) = reduced.and_then(|r| r.sample(m, dx, dy)) else { continue };
                    (s, 1.0 - s)
                }
                Some(m) => {
                    let (px, py) = (u * inv_scale + hot_x, -(v / ro) * inv_scale + hot_y);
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
                val = wet_coverage(val, rn, wet_measured);
            }
            if let Some(slot) = depth_row.as_deref_mut().and_then(|dp| dp.get_mut(xx)) {
                *slot = (1.0 - rn).clamp(0.0, 1.0);
            }
            *dst = val * d.alpha;
        }
    }
}

/// First-order signed distance to the ellipse, in document pixels. Using the compressed radial
/// distance as the edge width stretches a 1 px shoulder along the long axis (#18101).
#[inline]
fn hard_ellipse_coverage(u: f32, v: f32, (ax, ay): (f32, f32), minor_radius: f32, distance: f32) -> f32 {
    // A non-finite transform must not take the finite centre's zero-gradient fallback.
    if !distance.is_finite() {
        return 0.0;
    }
    // Only the narrow edge needs a normal; the compressed distance bounds the physical one.
    if distance < minor_radius - 1.0 {
        return 1.0;
    }
    if distance > minor_radius + 1.0 {
        return 0.0;
    }
    let gradient = (u * ax * ax).hypot(v * ay * ay);
    if gradient > 0.0 { (0.5 + (minor_radius - distance) * distance / gradient).clamp(0.0, 1.0) } else { 1.0 }
}

#[cfg(test)]
#[path = "elliptic_tip_hard_edge_tests.rs"]
mod elliptic_tip_hard_edge_tests;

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

#[cfg(test)]
#[path = "sampled_tip_hot_spot_tests.rs"]
mod sampled_tip_hot_spot_tests;

#[cfg(test)]
#[path = "sampled_tip_downscale_tests.rs"]
mod sampled_tip_downscale_tests;

#[cfg(test)]
#[path = "pencil_32bit_tip_tests.rs"]
mod pencil_32bit_tip_tests;

#[cfg(test)]
#[path = "pencil_disc_rim_tests.rs"]
mod pencil_disc_rim_tests;

#[cfg(test)]
#[path = "pencil_low_hardness_rim_tests.rs"]
mod pencil_low_hardness_rim_tests;

#[cfg(test)]
#[path = "block_square_tests.rs"]
mod block_square_tests;
