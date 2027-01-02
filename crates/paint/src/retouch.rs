//! Generic dab-driven stroke machinery for the retouching tools (Clone Stamp, Healing Brush, Spot
//! Healing, Dodge/Burn/Sponge, Blur/Sharpen, Smudge, History Brush).
//!
//! Two stroke shapes cover every retouching tool:
//!
//! * **Accumulate, then composite** ([`stroke_coverage`] + [`apply_coverage`]): the stroke's dabs build
//!   up one coverage map (flow builds up, capped at 1), and a *paint image* computed once from the
//!   pre-stroke state (a cloned source, a healed patch, an earlier history state…) is composited
//!   through it at the stroke's opacity. Pixels painted earlier in the same stroke are never re-sampled.
//! * **Sequential dabs** ([`apply_dab_stroke`]): each dab edits a working copy in place (so dab *n*
//!   sees the result of dab *n − 1*, as Dodge, Blur or Smudge need), and the finished working copy is
//!   mixed back at the stroke's opacity.
//!
//! All pixel data here is the surface's *native* channels as normalised `f32` (any depth, any colour
//! model); colour-space-specific work happens in the callbacks.

use photocraft_color::{BlendMode, PixelFormat, SampleType};
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::{Surface, from_rgba_into, to_rgba};

use crate::{Dab, Stroke, dab_coverage, dabs};

/// A rectangle of native-channel pixels (`rect.width() × rect.height() × ch` floats, row-major).
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub rect: Rect,
    pub ch: usize,
    pub data: Vec<f32>,
}

impl Region {
    /// A zeroed region.
    pub fn new(rect: Rect, ch: usize) -> Self {
        Self { rect, ch, data: vec![0.0; rect.width() as usize * rect.height() as usize * ch] }
    }
    /// Read `rect` from a surface.
    pub fn read(s: &Surface, rect: Rect) -> Self {
        Self { rect, ch: s.channels(), data: s.read_region(rect) }
    }
    pub fn width(&self) -> usize {
        self.rect.width() as usize
    }
    pub fn height(&self) -> usize {
        self.rect.height() as usize
    }
    /// Pixel index of document coordinate `(x, y)` (must lie inside `rect`).
    #[inline]
    pub fn index(&self, x: i32, y: i32) -> usize {
        (y - self.rect.y0) as usize * self.width() + (x - self.rect.x0) as usize
    }
    #[inline]
    pub fn px(&self, x: i32, y: i32) -> &[f32] {
        let i = self.index(x, y) * self.ch;
        &self.data[i..i + self.ch]
    }
    #[inline]
    pub fn px_mut(&mut self, x: i32, y: i32) -> &mut [f32] {
        let i = self.index(x, y) * self.ch;
        let n = self.ch;
        &mut self.data[i..i + n]
    }
    /// Copy of the sub-rectangle `r` (clipped to this region).
    pub fn crop(&self, r: Rect) -> Region {
        let r = r.intersect(&self.rect);
        let mut out = Region::new(r, self.ch);
        let (w, n) = (r.width() as usize, self.ch);
        for y in r.y0..r.y1 {
            let s = self.index(r.x0, y) * n;
            let d = (y - r.y0) as usize * w * n;
            out.data[d..d + w * n].copy_from_slice(&self.data[s..s + w * n]);
        }
        out
    }
    /// Write this region into a surface.
    pub fn write(&self, s: &mut Surface) {
        s.write_region(self.rect, &self.data);
    }
}

/// One dab's footprint: coverage (hardness falloff × dab alpha) over its bounding rectangle.
#[derive(Clone, Debug, PartialEq)]
pub struct Footprint {
    pub dab: Dab,
    /// Position of the dab in the stroke (0 = first).
    pub index: usize,
    pub rect: Rect,
    /// `rect.width() × rect.height()` coverage values in 0..1 (already multiplied by flow/pressure).
    pub cov: Vec<f32>,
    /// `cov` with the tip's own edge forced to full coverage: the dab's non-edge modulation (per-tip
    /// Texture combine × Wet Edges at the dab's depth, or for a measured plain round tip the Wet Edges
    /// coverage curve on the dab's own coverage, at least one half) times flow/pressure, per pixel (#13160).
    /// `None` when the brush carries neither, and for every footprint not built by a runner that
    /// asks for the map ([`crate::BrushContext::footprint_with_mods`], [`apply_color_replacement_dab_stroke`]):
    /// the modulation is then 1 and the value is the dab's alpha.
    pub mods: Option<Vec<f32>>,
}

impl Footprint {
    #[inline]
    pub fn at(&self, x: i32, y: i32) -> f32 {
        self.cov[(y - self.rect.y0) as usize * self.rect.width() as usize + (x - self.rect.x0) as usize]
    }

    /// The dab's strength at (x, y) with the tip's edge fully covering the pixel, modulations kept
    /// (#13160; see [`Footprint::mods`]).
    #[inline]
    pub fn modulated_at(&self, x: i32, y: i32) -> f32 {
        match &self.mods {
            Some(m) => m[(y - self.rect.y0) as usize * self.rect.width() as usize + (x - self.rect.x0) as usize],
            None => self.dab.alpha,
        }
    }
}

/// Bounding rectangle of a dab (1 px of anti-aliasing slack included).
pub fn dab_rect(d: &Dab) -> Rect {
    crate::render::rect_around(d, d.radius)
}

/// Rasterize one dab's coverage.
pub fn footprint(d: &Dab, index: usize, hardness: f32) -> Footprint {
    // A soft tip paints past its nominal radius.
    let rect = crate::render::rect_around(d, crate::tip_reach(d.radius, hardness).max(d.radius));
    let (cx, cy) = (d.center.x as f32, d.center.y as f32);
    let mut cov = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
    for y in rect.y0..rect.y1 {
        for x in rect.x0..rect.x1 {
            let dist = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            cov.push(dab_coverage(dist, d.radius, hardness) * d.alpha);
        }
    }
    Footprint { dab: *d, index, rect, cov, mods: None }
}

/// Union of the dabs' rectangles.
pub fn stroke_bounds(ds: &[Dab]) -> Rect {
    ds.iter().fold(Rect::EMPTY, |r, d| r.union(&dab_rect(d)))
}

/// Accumulated coverage of a whole stroke: dabs build up (`c ← c + d·(ceil − c)`, "flow"), capped at
/// each dab's opacity ceiling; stroke-level masks (dual brush, texture) applied. Returns the stroke
/// bounds and `width × height` coverage values. Uses the full brush engine (tips and dynamics).
pub fn stroke_coverage(stroke: &Stroke) -> (Rect, Vec<f32>) {
    let mut r = crate::StrokeRenderer::new(&stroke.brush, None, 1.0);
    r.push(&stroke.points);
    r.finish();
    r.dense_coverage()
}

/// [`stroke_coverage`] that admits the **rendered** extent before it is made dense: `None` when the
/// stroke covers more than `max_pixels`.
///
/// Two gates, because the precise one cannot come first. The stroke's points are checked against
/// the budget before anything is drawn: their box is a lower bound on where the dabs land, so a
/// stroke already too wide there cannot fit however it renders. Only then is it rendered, and the
/// bounds read from the tiles, after tips, dynamics and scattering have placed every dab, so the
/// decision is made on the stroke's real extent rather than on an estimate. Only then is the
/// `width × height` buffer allocated.
///
/// Rendering is tiled and holds only the tiles the dabs touch, but that is not the same as cheap:
/// a two-point stroke spanning the accepted coordinate range fills 93,754 of them, 1.5 GB, which
/// is why the cheap gate exists at all.
pub fn stroke_coverage_within(stroke: &Stroke, max_pixels: u64) -> Option<(Rect, Vec<f32>)> {
    bounded_coverage(stroke, max_pixels, crate::StrokeRenderer::new(&stroke.brush, None, 1.0), false)
}

/// Bounded stroke coverage with a clock that runs only while the brush is held still.
pub fn stationary_airbrush_coverage_within(stroke: &Stroke, max_pixels: u64) -> Option<(Rect, Vec<f32>)> {
    let renderer = crate::StrokeRenderer::new(&stroke.brush, None, 1.0).with_stationary_airbrush();
    bounded_coverage(stroke, max_pixels, renderer, true)
}

/// History Brush's coverage with the same extent admission as [`stroke_coverage_within`].
/// Live strokes use [`crate::StrokeRenderer::for_history_brush`] for the identical dab policy.
pub fn history_brush_coverage_within(stroke: &Stroke, max_pixels: u64) -> Option<(Rect, Vec<f32>)> {
    bounded_coverage(stroke, max_pixels, crate::StrokeRenderer::for_history_brush(&stroke.brush), false)
}

/// Admits the rendered extent before making a dense coverage buffer. A caller can supply the
/// same renderer it uses for live previews so the replay uses the same brush policy.
pub fn coverage_with_renderer(stroke: &Stroke, max_pixels: u64, r: crate::StrokeRenderer) -> Option<(Rect, Vec<f32>)> {
    bounded_coverage(stroke, max_pixels, r, false)
}

/// [`coverage_with_renderer`]; with `require_complete`, a stroke whose renderer ran out of its dab
/// budget has no coverage rather than a partial one.
fn bounded_coverage(stroke: &Stroke, max_pixels: u64, mut r: crate::StrokeRenderer, require_complete: bool) -> Option<(Rect, Vec<f32>)> {
    // Rendering is what the budget is for, so it cannot be the first thing that happens: the
    // tiles are built by `push` and held until the dense buffer is made, and a two-point stroke
    // spanning the accepted coordinate range fills 93,754 of them (1.5 GB) before the check
    // below ever runs. The points' own box is a lower bound on where the dabs land, so a stroke
    // already too wide at its points cannot fit however it renders, and can be refused without
    // rendering at all. Loose on purpose: it only has to catch the absurd ones.
    if points_extent(stroke) > max_pixels {
        return None;
    }
    r.push(&stroke.points);
    r.finish();
    if require_complete && r.budget_exhausted() {
        return None;
    }
    let b = r.bounds();
    if u64::from(b.width()).saturating_mul(u64::from(b.height())) > max_pixels {
        return None;
    }
    Some(r.dense_coverage())
}

