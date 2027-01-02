//! # photocraft-vector
//!
//! Rasterization of vector data from `photocraft-doc`: paths (with Photoshop path operations),
//! shape layers (fill + stroke), vector masks, and the inverse direction (tracing a coverage
//! mask back into a path for "Make Work Path").
//!
//! * [`corners`]: Round Corners for any path (corner anchors between straight or curved segments).
//! * [`edit`]: point-level path editing (Direct Selection, Convert Point) and hit testing.
//! * [`feather`]: the Gaussian blur of a feathered mask (vector masks, pixel masks, soft shapes).
//! * [`flatten`]: cubic Bézier flattening with a distance tolerance.
//! * [`map`]: non-affine maps of paths (Distort, Perspective, Warp).
//! * [`raster`]: exact area-coverage scanline rasterizer (non-zero / even-odd per component,
//!   boolean combination of components, inversion).
//! * [`stroke`]: polygon stroking with miter/round/bevel joins, butt/round/square caps, dashes.
//! * [`shapes`]: live shapes (rectangles with corner radii, ellipses, polygons, stars, lines).
//! * [`trace`]: contour tracing + curve fitting (selection → path).
//!
//! Output is either raw coverage (`f32` per pixel) or sparse tiled [`Surface`]s in any
//! [`PixelFormat`] (only tiles that differ from the default are allocated). Pure Rust, no
//! platform dependencies; builds for `wasm32` (single-threaded there, rayon elsewhere).
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod align_edges;
pub mod corners;
mod curvature;
pub mod edit;
pub mod feather;
pub mod flatten;
pub mod map;
pub mod raster;
pub mod shapes;
pub mod stroke;
pub mod trace;

use photocraft_color::{ColorMode, PixelFormat};
use photocraft_doc::{Fill, FillRule, GradientStyle, Path, PathOp, ShapeLayer, ShapeStroke, StrokeAlign, VectorMask};
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::{Interrupt, Surface};

pub use flatten::{Polyline, flatten_path, flatten_subpath};
pub use raster::Rasterizer;
pub use stroke::{StrokeStyle, stroke_polygons};

/// Default flattening tolerance in pixels (curve-to-chord distance).
pub const DEFAULT_TOLERANCE: f64 = 0.01;

/// Compiles the fill area of `path`: one component per subpath (filled with the path's rule)
/// folded with the subpath operations; open subpaths are closed implicitly.
pub fn fill_rasterizer(path: &Path, tol: f64) -> Rasterizer {
    fill_rasterizer_with(path, tol, &Interrupt::NONE).unwrap_or_default()
}

/// [`fill_rasterizer`] with cooperative cancellation while compiling the path.
fn fill_rasterizer_with(path: &Path, tol: f64, ctl: &Interrupt) -> Option<Rasterizer> {
    ctl.check().ok()?;
    let mut r = Rasterizer::new(path.inverted);
    // One point budget for the whole path, then one edge sort for all components.
    let polys: Vec<Vec<(f64, f64)>> = flatten::flatten_path_with(path, tol, ctl)?.into_iter().map(|l| l.pts).collect();
    for c in path.components() {
        r.push_component_with(polys.get(c.clone()).unwrap_or_default(), path.effective_op(c.start), path.fill_rule, ctl)?;
    }
    r.sort_edges();
    ctl.check().ok()?;
    Some(r)
}

/// Compiles the stroke outline of `path` (all subpaths, one non-zero component).
pub fn stroke_rasterizer(path: &Path, style: &StrokeStyle, tol: f64) -> Rasterizer {
    // Stroke outlines tolerate a coarser flattening than fills (the offset hides chord error).
    let lines = flatten_path(path, (tol * 4.0).min(style.width.max(0.01) * 0.1).max(1e-3));
    let polys = stroke_polygons(&lines, style, tol);
    let mut r = Rasterizer::new(false);
    r.add_component(&polys, PathOp::Combine, FillRule::NonZero);
    r
}

/// Stroke geometry for a shape stroke (dash lengths are multiples of the width in the model).
pub fn stroke_style(s: &ShapeStroke) -> StrokeStyle {
    let w = f64::from(s.width.max(0.0));
    StrokeStyle {
        width: w,
        cap: s.cap,
        join: s.join,
        miter_limit: f64::from(s.miter_limit.max(1.0)),
        dashes: s.dashes.iter().map(|d| f64::from(*d) * w).collect(),
        dash_offset: f64::from(s.dash_offset) * w,
    }
}

/// Fill coverage of `path` over `rect` (row-major, `0..=1`).
pub fn path_coverage(path: &Path, rect: Rect) -> Vec<f32> {
    path_coverage_with(path, rect, &Interrupt::NONE).unwrap_or_default()
}

/// [`path_coverage`] with cancellation during geometry preparation and scanline rendering.
/// Returns no partial coverage when cancelled.
pub fn path_coverage_with(path: &Path, rect: Rect, ctl: &Interrupt) -> Option<Vec<f32>> {
    fill_rasterizer_with(path, DEFAULT_TOLERANCE, ctl)?.render_with(rect, ctl)
}

enum MaskGeometry {
    Constant(f32),
    Path(Rasterizer),
}

/// Bytes a feathered fill's dense coverage plane and blur may hold: three `f32` planes over the
/// fill's area, as the compositor charges a feathered vector mask.
const MAX_FEATHER_WORKING_BYTES: u64 = 512 << 20;

