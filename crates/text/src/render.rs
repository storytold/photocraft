//! Rasterizes a [`TextLayout`] into a document-space [`Surface`] of any pixel format.

use photocraft_color::{Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::text::AntiAlias;
use photocraft_geom::{Affine, Rect, TILE_SIZE};
use photocraft_raster::Surface;
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::outline::DrawSettings;
use skrifa::string::StringId;
use skrifa::{GlyphId, MetadataProvider};
use std::sync::Arc;

use crate::bitmap_glyphs;
use crate::color_glyphs::{Ink, Limits, NoPaint, OutlineBounds, Painter, Shape};
use crate::layout::{DecorationRect, GlyphOrient, PlacedGlyph, TextLayout, effective_horizontal_scale};
use crate::raster::{Bounds, Coverage, LineSink, Pen, Xform, rect_to};
use crate::svg_glyphs::{self, SvgGlyph};
use crate::warp::{Placement, Warp};

#[cfg(not(target_arch = "wasm32"))]
use crate::raster::Line;
#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;

/// Faux-italic slant in degrees (Photoshop-like).
pub const FAUX_ITALIC_DEG: f32 = 12.0;
/// How far faux bold grows the outline on every side, in pixels (`crate::embolden`): stems get
/// twice this heavier. Photoshop thickens by about `size/72`; the flat 3.6% of the size used
/// before overshot its ink by 1.3–1.5× from 50 px up. So the ring follows the size, with a pixel
/// floor that fades in below ~32 px (Photoshop's small type reads heavier than `size/72`) and a
/// cap so a sub-pixel glyph does not grow into a blob.
pub fn faux_bold_radius(size_px: f32) -> f32 {
    (size_px / 72.0).max((size_px / 40.0).min(0.45))
}

/// Largest raster we produce (pixels), as a guard against absurd sizes.
const MAX_PIXELS: u64 = 256 * 1024 * 1024;
/// Cumulative work budget across the colour passes of one render, in coverage pixels and the
/// encoded PNG bytes of bitmap glyphs.
pub(crate) const MAX_PASS_PIXELS: u64 = MAX_PIXELS * 4;
/// Peak working bytes one rasterization may keep live. [`MAX_PIXELS`] does not bound them: the
/// accumulator and the output surface are both `stride` deep, so a CMYK render reserves several
/// times what a plain grey one does for the same pixels.
const MAX_RASTER_BYTES: u64 = if cfg!(target_pointer_width = "64") { 4 << 30 } else { 1 << 30 };

/// Whether a `w` x `h` render's peak working bytes fit `max_bytes`: the f32 accumulator and the
/// output surface (both `stride` deep), plus the coverage buffers. A pass is budgeted two, as
/// when `Coverage::finish` built its coverage beside the accumulator; it now resolves in place,
/// so that leaves headroom too.
/// Faux bold draws its thickened outlines in that same pass; a `bold` render is still budgeted
/// one buffer higher, as when it was stamped into a buffer of its own, which leaves it headroom.
/// `false` when the arithmetic overflows, so an absurd size is refused rather than wrapping.
fn fits_raster_budget(w: usize, h: usize, stride: usize, sample: SampleType, bold: bool, max_bytes: u64) -> bool {
    let f32s = size_of::<f32>() as u64;
    let peak = (w as u64).checked_mul(h as u64).and_then(|px| {
        let deep = px.checked_mul(stride as u64)?.checked_mul(f32s + sample.bytes() as u64)?;
        let coverage = px.checked_mul(if bold { 3 } else { 2 })?.checked_mul(f32s)?;
        deep.checked_add(coverage)
    });
    peak.is_some_and(|b| b <= max_bytes)
}

/// Whether the whole tiles the output surface stores for `rect` fit `max_bytes`. A thin rectangle
/// (an extreme transform of short text) crosses many tiles while holding few pixels, so the pixel
/// budget alone doesn't bound them. `held` is what the accumulator keeps alive meanwhile: the
/// tiles are allocated while it is still in use.
fn fits_tile_budget(rect: Rect, format: PixelFormat, held: u64, max_bytes: u64) -> bool {
    let tile_px = (TILE_SIZE as u64).pow(2);
    rect.tile_count()
        .checked_mul(tile_px)
        .and_then(|px| px.checked_mul(format.bytes_per_pixel() as u64))
        .and_then(|b| b.checked_add(held))
        .is_some_and(|b| b <= max_bytes)
}

/// Bounds the whole raster before either pass preparation or allocation.
fn fits_pixel_budget(rect: Rect) -> bool {
    rect.width() as u64 * rect.height() as u64 <= MAX_PIXELS
}

/// The byte budget left after the row flags, if the accumulator, coverage and output tiles fit.
fn raster_budget(rect: Rect, format: PixelFormat, any_bold: bool) -> Option<u64> {
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    let stride = format.channels();
    let acc_bytes = (w as u64).checked_mul(h as u64)?.checked_mul((stride * size_of::<f32>()) as u64)?;
    let budget = MAX_RASTER_BYTES.saturating_sub(h as u64);
    (fits_raster_budget(w, h, stride, format.sample, any_bold, budget) && fits_tile_budget(rect, format, acc_bytes, budget)).then_some(budget)
}

/// Builds the clipped bounds of each coverage pass before allocation, charging only the
/// area that pass draws. The renderer and redraw preflight use this same work limit.
fn plan_color_passes(
    layout: &TextLayout,
    transform: &Affine,
    warp: Option<&Warp>,
    rect: Rect,
    colors: &[(Color, bool, Pass)],
    per_colour: bool,
) -> Option<(Xform, Vec<Rect>, u64)> {
    let xf = Xform([1.0, 0.0, 0.0, 1.0, -f64::from(rect.x0), -f64::from(rect.y0)]).mul(&Xform(transform.m));
    let whole = Rect::new(0, 0, rect.width() as i32, rect.height() as i32);
    let mut rects = Vec::new();
    rects.try_reserve_exact(colors.len()).ok()?;
    let mut pixels = 0u64;
    for (_, _, pass) in colors {
        let sub = if per_colour {
            let mut bounds = Bounds::default();
            draw(layout, &xf, &mut bounds, Some(pass), warp, &[]);
            bounds.rect.map_or(Ok(Rect::EMPTY), rect_from_bounds).ok()?.intersect(&whole)
        } else {
            whole
        };
        if !sub.is_empty() {
            let cost = u64::from(sub.width()).checked_mul(u64::from(sub.height()))?;
            pixels = pixels.checked_add(cost).filter(|&total| total <= MAX_PASS_PIXELS)?;
        }
        rects.push(sub);
    }
    Some((xf, rects, pixels))
}

/// Refuses an ink rectangle or coverage plan that exceeds the renderer's limits.
pub(crate) fn check_raster_limits(layout: &TextLayout, transform: &Affine, format: PixelFormat, warp: Option<&Warp>) -> Result<(), Rect> {
    let rect = checked_ink_rect(layout, transform, warp)?;
    if !fits_pixel_budget(rect) {
        return Err(rect);
    }
    if !rect.is_empty() {
        let colors = visible_color_passes(layout, warp);
        let format = PixelFormat { alpha: true, ..format };
        if !colors.is_empty()
            && (raster_budget(rect, format, colors.iter().any(|(_, bold, _)| *bold)).is_none()
                || plan_color_passes(layout, transform, warp, rect, &colors, true).is_none())
        {
            return Err(rect);
        }
    }
    Ok(())
}

/// A zeroed buffer, or `None` when its bytes cannot be reserved.
fn zeroed(len: usize) -> Option<Vec<f32>> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).ok()?;
    v.resize(len, 0.0);
    Some(v)
}

/// What a refused or unrenderable layout returns.
fn nothing(format: PixelFormat) -> Rendered {
    Rendered { surface: Surface::new(format), rect: Rect::new(0, 0, 0, 0) }
}

/// Maps raw area-coverage to the opacity Photoshop's anti-alias modes imply. Exponents above 1 thin
/// the fringe (sharper); below 1 widen it (stronger smoothing).
pub(crate) fn shape_antialias_coverage(cv: f32, mode: AntiAlias) -> f32 {
    if !cv.is_finite() {
        return 0.0;
    }
    let cv = cv.clamp(0.0, 1.0);
    match mode {
        AntiAlias::None => {
            if cv >= 0.5 {
                1.0
            } else {
                0.0
            }
        }
        AntiAlias::Smooth => cv,
        AntiAlias::Strong => cv.powf(0.55),
        AntiAlias::Crisp => cv.powf(1.35),
        AntiAlias::Sharp | AntiAlias::Windows | AntiAlias::WindowsLcd => cv.powf(2.2),
    }
}

// Calibrated against the horizontal Arial 48 pt reference at 72 ppi (#32319).
// Other sizes, fonts, transforms and warps keep their existing coverage.
fn calibrated_edge_range(layout: &TextLayout, transform: &Affine, format: PixelFormat, warp: Option<&Warp>, mode: AntiAlias) -> Option<(f32, f32)> {
    if layout.vertical
        || warp.is_some()
        || layout.px_per_pt != 1.0
        || transform.m[..4] != Affine::IDENTITY.m[..4]
        || format != PixelFormat::RGBA8
        || layout.glyphs.is_empty()
        || !layout.styles.iter().all(|style| {
            effective_horizontal_scale(style) == 1.0
                && (style.vertical_scale == 1.0 || style.vertical_scale <= 0.0)
                && style.baseline_shift_pt == 0.0
                && !style.faux_italic
                && !style.faux_bold
        })
        || !layout.faces.iter().all(|face| {
            // Synthetic small caps have their own smaller face size. Font aliases and
            // fallbacks are resolved in the face data, independently of the run's family.
            face.size_px == 48.0
                && face.skew_deg == 0.0
                && !face.embolden
                && skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index).is_ok_and(|font| {
                    font.localized_strings(StringId::POSTSCRIPT_NAME).english_or_first().is_some_and(|name| name.chars().eq("ArialMT".chars()))
                })
        })
    {
        return None;
    }
    match mode {
        AntiAlias::None => None,
        AntiAlias::Sharp => Some((0.04, 0.88)),
        AntiAlias::Crisp => Some((0.08, 0.955)),
        AntiAlias::Strong => Some((0.0, 0.80)),
        AntiAlias::Smooth => Some((0.08, 0.90)),
        AntiAlias::WindowsLcd => Some((0.09, 0.84)),
        AntiAlias::Windows => Some((0.07, 0.80)),
    }
}