/// A lower bound on the pixels [`stroke_coverage_within`] will cover: the box the stroke's input
/// points span, grown by half the tip, so a single-point stroke still counts the dab it draws.
///
/// Grown on @FredApps's #8707 review: without the tip the box is a bound only for a zero-size
/// tip, so the gate refused less than it safely could.
///
/// **What "lower bound" is worth here**, since the comment this replaces claimed more than the
/// code does. It said scattering "only moves dabs further out", and that is not so. A dab is
/// displaced by `rand_signed * jitter * radius` (`dynamics.rs`), radially when `both_axes` is set
/// and otherwise perpendicular to the direction of travel, and the sign is random either way. On
/// an axis-aligned stroke perpendicular scatter only widens the box, but on a diagonal one it has
/// a component along each axis, so the outermost dab can be pulled inward and the rendered extent
/// can come in under this box by up to `jitter` radii.
///
/// That costs nothing for the job this does: it gates strokes spanning hundreds of thousands of
/// pixels, where a few radii cannot close the gap, and the exact extent is measured from the tiles
/// straight afterwards. It is not a bound to build anything exact on.
fn points_extent(stroke: &Stroke) -> u64 {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in &stroke.points {
        if !p.x.is_finite() || !p.y.is_finite() {
            continue;
        }
        (x0, y0) = (x0.min(p.x), y0.min(p.y));
        (x1, y1) = (x1.max(p.x), y1.max(p.y));
    }
    if x1 < x0 || y1 < y0 {
        return 0;
    }
    // The tip reaches its radius past the outermost point on each side (@FredApps, #8707 review):
    // without it the box is a bound only for a zero-size tip, and the gate refuses less than it
    // safely could.
    //
    // The floor is the renderer's own: `dynamics.rs` draws at `(diameter / 2.0).max(0.5)`, so a
    // size of zero, negative or non-finite still puts down a half-pixel radius. Without the floor
    // such a stroke measured as spanning nothing at all and walked straight through this gate
    // into the tiles. Note the floor belongs on the radius, not on the size: `size.max(0.5) / 2.0`
    // would give a quarter pixel, half of what is actually drawn. `f64::max` returns the other
    // operand for a NaN, so a non-finite size lands on the floor rather than poisoning the box.
    let grow = (f64::from(stroke.brush.size) / 2.0).max(0.5);
    let (x0, y0, x1, y1) = (x0 - grow, y0 - grow, x1 + grow, y1 + grow);
    // `as` on an out-of-range or non-finite f64 saturates, which is the answer wanted here.
    let side = |lo: f64, hi: f64| (hi - lo).max(0.0).ceil().min(u64::MAX as f64) as u64;
    side(x0, x1).saturating_mul(side(y0, y1))
}

#[cfg(test)]
#[path = "history_brush_light_pressure_tests.rs"]
mod history_brush_light_pressure_tests;

/// Index of the alpha channel, if the format has one.
#[inline]
pub fn alpha_index(fmt: &PixelFormat) -> Option<usize> {
    fmt.alpha.then(|| fmt.mode.color_channels())
}

/// Normal-mode "source over destination" at coverage `k`, in native channels (colour channels are
/// channel-agnostic, so this works for RGB, Gray, CMYK, Lab… at any depth).
#[inline]
pub fn over_native(fmt: &PixelFormat, dst: &mut [f32], src: &[f32], k: f32, lock_transparency: bool) {
    match alpha_index(fmt) {
        Some(a) => {
            let (da, sa) = (dst[a], src[a] * k);
            // Zero-weight source-over must preserve even the native float channel bits.
            if sa <= 0.0 {
                return;
            }
            if lock_transparency {
                // Alpha kept: source atop, the colour moves by the source alpha alone (#5783).
                for c in 0..a {
                    dst[c] += (src[c] - dst[c]) * sa;
                }
                return;
            }
            let oa = sa + da * (1.0 - sa);
            if oa > 0.0 {
                for c in 0..a {
                    dst[c] = (src[c] * sa + dst[c] * da * (1.0 - sa)) / oa;
                }
            }
            dst[a] = oa;
        }
        None => {
            for c in 0..dst.len() {
                dst[c] += (src[c] - dst[c]) * k;
            }
        }
    }
}

/// Parameters for compositing a coverage map onto a target surface.
pub struct CoverageMix<'a> {
    pub rect: Rect,
    pub cov: &'a [f32],
    pub opacity: f32,
    pub selection: Option<&'a Surface>,
    pub lock_transparency: bool,
}

/// Composite a paint image through a coverage map onto `target`.
///
/// `paint` must cover `rect`; `cov` has one value per pixel of `rect`. The per-pixel weight is
/// `cov × opacity × selection`. Non-normal blend modes composite in straight RGBA (W3C formula).
#[allow(clippy::too_many_arguments)]
pub fn apply_coverage(
    target: &mut Surface,
    rect: Rect,
    cov: &[f32],
    opacity: f32,
    selection: Option<&Surface>,
    lock_transparency: bool,
    paint: &Region,
    blend: BlendMode,
) -> Rect {
    composite_coverage(target, &CoverageMix { rect, cov, opacity, selection, lock_transparency }, paint, blend, false, false, None)
}

/// [`apply_coverage`] for the History Brush (#14701): in Normal mode the paint image *replaces*
/// the pixels at the per-pixel weight (a premultiplied mix, alpha included), so a transparent
/// source pixel clears what is there instead of leaving it under the restored pixels. The special
/// eight blend modes scale the source by the weight before the blend, as the Brush does (#33979),
/// except on 32-bit targets and in Difference on 16-bit ones (the Brush still scales there,
/// #34331). Everything else, Normal mode under locked transparency or without alpha included,
/// composites as [`apply_coverage`] does.
#[allow(clippy::too_many_arguments)]
pub fn restore_coverage(
    target: &mut Surface,
    rect: Rect,
    cov: &[f32],
    opacity: f32,
    selection: Option<&Surface>,
    lock_transparency: bool,
    paint: &Region,
    blend: BlendMode,
) -> Rect {
    composite_coverage(target, &CoverageMix { rect, cov, opacity, selection, lock_transparency }, paint, blend, true, false, None)
}

/// [`restore_coverage`] with a 50 % all-or-nothing threshold for Indexed Color and Bitmap
/// documents (#17837): pixels whose effective weight `cov x opacity x selection` is below 0.5 are
/// left untouched; pixels at 0.5 or above composite at full weight `1.0`, never partially blended.
pub fn restore_coverage_threshold(target: &mut Surface, mix: &CoverageMix<'_>, paint: &Region, blend: BlendMode) -> Rect {
    composite_coverage(target, mix, paint, blend, true, true, None)
}

/// [`restore_coverage`] in Dissolve mode (#17839): each pixel is either left alone or replaced by
/// its whole source pixel with probability `cov x opacity x selection`, never blended.
pub fn restore_coverage_dissolve(target: &mut Surface, mix: &CoverageMix<'_>, paint: &Region, seed: u64) -> Rect {
    composite_coverage(target, mix, paint, BlendMode::Dissolve, true, false, Some(seed))
}

fn composite_coverage(
    target: &mut Surface,
    mix: &CoverageMix<'_>,
    paint: &Region,
    blend: BlendMode,
    replace: bool,
    threshold: bool,
    dissolve_seed: Option<u64>,
) -> Rect {
    let CoverageMix { rect, cov, opacity, selection, lock_transparency } = *mix;
    if rect.is_empty() {
        return Rect::EMPTY;
    }
    let fmt = target.format();
    let n = fmt.channels();
    let mut region = target.read_region(rect);
    let w = rect.width() as usize;
    let a = alpha_index(&fmt);
    // The selection row under the current coverage row, read once per row.
    let mut sel_row = vec![1.0f32; if selection.is_some() { w } else { 0 }];
    let mut sel_y = None;
    for (i, c) in cov.iter().enumerate() {
        let x = rect.x0 + (i % w) as i32;
        let y = rect.y0 + (i / w) as i32;
        let sel = match selection {
            Some(s) => {
                if sel_y != Some(y) {
                    s.sample_row_strided(y, rect.x0, 1, 0, &mut sel_row);
                    sel_y = Some(y);
                }
                sel_row.get(i % w).copied().unwrap_or(1.0)
            }
            None => 1.0,
        };
        let mut k = (c * opacity * sel).min(1.0);
        if threshold {
            if k < 0.5 {
                continue;
            }
            k = 1.0;
        } else if k <= 0.0 {
            continue;
        }
        if let Some(seed) = dissolve_seed {
            if crate::rng::hash2(x, y, seed) >= k {
                continue;
            }
            k = 1.0;
        }
        let px = &mut region[i * n..(i + 1) * n];
        if lock_transparency && a.is_some_and(|a| px[a] <= 0.0) {
            continue;
        }
        let src = paint.px(x, y);
        if blend == BlendMode::Normal || dissolve_seed.is_some() {
            match a {
                Some(a) if replace && !lock_transparency => mix_premultiplied(px, src, a, k),
                // A scattered pixel under Lock Transparent Pixels takes the source colour whole and
                // keeps its alpha: blending by a partial source alpha would leave the palette (#17839).
                Some(a) if dissolve_seed.is_some() => {
                    if src.get(a).is_some_and(|&sa| sa > 0.0)
                        && let (Some(d), Some(s)) = (px.get_mut(..a), src.get(..a))
                    {
                        d.copy_from_slice(s);
                    }
                }
                _ => over_native(&fmt, px, src, k, lock_transparency),
            }
        } else {
            // A transparent source cannot paint. Skip it before an RGB round trip changes
            // untouched native CMYK/Lab values; Normal handles zero weight in over_native.
            if a.and_then(|a| src.get(a)).is_some_and(|alpha| *alpha <= 0.0) {
                continue;
            }
            let d = to_rgba(&fmt, px);
            let s = to_rgba(&fmt, src);
            // A 32-bit target fades the finished blend in the special eight too, as the Brush does. A
            // 16-bit one does so in Difference, as measured (#33979).
            let fades = fmt.sample == SampleType::F32 || (fmt.sample == SampleType::U16 && blend == BlendMode::Difference);
            let o = match (replace && !fades, lock_transparency) {
                (true, false) => photocraft_color::blend::composite_fill(blend, d, s, k),
                (true, true) => photocraft_color::blend::composite_fill_atop(blend, d, s, k),
                (false, false) => photocraft_color::blend::composite(blend, d, s, k),
                (false, true) => photocraft_color::blend::composite_atop(blend, d, s, k),
            };
            let mut enc = [0.0f32; 8];
            from_rgba_into(&fmt, o, &mut enc);
            px.copy_from_slice(&enc[..n]);
        }
    }
    target.write_region(rect, &region);
    rect
}

/// Pixels [`apply_dab_stroke`] copies for `stroke` with `halo`: the rendered union of its dabs
/// (after tips, dynamics and scattering place them) grown by the halo. Callers refuse an oversized
/// stroke with this before the dense working copy is read (#8666).
pub fn dab_stroke_area(stroke: &Stroke, halo: i32) -> u64 {
    dabs_area(stroke, &dabs(stroke), halo)
}

/// [`dab_stroke_area`] of the dabs [`apply_color_replacement`] paints, which leave the stroke's
/// very end open.
///
/// [`apply_color_replacement`]: crate::replace::apply_color_replacement
pub fn color_replacement_area(stroke: &Stroke) -> u64 {
    dabs_area(stroke, &crate::dabs_with(stroke, crate::dynamics::DabGenerator::new(&stroke.brush, 1.0).for_color_replacement()), 0)
}

/// [`dab_stroke_area`] of the dabs [`apply_dab_stroke_at_press`] paints.
pub fn dab_stroke_area_at_press(stroke: &Stroke, halo: i32) -> u64 {
    dabs_area(stroke, &crate::dabs_with(stroke, crate::dynamics::DabGenerator::new(&stroke.brush, 1.0).at_press()), halo)
}

fn dabs_area(stroke: &Stroke, ds: &[crate::Dab], halo: i32) -> u64 {
    let ctx = crate::BrushContext::new(&stroke.brush);
    let b = ds.iter().fold(Rect::EMPTY, |r, d| r.union(&ctx.dab_rect(d, false)));
    if b.is_empty() {
        return 0;
    }
    let grow = u64::from(halo.unsigned_abs()).saturating_mul(2);
    (u64::from(b.width()).saturating_add(grow)).saturating_mul(u64::from(b.height()).saturating_add(grow))
}