/// Whether a `w` x `h` feathered plane fits the feather's working budget (`MAX_FEATHER_WORKING_BYTES`);
/// a fill whose plane does not is rendered with a hard edge.
pub fn fits_feather_budget(w: usize, h: usize) -> bool {
    (w as u64).checked_mul(h as u64).and_then(|px| px.checked_mul(3 * size_of::<f32>() as u64)).is_some_and(|b| b <= MAX_FEATHER_WORKING_BYTES)
}

/// A vector mask's immutable geometry and density, reusable across render rectangles.
pub struct CompiledVectorMask {
    geometry: MaskGeometry,
    density: Option<f32>,
}

impl CompiledVectorMask {
    /// Compiles only enabled, nonempty paths using the default flattening tolerance.
    pub fn new(m: &VectorMask) -> Self {
        let geometry = if !m.enabled {
            MaskGeometry::Constant(1.0)
        } else if m.path.is_empty() {
            // An empty Photoshop vector mask reveals all, unlike an empty fill path.
            MaskGeometry::Constant(if m.path.inverted { 0.0 } else { 1.0 })
        } else {
            MaskGeometry::Path(fill_rasterizer(&m.path, DEFAULT_TOLERANCE))
        };
        Self { geometry, density: (m.enabled && m.density < 1.0).then(|| m.density.clamp(0.0, 1.0)) }
    }

    /// Effective mask values over `rect`, with invocation-local rasterization state.
    pub fn render(&self, rect: Rect) -> Vec<f32> {
        self.render_with(rect, Rasterizer::render)
    }

    /// Effective mask values without entering a thread pool. Use this while
    /// initializing a shared result that other Rayon workers may wait for.
    pub fn render_sequential(&self, rect: Rect) -> Vec<f32> {
        self.render_with(rect, |rasterizer, rect| {
            let mut v = vec![0.0; rect.width() as usize * rect.height() as usize];
            if !v.is_empty() {
                rasterizer.render_into(rect, &mut v);
            }
            v
        })
    }

    /// Mask values over `rect`, with a path's coverage from `coverage`.
    fn render_with(&self, rect: Rect, coverage: impl FnOnce(&Rasterizer, Rect) -> Vec<f32>) -> Vec<f32> {
        let mut v = match &self.geometry {
            MaskGeometry::Constant(value) => vec![*value; rect.width() as usize * rect.height() as usize],
            MaskGeometry::Path(rasterizer) => coverage(rasterizer, rect),
        };
        self.apply_density(&mut v);
        v
    }

    fn apply_density(&self, v: &mut [f32]) {
        if let Some(d) = self.density {
            for x in v {
                *x = 1.0 - d * (1.0 - *x);
            }
        }
    }
}

/// Effective vector-mask values over `rect` (density applied; all ones when disabled). Like
/// Photoshop, a vector mask without any subpath reveals everything (hides everything when
/// inverted): "Add Vector Mask" starts from an empty, revealing mask.
pub fn vector_mask_values(m: &VectorMask, rect: Rect) -> Vec<f32> {
    CompiledVectorMask::new(m).render(rect)
}

/// Tile-aligned bands (rows of tiles) covering `r`.
fn tile_bands(r: Rect) -> Vec<Rect> {
    let mut out = Vec::new();
    if r.is_empty() {
        return out;
    }
    let step = i64::from(TILE_SIZE);
    let (y0, y1) = (i64::from(r.y0), i64::from(r.y1));
    let mut y = y0.div_euclid(step) * step;
    while y < y1 {
        let next = (y + step).min(y1);
        let band = Rect::new(r.x0, y.max(y0) as i32, r.x1, next as i32);
        out.push(band);
        y = next;
    }
    out
}

/// Splits a band buffer (`channels` floats per pixel) into tile-aligned pieces, skipping
/// pieces where `keep` is false for every pixel.
fn band_tiles(band: Rect, data: &[f32], channels: usize, keep: impl Fn(&[f32]) -> bool) -> Vec<(Rect, Vec<f32>)> {
    let w = band.width() as usize;
    let mut out = Vec::new();
    if band.is_empty() {
        return out;
    }
    let step = i64::from(TILE_SIZE);
    let (x0, x1) = (i64::from(band.x0), i64::from(band.x1));
    let mut x = x0.div_euclid(step) * step;
    while x < x1 {
        let next = (x + step).min(x1);
        let tr = Rect::new(x.max(x0) as i32, band.y0, next as i32, band.y1);
        let tw = tr.width() as usize;
        let mut buf = Vec::with_capacity(tw * tr.height() as usize * channels);
        let mut any = false;
        for row in 0..tr.height() as usize {
            let o = (row * w + (tr.x0 - band.x0) as usize) * channels;
            let slice = &data[o..o + tw * channels];
            if !any && slice.chunks_exact(channels).any(&keep) {
                any = true;
            }
            buf.extend_from_slice(slice);
        }
        if any {
            out.push((tr, buf));
        }
        x = next;
    }
    out
}