/// Rendered text: pixels in document space plus the covered rectangle.
pub struct Rendered {
    pub surface: Surface,
    pub rect: Rect,
}

/// Bends text-space lines with a [`Warp`], then maps them through `post` into `inner`.
struct WarpSink<'a, S: LineSink> {
    inner: &'a mut S,
    warp: &'a Warp,
    post: Xform,
    /// The baseline of the line the lines belong to, when it is not their own y (a decoration
    /// shifted off its line): path text on two runs places them by it.
    baseline: Option<f64>,
}

impl<S: LineSink> LineSink for WarpSink<'_, S> {
    fn line(&mut self, p0: (f64, f64), p1: (f64, f64)) {
        let len = ((p1.0 - p0.0).powi(2) + (p1.1 - p0.1).powi(2)).sqrt();
        let n = ((len / self.warp.max_segment()).ceil() as usize).clamp(1, 256);
        let map = |t: f64| {
            let (x, y) = (p0.0 + (p1.0 - p0.0) * t, p0.1 + (p1.1 - p0.1) * t);
            let (x, y) = self.baseline.map_or_else(|| self.warp.apply(x, y), |baseline| self.warp.apply_on_line(x, y, baseline));
            self.post.apply(x, y)
        };
        let mut a = map(0.0);
        for i in 1..=n {
            let b = map(i as f64 / n as f64);
            self.inner.line(a, b);
            a = b;
        }
    }
}

fn is_bold(layout: &TextLayout, g: &PlacedGlyph) -> bool {
    let face_bold = layout.faces.get(g.face as usize).is_some_and(|f| f.embolden);
    layout.styles.get(g.style as usize).is_some_and(|s| s.faux_bold) || face_bold
}

/// Whether a path boundary hides any drawable glyph.
/// Uses the same glyph centers and placement rules as rasterization.
pub fn path_overflows(layout: &TextLayout, shape: &photocraft_doc::text::TextShape) -> bool {
    let Some(warp) = Warp::on_path_for_layout(shape, layout) else { return false };
    layout.glyphs.iter().any(|glyph| glyph_is_placed(layout, glyph, None) && !glyph_is_placed(layout, glyph, Some(&warp)))
}

fn glyph_is_placed(layout: &TextLayout, g: &PlacedGlyph, warp: Option<&Warp>) -> bool {
    let Some(face) = layout.faces.get(g.face as usize) else {
        return false;
    };
    let Ok(font) = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index) else {
        return false;
    };
    let coords: Vec<NormalizedCoord> = face.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
    // A colour glyph can paint layers, an SVG document or a bitmap even without a base outline.
    let id = GlyphId::new(g.id);
    if font.outline_glyphs().get(id).is_none()
        && color_glyph(&font, id, &coords).is_none()
        && svg_shape(&font, &face.font, id, &coords).is_none()
        && bitmap_glyphs::get(&font, id, face.size_px).is_none()
    {
        return false;
    }
    if let Some(w) = warp
        && matches!(w.place_glyph_at(glyph_center(layout, g, &font, face.size_px, &coords), f64::from(g.y)), Placement::Hidden)
    {
        return false;
    }
    true
}

/// The glyphs and decorations one colour pass draws, as indices into the layout's lists.
#[derive(Default)]
pub(crate) struct Pass {
    pub(crate) glyphs: Vec<usize>,
    pub(crate) decorations: Vec<usize>,
}

/// Distinct visible colours (`alpha > 0.0`) used by placed glyphs or decorations, each paired with
/// whether any placed glyph of that colour uses faux/synthetic bold and the items it draws. Built
/// in one pass with a hash of the colour: a linear search per glyph, and then a walk of every
/// glyph per colour, made text with many coloured runs quadratic.
pub(crate) fn visible_color_passes(layout: &TextLayout, warp: Option<&Warp>) -> Vec<(Color, bool, Pass)> {
    type Key = (std::mem::Discriminant<photocraft_color::ColorMode>, [u32; 4], u32);
    fn slot<'a>(colors: &'a mut Vec<(Color, bool, Pass)>, index: &mut std::collections::HashMap<Key, usize>, c: Color, bold: bool) -> Option<&'a mut Pass> {
        if !(c.alpha.is_finite() && c.alpha > 0.0) {
            return None;
        }
        // `+ 0.0` folds -0.0 into 0.0, which compare equal.
        let key = (std::mem::discriminant(&c.mode), c.c.map(|v| (v + 0.0).to_bits()), c.alpha.to_bits());
        let i = *index.entry(key).or_insert_with(|| {
            colors.push((c, false, Pass::default()));
            colors.len() - 1
        });
        colors[i].1 |= bold;
        Some(&mut colors[i].2)
    }
    let mut colors: Vec<(Color, bool, Pass)> = Vec::new();
    let mut index = std::collections::HashMap::new();
    for (i, g) in layout.glyphs.iter().enumerate() {
        let Some(st) = layout.styles.get(g.style as usize) else { continue };
        if !(st.color.alpha.is_finite() && st.color.alpha > 0.0) {
            continue;
        }
        if glyph_is_placed(layout, g, warp)
            && let Some(pass) = slot(&mut colors, &mut index, st.color, is_bold(layout, g))
        {
            pass.glyphs.push(i);
        }
    }
    for (i, d) in layout.decorations.iter().enumerate() {
        let Some(st) = layout.styles.get(d.style as usize) else { continue };
        if let Some(pass) = slot(&mut colors, &mut index, st.color, false) {
            pass.decorations.push(i);
        }
    }
    colors
}

/// Draws the glyphs and decorations of `layout` in `only` (or all of them when it is `None`) into `sink`, through `transform` (text space → sink space), bending
/// the outlines with `warp` first (in text space). Faux bold glyphs are drawn from their outline
/// thickened by [`faux_bold_radius`] ([`crate::embolden`]).
///
/// Off the web, the glyphs are decoded and flattened on all cores, a batch at a time, and their
/// lines handed to `sink` in glyph order: the very lines, in the very order, of a serial walk.
/// [`Coverage`] and [`Bounds`] take them on all cores too, bit for bit as one at a time (#7090).
/// Glyphs whose index is in `painted_bitmaps` (sorted) already painted as bitmaps and are skipped.
fn draw(layout: &TextLayout, transform: &Xform, sink: &mut impl LineSink, only: Option<&Pass>, warp: Option<&Warp>, painted_bitmaps: &[usize]) {
    let glyphs: Box<dyn Iterator<Item = (usize, &PlacedGlyph)>> = match only {
        Some(p) => Box::new(p.glyphs.iter().filter_map(|&i| Some((i, layout.glyphs.get(i)?)))),
        None => Box::new(layout.glyphs.iter().enumerate()),
    };
    let glyphs = glyphs.filter(|(i, _)| painted_bitmaps.binary_search(i).is_err()).map(|(_, g)| g);
    draw_glyphs(layout, transform, sink, only.is_none(), warp, glyphs);
    let decorations: Box<dyn Iterator<Item = &DecorationRect>> = match only {
        Some(p) => Box::new(p.decorations.iter().filter_map(|&i| layout.decorations.get(i))),
        None => Box::new(layout.decorations.iter()),
    };
    for d in decorations {
        draw_decoration(layout, transform, sink, warp, d);
    }
}

/// One underline or strikethrough of [`draw`] into `sink`: a closed outline, or nothing where the
/// path of `warp` leaves no room for it.
fn draw_decoration(layout: &TextLayout, transform: &Xform, sink: &mut impl LineSink, warp: Option<&Warp>, d: &DecorationRect) {
    match warp {
        Some(w) => {
            let (x0, y0, x1, y1) = if layout.vertical {
                let Some((y0, y1)) = w.clip_decoration(d.y0 as f64, d.y1 as f64) else { return };
                (d.x0 as f64, y0, d.x1 as f64, y1)
            } else {
                let Some((x0, x1)) = w.clip_decoration(d.x0 as f64, d.x1 as f64) else { return };
                (x0, d.y0 as f64, x1, d.y1 as f64)
            };
            // Its line's own baseline, not where the decoration sits after baseline shift.
            let baseline = (!layout.vertical).then(|| f64::from((d.y0 + d.y1) / 2.0 + layout.run_shift(d.style as usize)));
            let mut ws = WarpSink { inner: sink, warp: w, post: *transform, baseline };
            rect_to(&mut ws, &Xform::IDENTITY, x0, y0, x1, y1);
        }
        None => rect_to(sink, transform, d.x0 as f64, d.y0 as f64, d.x1 as f64, d.y1 as f64),
    }
}

/// Glyphs decoded and flattened together before their lines go to the sink: enough to keep every
/// core busy, few enough that the recorded lines stay small beside the coverage buffer.
#[cfg(not(target_arch = "wasm32"))]
const GLYPH_BATCH: usize = 1024;

/// The most lines one glyph of a batch records. Recording and replay each hold at most
/// [`GLYPH_BATCH`] times this many lines (64 MiB for both together). A glyph that draws more
/// records none and is drawn straight into the sink in its turn instead.
#[cfg(not(target_arch = "wasm32"))]
const GLYPH_LINES: usize = 1024;

/// The lines one glyph draws, recorded to be handed on in order; `None` once past [`GLYPH_LINES`].
#[cfg(not(target_arch = "wasm32"))]
struct Lines(Option<Vec<Line>>);

#[cfg(not(target_arch = "wasm32"))]
impl LineSink for Lines {
    fn line(&mut self, p0: (f64, f64), p1: (f64, f64)) {
        if let Some(lines) = &mut self.0 {
            if lines.len() < GLYPH_LINES {
                lines.push((p0, p1));
            } else {
                self.0 = None;
            }
        }
    }
}