/// Run a sequential-dab stroke: `effect(work, footprint)` edits the working copy for each dab in
/// order; the result is mixed back at `stroke.brush.opacity × selection`.
///
/// The working copy covers the stroke bounds grown by `halo` pixels so neighbourhood effects (blur,
/// sharpen) can read around each dab; only the stroke bounds are written back. With
/// `lock_transparency`, alpha is preserved. Returns the damaged rectangle, or [`StrokeTooLarge`]
/// when the working copy would not fit the budget (nothing is painted).
pub fn apply_dab_stroke(
    target: &mut Surface,
    stroke: &Stroke,
    selection: Option<&Surface>,
    lock_transparency: bool,
    halo: i32,
    effect: impl FnMut(&mut Region, &Footprint),
) -> Result<Rect, StrokeTooLarge> {
    apply_dab_stroke_opts(target, stroke, selection, lock_transparency, halo, DabStrokeMode::Plain, effect)
}

/// [`apply_dab_stroke`] with the first dab laid at the press ([`crate::dynamics::DabGenerator::at_press`]),
/// for the retouching tools: their live stroke has no finishing preview, so a first dab held for
/// the stroke's direction would not show until the pointer moves on.
pub fn apply_dab_stroke_at_press(
    target: &mut Surface,
    stroke: &Stroke,
    selection: Option<&Surface>,
    lock_transparency: bool,
    halo: i32,
    effect: impl FnMut(&mut Region, &Footprint),
) -> Result<Rect, StrokeTooLarge> {
    apply_dab_stroke_opts(target, stroke, selection, lock_transparency, halo, DabStrokeMode::AtPress, effect)
}

/// Run Color Replacement dabs, which leave the stroke's very end open
/// ([`crate::dynamics::DabGenerator::for_color_replacement`], #12524). With `mods`, each
/// [`Footprint`] also carries the dab's modulation map ([`Footprint::mods`]): with Anti-alias off
/// the effect hardens the tip's edge and must keep the rest of the dab's strength (#13160). The
/// map costs a second rasterising pass per dab.
pub fn apply_color_replacement_dab_stroke(
    target: &mut Surface,
    stroke: &Stroke,
    selection: Option<&Surface>,
    lock_transparency: bool,
    mods: bool,
    effect: impl FnMut(&mut Region, &Footprint),
) -> Result<Rect, StrokeTooLarge> {
    apply_dab_stroke_opts(target, stroke, selection, lock_transparency, 0, DabStrokeMode::ColorReplacement { mods }, effect)
}

/// Run Background Eraser dabs, including for a colour-channel target: on the tool's half-tip
/// spacing grid with Limits Contiguous, on the nominal grid with the other Limits (#18099).
pub fn apply_background_eraser_dab_stroke(
    target: &mut Surface,
    stroke: &Stroke,
    selection: Option<&Surface>,
    limits: crate::replace::Limits,
    effect: impl FnMut(&mut Region, &Footprint),
) -> Result<Rect, StrokeTooLarge> {
    let mode = if background_eraser_half_tip(limits) { DabStrokeMode::BackgroundEraser } else { DabStrokeMode::Plain };
    apply_dab_stroke_opts(target, stroke, selection, false, 0, mode, effect)
}

/// Whether Background Eraser dabs keep half a tip apart: measured with Limits Contiguous only;
/// Discontiguous stays on the nominal grid and Find Edges (not measured) keeps it too (#18099).
pub fn background_eraser_half_tip(limits: crate::replace::Limits) -> bool {
    limits == crate::replace::Limits::Contiguous
}

#[derive(PartialEq, Eq)]
enum DabStrokeMode {
    Plain,
    /// [`Plain`](Self::Plain) with the first dab laid at the press.
    AtPress,
    ColorReplacement {
        /// Footprints carry their modulation map ([`Footprint::mods`]).
        mods: bool,
    },
    BackgroundEraser,
}

fn apply_dab_stroke_opts(
    target: &mut Surface,
    stroke: &Stroke,
    selection: Option<&Surface>,
    lock_transparency: bool,
    halo: i32,
    mode: DabStrokeMode,
    mut effect: impl FnMut(&mut Region, &Footprint),
) -> Result<Rect, StrokeTooLarge> {
    let ds = match mode {
        DabStrokeMode::BackgroundEraser => crate::dabs_with(stroke, crate::dynamics::DabGenerator::new(&stroke.brush, 1.0).for_background_eraser()),
        DabStrokeMode::ColorReplacement { .. } => crate::dabs_with(stroke, crate::dynamics::DabGenerator::new(&stroke.brush, 1.0).for_color_replacement()),
        DabStrokeMode::AtPress => crate::dabs_with(stroke, crate::dynamics::DabGenerator::new(&stroke.brush, 1.0).at_press()),
        DabStrokeMode::Plain => dabs(stroke),
    };
    if ds.is_empty() {
        return Ok(Rect::EMPTY);
    }
    let ctx = crate::BrushContext::new(&stroke.brush);
    let bounds = ds.iter().fold(Rect::EMPTY, |r, d| r.union(&ctx.dab_rect(d, false)));
    let outer = Rect::new(bounds.x0 - halo, bounds.y0 - halo, bounds.x1 + halo, bounds.y1 + halo);
    // The working copy is dense over the whole stroke rectangle, so two distant dabs ask for the
    // area between them. Refuse before reading it.
    if !fits_dab_stroke_budget(outer, target.channels()) {
        return Err(StrokeTooLarge);
    }
    // One dense working plane over the grown bounds and nothing else: the originals stay in
    // `target`, which no effect writes, and the mix-back re-reads them row by row. Two more
    // page-sized copies (an `orig` plane and a cropped mix buffer) used to ride along here and
    // dominated a long thin stroke's memory (#11135).
    let mut work = Region::read(target, outer);
    for (i, d) in ds.iter().enumerate() {
        let fp = if mode == (DabStrokeMode::ColorReplacement { mods: true }) { ctx.footprint_with_mods(d, i) } else { ctx.footprint(d, i) };
        effect(&mut work, &fp);
    }
    mix_back_banded(target, &work, bounds, stroke.brush.opacity, selection, lock_transparency);
    Ok(bounds)
}

/// A sequential-dab stroke whose dense working copy would exceed the memory budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrokeTooLarge;

impl std::fmt::Display for StrokeTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stroke too large")
    }
}

impl std::error::Error for StrokeTooLarge {}

/// Bytes a sequential-dab stroke's dense working copy over the grown stroke rectangle may take,
/// `f32` samples. The mix back adds at most one tile row of the stroke bounds (#11135).
const MAX_DAB_STROKE_BYTES: u64 = if cfg!(target_pointer_width = "64") { 4 << 30 } else { 1 << 30 };

/// Whether [`apply_dab_stroke`]'s `channels`-deep working plane over `outer` fits [`MAX_DAB_STROKE_BYTES`].
fn fits_dab_stroke_budget(outer: Rect, channels: usize) -> bool {
    (outer.width() as u64)
        .checked_mul(outer.height() as u64)
        .and_then(|px| px.checked_mul(channels as u64)?.checked_mul(size_of::<f32>() as u64))
        .is_some_and(|b| b <= MAX_DAB_STROKE_BYTES)
}

/// [`mix_back`] without keeping the originals: `target` still holds them untouched when this
/// runs, so it walks `rect` in row bands, reading each band of originals straight from `target`,
/// mixing the working pixels over it at `opacity × selection`, and writing the band back. The
/// arithmetic is bit-for-bit [`mix_back`]'s — including the "untouched pixels stay exact" rule —
/// with a band of scratch instead of a second full plane (#11135).
///
/// The bands follow the tile rows, so each tile of `target` is read and written once, as with a
/// whole plane: a band that split a tile row would load a spilled tile and write it again once
/// per band. The selection is read a row at a time (one tile lookup per tile run, #11132).
fn mix_back_banded(target: &mut Surface, work: &Region, rect: Rect, opacity: f32, selection: Option<&Surface>, lock_transparency: bool) {
    let fmt = target.format();
    let a = alpha_index(&fmt);
    let n = work.ch;
    let w = rect.width() as usize;
    let opacity = opacity.clamp(0.0, 1.0);
    let mut band = Vec::new();
    let mut sel_row = vec![1.0f32; if selection.is_some() { w } else { 0 }];
    let mut y0 = rect.y0;
    while y0 < rect.y1 {
        // The start of the next tile row; saturating, so the last tile row of the plane ends there.
        let y1 = (y0.div_euclid(TILE_SIZE) + 1).saturating_mul(TILE_SIZE).min(rect.y1);
        let rows = Rect::new(rect.x0, y0, rect.x1, y1);
        target.read_region_into(rows, &mut band);
        for y in y0..y1 {
            let row_off = (y - y0) as usize * w * n;
            if let Some(s) = selection {
                s.sample_row_strided(y, rect.x0, 1, 0, &mut sel_row);
            }
            for x in rect.x0..rect.x1 {
                let sel = if selection.is_some() { sel_row.get((x - rect.x0) as usize).copied().unwrap_or(1.0) } else { 1.0 };
                let k = opacity * sel;
                if k <= 0.0 {
                    continue;
                }
                let wv = work.px(x, y);
                let i = row_off + (x - rect.x0) as usize * n;
                let o = &mut band[i..i + n];
                // Untouched by the dabs: keep the pixel exactly (the premultiplied mix can round it).
                if *o == *wv {
                    continue;
                }
                match a {
                    // Alpha changes: mix premultiplied, so colour under transparent pixels doesn't bleed in.
                    Some(a) if !lock_transparency => mix_premultiplied(o, wv, a, k),
                    _ => {
                        for c in 0..n {
                            if lock_transparency && Some(c) == a {
                                continue;
                            }
                            o[c] += (wv[c] - o[c]) * k;
                        }
                    }
                }
            }
        }
        target.write_region(rows, &band);
        y0 = y1;
    }
}

/// Mix a sequential-dab stroke's working pixels `work` back over the original `orig` at
/// `opacity × selection` inside `rect`, and write that area to `target`: the last step of
/// [`apply_dab_stroke`], shared with live previews that run the dabs as they come.
pub fn mix_back(target: &mut Surface, orig: &Region, work: &Region, rect: Rect, opacity: f32, selection: Option<&Surface>, lock_transparency: bool) {
    let fmt = target.format();
    let a = alpha_index(&fmt);
    let mut out = orig.crop(rect);
    let n = out.ch;
    let opacity = opacity.clamp(0.0, 1.0);
    let mut sel_row = vec![1.0f32; if selection.is_some() { rect.width() as usize } else { 0 }];
    for y in rect.y0..rect.y1 {
        if let Some(s) = selection {
            s.sample_row_strided(y, rect.x0, 1, 0, &mut sel_row);
        }
        for x in rect.x0..rect.x1 {
            let sel = if selection.is_some() { sel_row.get((x - rect.x0) as usize).copied().unwrap_or(1.0) } else { 1.0 };
            let k = opacity * sel;
            if k <= 0.0 {
                continue;
            }
            let wv = work.px(x, y);
            let i = out.index(x, y) * n;
            let o = &mut out.data[i..i + n];
            // Untouched by the dabs: keep the pixel exactly (the premultiplied mix can round it).
            if *o == *wv {
                continue;
            }
            match a {
                // Alpha changes: mix premultiplied, so colour under transparent pixels doesn't bleed in.
                Some(a) if !lock_transparency => mix_premultiplied(o, wv, a, k),
                _ => {
                    for c in 0..n {
                        if lock_transparency && Some(c) == a {
                            continue;
                        }
                        o[c] += (wv[c] - o[c]) * k;
                    }
                }
            }
        }
    }
    out.write(target);
}