/// Runs `f` over the bands of `r` (in parallel groups on native targets) and writes the
/// resulting pieces into `surface`.
fn render_bands(surface: &mut Surface, r: Rect, f: &(dyn Fn(Rect) -> Vec<(Rect, Vec<f32>)> + Sync)) {
    let bands = tile_bands(r);
    #[cfg(not(target_arch = "wasm32"))]
    if photocraft_raster::serial::parallel_allowed() {
        use rayon::prelude::*;
        let group = rayon::current_num_threads().max(1) * 2;
        for chunk in bands.chunks(group) {
            let parts: Vec<Vec<(Rect, Vec<f32>)>> = chunk.par_iter().map(|b| f(*b)).collect();
            for (tr, v) in parts.into_iter().flatten() {
                surface.write_region(tr, &v);
            }
        }
        return;
    }
    for b in bands {
        for (tr, v) in f(b) {
            surface.write_region(tr, &v);
        }
    }
}

/// Renders a rasterizer's coverage into a single-channel surface of `format` (grayscale
/// model, no alpha, e.g. a selection or mask) over `clip`. Outside `clip` the surface reads 0,
/// or 1 for inverted paths whose coverage is written everywhere inside `clip`.
pub fn coverage_surface(r: &Rasterizer, format: PixelFormat, clip: Rect) -> Surface {
    let fmt = PixelFormat::new(ColorMode::Grayscale, format.sample, false);
    let mut s = Surface::new(fmt);
    let area = if r.is_inverted() { clip } else { r.pixel_bounds().map_or(Rect::EMPTY, |b| b.intersect(&clip)) };
    render_bands(&mut s, area, &|band| {
        let cov = r.render(band);
        band_tiles(band, &cov, 1, |p| p[0] > 0.0)
    });
    s
}

/// Colours a caller computes for a fill this crate cannot render alone: a pattern, whose
/// pixels live in the document's pattern table above this crate.
pub trait PaintSource: Send + Sync + std::fmt::Debug {
    /// Straight RGBA at the document point `(x, y)` (a pixel centre).
    fn at(&self, x: f64, y: f64) -> [f32; 4];
}

/// Resolves a fill to a [`Paint`] given the shape's frame (`x0, y0, x1, y1`, the path's control
/// bounds); `None` keeps [`Paint::from_fill`].
pub type PaintResolver<'a> = &'a dyn Fn(&Fill, (f64, f64, f64, f64)) -> Option<Paint>;

/// Colour source for fills and strokes.
#[derive(Clone, Debug)]
pub enum Paint {
    None,
    /// Colours from the caller ([`PaintSource`]).
    Source(std::sync::Arc<dyn PaintSource>),
    /// Straight RGBA.
    Solid([f32; 4]),
    /// Straight CMYK and a separate alpha.
    Cmyk([f32; 4], f32),
    Gradient {
        /// Colour stops sorted by location (straight RGBA).
        stops: Vec<(f32, [f32; 4])>,
        /// Colour midpoint per segment between consecutive sorted stops (missing = 0.5).
        midpoints: Vec<f32>,
        /// Opacity stops `(location, opacity)` sorted by location; empty = each stop's alpha.
        opacity_stops: Vec<(f32, f32)>,
        style: GradientStyle,
        aspect_ratio: f32,
        /// Effective `(angle, scale, offset)` after whole-pixel snapping ([`gradient_layout`]).
        layout: (f32, f32, (f32, f32)),
        reverse: bool,
        dither: bool,
        /// Layout frame (`x0, y0, x1, y1`): the shape's bounds, or the canvas when the fill
        /// does not align with the layer.
        frame: (f64, f64, f64, f64),
    },
}

impl Paint {
    /// Paint for a model fill, with gradients laid out over `bounds` (`x0, y0, x1, y1`) — the
    /// layer's frame — or over `canvas` when the fill is not aligned with the layer. Every
    /// gradient field is honoured (midpoints, opacity stops, centre offset, dither, unsorted
    /// stops), rendering the same pixels as the compositor's fill layers; the parity tests in
    /// `photocraft-compose` (which this crate cannot depend on) keep the two in step. Pattern
    /// fills are transparent here: they need the document's pattern table, which lives above
    /// this crate, so the caller resolves them ([`CompiledShape::with_paints`]).
    pub fn from_fill(f: &Fill, bounds: (f64, f64, f64, f64), canvas: (f64, f64, f64, f64)) -> Paint {
        let rgba = |c: &photocraft_color::Color| {
            let v = c.to_rgb();
            [v[0], v[1], v[2], c.alpha]
        };
        match f {
            Fill::Solid(c) if c.mode == ColorMode::Cmyk => Paint::Cmyk(c.c, c.alpha),
            Fill::Solid(c) => Paint::Solid(rgba(c)),
            // No `..` here on purpose: a new gradient field must fail to compile until the
            // shape renderer honours it (the same sentinel the document/compositor pair uses).
            // `interpolation` is Photoshop's own gradient, already baked into `stops` (#13557).
            Fill::Gradient { aspect_ratio, stops, angle, scale, style, reverse, opacity_stops, midpoints, offset, dither, align, interpolation: _ } => {
                let frame = if *align { bounds } else { canvas };
                let mut stops: Vec<(f32, [f32; 4])> = stops.iter().map(|(p, c)| (*p, rgba(c))).collect();
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut opacity = opacity_stops.clone();
                opacity.sort_by(|a, b| a.0.total_cmp(&b.0));
                Paint::Gradient {
                    stops,
                    midpoints: midpoints.clone(),
                    opacity_stops: opacity,
                    style: *style,
                    aspect_ratio: *aspect_ratio,
                    layout: gradient_layout(*style, *angle, *scale, *offset, frame),
                    reverse: *reverse,
                    dither: *dither,
                    frame,
                }
            }
            Fill::Pattern { .. } => Paint::None,
        }
    }