/// [`draw_one`] for each of `glyphs` into `sink`, in order: a batch of glyphs is flattened on all
/// cores, then its lines go to [`LineSink::lines`] together, in glyph order. A glyph past
/// [`GLYPH_LINES`] is drawn on its own between the lines before it and those after.
#[cfg(not(target_arch = "wasm32"))]
fn draw_glyphs<'a>(
    layout: &'a TextLayout,
    transform: &Xform,
    sink: &mut impl LineSink,
    bounds_only: bool,
    warp: Option<&Warp>,
    glyphs: impl Iterator<Item = &'a PlacedGlyph>,
) {
    let mut glyphs = glyphs.peekable();
    let mut batch = Vec::with_capacity(GLYPH_BATCH);
    while glyphs.peek().is_some() {
        batch.clear();
        batch.extend(glyphs.by_ref().take(GLYPH_BATCH));
        let recorded: Vec<Option<Vec<Line>>> = batch
            .par_iter()
            .map(|g| {
                let mut lines = Lines(Some(Vec::new()));
                draw_one(layout, transform, &mut lines, bounds_only, warp, g);
                lines.0
            })
            .collect();
        // Reserve the exact maximum replay length for this batch; geometric growth could
        // otherwise put the recording and replay allocations over the joint line bound.
        let replay_len = recorded.iter().filter_map(Option::as_ref).map(Vec::len).sum();
        let mut lines = Vec::with_capacity(replay_len);
        for (g, recorded) in batch.iter().zip(recorded) {
            match recorded {
                Some(glyph) => lines.extend(glyph),
                None => {
                    sink.lines(&lines);
                    lines.clear();
                    draw_one(layout, transform, sink, bounds_only, warp, g);
                }
            }
        }
        sink.lines(&lines);
    }
}

/// [`draw_one`] for each of `glyphs` into `sink`, in order.
#[cfg(target_arch = "wasm32")]
fn draw_glyphs<'a>(
    layout: &'a TextLayout,
    transform: &Xform,
    sink: &mut impl LineSink,
    bounds_only: bool,
    warp: Option<&Warp>,
    glyphs: impl Iterator<Item = &'a PlacedGlyph>,
) {
    for g in glyphs {
        draw_one(layout, transform, sink, bounds_only, warp, g);
    }
}

/// One glyph of [`draw`] into `sink`. A colour glyph adds only its extent, and only when
/// `bounds_only`: its paint is [`paint_color_glyphs`]'s.
fn draw_one(layout: &TextLayout, transform: &Xform, sink: &mut impl LineSink, bounds_only: bool, warp: Option<&Warp>, g: &PlacedGlyph) {
    draw_one_with(layout, transform, sink, bounds_only, warp, g, true);
}

/// [`draw_one`], or without `svg` the glyph as if its SVG document were not there: what
/// [`paint_color_glyphs`] draws for a glyph whose document the renderer refuses.
fn draw_one_with(layout: &TextLayout, transform: &Xform, sink: &mut impl LineSink, bounds_only: bool, warp: Option<&Warp>, g: &PlacedGlyph, svg: bool) {
    let st = &layout.styles[g.style as usize];
    let face = &layout.faces[g.face as usize];
    let Ok(font) = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index) else {
        return;
    };
    let coords: Vec<NormalizedCoord> = face.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
    // Colour glyphs paint in their own colours ([`paint_color_glyphs`]); only their extent
    // counts here.
    // Smoothed or crisp, a glyph's edges stay in its bounds.
    if svg
        && let Some(svg) = svg_shape(&font, &face.font, GlyphId::new(g.id), &coords)
        && let Some((glyph, None)) = place(layout, g, &font, face.size_px, &coords, warp)
    {
        if bounds_only && let Some([x0, y0, x1, y1]) = svg.bounds() {
            rect_to(sink, &transform.mul(&svg_units(&font, face.size_px, &coords, glyph)), x0, y0, x1, y1);
        }
        return;
    }
    if let Some(color) = color_glyph(&font, GlyphId::new(g.id), &coords) {
        if bounds_only && let Some((glyph, bend)) = place(layout, g, &font, face.size_px, &coords, warp) {
            let unit = font_units(&font, face.size_px, &coords, glyph);
            let outline = |shape: Shape, m: &Xform, s: &mut Bounds| shape_into(&font, &coords, shape, unit.mul(m), transform, bend, s);
            let mut b = Bounds::default();
            let _ = color.paint(LocationRef::new(&coords), &mut OutlineBounds::new(&mut b, outline));
            if let Some([x0, y0, x1, y1]) = b.rect {
                rect_to(sink, &Xform::IDENTITY, x0, y0, x1, y1);
            }
        }
        return;
    }
    let Some((glyph, bend)) = place(layout, g, &font, face.size_px, &coords, warp) else {
        return;
    };
    // Reserve both possible extents without decoding untrusted images in
    // the bounds pass. The plain pass suppresses only bitmaps that painted.
    if bounds_only
        && st.color.alpha > 0.0
        && !font.bitmap_strikes().is_empty()
        && let Some((bitmap, m)) = bitmap_glyphs::place_for_output(&font, GlyphId::new(g.id), face.size_px, (glyph, bend), transform)
        && let Some([x0, y0, x1, y1]) = bitmap_glyphs::bounds(&bitmap, &m)
    {
        rect_to(sink, &Xform::IDENTITY, x0, y0, x1, y1);
    }
    let Some(outline) = font.outline_glyphs().get(GlyphId::new(g.id)) else {
        return;
    };
    let settings = || DrawSettings::unhinted(Size::new(face.size_px), LocationRef::new(&coords));
    // Faux bold thickens the outline in font units, before faux italic and scaling, so the
    // slant and proportions apply to the bold shape as they do to a real bold face. Other
    // glyphs draw straight into the pen.
    let mut bold = None;
    if st.faux_bold || face.embolden {
        let mut shape = crate::embolden::Outline::default();
        if outline.draw(settings(), &mut shape).is_err() {
            return;
        }
        shape.embolden(f64::from(faux_bold_radius(face.size_px)));
        bold = Some(shape);
    }
    let settings = settings();
    match bend {
        Some(w) => {
            let mut ws = WarpSink { inner: &mut *sink, warp: w, post: *transform, baseline: None };
            draw_glyph(&outline, settings, bold.as_ref(), &mut Pen::new(&mut ws, glyph));
        }
        None => draw_glyph(&outline, settings, bold.as_ref(), &mut Pen::new(&mut *sink, transform.mul(&glyph))),
    }
}

/// Where a placed glyph goes: its outline map (px-scaled font units, y up → text space) and the
/// warp still to bend it with. `None` when type on a path hides it.
fn place<'w>(
    layout: &TextLayout,
    g: &PlacedGlyph,
    font: &skrifa::FontRef,
    size_px: f32,
    coords: &[NormalizedCoord],
    warp: Option<&'w Warp>,
) -> Option<(Xform, Option<&'w Warp>)> {
    let face_skew = layout.faces.get(g.face as usize).map_or(0.0, |f| f.skew_deg);
    let glyph = glyph_xform(layout, g, face_skew);
    // Type on a path moves each glyph rigidly: turned to the curve at its centre.
    match warp.map(|w| w.place_glyph_at(glyph_center(layout, g, font, size_px, coords), f64::from(g.y))) {
        None | Some(Placement::Bend) => Some((glyph, warp)),
        Some(Placement::Hidden) => None,
        Some(Placement::Frame(m)) => Some((Xform(m).mul(&glyph), None)),
    }
}

/// `glyph` (see [`place`]) for unscaled font units, as colour glyphs paint in.
fn font_units(font: &skrifa::FontRef, size_px: f32, coords: &[NormalizedCoord], glyph: Xform) -> Xform {
    let upem = font.metrics(Size::unscaled(), LocationRef::new(coords)).units_per_em;
    let k = if upem > 0 { f64::from(size_px) / f64::from(upem) } else { 0.0 };
    glyph.mul(&Xform([k, 0.0, 0.0, k, 0.0, 0.0]))
}

/// `glyph` (see [`place`]) for SVG glyph units: font units with y pointing down.
fn svg_units(font: &skrifa::FontRef, size_px: f32, coords: &[NormalizedCoord], glyph: Xform) -> Xform {
    font_units(font, size_px, coords, glyph).mul(&Xform([1.0, 0.0, 0.0, -1.0, 0.0, 0.0]))
}

/// Draws `outline` through `local` (font space → text space), bent by `bend`, then mapped by
/// `transform` into `sink`.
fn draw_outline(
    outline: &skrifa::outline::OutlineGlyph,
    settings: DrawSettings,
    local: Xform,
    transform: &Xform,
    bend: Option<&Warp>,
    sink: &mut impl LineSink,
) {
    match bend {
        Some(w) => {
            let mut ws = WarpSink { inner: sink, warp: w, post: *transform, baseline: None };
            let mut pen = Pen::new(&mut ws, local);
            if outline.draw(settings, &mut pen).is_ok() {
                skrifa::outline::OutlinePen::close(&mut pen);
            }
        }
        None => {
            let mut pen = Pen::new(sink, transform.mul(&local));
            if outline.draw(settings, &mut pen).is_ok() {
                skrifa::outline::OutlinePen::close(&mut pen);
            }
        }
    }
}

/// The colour glyph `id` paints as, when the font has one and skrifa can walk its paint graph.
/// A graph it cannot walk (too deep, a cycle, a broken offset) leaves the glyph to its plain
/// outline in the text colour instead of dropping it.
fn color_glyph<'a>(font: &skrifa::FontRef<'a>, id: GlyphId, coords: &[NormalizedCoord]) -> Option<skrifa::color::ColorGlyph<'a>> {
    let color = font.color_glyphs().get(id)?;
    color.paint(LocationRef::new(coords), &mut NoPaint).is_ok().then_some(color)
}

/// The SVG glyph `id` paints as, when the font's SVG table has one that parses, its
/// `context-fill` in the text colour, its edges `crisp` or smoothed. Bent (warped) text leaves the glyph to its COLR or plain
/// outline, which bend with the type; type on a path and every other transform draw it.
fn svg_glyph(font: &skrifa::FontRef, data: &parley::FontData, id: GlyphId, coords: &[NormalizedCoord], color: &Color, crisp: bool) -> Option<Arc<SvgGlyph>> {
    svg_load(font, data, id, coords, color.to_rgb(), crisp)
}