/// `dst ← lerp(dst, src, k)` in premultiplied space (straight in, straight out; `a` = alpha index).
/// Where the result is fully transparent the colour is mixed straight, so it stays defined.
#[inline]
pub fn mix_premultiplied(dst: &mut [f32], src: &[f32], a: usize, k: f32) {
    let (Some(&da), Some(&sa)) = (dst.get(a), src.get(a)) else { return };
    // Weighted, not `d + (s - d) * k`: at k = 1 the destination drops out exactly, even for
    // large 32-bit values (or a tiny alpha next to 1) where the difference would round away the source.
    let oa = da * (1.0 - k) + sa * k;
    for (c, (d, s)) in dst.iter_mut().zip(src).enumerate() {
        if c == a {
            continue;
        }
        *d = if oa > 0.0 { (*d * da * (1.0 - k) + *s * sa * k) / oa } else { *d * (1.0 - k) + *s * k };
    }
    if let Some(d) = dst.get_mut(a) {
        *d = oa;
    }
}

/// Smudge state: a colour buffer carried from dab to dab (centred on the dab), which is laid down at
/// `strength` and then re-picks-up the pixels under the dab. Use with [`apply_dab_stroke`].
#[derive(Clone, Debug)]
pub struct Smudge {
    /// 0..1: how much carried colour each dab lays down (and keeps).
    pub strength: f32,
    /// Finger painting: start the stroke with this native-channel colour instead of the pixels under
    /// the first dab.
    pub finger: Option<Vec<f32>>,
    radius: i32,
    /// Alpha channel index: when set, the carried colour is premultiplied, so smudging into or out
    /// of transparency never drags in the (meaningless) colour of transparent pixels.
    alpha: Option<usize>,
    /// Carried colour (premultiplied when `alpha` is set).
    carry: Option<Vec<f32>>,
    /// Painting Mode (#12959): how the smudged colour replaces the pixel, see [`Smudge::with_mode`].
    mode: BlendMode,
    /// For a Mode other than Normal: the pixels as they were before the stroke first reached
    /// them, in cells of [`ORIGIN_CELL`]² × (R, G, B, alpha); a NaN red marks a pixel not reached yet.
    origin: std::collections::HashMap<(i32, i32), Vec<f32>>,
    /// Opt-in measured transport area; legacy callers retain the original dab arithmetic.
    transport: Option<Rect>,
    previous: Option<(photocraft_geom::Point, Rect)>,
    /// Transport resolution scales with the tip, so a large brush never subdivides per image pixel.
    transport_step: f64,
    hard_finger_start: bool,
}

/// Side of the cells of [`Smudge`]'s pre-stroke pixels (dense cells, as a map lookup per pixel is slow).
const ORIGIN_CELL: i32 = 64;

/// Mix the carried colour `carried` (premultiplied when `alpha` is set) into `px` at `k`.
#[inline]
fn lay_down(px: &mut [f32], carried: &[f32], alpha: Option<usize>, k: f32) {
    match alpha {
        Some(a) => {
            // Back to straight for the mix (premultiplied lerp towards the carried colour).
            let ca = carried[a];
            let mut buf = [0.0f32; 16];
            let m = carried.len().min(buf.len());
            buf[..m].copy_from_slice(&carried[..m]);
            let src = &mut buf[..m];
            if ca > 1e-6 {
                for (c, v) in src.iter_mut().enumerate() {
                    if c != a {
                        *v /= ca;
                    }
                }
            }
            mix_premultiplied(px, src, a, k);
        }
        None => {
            for (p, c) in px.iter_mut().zip(carried) {
                *p += (*c - *p) * k;
            }
        }
    }
}

impl Smudge {
    /// Radius of the carried-colour buffer, including pixels outside a pressure-sized dab.
    /// Both the first pickup and every subsequent pickup need this entire neighbourhood.
    pub fn sampling_radius(max_brush_size: f32) -> i32 {
        ((max_brush_size / 2.0).ceil() as i32).saturating_add(2)
    }

    pub fn new(strength: f32, finger: Option<Vec<f32>>, max_brush_size: f32) -> Self {
        Self {
            strength: strength.clamp(0.0, 1.0),
            finger,
            radius: Self::sampling_radius(max_brush_size),
            alpha: None,
            carry: None,
            mode: BlendMode::Normal,
            origin: Default::default(),
            transport: None,
            previous: None,
            transport_step: f64::from(max_brush_size.max(20.0)) / 20.0,
            hard_finger_start: false,
        }
    }

    /// Enable short-step, pre-deposition pickup within an explicitly admitted area.
    /// Hosts choose the measured format and brush settings; no colour assumptions live here.
    /// `hard_finger_start` admits uniform initial Finger Painting inside a hard round tip only.
    pub fn with_stroke_decay(mut self, bounds: Option<Rect>, hard_finger_start: bool) -> Self {
        self.transport = bounds;
        self.hard_finger_start = hard_finger_start;
        self
    }

    /// The bounded area a transport dab may write, shared with live working-tile runners.
    /// Disjoint stamps and edge-crossing neighbourhoods retain their original current-dab path.
    pub fn transport_rect(
        previous: Option<(photocraft_geom::Point, Rect)>,
        center: photocraft_geom::Point,
        rect: Rect,
        radius: i32,
        bounds: Rect,
    ) -> Option<Rect> {
        let (before, previous_rect) = previous.unwrap_or((center, rect));
        let distance = (center.x - before.x).hypot(center.y - before.y);
        if radius < 0 || !distance.is_finite() || distance > f64::from(radius) || rect.is_empty() {
            return None;
        }
        let swept = previous_rect.union(&rect);
        let mut read = swept;
        for point in [before, center] {
            if !point.x.is_finite() || !point.y.is_finite() {
                return None;
            }
            let (x, y) = (point.x.floor() as i32, point.y.floor() as i32);
            read = read.union(&Rect::new(
                x.saturating_sub(radius),
                y.saturating_sub(radius),
                x.saturating_add(radius).saturating_add(1),
                y.saturating_add(radius).saturating_add(1),
            ));
        }
        // Include both pickups: a live runner must not discard trailing transport writes.
        bounds.contains_rect(&read).then(|| read.intersect(&bounds))
    }

    /// Mix in premultiplied space using alpha channel `a` (the format's [`alpha_index`]).
    pub fn with_alpha(mut self, a: Option<usize>) -> Self {
        self.alpha = a;
        self
    }

    /// The options bar's Mode (#12959). The smudged colour (the pixel mixed with the carried colour
    /// at `strength`, as Normal writes it under a full tip) is blended with the pixel as it was
    /// before the stroke, the way a paint colour would be, and laid down through the tip's
    /// coverage: Darken keeps the darker of the two per channel, Hue takes the smudged colour's
    /// hue with the original saturation and luminosity. The next dab picks up what was written.
    /// For working copies whose first three channels are R, G, B; alpha is smudged as in Normal.
    pub fn with_mode(mut self, mode: BlendMode) -> Self {
        self.mode = mode;
        self
    }

    /// Apply one dab to the working copy.
    pub fn dab(&mut self, work: &mut Region, fp: &Footprint) {
        let (r, n) = (self.radius, work.ch);
        if n == 0 || work.rect.is_empty() {
            return;
        }
        let side = (2 * r + 1) as usize;
        let (cx, cy) = (fp.dab.center.x.floor() as i32, fp.dab.center.y.floor() as i32);
        let wr = work.rect;
        let alpha = self.alpha.filter(|a| *a < n);
        let previous = self.previous.replace((fp.dab.center, fp.rect));
        let transport = self.transport.and_then(|bounds| Self::transport_rect(previous, fp.dab.center, fp.rect, r, bounds));
        let blend = (self.mode != BlendMode::Normal && (3..=16).contains(&n) && alpha.is_none_or(|a| a >= 3)).then_some(self.mode);
        let mut cell: Option<((i32, i32), &mut Vec<f32>)> = None;
        let carry = self.carry.get_or_insert_with(|| {
            let mut c = vec![0.0f32; side * side * n];
            match &self.finger {
                Some(f) => {
                    let mut f = f.clone();
                    f.resize(n, 1.0);
                    premultiply(&mut f, alpha);
                    for dst in c.chunks_exact_mut(n) {
                        dst.copy_from_slice(&f);
                    }
                }
                None => {
                    // Straight into the buffer: no per-pixel allocation.
                    for (qy, row) in c.chunks_exact_mut(side * n).enumerate() {
                        let y = (cy + qy as i32 - r).clamp(wr.y0, wr.y1 - 1);
                        for (qx, dst) in row.chunks_exact_mut(n).enumerate() {
                            let x = (cx + qx as i32 - r).clamp(wr.x0, wr.x1 - 1);
                            dst.copy_from_slice(work.px(x, y));
                            premultiply(dst, alpha);
                        }
                    }
                }
            }
            c
        });
        if transport.is_some() && self.strength > 0.0 && self.strength < 1.0 && self.mode == BlendMode::Normal && n <= 16 {
            let hard_start = previous.is_none() && self.finger.is_some() && self.hard_finger_start;
            transport_smudge(work, fp, carry, r, previous.map(|p| p.0), (self.strength, self.transport_step, alpha, hard_start));
            return;
        }
        // Lay down the carried colour.
        for y in fp.rect.y0.max(wr.y0)..fp.rect.y1.min(wr.y1) {
            for x in fp.rect.x0.max(wr.x0)..fp.rect.x1.min(wr.x1) {
                let cov = fp.at(x, y);
                let k = cov * self.strength;
                let (qx, qy) = (x - cx + r, y - cy + r);
                if k <= 0.0 || qx < 0 || qy < 0 || qx >= side as i32 || qy >= side as i32 {
                    continue;
                }
                let q = (qy as usize * side + qx as usize) * n;
                let px = work.px_mut(x, y);
                let Some(mode) = blend else {
                    lay_down(px, &carry[q..q + n], alpha, k);
                    continue;
                };
                let key = (x.div_euclid(ORIGIN_CELL), y.div_euclid(ORIGIN_CELL));
                if cell.as_ref().map(|c| c.0) != Some(key) {
                    cell = Some((key, self.origin.entry(key).or_insert_with(|| vec![f32::NAN; (ORIGIN_CELL * ORIGIN_CELL * 4) as usize])));
                }
                let i = ((y.rem_euclid(ORIGIN_CELL) * ORIGIN_CELL + x.rem_euclid(ORIGIN_CELL)) * 4) as usize;
                let Some(first) = cell.as_mut().and_then(|c| c.1.get_mut(i..i + 4)) else { continue };
                if first[0].is_nan() {
                    // First touch: the working pixel is still the one from before the stroke.
                    first.copy_from_slice(&[px[0], px[1], px[2], alpha.map_or(1.0, |a| px[a])]);
                }
                let (backdrop, backdrop_alpha) = ([first[0], first[1], first[2]], first[3]);
                let mut buf = [0.0f32; 16];
                let smudged = &mut buf[..n];
                smudged.copy_from_slice(px);
                lay_down(smudged, &carry[q..q + n], alpha, self.strength);
                // A transparent pixel has no colour to blend with: there the smudged colour stays.
                let out = photocraft_color::blend::blend_rgb(mode, backdrop, [smudged[0], smudged[1], smudged[2]]);
                for c in 0..3 {
                    smudged[c] += (out[c] - smudged[c]) * backdrop_alpha;
                }
                match alpha {
                    Some(a) => mix_premultiplied(px, smudged, a, cov),
                    None => {
                        for c in 0..n {
                            px[c] += (smudged[c] - px[c]) * cov;
                        }
                    }
                }
            }
        }
        // Pick up: the carried colour keeps `strength` of itself. Row by row over the part of the
        // square inside the working copy.
        let keep = self.strength;
        let (qx0, qx1) = (wr.x0.saturating_sub(cx - r).clamp(0, side as i32) as usize, wr.x1.saturating_sub(cx - r).clamp(0, side as i32) as usize);
        if qx0 < qx1 {
            for qy in 0..side {
                let y = cy + qy as i32 - r;
                if y < wr.y0 || y >= wr.y1 {
                    continue;
                }
                let src = &work.data[work.index(cx - r + qx0 as i32, y) * n..][..(qx1 - qx0) * n];
                let dst = &mut carry[(qy * side + qx0) * n..(qy * side + qx1) * n];
                for (px, cv) in src.chunks_exact(n).zip(dst.chunks_exact_mut(n)) {
                    let pa = alpha.map_or(1.0, |a| px[a]);
                    for c in 0..n {
                        let v = if alpha.is_some_and(|a| a != c) { px[c] * pa } else { px[c] };
                        cv[c] = cv[c] * keep + v * (1.0 - keep);
                    }
                }
            }
        }
    }
}