    /// Straight RGBA at pixel centre `(x, y)`.
    pub fn at(&self, x: f64, y: f64) -> [f32; 4] {
        match self {
            Paint::None => [0.0; 4],
            Paint::Source(source) => source.at(x, y),
            Paint::Solid(c) => *c,
            Paint::Cmyk(inks, alpha) => {
                let [r, g, b] = photocraft_color::convert::cmyk_to_rgb(*inks);
                [r, g, b, *alpha]
            }
            Paint::Gradient { stops, .. } => self.gradient_at(stops, x, y),
        }
    }

    /// RGBA and CMYKA gradients share the layout and opacity ramp. Only the colour channels get dither.
    fn gradient_at<const N: usize>(&self, stops: &[(f32, [f32; N])], x: f64, y: f64) -> [f32; N] {
        let Self::Gradient { midpoints, opacity_stops, style, aspect_ratio, layout, reverse, dither: dith, frame, .. } = self else {
            return [0.0; N];
        };
        let t = gradient_t(*style, layout.0, layout.1, *reverse, layout.2, *frame, x, y, *aspect_ratio);
        let mut c = sample_color(stops, midpoints, t);
        if let Some((alpha, channels)) = c.split_last_mut() {
            *alpha *= sample_opacity(opacity_stops, t);
            if *dith {
                dither(channels, x.floor() as i32, y.floor() as i32);
            }
        }
        c
    }

    /// The most alpha the paint has anywhere (an upper bound; dither moves only the colour).
    fn max_alpha(&self) -> f32 {
        match self {
            Paint::None => 0.0,
            Paint::Source(_) => 1.0,
            Paint::Solid(c) => c[3],
            Paint::Cmyk(_, alpha) => *alpha,
            Paint::Gradient { stops, opacity_stops, .. } => {
                let colour = stops.iter().map(|s| s.1[3]).fold(0.0, f32::max);
                let opacity = if opacity_stops.is_empty() { 1.0 } else { opacity_stops.iter().map(|s| s.1).fold(0.0, f32::max) };
                colour * opacity
            }
        }
    }
}

/// Keep a CMYK gradient's original ink values alongside its RGB preview. Separating the
/// preview back into CMYK would change the inks even at a stop.
struct CompiledPaint {
    paint: Paint,
    ink_stops: Vec<(f32, [f32; 5])>,
}