/// [`svg_glyph`] for what does not depend on the colour or edges: whether the glyph draws, and its
/// ink bounds. Every colour of a text shares the one parsed document.
fn svg_shape(font: &skrifa::FontRef, data: &parley::FontData, id: GlyphId, coords: &[NormalizedCoord]) -> Option<Arc<SvgGlyph>> {
    svg_load(font, data, id, coords, svg_glyphs::NEUTRAL, false)
}

fn svg_load(font: &skrifa::FontRef, data: &parley::FontData, id: GlyphId, coords: &[NormalizedCoord], rgb: [f32; 3], crisp: bool) -> Option<Arc<SvgGlyph>> {
    if !svg_glyphs::has(font, id) {
        return None;
    }
    let upem = font.metrics(Size::unscaled(), LocationRef::new(coords)).units_per_em;
    let source = svg_glyphs::Source { blob: data.data.id(), index: data.index, base: data.data.as_ref().as_ptr() as usize };
    svg_glyphs::load(font, source, id, upem, rgb, crisp)
}

/// A colour glyph's clip [`Shape`], unscaled font units through `local` (font units → text
/// space), into `sink`: a glyph's outline, or a clip box, bent by `bend` like the outlines so it
/// still crops what it was meant to.
fn shape_into(
    font: &skrifa::FontRef,
    coords: &[NormalizedCoord],
    shape: Shape,
    local: Xform,
    transform: &Xform,
    bend: Option<&Warp>,
    sink: &mut impl LineSink,
) {
    match shape {
        Shape::Glyph(id) => {
            if let Some(outline) = font.outline_glyphs().get(id) {
                draw_outline(&outline, DrawSettings::unhinted(Size::unscaled(), LocationRef::new(coords)), local, transform, bend, sink);
            }
        }
        Shape::Box(b) => {
            let (x0, y0, x1, y1) = (f64::from(b.x_min), f64::from(b.y_min), f64::from(b.x_max), f64::from(b.y_max));
            match bend {
                Some(w) => rect_to(&mut WarpSink { inner: sink, warp: w, post: *transform, baseline: None }, &local, x0, y0, x1, y1),
                None => rect_to(sink, &transform.mul(&local), x0, y0, x1, y1),
            }
        }
    }
}

/// The premultiplied text accumulator colour glyphs composite into: `w` pixels wide, `format`'s
/// colour channels then alpha, with the rows anything was drawn in.
struct Canvas<'a> {
    acc: &'a mut [f32],
    w: usize,
    format: &'a PixelFormat,
    dirty_rows: &'a mut [bool],
}

impl Canvas<'_> {
    /// Composites `px`, a `ww`-wide window of premultiplied sRGB at `(x0, y0)`, over the text
    /// in the document's colour model, times the text colour's opacity. `quantum` is the step of
    /// the window's channels (0 for float windows).
    fn put(&mut self, (x0, y0, ww): (usize, usize, usize), px: impl IntoIterator<Item = [f32; 4]>, color: &Color, quantum: f32) {
        let format = self.format;
        let n = format.mode.color_channels();
        let stride = n + 1;
        let opaque = PixelFormat { alpha: false, ..*format };
        let opacity = color.alpha.clamp(0.0, 1.0);
        // Float documents keep extended (HDR, signed) colours, as the plain passes do.
        let keep_range = |v: f32| if format.sample == SampleType::F32 && v.is_finite() { v } else { v.clamp(0.0, 1.0) };
        let [r, gr, bl] = color.to_rgb();
        // Pixels in the text colour alone keep its own components, as plain glyphs do (a CMYK
        // black stays K only instead of coming back from sRGB as a four-colour black).
        let native = (format.mode != ColorMode::Rgb).then(|| color_in(format, color));
        for (i, s) in px.into_iter().enumerate() {
            let a = s[3] * opacity;
            let o = ((y0 + i / ww) * self.w + x0 + i % ww) * stride;
            let (true, Some(px)) = (a > 0.0, self.acc.get_mut(o..o + stride)) else { continue };
            if let Some(row) = self.dirty_rows.get_mut(y0 + i / ww) {
                *row = true;
            }
            let straight = [s[0] / s[3], s[1] / s[3], s[2] / s[3]];
            let rgb = straight.map(keep_range);
            // A quantised window holds the text colour rounded to its step, then premultiplied
            // and rounded again: half a step each, the second divided by the alpha.
            let tolerance = 1e-5 + quantum / s[3];
            let comps = match &native {
                None => rgb.to_vec(),
                Some(c) if straight.iter().zip([r, gr, bl]).all(|(v, f)| (v - f).abs() < tolerance) => c.iter().copied().map(keep_range).collect(),
                Some(_) => photocraft_raster::from_rgba(&opaque, [rgb[0], rgb[1], rgb[2], 1.0]),
            };
            let keep = 1.0 - a;
            for (p, c) in px.iter_mut().zip(&comps).take(n) {
                *p = c * a + *p * keep;
            }
            px[n] = a + px[n] * keep;
        }
    }
}

impl Canvas<'_> {
    /// Composites `cov`, the coverage of the `[x0, y0, x1, y1]` window, in `color` as a plain colour
    /// pass does ([`composite`]), with the rows it inks marked.
    fn put_outline(
        &mut self,
        (x0, y0, x1, y1): (usize, usize, usize, usize),
        cov: &[f32],
        color: &Color,
        antialias: AntiAlias,
        edges: Option<(f32, f32)>,
    ) -> Option<()> {
        let sub = Rect { x0: i32::try_from(x0).ok()?, y0: i32::try_from(y0).ok()?, x1: i32::try_from(x1).ok()?, y1: i32::try_from(y1).ok()? };
        for (y, row) in cov.chunks((x1 - x0).max(1)).enumerate() {
            if row.iter().any(|&coverage| coverage != 0.0)
                && let Some(dirty) = self.dirty_rows.get_mut(y0 + y)
            {
                *dirty = true;
            }
        }
        let comps = color_in(self.format, color);
        composite(self.acc, self.w, sub, cov, self.format.mode.color_channels() + 1, &comps, color.alpha.clamp(0.0, 1.0), antialias, edges);
        Some(())
    }
}

/// The pixel window `[x0, y0, x1, y1]` (a pixel of margin around a glyph's bounds) clamped to a
/// `w × h` raster, `None` when nothing of it is inside.
fn window([x0, y0, x1, y1]: [f64; 4], w: usize, h: usize) -> Option<(usize, usize, usize, usize)> {
    let clamp = |v: f64, hi: usize| v.clamp(0.0, hi as f64) as usize;
    let (wx0, wy0, wx1, wy1) = (clamp(x0.floor() - 1.0, w), clamp(y0.floor() - 1.0, h), clamp(x1.ceil() + 1.0, w), clamp(y1.ceil() + 1.0, h));
    (wx1 > wx0 && wy1 > wy0).then_some((wx0, wy0, wx1, wy1))
}

/// Paints the colour glyphs of `layout` in their own colours over the premultiplied accumulator
/// (`w × h`, `format`'s colour channels then alpha): their palette's or SVG document's sRGB
/// converted to the document's colour model, times the text colour's opacity. The filter work an
/// SVG glyph is allowed comes off `limits.work` like the other passes, and a glyph whose document
/// the renderer refuses paints its COLR artwork, or else its plain outline. `None` when a glyph's
/// buffers could not be reserved or `limits` ran out (see [`Limits`]).
#[allow(clippy::too_many_arguments)]
fn paint_color_glyphs(
    layout: &TextLayout,
    xf: &Xform,
    warp: Option<&Warp>,
    format: &PixelFormat,
    antialias: AntiAlias,
    acc: &mut [f32],
    (w, h): (usize, usize),
    mut limits: Limits,
    dirty_rows: &mut [bool],
    edges: Option<(f32, f32)>,
) -> Option<()> {
    let mut canvas = Canvas { acc, w, format, dirty_rows };
    for g in &layout.glyphs {
        let (Some(st), Some(face)) = (layout.styles.get(g.style as usize), layout.faces.get(g.face as usize)) else { continue };
        // A glyph the text colour's opacity hides paints nothing; walking it would only spend the
        // budget the visible text needs (as the plain passes skip it, `visible_color_passes`).
        let opacity = st.color.alpha.clamp(0.0, 1.0);
        if opacity.is_nan() || opacity <= 0.0 {
            continue;
        }
        let Ok(font) = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index) else { continue };
        let coords: Vec<NormalizedCoord> = face.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
        let id = GlyphId::new(g.id);
        // Without anti-aliasing the renderer draws hard edges; the artwork's own opacity stays.
        let svg = svg_glyph(&font, &face.font, id, &coords, &st.color, antialias == AntiAlias::None);
        let color = color_glyph(&font, id, &coords);
        if svg.is_none() && color.is_none() {
            continue;
        }
        let Some((glyph, bend)) = place(layout, g, &font, face.size_px, &coords, warp) else { continue };
        if let (Some(svg), None) = (&svg, bend) {
            let m = xf.mul(&svg_units(&font, face.size_px, &coords, glyph));
            let Some([x0, y0, x1, y1]) = svg.bounds() else { continue };
            let corners = [m.apply(x0, y0), m.apply(x1, y0), m.apply(x1, y1), m.apply(x0, y1)];
            let fold = |f: fn(f64, f64) -> f64, init: f64, y: bool| corners.iter().map(|p| if y { p.1 } else { p.0 }).fold(init, f);
            let rect = [
                fold(f64::min, f64::INFINITY, false),
                fold(f64::min, f64::INFINITY, true),
                fold(f64::max, f64::NEG_INFINITY, false),
                fold(f64::max, f64::NEG_INFINITY, true),
            ];
            let Some((wx0, wy0, wx1, wy1)) = window(rect, w, h) else { continue };
            let (ww, wh) = (wx1 - wx0, wy1 - wy0);
            let to_window = Xform([1.0, 0.0, 0.0, 1.0, -(wx0 as f64), -(wy0 as f64)]).mul(&m);
            // Drawing the window and compositing it into the text are two passes over it.
            limits.work = limits.work.checked_sub((ww as u64).checked_mul(wh as u64)?.checked_mul(2)?)?;
            if let Some((pixmap, filters)) = svg.render(&to_window, u32::try_from(ww).ok()?, u32::try_from(wh).ok()?, limits.bytes, limits.work) {
                // The filters it was allowed are spent for the glyphs after it (the renderer
                // returns at most what it was given).
                limits.work = limits.work.checked_sub(filters)?;
                // The pixmap's alpha is the artwork's opacity times its edge coverage, which cannot be
                // told apart, so the anti-aliasing curves that reshape outline coverage leave it as is.
                let px = pixmap.pixels().iter().map(|p| [p.red(), p.green(), p.blue(), p.alpha()].map(|v| f32::from(v) / 255.0));
                canvas.put((wx0, wy0, ww), px, &st.color, 1.0 / 255.0);
                continue;
            }
            // A document the renderer refuses (too costly filters, too many layers) keeps the
            // glyph's COLR artwork below, or else its plain outline, in the window its ink
            // reserved; the outline is cropped to it.
            if color.is_none() {
                let needed = (ww as u64).checked_mul(wh as u64)?.checked_add(2)?.checked_mul(size_of::<f32>() as u64)?;
                if needed > limits.bytes {
                    continue;
                }
                let Some(mut cov) = Coverage::try_new(ww, wh) else { continue };
                let local = Xform([1.0, 0.0, 0.0, 1.0, -(wx0 as f64), -(wy0 as f64)]).mul(xf);
                draw_one_with(layout, &local, &mut cov, false, warp, g, false);
                let Some(cov) = cov.finish() else { continue };
                canvas.put_outline((wx0, wy0, wx1, wy1), &cov, &st.color, antialias, edges)?;
                continue;
            }
        }
        let Some(color) = color else { continue };
        let unit = font_units(&font, face.size_px, &coords, glyph);
        // The window the glyph can paint: its fills within their clips.
        let mut b = Bounds::default();
        let outline = |shape: Shape, m: &Xform, s: &mut Bounds| shape_into(&font, &coords, shape, unit.mul(m), xf, bend, s);
        if color.paint(LocationRef::new(&coords), &mut OutlineBounds::new(&mut b, outline)).is_err() {
            continue;
        }
        let Some(rect) = b.rect else { continue };
        let Some((wx0, wy0, wx1, wy1)) = window(rect, w, h) else { continue };
        let (ww, wh) = (wx1 - wx0, wy1 - wy0);
        let to_window = Xform([1.0, 0.0, 0.0, 1.0, -(wx0 as f64), -(wy0 as f64)]).mul(xf);
        let palettes = font.color_palettes();
        let palette = palettes.get(0);
        let [r, gr, bl] = st.color.to_rgb();
        let outline = |shape: Shape, m: &Xform, s: &mut Coverage| shape_into(&font, &coords, shape, unit.mul(m), &to_window, bend, s);
        let ink = Ink { palette: palette.as_ref().map_or(&[][..], |p| p.colors()), foreground: [r, gr, bl, 1.0] };
        let mut painter = Painter::new(ww, wh, outline, to_window.mul(&unit), ink, antialias, limits);
        if color.paint(LocationRef::new(&coords), &mut painter).is_err() {
            continue;
        }
        // Compositing the window into the text is one more pass over it.
        limits.work = painter.work_left().checked_sub((ww as u64).checked_mul(wh as u64)?)?;
        canvas.put((wx0, wy0, ww), painter.finish()?, &st.color, 0.0);
    }
    Some(())
}