/// At most eight samples per input dab; ordinary 25%-spacing tips take about five.
/// The existing carry buffer is reused, with only one pixel of stack scratch.
fn transport_smudge(
    work: &mut Region,
    fp: &Footprint,
    carry: &mut [f32],
    radius: i32,
    previous: Option<photocraft_geom::Point>,
    mix: (f32, f64, Option<usize>, bool),
) {
    let (strength, unit, alpha, hard_start) = mix;
    let (n, rect) = (work.ch, work.rect);
    let Some(side) = usize::try_from(radius).ok().and_then(|r| r.checked_mul(2)?.checked_add(1)) else { return };
    let start = previous.unwrap_or(fp.dab.center);
    let (dx, dy) = (fp.dab.center.x - start.x, fp.dab.center.y - start.y);
    let distance = dx.hypot(dy);
    let count = (distance / unit).ceil().clamp(1.0, 8.0) as u32;
    let share = if distance > 0.0 { (distance / (f64::from(count) * unit)) as f32 } else { 1.0 };
    let deposit = 1.0 - (1.0 - strength).powf(share);
    let keep = strength.powf(share);
    for step in 1..=count {
        let t = f64::from(step) / f64::from(count);
        let (at_x, at_y) = (start.x + dx * t, start.y + dy * t);
        let (cx, cy) = (at_x.floor() as i32, at_y.floor() as i32);
        for qy in 0..side {
            let y = cy.saturating_add(qy as i32).saturating_sub(radius);
            if y < rect.y0 || y >= rect.y1 {
                continue;
            }
            for qx in 0..side {
                let x = cx.saturating_add(qx as i32).saturating_sub(radius);
                if x < rect.x0 || x >= rect.x1 {
                    continue;
                }
                let Some(q) = qy.checked_mul(side).and_then(|q| q.checked_add(qx)?.checked_mul(n)) else { return };
                let Some(cell) = q.checked_add(n).and_then(|end| carry.get_mut(q..end)) else { continue };
                let mut before = [0.0; 16];
                before[..n].copy_from_slice(work.px(x, y));
                // Finger Painting starts at the selected Strength throughout a hard tip's nominal disc.
                // Keep the outer shoulder, soft tips and subsequent transport samples unchanged.
                let in_disc = hard_start && (f64::from(x) + 0.5 - at_x).powi(2) + (f64::from(y) + 0.5 - at_y).powi(2) <= f64::from(fp.dab.radius).powi(2);
                let coverage =
                    if in_disc { fp.dab.alpha } else { translated_coverage(fp, f64::from(x) + fp.dab.center.x - at_x, f64::from(y) + fp.dab.center.y - at_y) };
                // Pickup uses the pixel BEFORE this deposit, so overlap cannot reinforce itself.
                if coverage > 0.0 {
                    lay_down(work.px_mut(x, y), cell, alpha, coverage * deposit);
                }
                premultiply(&mut before[..n], alpha);
                for (carried, source) in cell.iter_mut().zip(&before[..n]) {
                    *carried = *carried * keep + *source * (1.0 - keep);
                }
            }
        }
    }
}

/// Translate the already-rasterized tip without allocating a footprint for each transport step.
fn translated_coverage(fp: &Footprint, x: f64, y: f64) -> f32 {
    let (x, y) = (x - f64::from(fp.rect.x0), y - f64::from(fp.rect.y0));
    let (ix, iy) = (x.floor() as i64, y.floor() as i64);
    let (tx, ty) = ((x - ix as f64) as f32, (y - iy as f64) as f32);
    let sample = |x: i64, y: i64| {
        if x < 0 || y < 0 || x >= i64::from(fp.rect.width()) || y >= i64::from(fp.rect.height()) {
            return 0.0;
        }
        usize::try_from(y)
            .ok()
            .and_then(|y| y.checked_mul(fp.rect.width() as usize))
            .and_then(|i| i.checked_add(x as usize))
            .and_then(|i| fp.cov.get(i))
            .copied()
            .unwrap_or(0.0)
    };
    let (x1, y1) = (ix.saturating_add(1), iy.saturating_add(1));
    if tx == 0.0 && ty == 0.0 {
        return sample(ix, iy);
    }
    (sample(ix, iy) * (1.0 - tx) + sample(x1, iy) * tx) * (1.0 - ty) + (sample(ix, y1) * (1.0 - tx) + sample(x1, y1) * tx) * ty
}