impl CompiledPaint {
    fn new(fill: &Fill, bounds: (f64, f64, f64, f64), canvas: (f64, f64, f64, f64), resolve: PaintResolver<'_>) -> Self {
        if let Some(paint) = resolve(fill, bounds) {
            return Self { paint, ink_stops: Vec::new() };
        }
        let mut ink_stops = Vec::new();
        if let Fill::Gradient { stops, .. } = fill
            && stops.iter().all(|(_, c)| c.mode == ColorMode::Cmyk)
        {
            ink_stops.extend(stops.iter().map(|(p, c)| (*p, [c.c[0], c.c[1], c.c[2], c.c[3], c.alpha])));
            ink_stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        Self { paint: Paint::from_fill(fill, bounds, canvas), ink_stops }
    }

    fn has_inks(&self) -> bool {
        matches!(self.paint, Paint::Cmyk(..)) || !self.ink_stops.is_empty()
    }

    fn cmyka_at(&self, x: f64, y: f64) -> [f32; 5] {
        if let Paint::Cmyk([c, m, y, k], alpha) = self.paint {
            return [c, m, y, k, alpha];
        }
        if !self.ink_stops.is_empty() {
            return self.paint.gradient_at(&self.ink_stops, x, y);
        }
        let [r, g, b, alpha] = self.paint.at(x, y);
        let [c, m, y, k] = photocraft_color::convert::rgb_to_cmyk([r, g, b]);
        [c, m, y, k, alpha]
    }
}

/// `(chord, diagonal)` gradient lengths over a `w × h` frame at `angle` (radians): Linear and
/// Reflected gradients span the chord, the other styles the half-diagonal. Mirrors the
/// compositor's `effects::gradient_units` (fitted against psd-tools shape-fx2, layer_effects).
fn gradient_units(angle: f64, w: f64, h: f64) -> (f64, f64) {
    let (s, c) = angle.sin_cos();
    let len = ((c * w).powi(2) + (s * h).powi(2)).sqrt().max(1.0);
    let chord = (w / c.abs().max(1e-6)).min(h / s.abs().max(1e-6)).max(1.0);
    (chord, len)
}

/// Effective `(angle, scale, offset)` for a gradient laid out in `frame`, snapping Linear and
/// Reflected end points to whole pixels as Photoshop does: on small frames that changes the
/// effective angle. Mirrors the compositor's `fill_layout::gradient_layout`, which the GPU
/// compositor shares.
fn gradient_layout(style: GradientStyle, angle: f32, scale: f32, offset: (f32, f32), frame: (f64, f64, f64, f64)) -> (f32, f32, (f32, f32)) {
    let unchanged = (angle, scale, offset);
    // Shape Burst reads as Linear anywhere but in a stroke.
    if !matches!(style, GradientStyle::Linear | GradientStyle::ShapeBurst | GradientStyle::Reflected)
        || !angle.is_finite()
        || !scale.is_finite()
        || !offset.0.is_finite()
        || !offset.1.is_finite()
    {
        return unchanged;
    }
    let w = (frame.2 - frame.0).max(1.0);
    let h = (frame.3 - frame.1).max(1.0);
    let (cx, cy) = (frame.0 + w / 2.0 + f64::from(offset.0) * w, frame.1 + h / 2.0 + f64::from(offset.1) * h);
    // Unscaled chord length along `a` (radians), as `gradient_t`.
    let chord_of = |a: f64| gradient_units(a, w, h).0;
    let a = f64::from(angle).to_radians();
    let half = chord_of(a) * f64::from(scale.max(1e-3)) / 2.0;
    let (s, c) = a.sin_cos();
    let (dx, dy) = (c * half, -s * half);
    // Truncate to the pixel grid (with a little slack for rounding error in exact cases).
    let snap = |v: f64| (v + 1e-4).floor();
    let end = (snap(cx + dx), snap(cy + dy));
    let (start, mid) = match style {
        GradientStyle::Reflected => ((cx, cy), (cx, cy)),
        _ => {
            let s0 = (snap(cx - dx), snap(cy - dy));
            (s0, ((s0.0 + end.0) / 2.0, (s0.1 + end.1) / 2.0))
        }
    };
    let v = (end.0 - start.0, end.1 - start.1);
    let len = v.0.hypot(v.1);
    if len < 0.5 {
        return unchanged;
    }
    let a2 = (-v.1).atan2(v.0);
    // Reflected spans half the chord from the centre; Linear the whole chord.
    let span = if style == GradientStyle::Reflected { 2.0 * len } else { len };
    let scale2 = span / chord_of(a2);
    let shift = (((mid.0 - cx) / w) as f32, ((mid.1 - cy) / h) as f32);
    (a2.to_degrees() as f32, scale2 as f32, (offset.0 + shift.0, offset.1 + shift.1))
}

/// Gradient parameter `t` (`0..=1`) at pixel centre `(x, y)` in `frame`: the centre moves by
/// `offset` (a fraction of the frame), Linear and Reflected gradients sample the pixel's
/// top-left corner (Photoshop's whole-pixel end points). Mirrors the compositor's
/// `effects::gradient_t` (which the parity tests keep in step); unlike the compositor, the
/// frame stays exact fractional shape bounds.
#[allow(clippy::too_many_arguments)]
fn gradient_t(
    style: GradientStyle,
    angle: f32,
    scale: f32,
    reverse: bool,
    offset: (f32, f32),
    frame: (f64, f64, f64, f64),
    x: f64,
    y: f64,
    aspect_ratio: f32,
) -> f32 {
    let w = (frame.2 - frame.0).max(1.0);
    let h = (frame.3 - frame.1).max(1.0);
    let cx = frame.0 + w / 2.0 + f64::from(offset.0) * w;
    let cy = frame.1 + h / 2.0 + f64::from(offset.1) * h;
    let a = f64::from(angle).to_radians();
    let (s, c) = a.sin_cos();
    let (dx, dy) = (x - cx, y - cy);
    let along = dx * c - dy * s;
    let across = dx * s + dy * c;
    let ratio = if aspect_ratio.is_finite() { f64::from(aspect_ratio.clamp(1.0, 20.0)) } else { 1.0 };
    let (chord, len) = gradient_units(a, w, h);
    let (chord, len) = (chord * f64::from(scale.max(1e-3)), len * f64::from(scale.max(1e-3)));
    let corner = 0.5 * (c - s);
    let mut t = match style {
        GradientStyle::Linear | GradientStyle::ShapeBurst => (along - corner) / chord + 0.5,
        GradientStyle::Reflected => ((along - corner) / (chord / 2.0)).abs(),
        GradientStyle::Radial if ratio != 1.0 => along.hypot(across * ratio) / (len / 2.0),
        GradientStyle::Radial => dx.hypot(dy) / (len / 2.0),
        GradientStyle::Diamond => (along.abs() + across.abs() * ratio) / (len / 2.0),
        // Clockwise sweep starting at the gradient angle.
        GradientStyle::Angle => ((a - (-dy).atan2(dx)) / std::f64::consts::TAU).rem_euclid(1.0),
    };
    t = t.clamp(0.0, 1.0);
    (if reverse { 1.0 - t } else { t }) as f32
}

/// Where a segment of relative position `u` lands once its midpoint is `m` (0.5 = unchanged):
/// the colour is half-way at `m`, linear on either side. Mirrors the compositor's
/// `gradient_fill::midpoint_remap`.
fn midpoint_remap(u: f32, m: f32) -> f32 {
    let m = m.clamp(0.05, 0.95);
    if (m - 0.5).abs() < 1e-6 {
        u
    } else if u <= m {
        0.5 * u / m
    } else {
        0.5 + 0.5 * (u - m) / (1.0 - m)
    }
}

/// Colour stops with midpoints at `t` (stops sorted by location).
fn sample_color<const N: usize>(stops: &[(f32, [f32; N])], mids: &[f32], t: f32) -> [f32; N] {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return [0.0; N] };
    if t <= first.0 {
        return first.1;
    }
    // The segment ending at the first stop at or past `t` (bisection: this runs per pixel, and a
    // gradient can carry any number of stops). Past the last stop, or for a NaN, there is none.
    let at = stops.partition_point(|s| s.0 < t);
    let (Some(a), Some(b)) = (at.checked_sub(1).and_then(|k| stops.get(k)), stops.get(at)) else { return last.1 };
    let u = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
    let k = midpoint_remap(u, mids.get(at - 1).copied().unwrap_or(0.5));
    std::array::from_fn(|ch| a.1[ch] + (b.1[ch] - a.1[ch]) * k)
}