/// Paints the bitmap glyphs (sbix, CBDT) of `layout` into the premultiplied accumulator `acc`
/// (`size`, `format`'s colour channels then alpha) within `limits`, and returns the indices, in
/// order, of the glyphs that painted: their outlines are left out of the plain passes.
fn paint_bitmap_glyphs(
    layout: &TextLayout,
    xf: &Xform,
    warp: Option<&Warp>,
    format: &PixelFormat,
    (acc, size): (&mut [f32], (usize, usize)),
    limits: &mut Limits,
    dirty_rows: &mut [bool],
) -> Vec<usize> {
    let strikes: Vec<_> = layout
        .faces
        .iter()
        .map(|face| {
            let font = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index).ok()?;
            (!font.bitmap_strikes().is_empty()).then_some(font)
        })
        .collect();
    let mut painted = Vec::new();
    if strikes.iter().all(Option::is_none) {
        return painted;
    }
    for (i, g) in layout.glyphs.iter().enumerate() {
        let Some(Some(font)) = strikes.get(g.face as usize) else { continue };
        let (Some(st), Some(face)) = (layout.styles.get(g.style as usize), layout.faces.get(g.face as usize)) else { continue };
        let opacity = st.color.alpha.clamp(0.0, 1.0);
        if !st.color.alpha.is_finite() || opacity <= 0.0 {
            continue;
        }
        let id = GlyphId::new(g.id);
        let coords: Vec<_> = face.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
        if color_glyph(font, id, &coords).is_some() {
            continue;
        }
        let Some(placed) = place(layout, g, font, face.size_px, &coords, warp) else { continue };
        // An unbent glyph with an SVG document painted that ([`paint_color_glyphs`]), not its bitmap.
        if placed.1.is_none() && svg_shape(font, &face.font, id, &coords).is_some() {
            continue;
        }
        let Some((bitmap, m)) = bitmap_glyphs::place_for_output(font, id, face.size_px, placed, xf) else { continue };
        if painted.try_reserve(1).is_err() {
            break;
        }
        match bitmap_glyphs::paint(&bitmap, &m, opacity, format, acc, size, limits) {
            Some(true) => {
                // The unpremultiply pass visits only the rows it is told about.
                if let Some([_, top, _, bottom]) = bitmap_glyphs::bounds(&bitmap, &m) {
                    let row = |v: f64| v.clamp(0.0, size.1 as f64) as usize;
                    for dirty in dirty_rows.iter_mut().take(row(bottom.ceil())).skip(row(top.floor())) {
                        *dirty = true;
                    }
                }
                painted.push(i);
            }
            Some(false) => {}
            None => break,
        }
    }
    painted
}

/// One glyph into `pen`: its thickened `bold` outline when there is one, else the font's own.
fn draw_glyph(
    outline: &skrifa::outline::OutlineGlyph,
    settings: DrawSettings,
    bold: Option<&crate::embolden::Outline>,
    pen: &mut impl skrifa::outline::OutlinePen,
) {
    match bold {
        Some(shape) => shape.replay(pen),
        None => {
            if outline.draw(settings, &mut *pen).is_ok() {
                pen.close();
            }
        }
    }
}

/// Font units (scaled to px, y up) → text space for a placed glyph: scales, faux italic,
/// baseline shift, and the vertical-type orientation.
fn glyph_xform(layout: &TextLayout, g: &PlacedGlyph, face_skew_deg: f32) -> Xform {
    let Some(st) = layout.styles.get(g.style as usize) else { return Xform([1.0, 0.0, 0.0, -1.0, g.x as f64, g.y as f64]) };
    let hs = f64::from(effective_horizontal_scale(st) * g.x_scale);
    let vs = if st.vertical_scale > 0.0 { st.vertical_scale } else { 1.0 } as f64;
    let skew_deg = if st.faux_italic { FAUX_ITALIC_DEG } else { 0.0 } + face_skew_deg;
    let skew = (skew_deg as f64).to_radians().tan() * vs;
    let shift = (st.baseline_shift_pt * layout.px_per_pt) as f64;
    let (x, y) = (g.x as f64, g.y as f64);
    match g.orient {
        GlyphOrient::Horizontal => Xform([hs, 0.0, skew, -vs, x, y - shift]),
        // Baseline shift moves upright glyphs in vertical type to the right.
        GlyphOrient::Upright => Xform([hs, 0.0, skew, -vs, x + shift, y]),
        // 90° clockwise: the glyph's up direction (and its baseline shift) points right.
        GlyphOrient::Rotated => Xform([0.0, 1.0, -1.0, 0.0, x, y]).mul(&Xform([hs, 0.0, skew, -vs, 0.0, -shift])),
    }
}

/// The horizontal centre (text space) of a placed glyph: the pen position plus half its advance.
fn glyph_center(layout: &TextLayout, g: &PlacedGlyph, font: &skrifa::FontRef, size_px: f32, coords: &[NormalizedCoord]) -> f64 {
    if let Some(lc) = g.line_center {
        return f64::from(lc);
    }
    let hs = layout.styles.get(g.style as usize).map_or(1.0, effective_horizontal_scale) * g.x_scale;
    let advance = match g.orient {
        GlyphOrient::Horizontal => font.glyph_metrics(Size::new(size_px), LocationRef::new(coords)).advance_width(GlyphId::new(g.id)).unwrap_or(0.0),
        _ => 0.0,
    };
    f64::from(g.x) + f64::from(advance * hs) / 2.0
}

/// The deformation of a type layer: the path it runs along, or its Warp Text settings (None
/// when neither applies).
pub fn layout_deform(layout: &TextLayout, layer: &photocraft_doc::TextLayer) -> Option<Warp> {
    Warp::on_path_for_layout(&layer.shape, layout).or_else(|| layout_warp(layout, layer))
}

/// The Warp Text of `layer` to apply to its `layout` (None when it has none, `warpNone` or a flat one).
pub fn layout_warp(layout: &TextLayout, layer: &photocraft_doc::TextLayer) -> Option<Warp> {
    Warp::new(layer.warp.as_ref()?, warp_box(layout, layer)?)
}

/// The box Warp Text bends `layer` over (x0, y0, x1, y1), text space. For one horizontal line of point type it is
/// the text box ([`TextLayout::type_box`]), as measured in the reference application (#32423); for any other text
/// the laid-out lines.
pub fn warp_box(layout: &TextLayout, layer: &photocraft_doc::TextLayer) -> Option<[f32; 4]> {
    let point = matches!(layer.shape, photocraft_doc::text::TextShape::Point);
    point.then(|| layout.type_box()).flatten().or_else(|| layout.bounds())
}

/// Colour components in `format`'s model (without alpha).
fn color_in(format: &PixelFormat, c: &Color) -> Vec<f32> {
    let n = format.mode.color_channels();
    if c.mode == format.mode {
        c.c[..n].to_vec()
    } else {
        let [r, g, b] = c.to_rgb();
        let mut v = photocraft_raster::from_rgba(&PixelFormat { alpha: false, ..*format }, [r, g, b, 1.0]);
        v.truncate(n);
        v
    }
}