/// Premultiply a straight pixel in place (no-op without alpha).
fn premultiply(px: &mut [f32], alpha: Option<usize>) {
    let Some(pa) = alpha.and_then(|a| px.get(a).copied()) else { return };
    for (c, v) in px.iter_mut().enumerate() {
        if Some(c) != alpha {
            *v *= pa;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushSettings, StrokePoint};
    use photocraft_geom::Point;

    fn stroke(points: &[(f64, f64)], size: f32, hardness: f32) -> Stroke {
        Stroke {
            brush: BrushSettings { size, hardness, spacing: 0.25, pressure_size: false, ..Default::default() },
            points: points.iter().map(|&(x, y)| StrokePoint::new(x, y, 1.0)).collect(),
        }
    }

    #[test]
    fn stationary_repeats_cannot_silently_commit_partial_coverage() {
        let mut st = stroke(&[(10.0, 10.0), (10.0, 10.0)], 8.0, 1.0);
        st.brush.build_up = true;
        st.points[1].time = 2000.0;
        let renderer = crate::StrokeRenderer::new(&st.brush, None, 1.0).with_stationary_airbrush().with_dab_area_budget(256);
        assert!(bounded_coverage(&st, 4096, renderer, true).is_none());
        assert!(stationary_airbrush_coverage_within(&st, 4096).is_some());
    }

    #[test]
    fn coverage_matches_apply_stroke_bounds() {
        let st = stroke(&[(10.0, 10.0), (40.0, 12.0)], 8.0, 1.0);
        let (r, cov) = stroke_coverage(&st);
        assert!(r.contains(10, 10) && r.contains(40, 12));
        let w = r.width() as usize;
        assert!((cov[(10 - r.y0) as usize * w + (25 - r.x0) as usize] - 1.0).abs() < 1e-6);
        assert!(cov.iter().all(|c| (0.0..=1.0).contains(c)));
    }

    #[test]
    fn coverage_composite_copies_exactly_at_full_hardness() {
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F, PixelFormat::CMYKA8, PixelFormat::GRAYA8] {
            let mut s = Surface::new(fmt);
            s.fill_rect(
                Rect::new(0, 0, 64, 64),
                &vec![0.2; fmt.channels()].iter().enumerate().map(|(i, v)| if i + 1 == fmt.channels() { 1.0 } else { *v }).collect::<Vec<_>>(),
            );
            let st = stroke(&[(20.0, 20.0)], 10.0, 1.0);
            let (r, cov) = stroke_coverage(&st);
            let mut paint = Region::new(r, fmt.channels());
            let n = fmt.channels();
            paint.data.iter_mut().enumerate().for_each(|(i, v)| *v = if fmt.alpha && i % n == n - 1 { 1.0 } else { 0.8 });
            apply_coverage(&mut s, r, &cov, 1.0, None, false, &paint, BlendMode::Normal);
            let p = s.pixel(20, 20);
            assert!(p[..n - 1].iter().all(|v| (v - 0.8).abs() < 1e-2) && p[n - 1] == 1.0, "{fmt:?} {p:?}");
            assert!((s.pixel(40, 40)[0] - 0.2).abs() < 1e-2);
        }
    }

    #[test]
    fn coverage_composite_under_lock_blends_source_atop() {
        // Locked half-transparent white, black at coverage 0.5: colour halfway, alpha kept (#5783).
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
            for mode in [BlendMode::Normal, BlendMode::Multiply] {
                let mut s = Surface::new(fmt);
                s.fill_rect(Rect::new(0, 0, 4, 4), &[1.0, 1.0, 1.0, 0.5]);
                let r = Rect::new(0, 0, 4, 4);
                let mut paint = Region::new(r, 4);
                paint.data.chunks_mut(4).for_each(|p| p.copy_from_slice(&[0.0, 0.0, 0.0, 1.0]));
                apply_coverage(&mut s, r, &[1.0; 16], 0.5, None, true, &paint, mode);
                let p = s.rgba(1, 1);
                assert!((p[0] - 0.5).abs() < 0.01 && (p[3] - 0.5).abs() < 0.01, "{fmt:?} {mode:?} {p:?}");
            }
        }
    }

    /// #33979: only the History Brush scales the source in the special eight modes, whatever
    /// leaves the pixel below full strength. 32-bit targets, Difference at 16 bit and the other
    /// retouch tools fade the finished blend.
    #[test]
    fn special_modes_scale_the_source_only_for_the_history_brush() {
        use photocraft_color::{ColorMode, blend};
        let r = Rect::new(0, 0, 4, 4);
        let (base, source) = ([0.8, 0.4, 0.2], [0.16, 0.9, 0.24, 1.0]);
        let mut partly = Surface::new(PixelFormat::GRAY8);
        partly.fill_rect(r, &[0.6]);
        let strengths = [(1.0, 0.6, None), (0.6, 1.0, None), (1.0, 1.0, Some(&partly))];
        for mode in BlendMode::layer_modes().filter(|m| blend::fill_is_special(*m)) {
            for sample in SampleType::ALL {
                for (lock, alpha) in [(false, None), (false, Some(1.0)), (false, Some(0.5)), (true, Some(0.5))] {
                    let fmt = PixelFormat::new(ColorMode::Rgb, sample, alpha.is_some());
                    let pixel = |c: [f32; 3], a: f32| [c[0], c[1], c[2], a];
                    let mut paint = Region::new(r, fmt.channels());
                    paint.data.chunks_mut(fmt.channels()).for_each(|p| p.copy_from_slice(&source[..p.len()]));
                    for history in [true, false] {
                        let scales = history && sample != SampleType::F32 && (sample, mode) != (SampleType::U16, BlendMode::Difference);
                        let expected = match (scales, lock) {
                            (true, false) => blend::composite_fill,
                            (true, true) => blend::composite_fill_atop,
                            (false, false) => blend::composite,
                            (false, true) => blend::composite_atop,
                        }(mode, pixel(base, alpha.unwrap_or(1.0)), source, 0.6);
                        for (cov, opacity, selection) in strengths {
                            let mut s = Surface::new(fmt);
                            s.fill_rect(r, &pixel(base, alpha.unwrap_or(1.0))[..fmt.channels()]);
                            let composite = if history { restore_coverage } else { apply_coverage };
                            composite(&mut s, r, &[cov; 16], opacity, selection, lock, &paint, mode);
                            let got = s.rgba(1, 1);
                            assert!(
                                got.iter().zip(expected).all(|(g, e)| (g - e).abs() < 0.015),
                                "{mode:?} {fmt:?} history {history} lock {lock} coverage {cov} opacity {opacity}: {got:?}, not {expected:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Missing source pixels must preserve native ink values even for non-Normal blend modes.
    #[test]
    fn transparent_retouch_source_preserves_native_channels_in_every_blend_mode() {
        use photocraft_color::{ColorMode, SampleType};
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
                let fmt = PixelFormat::new(mode, sample, true);
                for blend in std::iter::once(BlendMode::PassThrough).chain(BlendMode::layer_modes()) {
                    let mut target = Surface::with_default(fmt, &vec![0.3; fmt.channels()]);
                    let rect = Rect::new(0, 0, 2, 2);
                    let before = target.read_region(rect);
                    let paint = Region::new(rect, fmt.channels());
                    apply_coverage(&mut target, rect, &[1.0; 4], 1.0, None, false, &paint, blend);
                    assert_eq!(target.read_region(rect), before, "{fmt:?}, {blend:?}");
                }
            }
        }
    }

    #[test]
    fn footprints_carry_a_modulation_map_only_when_the_runner_asks() {
        // #13160: the map costs a second rasterising pass, so a footprint from the plain entry
        // point carries none — wet brush or not — and only a runner that reads it asks for one.
        let wet = BrushSettings { size: 80.0, hardness: 1.0, wet_edges: true, pressure_size: false, ..Default::default() };
        let ctx = crate::BrushContext::new(&wet);
        let d = Dab::round(Point::new(40.0, 40.0), 20.0, 0.5);
        assert!(ctx.footprint(&d, 0).mods.is_none(), "the plain footprint pays no second pass");
        let asked = ctx.footprint_with_mods(&d, 0);
        assert!(asked.mods.is_some(), "the asked footprint carries the wet modulation");
        // At a dab's centre Wet Edges keep 59 % of the paint (#17316): that factor times the dab's alpha.
        assert!((asked.modulated_at(40, 40) - 0.59 * 0.5).abs() < 1e-6);
        // A brush with neither modulation keeps no map even when asked: factor 1, the dab's alpha.
        let plain = crate::BrushContext::new(&BrushSettings::default());
        assert!(plain.footprint_with_mods(&d, 0).mods.is_none(), "no modulation on this brush");
        assert_eq!(plain.footprint_with_mods(&d, 0).modulated_at(40, 40), 0.5);
    }

    #[test]
    fn a_dab_stroke_between_distant_points_is_refused_before_reading() {
        assert!(fits_dab_stroke_budget(Rect::new(0, 0, 4096, 4096), 4));
        assert!(!fits_dab_stroke_budget(Rect::new(0, 0, 300_000, 300_000), 1));
        assert!(!fits_dab_stroke_budget(Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX), usize::MAX));
        // Two small dabs 40000 px apart on both axes: a 1.6 Gpx working rectangle.
        let mut s = Surface::new(PixelFormat::GRAY8);
        let st = stroke(&[(0.0, 0.0), (40_000.0, 40_000.0)], 6.0, 1.0);
        let mut called = false;
        assert_eq!(apply_dab_stroke(&mut s, &st, None, false, 2, |_, _| called = true), Err(StrokeTooLarge));
        assert!(!called);
    }

    #[test]
    fn dab_stroke_runs_sequentially_and_respects_selection() {
        let mut s = Surface::new(PixelFormat::GRAY8);
        let mut sel = Surface::new(PixelFormat::GRAY8);
        sel.fill_rect(Rect::new(0, 0, 30, 100), &[1.0]);
        let st = stroke(&[(10.0, 10.0), (50.0, 10.0)], 6.0, 1.0);
        let mut seen = Vec::new();
        apply_dab_stroke(&mut s, &st, Some(&sel), false, 2, |work, fp| {
            seen.push(fp.index);
            for y in fp.rect.y0..fp.rect.y1 {
                for x in fp.rect.x0..fp.rect.x1 {
                    if fp.at(x, y) > 0.5 {
                        work.px_mut(x, y)[0] += 0.1;
                    }
                }
            }
        })
        .unwrap();
        assert!(seen.windows(2).all(|w| w[1] == w[0] + 1));
        assert!(s.pixel(20, 10)[0] > 0.1, "dabs accumulate");
        assert_eq!(s.pixel(40, 10)[0], 0.0, "outside the selection untouched");
    }

    #[test]
    fn smudge_drags_colour_along_the_stroke() {
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
            let mut s = Surface::new(fmt);
            s.fill_rect(Rect::new(0, 0, 100, 40), &[1.0, 1.0, 1.0, 1.0]);
            s.fill_rect(Rect::new(0, 0, 30, 40), &[1.0, 0.0, 0.0, 1.0]);
            let st = stroke(&[(20.0, 20.0), (70.0, 20.0)], 12.0, 1.0);
            let mut sm = Smudge::new(0.8, None, 12.0);
            apply_dab_stroke(&mut s, &st, None, false, 0, |w, fp| sm.dab(w, fp)).unwrap();
            // Red dragged to the right of the edge, fading with distance.
            let g = |x| s.pixel(x, 20)[1];
            assert!(g(35) < 0.5, "{fmt:?} {}", g(35));
            assert!(g(35) < g(60), "{fmt:?}");
            assert_eq!(s.pixel(35, 35)[1], 1.0, "off-stroke untouched");
            // Finger painting starts with the given colour.
            let mut s2 = Surface::new(fmt);
            s2.fill_rect(Rect::new(0, 0, 100, 40), &[1.0, 1.0, 1.0, 1.0]);
            let mut fg = Smudge::new(0.8, Some(vec![0.0, 0.0, 1.0, 1.0]), 12.0);
            apply_dab_stroke(&mut s2, &st, None, false, 0, |w, fp| fg.dab(w, fp)).unwrap();
            assert!(s2.pixel(22, 20)[0] < 0.5);
        }
    }

    #[test]
    fn smudge_into_transparency_leaves_no_dark_fringe() {
        // #207: straight mixing dragged the black of transparent pixels into the colour.
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
            let mut s = Surface::new(fmt);
            s.fill_rect(Rect::new(0, 0, 30, 40), &[1.0, 0.8, 0.0, 1.0]);
            let st = stroke(&[(20.0, 20.0), (70.0, 20.0)], 12.0, 0.5);
            let mut sm = Smudge::new(0.8, None, 12.0).with_alpha(Some(3));
            apply_dab_stroke(&mut s, &st, None, false, 0, |w, fp| sm.dab(w, fp)).unwrap();
            let mut smudged = 0;
            for x in 30..80 {
                for y in 14..27 {
                    let p = s.rgba(x, y);
                    if p[3] > 0.02 {
                        smudged += 1;
                        assert!(p[0] > 0.97 && (p[1] - 0.8).abs() < 0.03, "{fmt:?} ({x},{y}): {p:?} darkened");
                    }
                }
            }
            assert!(smudged > 50, "{fmt:?}: colour was dragged into the transparent area");
            // And at partial opacity the mix back is premultiplied too.
            let mut s = Surface::new(fmt);
            s.fill_rect(Rect::new(0, 0, 30, 40), &[1.0, 0.8, 0.0, 1.0]);
            let mut st = st.clone();
            st.brush.opacity = 0.5;
            let mut sm = Smudge::new(0.8, None, 12.0).with_alpha(Some(3));
            apply_dab_stroke(&mut s, &st, None, false, 0, |w, fp| sm.dab(w, fp)).unwrap();
            let p = s.rgba(34, 20);
            assert!(p[3] > 0.02 && p[0] > 0.97, "{fmt:?}: {p:?}");
        }
    }

    /// #11135: `apply_dab_stroke` now mixes back in row bands, re-reading the originals from
    /// `target` instead of a plane of them. That must agree bit-for-bit with the plane-based
    /// `mix_back` the live previews still use, for every opacity, selection, alpha-lock and
    /// format combination — including pixels the stroke leaves exact.
    #[test]
    fn banded_mix_back_is_bit_identical_to_the_plane_version() {
        let full = Rect::new(0, 0, 40, 160);
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F, PixelFormat::GRAYA8, PixelFormat::CMYKA8] {
            let n = fmt.channels();
            let mut base = Surface::new(fmt);
            for y in 0..160i32 {
                for x in 0..40i32 {
                    // Include `-0.0` samples: `f32` equality cannot tell them from `+0.0`, and
                    // the "keep the pixel exactly" rule must not flip the sign bit.
                    let px: Vec<f32> = (0..n)
                        .map(|c| match (x as usize * 7 + y as usize * 13 + c * 31) % 101 {
                            0 => -0.0,
                            k => k as f32 / 100.0,
                        })
                        .collect();
                    base.fill_rect(Rect::new(x, y, x + 1, y + 1), &px);
                }
            }
            // The working rectangle is grown by the halo; only the stroke bounds mix back.
            let outer = Rect::new(4, 3, 34, 151);
            let bounds = Rect::new(8, 6, 30, 147);
            let orig = Region::read(&base, outer);
            let mut work = orig.clone();
            for (i, v) in work.data.iter_mut().enumerate() {
                if i % 5 != 0 {
                    *v = 1.0 - *v;
                }
            }
            let mut sel = Surface::new(PixelFormat::GRAYA8);
            sel.fill_rect(Rect::new(12, 9, 26, 140), &[1.0, 1.0]);
            for (opacity, sel_use, lock) in [(1.0, false, false), (0.6, true, false), (0.6, true, true), (0.0, true, false), (0.6, false, true)] {
                let selection = if sel_use { Some(&sel) } else { None };
                let mut plane = base.clone();
                let mut banded = base.clone();
                mix_back(&mut plane, &orig, &work, bounds, opacity, selection, lock);
                mix_back_banded(&mut banded, &work, bounds, opacity, selection, lock);
                // Bit-level equality: `==` on floats blurs -0.0 with 0.0.
                let (p, b) = (plane.read_region(full), banded.read_region(full));
                assert!(p.iter().map(|v| v.to_bits()).eq(b.iter().map(|v| v.to_bits())), "{fmt:?} opacity {opacity} selection {sel_use} lock {lock}");
            }
        }
    }

    /// `apply_dab_stroke` as it was before #11135: an `orig` plane, a cloned working plane and
    /// the plane-based `mix_back`. Kept as the oracle for the banded commit.
    fn reference_apply_dab_stroke(
        target: &mut Surface,
        stroke: &Stroke,
        selection: Option<&Surface>,
        lock: bool,
        halo: i32,
        mut effect: impl FnMut(&mut Region, &Footprint),
    ) -> Rect {
        let ds = dabs(stroke);
        let ctx = crate::BrushContext::new(&stroke.brush);
        let bounds = ds.iter().fold(Rect::EMPTY, |r, d| r.union(&ctx.dab_rect(d, false)));
        let outer = Rect::new(bounds.x0 - halo, bounds.y0 - halo, bounds.x1 + halo, bounds.y1 + halo);
        let orig = Region::read(target, outer);
        let mut work = orig.clone();
        for (i, d) in ds.iter().enumerate() {
            effect(&mut work, &ctx.footprint(d, i));
        }
        mix_back(target, &orig, &work, bounds, stroke.brush.opacity, selection, lock);
        bounds
    }

    /// #11135 through the real entry point: the banded commit paints what the three-plane one
    /// did, bit for bit, on a stroke whose bounds cross tile rows and columns at negative
    /// coordinates, over pixels partly in missing tiles (a non-zero default pixel), with a graded
    /// selection that has missing tiles too, at every depth, with and without alpha.
    #[test]
    fn apply_dab_stroke_matches_the_three_plane_commit() {
        use photocraft_color::{ColorMode, SampleType};
        let lab16 = PixelFormat { mode: ColorMode::Lab, sample: SampleType::U16, alpha: true };
        let mut st = stroke(&[(-37.0, -251.0), (300.0, 513.0)], 24.0, 0.5);
        let mut sel = Surface::new(PixelFormat::GRAY8);
        let sel_rect = Rect::new(-60, -200, 150, 400);
        let sel_px: Vec<f32> =
            (sel_rect.y0..sel_rect.y1).flat_map(|y| (sel_rect.x0..sel_rect.x1).map(move |x| (x * 3 + y * 5).rem_euclid(17) as f32 / 16.0)).collect();
        sel.write_region(sel_rect, &sel_px);
        // Inverts each pixel towards `1 - v` by the dab's coverage.
        let invert = |w: &mut Region, fp: &Footprint| {
            let r = fp.rect.intersect(&w.rect);
            for y in r.y0..r.y1 {
                for x in r.x0..r.x1 {
                    let k = fp.at(x, y);
                    for v in w.px_mut(x, y) {
                        *v += (1.0 - 2.0 * *v) * k;
                    }
                }
            }
        };
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F, PixelFormat::GRAYA8, PixelFormat::GRAY8, PixelFormat::CMYKA8, lab16] {
            let n = fmt.channels();
            let mut base = Surface::with_default(fmt, &vec![0.25; n]);
            // Painted only left of x = 200: the tiles right of it stay missing.
            let fill = Rect::new(-80, -300, 200, 560);
            let px: Vec<f32> = (fill.y0..fill.y1)
                .flat_map(|y| (fill.x0..fill.x1).flat_map(move |x| (0..n as i32).map(move |c| (x * 7 + y * 13 + c * 31).rem_euclid(101) as f32 / 100.0)))
                .collect();
            base.write_region(fill, &px);
            for (opacity, use_sel, lock) in [(1.0, false, false), (0.6, true, false), (0.6, true, true), (1.0, true, false)] {
                st.brush.opacity = opacity;
                let selection = if use_sel { Some(&sel) } else { None };
                let mut want = base.clone();
                let mut got = base.clone();
                let want_rect = reference_apply_dab_stroke(&mut want, &st, selection, lock, 3, invert);
                let got_rect = apply_dab_stroke(&mut got, &st, selection, lock, 3, invert).unwrap();
                assert_eq!(got_rect, want_rect);
                assert!(want_rect.y0 < -256 && want_rect.y1 > 512 && want_rect.x0 < 0 && want_rect.x1 > 256, "the stroke crosses tiles: {want_rect:?}");
                let all = Rect::new(want_rect.x0 - 2, want_rect.y0 - 2, want_rect.x1 + 2, want_rect.y1 + 2);
                let (w, g) = (want.read_region(all), got.read_region(all));
                assert!(w.iter().map(|v| v.to_bits()).eq(g.iter().map(|v| v.to_bits())), "{fmt:?} opacity {opacity} selection {use_sel} lock {lock}");
            }
        }
    }

    /// A region without channels is left alone: the carry buffers would be chunked by zero.
    #[test]
    fn smudge_leaves_a_zero_channel_region_alone() {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(0, 0, 60, 40), &[1.0, 1.0, 1.0, 1.0]);
        let st = stroke(&[(20.0, 20.0), (40.0, 20.0)], 12.0, 1.0);
        let mut sm = Smudge::new(0.8, None, 12.0);
        let mut calls = 0;
        apply_dab_stroke(&mut s, &st, None, false, 0, |w, fp| {
            let mut empty = Region::new(w.rect, 0);
            sm.dab(&mut empty, fp);
            assert!(empty.data.is_empty() && sm.carry.is_none(), "no carry is built for zero channels");
            calls += 1;
        })
        .unwrap();
        assert!(calls > 0);
    }

    /// The pre-optimisation `Smudge::dab` (one `Vec` per carry pixel, per-pixel pick-up), kept as an oracle.
    fn reference_dab(sm: &mut Smudge, work: &mut Region, fp: &Footprint) {
        let (r, n) = (sm.radius, work.ch);
        let side = (2 * r + 1) as usize;
        let (cx, cy) = (fp.dab.center.x.floor() as i32, fp.dab.center.y.floor() as i32);
        let wr = work.rect;
        let alpha = sm.alpha.filter(|a| *a < n);
        let clamp_px = |work: &Region, x: i32, y: i32| -> Vec<f32> {
            let mut v = work.px(x.clamp(wr.x0, wr.x1 - 1), y.clamp(wr.y0, wr.y1 - 1)).to_vec();
            premultiply(&mut v, alpha);
            v
        };
        let carry = sm.carry.get_or_insert_with(|| {
            let mut c = vec![0.0f32; side * side * n];
            for qy in 0..side {
                for qx in 0..side {
                    let v = match &sm.finger {
                        Some(f) => {
                            let mut f = f.clone();
                            f.resize(n, 1.0);
                            premultiply(&mut f, alpha);
                            f
                        }
                        None => clamp_px(work, cx + qx as i32 - r, cy + qy as i32 - r),
                    };
                    c[(qy * side + qx) * n..(qy * side + qx + 1) * n].copy_from_slice(&v[..n]);
                }
            }
            c
        });
        for y in fp.rect.y0.max(wr.y0)..fp.rect.y1.min(wr.y1) {
            for x in fp.rect.x0.max(wr.x0)..fp.rect.x1.min(wr.x1) {
                let k = fp.at(x, y) * sm.strength;
                let (qx, qy) = (x - cx + r, y - cy + r);
                if k <= 0.0 || qx < 0 || qy < 0 || qx >= side as i32 || qy >= side as i32 {
                    continue;
                }
                let q = (qy as usize * side + qx as usize) * n;
                let px = work.px_mut(x, y);
                match alpha {
                    Some(a) => {
                        let ca = carry[q + a];
                        let mut buf = [0.0f32; 16];
                        let m = n.min(buf.len());
                        buf[..m].copy_from_slice(&carry[q..q + m]);
                        let src = &mut buf[..m];
                        if ca > 1e-6 {
                            for (c, v) in src.iter_mut().enumerate() {
                                if c != a {
                                    *v /= ca;
                                }
                            }
                        }
                        mix_premultiplied(px, src, a, k);
                    }
                    None => {
                        for c in 0..n {
                            px[c] += (carry[q + c] - px[c]) * k;
                        }
                    }
                }
            }
        }
        let keep = sm.strength;
        for qy in 0..side {
            for qx in 0..side {
                let (x, y) = (cx + qx as i32 - r, cy + qy as i32 - r);
                if !wr.contains(x, y) {
                    continue;
                }
                let q = (qy * side + qx) * n;
                let px = work.px(x, y);
                let pa = alpha.map_or(1.0, |a| px[a]);
                for c in 0..n {
                    let v = if alpha.is_some_and(|a| a != c) { px[c] * pa } else { px[c] };
                    carry[q + c] = carry[q + c] * keep + v * (1.0 - keep);
                }
            }
        }
    }

    /// A busy test image: gradients plus a hole, so alpha and colour both vary.
    fn busy(fmt: PixelFormat) -> Surface {
        let mut s = Surface::new(fmt);
        let n = fmt.channels();
        for y in 0..60 {
            for x in 0..90 {
                let mut v = vec![(x as f32 / 90.0).min(1.0); n];
                v[0] = (y as f32 / 60.0).min(1.0);
                if n > 1 {
                    v[1] = ((x * 7 + y * 3) % 17) as f32 / 17.0;
                }
                if fmt.alpha {
                    v[n - 1] = if (30..45).contains(&x) && (20..40).contains(&y) { 0.0 } else { 0.25 + 0.75 * (((x + y) % 5) as f32 / 4.0) };
                }
                s.fill_rect(Rect::new(x, y, x + 1, y + 1), &v);
            }
        }
        s
    }

    #[test]
    fn smudge_matches_the_per_pixel_reference_bit_for_bit() {
        // Strokes that start and end at the page edge exercise the clamped start-up and the clipped pick-up.
        let paths: [&[(f64, f64)]; 3] = [&[(2.0, 3.0), (45.0, 30.0), (88.0, 58.0)], &[(0.0, 0.0), (89.0, 0.0)], &[(40.0, 30.0), (50.0, 31.0)]];
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA32F, PixelFormat::GRAYA8, PixelFormat::GRAY8, PixelFormat::CMYKA8] {
            let alpha = alpha_index(&fmt);
            let n = fmt.channels();
            for finger in [None, Some(vec![0.3; n])] {
                for path in paths {
                    let st = stroke(path, 14.0, 0.6);
                    let mut a = busy(fmt);
                    let mut b = a.clone();
                    let mut sm_a = Smudge::new(0.7, finger.clone(), 14.0).with_alpha(alpha);
                    let mut sm_b = sm_a.clone();
                    apply_dab_stroke(&mut a, &st, None, false, 0, |w, fp| sm_a.dab(w, fp)).unwrap();
                    apply_dab_stroke(&mut b, &st, None, false, 0, |w, fp| reference_dab(&mut sm_b, w, fp)).unwrap();
                    let rect = Rect::new(-20, -20, 120, 90);
                    assert_eq!(a.read_region(rect), b.read_region(rect), "{fmt:?} finger {} {path:?}", finger.is_some());
                    assert_eq!(sm_a.carry, sm_b.carry, "{fmt:?} carry");
                }
            }
        }
    }

    /// A selection that varies per pixel and has a gap, so a wrong row or column shows.
    fn patterned_selection() -> Surface {
        let mut sel = Surface::new(PixelFormat::GRAY8);
        for y in 0..60 {
            for x in 0..90 {
                if (x + 2 * y) % 11 != 0 {
                    sel.fill_rect(Rect::new(x, y, x + 1, y + 1), &[((x * 5 + y * 13) % 256) as f32 / 255.0]);
                }
            }
        }
        sel
    }

    #[test]
    fn selection_rows_match_per_pixel_sampling() {
        let sel = patterned_selection();
        for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA32F, PixelFormat::GRAY8] {
            // Mix back: the selection weights each pixel of the stroke.
            let st = stroke(&[(10.0, 10.0), (70.0, 40.0)], 16.0, 1.0);
            let mut got = busy(fmt);
            let mut want = got.clone();
            let effect = |w: &mut Region, fp: &Footprint| {
                for y in fp.rect.y0.max(w.rect.y0)..fp.rect.y1.min(w.rect.y1) {
                    for x in fp.rect.x0.max(w.rect.x0)..fp.rect.x1.min(w.rect.x1) {
                        w.px_mut(x, y).iter_mut().for_each(|v| *v = (*v * 0.5 + 0.1).min(1.0));
                    }
                }
            };
            let bounds = apply_dab_stroke(&mut got, &st, Some(&sel), false, 0, effect).unwrap();
            let orig = Region::read(&want, bounds);
            let mut work = orig.clone();
            let ctx = crate::BrushContext::new(&st.brush);
            for (i, d) in dabs(&st).iter().enumerate() {
                effect(&mut work, &ctx.footprint(d, i));
            }
            let a = alpha_index(&fmt);
            let mut out = orig.clone();
            for y in bounds.y0..bounds.y1 {
                for x in bounds.x0..bounds.x1 {
                    let k = st.brush.opacity.clamp(0.0, 1.0) * sel.sample_channel(x, y, 0);
                    if k <= 0.0 {
                        continue;
                    }
                    let wv = work.px(x, y).to_vec();
                    let i = out.index(x, y) * out.ch;
                    let o = &mut out.data[i..i + wv.len()];
                    if *o == wv[..] {
                        continue;
                    }
                    match a {
                        Some(a) => mix_premultiplied(o, &wv, a, k),
                        None => (0..wv.len()).for_each(|c| o[c] += (wv[c] - o[c]) * k),
                    }
                }
            }
            out.write(&mut want);
            let rect = Rect::new(-20, -20, 120, 90);
            assert_eq!(got.read_region(rect), want.read_region(rect), "mix_back {fmt:?}");

            // Coverage composite with the same selection.
            let r = Rect::new(-5, 3, 60, 50);
            let w = r.width() as usize;
            let cov: Vec<f32> = (0..w * r.height() as usize).map(|i| ((i * 7) % 10) as f32 / 9.0).collect();
            let mut paint = Region::new(r, fmt.channels());
            paint.data.iter_mut().enumerate().for_each(|(i, v)| *v = ((i * 3) % 7) as f32 / 6.0);
            let mut got = busy(fmt);
            let mut want = got.clone();
            apply_coverage(&mut got, r, &cov, 0.8, Some(&sel), false, &paint, BlendMode::Normal);
            let mut region = want.read_region(r);
            let n = fmt.channels();
            for (i, c) in cov.iter().enumerate() {
                let (x, y) = (r.x0 + (i % w) as i32, r.y0 + (i / w) as i32);
                let k = (c * 0.8 * sel.sample_channel(x, y, 0)).min(1.0);
                if k > 0.0 {
                    over_native(&fmt, &mut region[i * n..(i + 1) * n], paint.px(x, y), k, false);
                }
            }
            want.write_region(r, &region);
            assert_eq!(got.read_region(rect), want.read_region(rect), "apply_coverage {fmt:?}");
        }
    }

    #[test]
    fn premultiplied_mix_ignores_colour_of_transparent_pixels() {
        let mut d = [0.0, 0.0, 0.0, 0.0];
        mix_premultiplied(&mut d, &[1.0, 0.5, 0.0, 1.0], 3, 0.25);
        assert_eq!(d, [1.0, 0.5, 0.0, 0.25]);
        let mut d = [0.2, 0.2, 0.2, 1.0];
        mix_premultiplied(&mut d, &[0.0, 0.0, 0.0, 0.0], 3, 1.0);
        assert_eq!(d[3], 0.0);
        // Out-of-range alpha index: untouched, no panic.
        let mut d = [0.5, 0.5];
        mix_premultiplied(&mut d, &[1.0, 1.0], 7, 0.5);
        assert_eq!(d, [0.5, 0.5]);
    }

    #[test]
    fn premultiplied_mix_at_full_weight_keeps_the_source_exactly() {
        let mut d = [67_108_864.0, 0.0, 0.0, 1.0];
        mix_premultiplied(&mut d, &[1.0, 0.0, 0.0, 1.0], 3, 1.0);
        assert_eq!(d, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn premultiplied_mix_keeps_colour_at_tiny_alpha() {
        // Half of a barely-there 32-bit red over transparent black is still that red, not half of it.
        let mut d = [0.0, 0.0, 0.0, 0.0];
        mix_premultiplied(&mut d, &[1.0e6, 0.0, 0.0, 5.0e-7], 3, 0.5);
        assert_eq!(d, [1.0e6, 0.0, 0.0, 2.5e-7]);
    }

    #[test]
    fn premultiplied_mix_at_full_weight_keeps_a_tiny_source_alpha() {
        let mut d = [0.0, 0.0, 0.0, 1.0];
        mix_premultiplied(&mut d, &[1.0, 0.0, 0.0, 1.0e-8], 3, 1.0);
        assert_eq!(d, [1.0, 0.0, 0.0, 1.0e-8]);
    }

    #[test]
    fn footprint_stays_inside_the_tips_reach() {
        let radius = 10.5f32;
        for hardness in [1.0, 0.5, 0.0] {
            let dab = Dab::round(Point::new(32.0, 32.0), radius, 1.0);
            let fp = footprint(&dab, 0, hardness);
            let mut painted = 0usize;
            let mut farthest = 0.0f64;
            for y in fp.rect.y0..fp.rect.y1 {
                for x in fp.rect.x0..fp.rect.x1 {
                    let dist = ((x as f64 + 0.5 - dab.center.x).powi(2) + (y as f64 + 0.5 - dab.center.y).powi(2)).sqrt();
                    if fp.at(x, y) <= 0.0 {
                        continue;
                    }
                    painted += 1;
                    farthest = farthest.max(dist);
                    let reach = f64::from(crate::tip_reach(radius, hardness));
                    assert!(
                        dist < reach.max(radius as f64) + 0.5,
                        "hardness {hardness}: pixel ({x}, {y}) at {dist} px from \
                         the centre is painted past the Full Size ring of \
                         {radius} px"
                    );
                }
            }
            assert!(painted > 0, "hardness {hardness}: nothing painted");
            if hardness == 1.0 {
                assert!(
                    farthest > radius as f64,
                    "a hard tip painted only {farthest} px out, so the Full \
                     Size ring at {radius} px is never reached"
                );
            }
        }
    }
}

#[cfg(test)]
mod extent_tests {
    use super::*;
    use crate::{BrushSettings, StrokePoint};

    fn stroke(points: &[(f64, f64)]) -> Stroke {
        Stroke {
            brush: BrushSettings { pressure_size: false, spacing: 0.25, ..Default::default() },
            points: points.iter().map(|&(x, y)| StrokePoint::new(x, y, 1.0)).collect(),
        }
    }

    /// Default `BrushSettings::size` is 20 px, so the box grows by 10 on every side: 20 wider and
    /// 20 taller than the points alone. The expectations below are written as the points' span
    /// plus that, rather than as bare numbers, so the reason for each is visible.
    #[test]
    fn the_points_span_is_measured_without_overflowing() {
        let grown = |w: u64, h: u64| (w + 20) * (h + 20);
        assert_eq!(points_extent(&stroke(&[])), 0, "nothing spans nothing");
        // A single point does draw a dab, so it is no longer treated as spanning nothing: that was
        // the gap @FredApps spotted in the #8707 review.
        assert_eq!(points_extent(&stroke(&[(5.0, 5.0)])), grown(0, 0), "one point spans its own tip");
        assert_eq!(points_extent(&stroke(&[(0.0, 0.0), (10.0, 4.0)])), grown(10, 4));
        assert_eq!(points_extent(&stroke(&[(10.0, 4.0), (0.0, 0.0)])), grown(10, 4), "order does not matter");
        // A fractional span is rounded up, so the bound never reads smaller than the pixels.
        assert_eq!(points_extent(&stroke(&[(0.0, 0.0), (10.5, 4.5)])), grown(11, 5));
        // Input-derived and hostile: the far corners of the accepted range, and non-finite
        // values, answer instead of overflowing or panicking.
        assert_eq!(points_extent(&stroke(&[(-1e6, -1e6), (1e6, 1e6)])), grown(2_000_000, 2_000_000));
        assert_eq!(points_extent(&stroke(&[(f64::MIN, f64::MIN), (f64::MAX, f64::MAX)])), u64::MAX);
        assert_eq!(points_extent(&stroke(&[(f64::NAN, 0.0), (f64::INFINITY, 1.0), (0.0, 0.0), (3.0, 2.0)])), grown(3, 2));
        assert_eq!(points_extent(&stroke(&[(f64::NAN, f64::NAN)])), 0, "no finite point is no span");
        let mut odd = stroke(&[(0.0, 0.0), (10.0, 4.0)]);
        // A nonsense size falls to the renderer's half-pixel radius rather than to nothing: the
        // renderer still draws at that size, so a zero-area box here would walk such a stroke
        // straight into the tiles (#8707 follow-up). 10 x 4 points grown by 0.5 each side.
        odd.brush.size = -50.0;
        assert_eq!(points_extent(&odd), 11 * 5, "a negative size still spans the smallest tip drawn");
        odd.brush.size = f32::NAN;
        assert_eq!(points_extent(&odd), 11 * 5, "and so does a non-finite one");
        odd.brush.size = 0.0;
        assert_eq!(points_extent(&odd), 11 * 5, "and a zero one");
    }

    /// #4961 follow-up: a stroke whose points already span more than the budget is refused
    /// before anything is rendered. Rendering it first builds the tiles the budget exists to
    /// prevent: measured at 93,754 tiles holding 1.5 GB for this very stroke.
    #[test]
    fn a_stroke_wider_than_the_budget_is_refused_without_rendering() {
        let huge = stroke(&[(-1e6, -1e6), (1e6, 1e6)]);
        assert!(points_extent(&huge) > 4_000_000_000);
        let started = std::time::Instant::now();
        assert!(stroke_coverage_within(&huge, 67_108_864).is_none());
        // Rendering this stroke takes seconds and gigabytes; refusing it takes neither. The
        // bound is loose (whole seconds) so a slow machine cannot make this flaky.
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "it was rendered after all: {:?}", started.elapsed());
    }

    #[test]
    fn a_stroke_inside_the_budget_still_renders_its_real_extent() {
        let s = stroke(&[(0.0, 0.0), (40.0, 0.0)]);
        let (bounds, cov) = stroke_coverage_within(&s, 67_108_864).expect("a small stroke fits");
        assert!(bounds.width() > 40 && bounds.height() > 0, "the dabs reach past the points: {bounds:?}");
        assert_eq!(cov.len(), bounds.width() as usize * bounds.height() as usize);
        assert!(cov.iter().any(|&c| c > 0.0), "something was drawn");
        // The precise check still has the last word: the rendered extent is wider than the
        // points, so a budget between the two refuses even though the points would pass.
        let points_only = points_extent(&s);
        let rendered = u64::from(bounds.width()) * u64::from(bounds.height());
        assert!(rendered > points_only, "the rendered box is the larger one: {rendered} vs {points_only}");
        assert!(stroke_coverage_within(&s, rendered - 1).is_none(), "the post-render check still decides");
        assert!(stroke_coverage_within(&s, rendered).is_some(), "and admits the exact extent");
    }
}

#[cfg(test)]
mod dissolve_lock_tests {
    use super::*;

    /// #17839: under Lock Transparent Pixels a scattered pixel takes the source colour whole, even
    /// from a partly transparent source, and keeps its own alpha; a fractional blend would leave
    /// the palette.
    #[test]
    fn a_locked_dissolve_pixel_takes_the_whole_source_colour() {
        let rect = Rect::new(0, 0, 1, 1);
        let mut target = Surface::new(PixelFormat::RGBA32F);
        target.write_region(rect, &[0.0, 1.0, 0.0, 1.0]);
        let paint = Region { rect, ch: 4, data: vec![1.0, 0.0, 0.0, 0.4] };
        let cov = [1.0];
        let mix = CoverageMix { rect, cov: &cov, opacity: 1.0, selection: None, lock_transparency: true };
        restore_coverage_dissolve(&mut target, &mix, &paint, 7);
        assert_eq!(target.rgba(0, 0), [1.0, 0.0, 0.0, 1.0]);
    }
}