/// Opacity stops at `t` (stops sorted by location; 1.0 when empty).
fn sample_opacity(stops: &[(f32, f32)], t: f32) -> f32 {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return 1.0 };
    if t <= first.0 {
        return first.1;
    }
    let at = stops.partition_point(|s| s.0 < t);
    let (Some(a), Some(b)) = (at.checked_sub(1).and_then(|k| stops.get(k)), stops.get(at)) else { return last.1 };
    let u = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
    a.1 + (b.1 - a.1) * u
}

/// Adds one level of the shared dither noise to a colour's channels (as the Gradient tool and
/// the compositor's fill layers do).
fn dither(c: &mut [f32], x: i32, y: i32) {
    let n = (photocraft_color::dither_noise(x, y) - 0.5) / 255.0;
    for ch in c {
        *ch = (*ch + n).clamp(0.0, 1.0);
    }
}

/// How much of a shape's fill shows at each pixel: the path's coverage, or (with a density or
/// feather) the path as the fill's soft vector mask.
enum FillCoverage {
    Path(Rasterizer),
    /// Density without feather: `1 - density × (1 - coverage)`.
    Dense(Rasterizer, f32),
    /// Feathered (and maybe less dense): the mask over `area`, `outside` everywhere else.
    Plane {
        area: Rect,
        values: Vec<f32>,
        outside: f32,
    },
}

impl FillCoverage {
    /// Builds the fill's coverage for `shape` over the frame `canvas` (a feather is blurred
    /// within it, as the compositor blurs a vector mask within the canvas).
    fn new(shape: &ShapeLayer, area: &Rasterizer, canvas: Rect) -> Self {
        if !shape.has_soft_mask() {
            return FillCoverage::Path(area.clone());
        }
        let density = if shape.density.is_finite() { shape.density.clamp(0.0, 1.0) } else { 1.0 };
        let sigma = feather::feather_sigma(shape.feather);
        if sigma <= 0.0 {
            return FillCoverage::Dense(area.clone(), density);
        }
        // Exactly what the compositor does for a vector mask with these settings
        // (`photocraft-compose::masks::build_mask`): coverage with density, blurred.
        let soften = |v: &mut [f32]| {
            if density < 1.0 {
                for x in v.iter_mut() {
                    *x = 1.0 - density * (1.0 - *x);
                }
            }
        };
        let mut far = area.render(Rect::from_xywh(canvas.x0.saturating_sub(1_000_000), canvas.y0.saturating_sub(1_000_000), 1, 1));
        soften(&mut far);
        let outside = far.first().copied().unwrap_or(0.0);
        let region = feather::path_area(&shape.path, sigma).intersect(&canvas);
        let (w, h) = (region.width() as usize, region.height() as usize);
        // The plane spans the path's whole bounds, so a few distant contours can make it
        // canvas-sized; with the blur's line buffers it is held at once. Same budget as the
        // compositor's feathered vector masks (`photocraft-compose::masks::build_mask`).
        if !fits_feather_budget(w, h) {
            return FillCoverage::Dense(area.clone(), density);
        }
        let mut values = Vec::new();
        if values.try_reserve_exact(w.saturating_mul(h)).is_err() {
            // Too large to blur: keep the edge hard rather than fail the render.
            return FillCoverage::Dense(area.clone(), density);
        }
        values.resize(w * h, 0.0);
        if !values.is_empty() {
            area.render_into(region, &mut values);
            soften(&mut values);
            feather::gaussian(&mut values, w, h, sigma);
        }
        FillCoverage::Plane { area: region, values, outside }
    }

    /// Pixel bounds of the visible fill (`None` = nothing).
    fn bounds(&self) -> Option<Rect> {
        const ALL: Rect = Rect::new(i32::MIN / 4, i32::MIN / 4, i32::MAX / 4, i32::MAX / 4);
        match self {
            FillCoverage::Path(r) => r.pixel_bounds(),
            FillCoverage::Dense(_, d) if *d < 1.0 => Some(ALL),
            FillCoverage::Dense(r, _) => r.pixel_bounds(),
            FillCoverage::Plane { outside, .. } if *outside > 0.0 => Some(ALL),
            FillCoverage::Plane { area, .. } => (!area.is_empty()).then_some(*area),
        }
    }

    fn render(&self, rect: Rect) -> Vec<f32> {
        match self {
            FillCoverage::Path(r) => r.render(rect),
            FillCoverage::Dense(r, d) => {
                let mut v = r.render(rect);
                for x in &mut v {
                    *x = 1.0 - d * (1.0 - *x);
                }
                v
            }
            FillCoverage::Plane { area, values, outside } => {
                let w = area.width() as usize;
                let mut v = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
                for y in rect.y0..rect.y1 {
                    for x in rect.x0..rect.x1 {
                        let inside = area.contains(x, y);
                        let i = if inside { (y - area.y0) as usize * w + (x - area.x0) as usize } else { usize::MAX };
                        v.push(values.get(i).copied().unwrap_or(*outside));
                    }
                }
                v
            }
        }
    }
}