/// Document-space bounds of the drawn text (integer pixel rectangle).
pub fn ink_rect(layout: &TextLayout, transform: &Affine) -> Rect {
    ink_rect_warped(layout, transform, None)
}

fn rect_from_bounds([x0, y0, x1, y1]: [f64; 4]) -> Result<Rect, Rect> {
    if ![x0, y0, x1, y1].into_iter().all(f64::is_finite) {
        return Err(Rect::EMPTY);
    }

    let min = f64::from(i32::MIN);
    let max = f64::from(i32::MAX);
    let (x0, y0, x1, y1) =
        ((x0.floor() - 1.0).clamp(min, max), (y0.floor() - 1.0).clamp(min, max), (x1.ceil() + 1.0).clamp(min, max), (y1.ceil() + 1.0).clamp(min, max));
    let rect = Rect::new(x0 as i32, y0 as i32, x1 as i32, y1 as i32);
    if rect.is_empty() || u64::from(rect.width()) > MAX_PIXELS || u64::from(rect.height()) > MAX_PIXELS {
        return Err(rect);
    }
    Ok(rect)
}

/// Text-space bounds of the drawn glyphs and decorations, unrounded (`[x0, y0, x1, y1]`),
/// or `None` when nothing is drawn.
pub fn ink_bounds(layout: &TextLayout) -> Option<[f64; 4]> {
    let mut b = Bounds::default();
    draw(layout, &Xform::IDENTITY, &mut b, None, None, &[]);
    b.rect
}

/// [`ink_rect`] of warped text.
pub fn ink_rect_warped(layout: &TextLayout, transform: &Affine, warp: Option<&Warp>) -> Rect {
    checked_ink_rect(layout, transform, warp).unwrap_or(Rect::EMPTY)
}

/// Missing ink has an empty rectangle. Ink outside the supported span is a refusal.
fn checked_ink_rect(layout: &TextLayout, transform: &Affine, warp: Option<&Warp>) -> Result<Rect, Rect> {
    let mut b = Bounds::default();
    draw(layout, &Xform(transform.m), &mut b, None, warp, &[]);
    b.rect.map_or(Ok(Rect::EMPTY), rect_from_bounds)
}

/// Rasterizes `layout` through `transform` (text space → document pixels). The result always
/// has an alpha channel; colour is written in `format`'s colour model and sample depth.
pub fn rasterize(layout: &TextLayout, transform: &Affine, format: PixelFormat, antialias: AntiAlias) -> Rendered {
    rasterize_warped(layout, transform, format, antialias, None)
}

/// [`rasterize`] with the glyph outlines bent by `warp` (Type › Warp Text).
pub fn rasterize_warped(layout: &TextLayout, transform: &Affine, format: PixelFormat, antialias: AntiAlias, warp: Option<&Warp>) -> Rendered {
    rasterize_checked(layout, transform, format, antialias, warp).unwrap_or_else(|_| nothing(PixelFormat { alpha: true, ..format }))
}

pub(crate) fn rasterize_checked(
    layout: &TextLayout,
    transform: &Affine,
    format: PixelFormat,
    antialias: AntiAlias,
    warp: Option<&Warp>,
) -> Result<Rendered, Rect> {
    rasterize_passes(layout, transform, format, antialias, warp, true, MAX_PASS_PIXELS)
}

/// Whether [`rasterize_warped`] is known, without rasterizing, to draw these arguments: they have
/// visible ink, pass the pixel, byte and pass-work budgets (the checks [`rasterize_passes`] makes
/// before allocating) and paint no colour glyphs.
/// `false` for a render it refuses or one with no visible ink, and also for text with colour
/// glyphs: their budgets can only be checked by painting them, so only rasterizing tells. An
/// allocation that fails while rasterizing is not foreseen.
pub fn renders(layout: &TextLayout, transform: &Affine, format: PixelFormat, warp: Option<&Warp>) -> bool {
    let format = PixelFormat { alpha: true, ..format };
    let Ok(rect) = checked_ink_rect(layout, transform, warp) else { return false };
    if rect.is_empty() || !fits_pixel_budget(rect) {
        return false;
    }
    let colors = visible_color_passes(layout, warp);
    !colors.is_empty()
        && raster_budget(rect, format, colors.iter().any(|(_, bold, _)| *bold)).is_some()
        && plan_color_passes(layout, transform, warp, rect, &colors, true).is_some()
        && !paints_color_glyphs(layout, warp)
}

/// Whether [`paint_color_glyphs`] has a glyph to paint.
fn paints_color_glyphs(layout: &TextLayout, warp: Option<&Warp>) -> bool {
    layout.glyphs.iter().any(|g| {
        let (Some(st), Some(face)) = (layout.styles.get(g.style as usize), layout.faces.get(g.face as usize)) else { return false };
        let opacity = st.color.alpha.clamp(0.0, 1.0);
        if opacity.is_nan() || opacity <= 0.0 {
            return false;
        }
        let Ok(font) = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index) else { return false };
        let coords: Vec<NormalizedCoord> = face.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
        let id = GlyphId::new(g.id);
        (color_glyph(&font, id, &coords).is_some() || svg_shape(&font, &face.font, id, &coords).is_some())
            && place(layout, g, &font, face.size_px, &coords, warp).is_some()
    })
}

/// [`rasterize_warped`] with every colour's coverage either confined to that colour's own ink
/// (`per_colour`) or spanning the whole text, the oracle the tests compare it with (#8602).
pub(crate) fn rasterize_passes(
    layout: &TextLayout,
    transform: &Affine,
    format: PixelFormat,
    antialias: AntiAlias,
    warp: Option<&Warp>,
    per_colour: bool,
    max_pass_pixels: u64,
) -> Result<Rendered, Rect> {
    let format = PixelFormat { alpha: true, ..format };
    let rect = checked_ink_rect(layout, transform, warp)?;
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    if !fits_pixel_budget(rect) {
        return Err(rect);
    }
    let colors = visible_color_passes(layout, warp);
    if rect.is_empty() || colors.is_empty() {
        return Ok(nothing(format));
    }
    let n = format.mode.color_channels();
    let stride = n + 1;
    let any_bold = colors.iter().any(|(_, b, _)| *b);
    let budget = raster_budget(rect, format, any_bold).ok_or(rect)?;
    let (xf, pass_rects, pass_pixels) = plan_color_passes(layout, transform, warp, rect, &colors, per_colour).ok_or(rect)?;
    let work = max_pass_pixels.checked_sub(pass_pixels).ok_or(rect)?;
    // Premultiplied accumulation.
    let mut acc = zeroed(w * h * stride).ok_or(rect)?;
    let mut dirty_rows = Vec::new();
    dirty_rows.try_reserve_exact(h).map_err(|_| rect)?;
    dirty_rows.resize(h, false);
    // Colour glyphs and bitmaps get what the plain passes left of both budgets: the bytes beside
    // the accumulator and the output surface ([`fits_raster_budget`]), and the pixel work.
    let deep = (w as u64).saturating_mul(h as u64).saturating_mul(stride as u64).saturating_mul(size_of::<f32>() as u64 + format.sample.bytes() as u64);
    let mut limits = Limits { bytes: budget.saturating_sub(deep), work };
    // Plain glyphs and decorations are already paid for. Bitmaps may use only
    // what remains, and are painted first so decorations still cover them.
    let before_bitmaps = limits.work;
    let painted_bitmaps = paint_bitmap_glyphs(layout, &xf, warp, &format, (acc.as_mut_slice(), (w, h)), &mut limits, &mut dirty_rows);
    let edges = calibrated_edge_range(layout, transform, format, warp, antialias);
    for ((c, _, pass), sub) in colors.iter().zip(pass_rects) {
        if sub.is_empty() {
            continue;
        }
        let (sw, sh) = (sub.width() as usize, sub.height() as usize);
        let xf = Xform([1.0, 0.0, 0.0, 1.0, -sub.x0 as f64, -sub.y0 as f64]).mul(&xf);
        let mut cov = Coverage::try_new(sw, sh).ok_or(rect)?;
        draw(layout, &xf, &mut cov, Some(pass), warp, &painted_bitmaps);
        let cov = cov.finish().ok_or(rect)?;
        let comps = color_in(&format, c);
        let a = c.alpha.clamp(0.0, 1.0);
        for (y, row) in cov.chunks(sw).enumerate() {
            if row.iter().any(|&coverage| coverage != 0.0)
                && let Some(dirty) = dirty_rows.get_mut(sub.y0 as usize + y)
            {
                *dirty = true;
            }
        }
        composite(&mut acc, w, sub, &cov, stride, &comps, a, antialias, edges);
    }
    // A bitmap can also use work that COLR painting otherwise would have had. Keep completed
    // ink rather than blanking the entire layer in that case.
    if paint_color_glyphs(layout, &xf, warp, &format, antialias, &mut acc, (w, h), limits, &mut dirty_rows, edges).is_none() && limits.work == before_bitmaps {
        return Err(rect);
    }
    // Unpremultiply.
    unpremultiply(&mut acc, w, n, stride, format.sample, &dirty_rows);
    let mut surface = Surface::new(format);
    surface.write_region_par(rect, &acc);
    surface.prune();
    Ok(Rendered { surface, rect })
}