/// Everything needed to render a shape layer, compiled once.
pub struct CompiledShape {
    fill: Option<(FillCoverage, CompiledPaint)>,
    stroke: Option<(Rasterizer, CompiledPaint, f32)>,
    /// Fill area used to clip inside/outside strokes.
    align: Option<(Rasterizer, bool)>,
    bounds: Option<Rect>,
}

impl CompiledShape {
    /// Compiles the shape at flattening tolerance `tol`. `canvas` is the frame gradients
    /// without "Align with layer" are laid out in, and the area a feather is computed over.
    pub fn new(shape: &ShapeLayer, tol: f64, canvas: Rect) -> Self {
        Self::with_frames(shape, tol, canvas, canvas)
    }

    /// [`CompiledShape::new`] with the feather computed over `coverage` while gradients still lay
    /// out in `gradient_frame`: measuring a shape beyond the canvas it is drawn in.
    ///
    /// A shape with Align Edges on (`use_aligned_rendering`) renders [`align_edges::aligned_path`]
    /// instead of its stored path: every renderer (layer caches, the compositor's fill/stroke
    /// split, previews, extents) compiles shapes here, so they all agree.
    pub fn with_frames(shape: &ShapeLayer, tol: f64, coverage: Rect, gradient_frame: Rect) -> Self {
        Self::with_paints(shape, tol, coverage, gradient_frame, &|_, _| None)
    }

    /// [`CompiledShape::with_frames`] with the fill and stroke paints that `resolve` gives (a
    /// pattern from the document's table) in place of [`Paint::from_fill`]'s.
    pub fn with_paints(shape: &ShapeLayer, tol: f64, coverage: Rect, gradient_frame: Rect, resolve: PaintResolver<'_>) -> Self {
        let aligned = align_edges::aligned_shape(shape, tol);
        let shape = aligned.as_ref().unwrap_or(shape);
        let pb = shape.path.control_bounds().unwrap_or((0.0, 0.0, 0.0, 0.0));
        let g = gradient_frame;
        let cb = (f64::from(g.x0), f64::from(g.y0), f64::from(g.x1), f64::from(g.y1));
        let area = fill_rasterizer(&shape.path, tol);
        let mut bounds = None;
        let fill = shape.fill.as_ref().map(|f| {
            let coverage = FillCoverage::new(shape, &area, coverage);
            bounds = coverage.bounds();
            (coverage, CompiledPaint::new(f, pb, cb, resolve))
        });
        let all_closed = shape.path.subpaths.iter().all(|s| s.closed);
        let mut align = None;
        let stroke = shape.stroke.as_ref().filter(|s| s.width > 0.0 && s.opacity > 0.0).map(|s| {
            let mut st = stroke_style(s);
            if all_closed && s.align != StrokeAlign::Center {
                // Inside/outside strokes: a centred stroke twice as wide, clipped by the fill area.
                st.width *= 2.0;
                align = Some((area.clone(), s.align == StrokeAlign::Inside));
            }
            let r = stroke_rasterizer(&shape.path, &st, tol);
            let sb = r.pixel_bounds();
            bounds = match (bounds, sb) {
                (Some(a), Some(b)) => Some(a.union(&b)),
                (a, b) => a.or(b),
            };
            (r, CompiledPaint::new(&s.paint, pb, cb, resolve), s.opacity.clamp(0.0, 1.0))
        });
        if shape.path.inverted && shape.fill.is_some() {
            bounds = Some(Rect::new(i32::MIN / 4, i32::MIN / 4, i32::MAX / 4, i32::MAX / 4));
        }
        CompiledShape { fill, stroke, align, bounds }
    }

    /// Pixel bounds of the rendering (`None` = nothing visible).
    pub fn bounds(&self) -> Option<Rect> {
        self.bounds
    }

    /// Straight RGBA for every pixel of `rect`.
    pub fn render_rgba(&self, rect: Rect) -> Vec<[f32; 4]> {
        self.render_components(rect, |p, x, y| p.paint.at(x, y))
    }

    fn render_components<const N: usize>(&self, rect: Rect, at: impl Fn(&CompiledPaint, f64, f64) -> [f32; N]) -> Vec<[f32; N]> {
        let n = rect.width() as usize * rect.height() as usize;
        let mut out = vec![[0.0; N]; n];
        let alpha = N - 1;
        let w = rect.width() as usize;
        if let Some((r, paint)) = &self.fill {
            let cov = r.render(rect);
            for (i, (o, c)) in out.iter_mut().zip(&cov).enumerate() {
                if *c > 0.0 {
                    let (x, y) = ((rect.x0 + (i % w) as i32) as f64 + 0.5, (rect.y0 + (i / w) as i32) as f64 + 0.5);
                    let mut p = at(paint, x, y);
                    p[alpha] *= c;
                    *o = p;
                }
            }
        }
        if let Some((r, paint, opacity)) = &self.stroke {
            let mut cov = r.render(rect);
            if let Some((area, inside)) = &self.align {
                let a = area.render(rect);
                for (c, f) in cov.iter_mut().zip(&a) {
                    *c *= if *inside { *f } else { 1.0 - *f };
                }
            }
            for (i, (o, c)) in out.iter_mut().zip(&cov).enumerate() {
                if *c <= 0.0 {
                    continue;
                }
                let (x, y) = ((rect.x0 + (i % w) as i32) as f64 + 0.5, (rect.y0 + (i / w) as i32) as f64 + 0.5);
                let s = at(paint, x, y);
                let sa = s[alpha] * c * opacity;
                let da = o[alpha];
                let a = sa + da * (1.0 - sa);
                if a > 0.0 {
                    for k in 0..alpha {
                        o[k] = (s[k] * sa + o[k] * da * (1.0 - sa)) / a;
                    }
                }
                o[alpha] = a;
            }
        }
        out
    }