/// Composites one colour's coverage, covering `sub` of a `width`-pixel-wide premultiplied
/// accumulator, after [`shape_antialias_coverage`]. A pixel's maths reads and writes only its own
/// slots, so the rows are done in any order — one per thread — for exactly the same bytes.
#[allow(clippy::too_many_arguments)]
fn composite(acc: &mut [f32], width: usize, sub: Rect, cov: &[f32], stride: usize, comps: &[f32], a: f32, antialias: AntiAlias, edges: Option<(f32, f32)>) {
    let n = comps.len();
    let (x0, x1) = (sub.x0.max(0) as usize * stride, sub.x1.max(0) as usize * stride);
    let (y0, sw, sh) = (sub.y0.max(0) as usize, sub.width() as usize, sub.height() as usize);
    if sw == 0 || sh == 0 {
        return;
    }
    let row = |acc: &mut [f32], cov: &[f32]| {
        if cov.iter().all(|&v| v == 0.0) {
            return;
        }
        let Some(acc) = acc.get_mut(x0..x1) else { return };
        for (cv, px) in cov.iter().zip(acc.chunks_exact_mut(stride)) {
            let cv = if let Some((transparent, opaque)) = edges {
                let coverage = ((*cv - transparent) / (opaque - transparent)).clamp(0.0, 1.0);
                if antialias == AntiAlias::Strong { coverage.sqrt() } else { coverage }
            } else {
                shape_antialias_coverage(*cv, antialias)
            };
            let s = cv * a;
            if s <= 0.0 {
                continue;
            }
            let keep = 1.0 - s;
            for j in 0..n {
                px[j] = comps[j] * s + px[j] * keep;
            }
            px[n] = s + px[n] * keep;
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    acc.par_chunks_mut(width * stride).skip(y0).take(sh).zip(cov.par_chunks(sw)).for_each(|(a, c)| row(a, c));
    #[cfg(target_arch = "wasm32")]
    acc.chunks_mut(width * stride).skip(y0).take(sh).zip(cov.chunks(sw)).for_each(|(a, c)| row(a, c));
}

/// Divides the premultiplied accumulator back to straight colour. Each pixel stands alone.
fn unpremultiply(acc: &mut [f32], width: usize, n: usize, stride: usize, sample: SampleType, dirty_rows: &[bool]) {
    let one = |px: &mut [f32]| {
        let a = px[n];
        if a > 0.0 {
            for v in &mut px[..n] {
                let straight = *v / a;
                // Float text can carry HDR and signed colours. Keep integer output bounded
                // and retain the old handling of non-finite intermediate values.
                *v = if sample == SampleType::F32 && straight.is_finite() { straight } else { straight.clamp(0.0, 1.0) };
            }
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    acc.par_chunks_mut(width * stride).zip(dirty_rows.par_iter()).filter(|(_, dirty)| **dirty).for_each(|(row, _)| row.chunks_exact_mut(stride).for_each(one));
    #[cfg(target_arch = "wasm32")]
    acc.chunks_mut(width * stride).zip(dirty_rows).filter(|(_, dirty)| **dirty).for_each(|(row, _)| row.chunks_exact_mut(stride).for_each(one));
}

/// One element of a glyph outline in document space (see [`outlines`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathEl {
    MoveTo([f64; 2]),
    LineTo([f64; 2]),
    QuadTo([f64; 2], [f64; 2]),
    CurveTo([f64; 2], [f64; 2], [f64; 2]),
    Close,
}

/// Records outline commands through a text→document map (and an optional warp).
struct Recorder<'a> {
    glyph: Xform,
    post: Xform,
    warp: Option<&'a Warp>,
    out: Vec<PathEl>,
}

impl Recorder<'_> {
    fn map(&self, x: f32, y: f32) -> [f64; 2] {
        let (tx, ty) = self.glyph.apply(f64::from(x), f64::from(y));
        let (tx, ty) = match self.warp {
            Some(w) => w.apply(tx, ty),
            None => (tx, ty),
        };
        let (dx, dy) = self.post.apply(tx, ty);
        [dx, dy]
    }
}

impl skrifa::outline::OutlinePen for Recorder<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.map(x, y);
        self.out.push(PathEl::MoveTo(p));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.map(x, y);
        self.out.push(PathEl::LineTo(p));
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let (c, p) = (self.map(cx0, cy0), self.map(x, y));
        self.out.push(PathEl::QuadTo(c, p));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (a, b, p) = (self.map(cx0, cy0), self.map(cx1, cy1), self.map(x, y));
        self.out.push(PathEl::CurveTo(a, b, p));
    }
    fn close(&mut self) {
        self.out.push(PathEl::Close);
    }
}

/// Positioned glyph outline with its style and character run information.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphOutline {
    pub glyph_index: usize,
    pub style: u32,
    pub elements: Vec<PathEl>,
}

/// Glyph outlines of `layout` preserving the style index of each glyph.
pub fn glyph_outlines(layout: &TextLayout, transform: &Affine, warp: Option<&Warp>) -> Vec<GlyphOutline> {
    let mut glyphs = Vec::new();
    for (i, g) in layout.glyphs.iter().enumerate() {
        let face = &layout.faces[g.face as usize];
        let Ok(font) = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index) else {
            continue;
        };
        let Some(outline) = font.outline_glyphs().get(GlyphId::new(g.id)) else {
            continue;
        };
        let coords: Vec<NormalizedCoord> = face.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
        let mut glyph = glyph_xform(layout, g, face.skew_deg);
        let mut bend = warp;
        if let Some(w) = warp {
            match w.place_glyph_at(glyph_center(layout, g, &font, face.size_px, &coords), f64::from(g.y)) {
                Placement::Bend => {}
                Placement::Hidden => continue,
                Placement::Frame(m) => {
                    glyph = Xform(m).mul(&glyph);
                    bend = None;
                }
            }
        }
        let mut rec = Recorder { glyph, post: Xform(transform.m), warp: bend, out: Vec::new() };
        let settings = DrawSettings::unhinted(Size::new(face.size_px), LocationRef::new(&coords));
        if outline.draw(settings, &mut rec).is_ok() && !rec.out.is_empty() {
            glyphs.push(GlyphOutline { glyph_index: i, style: g.style, elements: rec.out });
        }
    }
    glyphs
}

/// Glyph outlines of `layout` in document space (through `transform`, bent by `warp`), one
/// element list per glyph, for Type › Create Work Path and Convert to Shape. Faux bold is not
/// applied (the regular outline is converted); faux italic and scaling are. Under a
/// warp, control points are mapped directly, which is exact for straight segments and a close
/// approximation for curves.
pub fn outlines(layout: &TextLayout, transform: &Affine, warp: Option<&Warp>) -> Vec<Vec<PathEl>> {
    glyph_outlines(layout, transform, warp).into_iter().map(|g| g.elements).collect()
}

/// The start point of every line drawn into it: the corners of a closed outline.
#[derive(Default)]
struct Corners(Vec<[f64; 2]>);

impl LineSink for Corners {
    fn line(&mut self, p0: (f64, f64), _: (f64, f64)) {
        self.0.push([p0.0, p0.1]);
    }
}

/// The underlines and strikethroughs of `layout` in document space, one closed outline each, where
/// the rendered text draws them. The companion of [`outlines`], which has the glyphs only.
pub fn decoration_outlines(layout: &TextLayout, transform: &Affine, warp: Option<&Warp>) -> Vec<Vec<PathEl>> {
    let has_area = |d: &&DecorationRect| d.x0 != d.x1 && d.y0 != d.y1;
    let outline = |d: &DecorationRect| {
        let mut corners = Corners::default();
        draw_decoration(layout, &Xform(transform.m), &mut corners, warp, d);
        let (first, rest) = corners.0.split_first()?;
        let mut elements = vec![PathEl::MoveTo(*first)];
        elements.extend(rest.iter().map(|p| PathEl::LineTo(*p)));
        elements.push(PathEl::Close);
        Some(elements)
    };
    layout.decorations.iter().filter(has_area).filter_map(outline).collect()
}

#[cfg(test)]
mod tests {
    use super::{MAX_PIXELS, fits_raster_budget, fits_tile_budget, rect_from_bounds, zeroed};
    use photocraft_color::{PixelFormat, SampleType};
    use photocraft_geom::Rect;

    #[test]
    fn disabled_antialiasing_produces_only_binary_coverage() {
        use super::{AntiAlias, shape_antialias_coverage};

        for step in 0..=1024 {
            let coverage = step as f32 / 1024.0;
            let shaped = shape_antialias_coverage(coverage, AntiAlias::None);
            assert!(shaped == 0.0 || shaped == 1.0, "partial coverage at {coverage}");
        }
    }

    /// Verifies underline and strikethrough decoration drawing bounds clip strictly to the text shape's explicit path span.
    #[test]
    fn path_decorations_respect_explicit_range() {
        use super::{Bounds, DecorationRect, TextLayout, Warp, Xform, draw};
        use photocraft_doc::text::TextShape;
        use photocraft_doc::vector::Subpath;

        let path = Subpath::polyline(&[(0.0, 0.0), (100.0, 0.0)]);
        // Underline and strikethrough occupy separate bands but share the draw path.
        for y in [2.0, -4.0] {
            let layout = TextLayout { decorations: vec![DecorationRect { x0: 0.0, y0: y, x1: 40.0, y1: y + 1.0, style: 0 }], ..Default::default() };
            for flip in [false, true] {
                for (end, expected) in [(Some(30.0), Some((20.0, 30.0))), (Some(20.0), None), (None, Some((20.0, 60.0)))] {
                    let shape = TextShape::Path { path: path.clone(), start: 20.0, end, flip, lower_half: false };
                    let warp = Warp::on_path(&shape).unwrap();
                    let mut bounds = Bounds::default();
                    draw(&layout, &Xform::IDENTITY, &mut bounds, None, Some(&warp), &[]);
                    match (bounds.rect, expected) {
                        (None, None) => {}
                        (Some(r), Some((a, b))) => {
                            let (a, b) = if flip { (100.0 - b, 100.0 - a) } else { (a, b) };
                            assert!((r[0] - a).abs() < 1e-6 && (r[2] - b).abs() < 1e-6, "{r:?}");
                        }
                        other => panic!("unexpected bounds: {other:?}"),
                    }
                }
            }
        }
    }