    /// Renders into a new surface of `format` over `clip` (typically the canvas: it bounds the
    /// render and anchors gradients whose fill is not aligned with the layer).
    pub fn render(&self, format: PixelFormat, clip: Rect) -> Surface {
        let mut s = Surface::new(format);
        let Some(b) = self.bounds else { return s };
        let area = b.intersect(&clip);
        let ch = format.channels();
        let native_cmyk = format.mode == ColorMode::Cmyk
            && (self.fill.as_ref().is_some_and(|(_, paint)| paint.has_inks()) || self.stroke.as_ref().is_some_and(|(_, paint, _)| paint.has_inks()));
        let space = photocraft_color::convert::active_cmyk_space();
        let render = |band| {
            if native_cmyk {
                let mut cmyka = self.render_components(band, CompiledPaint::cmyka_at);
                for pixel in &mut cmyka {
                    if pixel[4] <= 0.0 {
                        *pixel = [0.0; 5];
                    }
                }
                let vals: Vec<_> = cmyka.iter().flat_map(|p| p[..ch].iter().copied()).collect();
                return band_tiles(band, &vals, ch, |px| if format.alpha { px[4] > 0.0 } else { px.iter().any(|v| *v != 0.0) });
            }
            let rgba = self.render_rgba(band);
            let mut vals = vec![0.0f32; rgba.len() * ch];
            for (p, o) in rgba.iter().zip(vals.chunks_exact_mut(ch)) {
                if p[3] > 0.0 {
                    photocraft_raster::from_rgba_into(&format, *p, o);
                }
            }
            let alpha = format.alpha;
            band_tiles(band, &vals, ch, |px| if alpha { px[ch - 1] > 0.0 } else { px.iter().any(|v| *v != 0.0) })
        };
        // A band's RGB↔CMYK conversions run on workers that do not inherit the document profile.
        render_bands(&mut s, area, &|band| photocraft_color::convert::with_cmyk_space(space.as_ref(), || render(band)));
        s
    }
}

/// Whether `shape` can draw anything a document of sample type `sample` stores: false when its fill and
/// stroke paints are clear, or together so faint that every pixel's alpha rounds to zero there (the
/// alpha [`Surface::covered_bounds`] reads). Decided from the paints alone, without building the
/// shape's coverage or blurring its feather.
pub fn shape_may_draw(shape: &ShapeLayer, sample: photocraft_color::SampleType) -> bool {
    let none = (0.0, 0.0, 0.0, 0.0);
    let fill = shape.fill.as_ref().map_or(0.0, |f| Paint::from_fill(f, none, none).max_alpha());
    let stroke = shape
        .stroke
        .as_ref()
        .filter(|s| s.width > 0.0 && s.opacity > 0.0)
        .map_or(0.0, |s| Paint::from_fill(&s.paint, none, none).max_alpha() * s.opacity.clamp(0.0, 1.0));
    // The stroke composites over the fill (in the renderer's order), so a pixel holds at most both
    // together. The margin keeps the bound above float rounding the render adds (a blurred feather's
    // coverage can pass 1 by an ulp): a bound too high only renders a probe that finds nothing.
    let (fill, stroke) = (fill.clamp(0.0, 1.0), stroke.clamp(0.0, 1.0));
    let alpha = (stroke + fill * (1.0 - stroke)) * 1.001;
    let format = PixelFormat::new(ColorMode::Grayscale, sample, true);
    let mut px = vec![0u8; format.bytes_per_pixel()];
    photocraft_raster::encode_pixel(&format, &[0.0, alpha], &mut px);
    px.get(format.bytes_per_pixel() - sample.bytes()..).is_some_and(|a| a.iter().any(|&b| b != 0))
}

/// Renders a shape layer's appearance (fill, then stroke over it) in `format`, clipped to
/// `clip` — the canvas, which also lays out gradients whose fill is not aligned with the layer.
pub fn render_shape(shape: &ShapeLayer, format: PixelFormat, clip: Rect) -> Surface {
    render_shape_with(shape, format, clip, &|_, _| None)
}

/// [`render_shape`] with the paints `resolve` gives ([`CompiledShape::with_paints`]).
pub fn render_shape_with(shape: &ShapeLayer, format: PixelFormat, clip: Rect, resolve: PaintResolver<'_>) -> Surface {
    CompiledShape::with_paints(shape, DEFAULT_TOLERANCE, clip, clip, resolve).render(format, clip)
}

#[cfg(test)]
mod tests;