    /// The glyphs flattened a batch at a time on all cores reach the sink as a serial walk would
    /// send them: the same coverage bit for bit, and the same ink bounds, across batch edges and
    /// for faux bold as well as plain glyphs (#7090).
    /// `layout` drawn through [`draw`], a batch at a time, matches one glyph after another drawn
    /// straight into the sink: the same ink bounds, and the same coverage bit for bit.
    #[cfg(not(target_arch = "wasm32"))]
    fn assert_batched_draw_is_serial(layout: &super::TextLayout) {
        use super::{Bounds, Coverage, Xform, draw, draw_one};

        let mut serial_bounds = Bounds::default();
        layout.glyphs.iter().for_each(|g| draw_one(layout, &Xform::IDENTITY, &mut serial_bounds, true, None, g));
        let mut bounds = Bounds::default();
        draw(layout, &Xform::IDENTITY, &mut bounds, None, None, &[]);
        let [x0, y0, x1, y1] = bounds.rect.expect("the text has ink");
        assert_eq!(Some([x0, y0, x1, y1]), serial_bounds.rect);

        let xf = Xform([1.0, 0.0, 0.0, 1.0, 1.0 - x0, 1.0 - y0]);
        let (w, h) = ((x1 - x0).ceil() as usize + 2, (y1 - y0).ceil() as usize + 2);
        let mut serial = Coverage::try_new(w, h).unwrap();
        layout.glyphs.iter().for_each(|g| draw_one(layout, &xf, &mut serial, false, None, g));
        let mut batched = Coverage::try_new(w, h).unwrap();
        draw(layout, &xf, &mut batched, None, None, &[]);
        let (serial, batched) = (serial.finish().unwrap(), batched.finish().unwrap());
        assert!(serial.iter().any(|&c| c > 0.0), "the serial walk drew ink");
        let differ = serial.iter().zip(&batched).filter(|(a, b)| a.to_bits() != b.to_bits()).count();
        assert_eq!(differ, 0, "pixels whose coverage differs from the serial walk's");
    }

    /// The glyphs flattened a batch at a time on all cores reach the sink as a serial walk would
    /// send them: the same coverage bit for bit, and the same ink bounds, across batch edges and
    /// for faux bold as well as plain glyphs (#7090).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn batched_glyphs_draw_what_a_serial_walk_draws() {
        use super::GLYPH_BATCH;
        use photocraft_doc::TextLayer;
        use photocraft_doc::text::{CharStyle, TextRun};

        let line = "The quick brown fox jumps over the lazy dog. ";
        let text = line.repeat((2 * GLYPH_BATCH + 100) / line.len() + 1);
        let plain = CharStyle { size_pt: 9.0, ..Default::default() };
        let bold = CharStyle { faux_bold: true, ..plain.clone() };
        let half = text.len() / 2;
        let runs = vec![TextRun { len: half, style: plain }, TextRun { len: text.len() - half, style: bold }];
        let layer = TextLayer { text, font_family: "Inter".into(), runs, ..Default::default() };
        let layout = crate::TextEngine::new().layout(&layer, 72.0);
        assert!(layout.glyphs.len() > 2 * GLYPH_BATCH, "the text spans more than two batches");
        assert_batched_draw_is_serial(&layout);
    }

    /// A glyph that draws more lines than a batch records for one is still drawn, in its turn
    /// between the small glyphs either side of it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_glyph_past_the_line_cap_is_drawn_in_its_turn() {
        use super::{GLYPH_LINES, Lines, Xform, draw_one};
        use photocraft_doc::TextLayer;
        use photocraft_doc::text::{CharStyle, TextRun};

        let small = CharStyle { size_pt: 12.0, ..Default::default() };
        let big = CharStyle { size_pt: 400.0, ..small.clone() };
        let (text, runs) =
            ("abS@cd".to_string(), vec![TextRun { len: 2, style: small.clone() }, TextRun { len: 2, style: big }, TextRun { len: 2, style: small }]);
        let layer = TextLayer { text, font_family: "Inter".into(), runs, ..Default::default() };
        let layout = crate::TextEngine::new().layout(&layer, 72.0);
        let over = layout.glyphs.iter().filter(|g| {
            let mut lines = Lines(Some(Vec::new()));
            draw_one(&layout, &Xform::IDENTITY, &mut lines, false, None, g);
            lines.0.is_none()
        });
        assert!(over.count() > 0, "a glyph draws more than {GLYPH_LINES} lines");
        assert_batched_draw_is_serial(&layout);
    }

    #[test]
    fn redraw_preflight_charges_clipped_color_passes() {
        use super::{DecorationRect, MAX_PASS_PIXELS, TextLayout, check_raster_limits, ink_rect, raster_budget};
        use photocraft_color::Color;
        use photocraft_doc::text::CharStyle;
        use photocraft_geom::Affine;

        let styles = (0..64).map(|i| CharStyle { color: Color::rgb(i as f32 / 64.0, 0.0, 0.0), ..Default::default() }).collect();
        let decoration = |style, x0, y0, x1, y1| DecorationRect { x0, y0, x1, y1, style };
        let mut layout = TextLayout {
            decorations: (0..64).flat_map(|i| [decoration(i, 0.0, 0.0, 3.0, 3.0), decoration(i, 4497.0, 4197.0, 4500.0, 4200.0)]).collect(),
            styles,
            ..Default::default()
        };
        let format = PixelFormat::RGBA8;
        let transform = Affine::translate(250.0, -285.0);
        let rect = ink_rect(&layout, &transform);
        assert!(raster_budget(rect, format, false).is_some(), "only the cumulative pass budget is exceeded");
        assert_eq!(check_raster_limits(&layout, &transform, format, None), Err(rect));

        layout.decorations = (0..64)
            .map(|i| {
                let x = i as f32 * 71.0;
                decoration(i, x, 0.0, x + 64.0, 4200.0)
            })
            .collect();
        let rect = ink_rect(&layout, &transform);
        assert!(u64::from(rect.width()) * u64::from(rect.height()) * 64 > MAX_PASS_PIXELS);
        assert!(check_raster_limits(&layout, &transform, format, None).is_ok(), "disjoint colors only pay for the bands they occupy");
    }

    #[test]
    fn a_thin_rectangle_is_charged_for_the_tiles_it_crosses() {
        let format = PixelFormat::RGBA8;
        // One pixel high, 2^24 wide: 16 Mi pixels, but 65536 tiles of 256 KiB (16 GiB).
        let thin = Rect::new(0, 0, 1 << 24, 1);
        assert!(!fits_tile_budget(thin, format, 0, 4 << 30));
        // The same pixels in a square fit in 16 MiB of tiles.
        let square = Rect::new(0, 0, 4096, 4096);
        assert!(fits_tile_budget(square, format, 0, 64 << 20));
        assert!(!fits_tile_budget(square, format, 0, (64 << 20) - 1), "the allowance is exact");
        assert!(!fits_tile_budget(square, format, 1, 64 << 20), "the accumulator is charged with the tiles");
    }

    #[test]
    fn bounds_are_clipped_without_overflow_and_oversized_rectangles_rejected() {
        let min = f64::from(i32::MIN);
        let max = f64::from(i32::MAX);
        let cases = [
            ([min, 0.0, min + 8.0, 8.0], Ok(Rect::new(i32::MIN, -1, i32::MIN + 9, 9))),
            ([max - 8.0, 0.0, max, 8.0], Ok(Rect::new(i32::MAX - 9, -1, i32::MAX, 9))),
            ([-f64::MAX, 0.0, f64::MAX, 8.0], Err(Rect::new(i32::MIN, -1, i32::MAX, 9))),
            ([0.0, 0.0, MAX_PIXELS as f64, 8.0], Err(Rect::new(-1, -1, MAX_PIXELS as i32 + 1, 9))),
            ([0.25, -3.25, 10.1, 8.8], Ok(Rect::new(-1, -5, 12, 10))),
        ];

        for (bounds, expected) in cases {
            let first = rect_from_bounds(bounds);
            assert_eq!(first, expected, "bounds: {bounds:?}");
            assert_eq!(rect_from_bounds(bounds), first, "bounds: {bounds:?}");
        }
    }

    #[test]
    fn checked_redraw_rejects_oversized_ink_and_accepts_blank_text() {
        use super::{DecorationRect, TextLayout, check_raster_limits, rasterize_checked};
        use photocraft_doc::text::{AntiAlias, CharStyle};
        use photocraft_geom::Affine;

        let mut layout = TextLayout {
            decorations: vec![DecorationRect { x0: 0.0, y0: 0.0, x1: 4.0, y1: 1.0, style: 0 }],
            styles: vec![CharStyle::default()],
            ..Default::default()
        };
        let format = PixelFormat::RGBA8;
        let transform = Affine { m: [MAX_PIXELS as f64, 0.0, 0.0, 1.0, 0.0, 0.0] };
        let result = check_raster_limits(&layout, &transform, format, None);
        let refused = Rect::new(-1, -1, MAX_PIXELS as i32 * 4 + 1, 2);
        assert_eq!(result, Err(refused));
        assert_eq!(rasterize_checked(&layout, &transform, format, AntiAlias::Sharp, None).err(), Some(refused));

        layout.decorations.clear();
        assert_eq!(check_raster_limits(&layout, &transform, format, None), Ok(()));
        assert!(rasterize_checked(&layout, &transform, format, AntiAlias::Sharp, None).unwrap().rect.is_empty());
    }

    /// #4979: the pixel cap says nothing about bytes, so the peak is admitted from the channel
    /// depth of the accumulator and surface, the sample size and the faux-bold coverage buffers.
    /// A 100 x 100 grey+alpha render at 8-bit keeps 2 x (4 + 1) + 2 x 4 = 18 bytes a pixel live.
    #[test]
    fn the_byte_budget_follows_channels_depth_and_faux_bold() {
        let px = 100 * 100;
        assert!(fits_raster_budget(100, 100, 2, SampleType::U8, false, px * 18));
        assert!(!fits_raster_budget(100, 100, 2, SampleType::U8, false, px * 18 - 1), "the allowance is exact");

        // The same pixels cost more with more channels, a wider sample, or a bold pass.
        assert!(!fits_raster_budget(100, 100, 5, SampleType::U8, false, px * 18), "CMYK is deeper");
        assert!(!fits_raster_budget(100, 100, 2, SampleType::F32, false, px * 18), "f32 output is wider");
        assert!(!fits_raster_budget(100, 100, 2, SampleType::U8, true, px * 18), "bold holds one more buffer");
        assert!(fits_raster_budget(100, 100, 2, SampleType::U8, true, px * 22), "2 x 5 + 3 x 4 bytes a pixel");

        // A size whose peak overflows is refused rather than wrapping to a small number.
        assert!(!fits_raster_budget(usize::MAX, usize::MAX, 5, SampleType::F32, true, u64::MAX));
        // Nothing is reserved for a buffer that cannot be served.
        assert!(zeroed(usize::MAX).is_none());
    }
}
