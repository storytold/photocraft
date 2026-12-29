//! Pattern paint: Pattern Overlay, pattern strokes and pattern fill layers.
//!
//! A pattern tiles the plane from an origin (the layer's frame when linked, else the canvas
//! origin, plus the phase), scaled and rotated about that origin. Samples are bilinear with
//! wrap-around on premultiplied colour, so integer placements at 100 % reproduce the tile
//! exactly and scaled ones stay seamless. Below 100 % each document pixel averages an
//! `n × n` grid of bilinear taps over its footprint in the tile (see [`pixel_taps`]), so a
//! minified tile is box-filtered instead of aliased; at 100 % and above it is a single tap.
//! Below 1 / [`MAX_TAPS`] the taps sit more than a tile pixel apart, so they read a copy of the
//! tile box-blurred over that spacing (see [`Tile::minified`]): every tile pixel under the
//! footprint still counts, and fine lines average out instead of beating into moiré (#11304).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use photocraft_doc::{ColorMode, Document, Pattern, PixelFormat, Rect, SampleType};

/// What one rendering call may keep of its patterns' working copies: every pattern it paints with
/// stays converted for the call (four of the largest 8-bit ones on desktop), so none is converted
/// once per output tile. A ceiling, not an allocation: only the patterns a call paints with are
/// converted. Past it a pattern is converted under one lock and shared while in use (see
/// [`PreparedPatterns::get`]). The web build keeps a quarter of that.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const PREPARED_PATTERN_BYTES: usize = 1 << 30;
/// See the desktop value above.
#[cfg(target_arch = "wasm32")]
pub(crate) const PREPARED_PATTERN_BYTES: usize = 256 << 20;
const MAX_PREPARED_PATTERNS: usize = 64;
/// Absolute cap on a single pattern's working copy on the uncached path: the document's own cap
/// on what paints (`Pattern::is_paintable`). A pattern above it is skipped, not converted.
const MAX_UNCACHED_PATTERN_BYTES: usize = photocraft_doc::pattern::MAX_WORKING_BYTES as usize;
// A call keeps at least two of the largest, or a second large fill is converted for every tile.
const _: () = assert!(2 * photocraft_doc::pattern::MAX_WORKING_BYTES <= PREPARED_PATTERN_BYTES as u64);
type PreparedSlot = Arc<OnceLock<Option<Arc<Tile>>>>;

struct PreparedState {
    slots: HashMap<usize, PreparedSlot>,
    reserved_bytes: usize,
}

#[derive(Default)]
struct LiveTiles {
    shared: HashMap<usize, Weak<Tile>>,
    // Pin just the last direct surface so sequential output tiles can reuse its
    // sparse index after all workers release it. Converted pixels stay weak.
    recent_direct: Option<Arc<Tile>>,
}

impl LiveTiles {
    fn remember(&mut self, key: usize, tile: &Arc<Tile>, direct: bool) {
        if direct {
            self.recent_direct = Some(Arc::clone(tile));
        }
        self.shared.retain(|_, w| w.strong_count() > 0);
        self.shared.insert(key, Arc::downgrade(tile));
    }
}

/// Patterns past the call's budget: converted one at a time under this lock, and shared by the
/// workers using one at the same moment (a `Weak` per pattern), so the extra copies in memory are
/// the patterns in use, not one per worker.
struct OverBudget {
    live: Mutex<LiveTiles>,
    warned: AtomicBool,
    /// Bytes of working copies converted for patterns past the budget during this call.
    converted: std::sync::atomic::AtomicU64,
    /// Bytes the call may convert this way before it stops converting.
    cap: u64,
}

impl Default for OverBudget {
    fn default() -> Self {
        Self { live: Mutex::default(), warned: AtomicBool::new(false), converted: std::sync::atomic::AtomicU64::new(0), cap: MAX_OVER_BUDGET_CONVERSION_BYTES }
    }
}

/// Bytes of pattern working copies one rendering call converts again and again for patterns past
/// its budget, before further requests sample the original surface directly. Every output tile converts such a
/// pattern anew, so without a limit the work grows with tiles times pattern size. The limit is
/// 32 conversions of the largest legal pattern, far past what a document that fits the budget
/// (or a few patterns over it) needs.
const MAX_OVER_BUDGET_CONVERSION_BYTES: u64 = 32 * photocraft_doc::pattern::MAX_WORKING_BYTES;

/// Demand-prepared pixels owned by one rendering call, never by the document.
pub(crate) struct PreparedPatterns<'a> {
    patterns: &'a [Pattern],
    budget: usize,
    /// How the document the patterns are painted into takes their colours (see [`pattern_rgba`]).
    space: PatternSpace,
    /// Optional native CMYK/Lab → working Gray projection for `gray_bands` brush capture (#21405).
    native_gray: Option<NativePatternGray<'a>>,
    state: Mutex<PreparedState>,
    over_budget: OverBudget,
}

impl<'a> PreparedPatterns<'a> {
    pub(crate) fn new(patterns: &'a [Pattern], budget: usize) -> Self {
        Self {
            patterns,
            budget,
            space: PatternSpace::Mode(ColorMode::Rgb),
            native_gray: None,
            state: Mutex::new(PreparedState { slots: HashMap::new(), reserved_bytes: 0 }),
            over_budget: OverBudget::default(),
        }
    }

    /// Patterns painted into `doc` ([`PatternSpace::of`]).
    pub(crate) fn in_doc(self, doc: &Document) -> Self {
        self.in_space(PatternSpace::of(doc))
    }

    /// Patterns painted in `space`.
    pub(crate) fn in_space(mut self, space: PatternSpace) -> Self {
        self.space = space;
        self.native_gray = None;
        self
    }

    /// Patterns converted from the document's native CMYK/Lab space straight into working Gray.
    /// Tiles stay in the document's mode so bilinear scaling, rotation and minification match
    /// flattening in `doc.mode`, and sampled pixels project through `transform` afterward.
    pub(crate) fn in_native_gray(mut self, projection: NativePatternGray<'a>) -> Self {
        self.space = PatternSpace::Mode(projection.mode);
        self.native_gray = Some(projection);
        self
    }

    fn build_tile(&self, p: &Pattern) -> Option<Tile> {
        match self.native_gray {
            Some(proj) => photocraft_color::convert::with_cmyk_space(proj.cmyk, || Tile::new_in(p, self.space)),
            None => Tile::new_in(p, self.space),
        }
    }

    /// Run `f` with the document's CMYK profile active when projecting native patterns.
    pub(crate) fn with_projection_space<R>(&self, f: impl FnOnce() -> R) -> R {
        match self.native_gray {
            Some(proj) => photocraft_color::convert::with_cmyk_space(proj.cmyk, f),
            None => f(),
        }
    }

    /// Project one sampled pattern pixel through the native CMYK/Lab → working Gray transform
    /// (caller must be inside [`Self::with_projection_space`]). No-op for normal renders.
    #[inline]
    pub(crate) fn project_pixel(&self, pixel: [f32; 4]) -> [f32; 4] {
        match self.native_gray {
            Some(proj) => proj.project_pixel(pixel),
            None => pixel,
        }
    }

    /// Project a rendered pattern buffer through the native CMYK/Lab → working Gray transform.
    /// No-op for normal renders.
    pub(crate) fn project_buffer(&self, pixels: &mut [[f32; 4]]) {
        let Some(proj) = self.native_gray else { return };
        photocraft_color::convert::with_cmyk_space(proj.cmyk, || {
            for pixel in pixels.iter_mut() {
                *pixel = proj.project_pixel(*pixel);
            }
        });
    }

    /// How the patterns' colours are painted: a colour mode's pixel-format conversion, or grey
    /// through the grey profile. Two spaces of the same mode can sample different pixels.
    pub(crate) fn space(&self) -> PatternSpace {
        self.space
    }

    pub(crate) fn source(&self) -> &'a [Pattern] {
        self.patterns
    }

    /// Only a pattern charged to this render may be retained by a compiled paint.
    pub(crate) fn retains(&self, id: &str, name: &str) -> bool {
        let Some(p) = photocraft_doc::pattern::find(self.patterns, id, name) else { return false };
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.slots.contains_key(&(std::ptr::from_ref(p) as usize))
    }

    /// True when a `None` from [`PreparedPatterns::get`] for this pattern may succeed on a later
    /// call: the pattern is paintable, within the uncached cap and not charged to this render, so
    /// `get` tried to convert it and the conversion failed (for example, memory was short). A
    /// missing, unpaintable or over-cap pattern, or one whose slot is already charged, stays
    /// unavailable.
    pub(crate) fn failed_get_may_retry(&self, id: &str, name: &str) -> bool {
        let Some(p) = photocraft_doc::pattern::find(self.patterns, id, name) else { return false };
        if !p.is_paintable() || !usize::try_from(p.working_bytes()).is_ok_and(|b| b <= MAX_UNCACHED_PATTERN_BYTES) {
            return false;
        }
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        !state.slots.contains_key(&(std::ptr::from_ref(p) as usize))
    }

    pub(crate) fn get(&self, id: &str, name: &str) -> Option<Arc<Tile>> {
        let p = photocraft_doc::pattern::find(self.patterns, id, name)?;
        if !p.is_paintable() {
            return None;
        }
        let bytes = usize::try_from(p.working_bytes()).ok();
        // The borrowed immutable slice pins these addresses for the complete call.
        let key = std::ptr::from_ref(p) as usize;
        let slot = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(slot) = state.slots.get(&key) {
                Some(Arc::clone(slot))
            } else if let Some(bytes) = bytes
                && bytes <= self.budget.saturating_sub(state.reserved_bytes)
                && state.slots.len() < MAX_PREPARED_PATTERNS
            {
                let slot: PreparedSlot = Arc::new(OnceLock::new());
                // Reserve before initialization: concurrent pending buffers consume the budget too.
                state.reserved_bytes += bytes;
                state.slots.insert(key, Arc::clone(&slot));
                Some(slot)
            } else {
                None
            }
        };
        match slot {
            Some(slot) => {
                // Conversion must stay serial: Rayon work stealing can re-enter this slot
                // while its initializer is running inside an effect-map OnceLock.
                // Run on the requesting worker to preserve its active CMYK profile.
                slot.get_or_init(|| {
                    let tile = self.build_tile(p)?;
                    if tile.source.is_none() {
                        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                        state.slots.remove(&key);
                        state.reserved_bytes -= bytes.unwrap_or_default();
                    }
                    Some(Arc::new(tile))
                })
                .clone()
            }
            // Uncached path: a pattern whose working copy would exceed an absolute cap is not
            // materialized at all. One past the call's budget is converted under one lock, and
            // shared while some worker still holds it, so workers painting tiles at the same
            // time do not each convert their own copy (CPU and memory), and it says so once.
            // The cap is independent of the (possibly zero) cache budget, so small patterns
            // still convert on demand when nothing is cached.
            None if bytes.is_none_or(|b| b > MAX_UNCACHED_PATTERN_BYTES) => None,
            None => {
                // The lock is held through the conversion, so conversions of different
                // over-budget patterns run one at a time. That is the point (one extra copy
                // being built at once, not one per worker) and fine for a fallback: patterns
                // that fit the budget never come here.
                let mut live = self.over_budget.live.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(shared) = live.shared.get(&key).and_then(Weak::upgrade) {
                    return Some(shared);
                }
                if !self.over_budget.warned.swap(true, Ordering::Relaxed) {
                    // Written, not printed: a warning must never panic, even with no stderr.
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        use std::io::Write as _;
                        let _ = writeln!(
                            std::io::stderr(),
                            "photocraft: pattern \"{}\" is past this render's pattern memory ({} MiB) and is converted again as tiles need it",
                            p.display_name(),
                            self.budget >> 20
                        );
                    }
                }
                let cost = bytes? as u64;
                if self
                    .over_budget
                    .converted
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(cost).filter(|&v| v <= self.over_budget.cap))
                    .is_err()
                {
                    // Work is now proportional to requested samples, independent of
                    // pattern dimensions. Match the normal tile's sample grid.
                    let compact = p.pixel_count().saturating_mul(16) > photocraft_doc::pattern::MAX_WORKING_BYTES;
                    let texels = Texels::Direct(Box::new(p.surface.clone()), self.space, compact);
                    let tile = Arc::new(Tile::with_texels(p.width as usize, p.height as usize, texels, None));
                    live.remember(key, &tile, true);
                    return Some(tile);
                }
                let tile = self.build_tile(p).map(Arc::new)?;
                if tile.source.is_some() {
                    live.remember(key, &tile, false);
                }
                Some(tile)
            }
        }
    }
}

/// Native CMYK/Lab pattern conversion into the active working Gray space (#21405).
#[derive(Clone, Copy)]
pub(crate) struct NativePatternGray<'a> {
    pub mode: ColorMode,
    pub depth: SampleType,
    pub transform: &'a craft_cms::Transform,
    pub cmyk: Option<&'a Arc<photocraft_color::convert::CmykSpace>>,
    /// Set when a painted sample could not be converted: the render then fails, as it does for
    /// the other sources, instead of painting an unconverted or invented colour.
    pub failed: &'a AtomicBool,
}

impl NativePatternGray<'_> {
    #[inline]
    fn project_pixel(self, q: [f32; 4]) -> [f32; 4] {
        if q[3] <= 0.0 {
            return [0.0; 4];
        }
        self.convert(q).unwrap_or_else(|| {
            self.failed.store(true, Ordering::Relaxed);
            [0.0, 0.0, 0.0, q[3]]
        })
    }

    /// `None` for a non-finite sample and for one the transform cannot convert.
    fn convert(self, q: [f32; 4]) -> Option<[f32; 4]> {
        let native_fmt = PixelFormat::new(self.mode, SampleType::F32, true);
        let color_channels = self.mode.color_channels();
        let mut native_px = [0.0f32; 5];
        photocraft_raster::from_rgba_into(&native_fmt, q, &mut native_px);
        // Before the depth rounding, which would turn a NaN into a plausible 0.
        if !q.iter().chain(&native_px).all(|v| v.is_finite()) {
            return None;
        }
        let color = native_px.get_mut(..color_channels)?;
        for sample in color.iter_mut() {
            *sample = quantize_sample(*sample, self.depth);
        }
        let mut converted = [0.0f32; 16];
        self.transform.eval(color, &mut converted).ok()?;
        converted[0].is_finite().then(|| {
            let gray = quantize_sample(converted[0], self.depth);
            [gray, gray, gray, q[3]]
        })
    }
}

/// How a document takes the colours of the patterns painted into it. A [`ColorMode`] converts to
/// [`PatternSpace::Mode`], so a caller that names a colour mode gets that mode's pixel-format
/// conversion; a document's own space is [`PatternSpace::of`] it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PatternSpace {
    /// As the pixel format of this colour mode converts them: the pattern's own colours in RGB
    /// and Lab, the inks in CMYK, and in Grayscale the luma formula's grey.
    Mode(ColorMode),
    /// Grey through the grey profile (#14975): sRGB to sGray, relative colorimetric with black
    /// point compensation, as the swatch colours convert (`swatch_in_doc` in the engine).
    /// Measured in the reference application, an RGB pattern's blue, green and red paint grey
    /// 69, 221 and 129 of 255 in an 8-bit Grayscale document.
    ProfileGray,
}

impl From<ColorMode> for PatternSpace {
    fn from(mode: ColorMode) -> Self {
        PatternSpace::Mode(mode)
    }
}

impl PatternSpace {
    /// How `doc` takes the patterns the compositor paints into it (Pattern Overlay, pattern fill
    /// layers, pattern strokes). An 8- or 16-bit Grayscale document in the default grey working
    /// space takes them through the grey profile. What #14975 did not measure keeps the
    /// pixel-format conversion of the document's colour mode: 32-bit Grayscale, Duotone and
    /// Bitmap documents, and a Grayscale document tagged with another grey profile.
    pub fn of(doc: &Document) -> Self {
        if doc.mode == ColorMode::Grayscale && doc.depth != SampleType::F32 && in_default_gray_space(doc.icc_profile.as_ref()) {
            PatternSpace::ProfileGray
        } else {
            PatternSpace::Mode(doc.pixel_format().mode)
        }
    }

    /// The space of a tile whose pixels are written into `doc` in its pixel format (Edit › Fill,
    /// the Paint Bucket, the pixels a file stores for a pattern fill layer): the grey profile's
    /// greys where the compositor paints them ([`Self::of`]), so the written pixels are what a
    /// pattern fill layer shows; everywhere else the pattern's own colours, which the pixel
    /// format converts.
    pub fn of_pixels(doc: &Document) -> Self {
        match Self::of(doc) {
            PatternSpace::ProfileGray => PatternSpace::ProfileGray,
            PatternSpace::Mode(_) => PatternSpace::Mode(ColorMode::Rgb),
        }
    }

    /// The colour mode of the painted pattern.
    fn mode(self) -> ColorMode {
        match self {
            PatternSpace::Mode(mode) => mode,
            PatternSpace::ProfileGray => ColorMode::Grayscale,
        }
    }
}

/// Whether a Grayscale document with the embedded profile `icc` is in the default grey working
/// space (the engine's `swatch_in_doc` asks the same of the document): untagged, tagged with
/// bytes that are no grey profile (the document's profile is then the default one), or tagged
/// with the default grey profile itself. Cached by allocation, like
/// `photocraft_color::convert::CmykSpace::for_profile`, so asking per render is cheap.
fn in_default_gray_space(icc: Option<&Arc<Vec<u8>>>) -> bool {
    type Cache = Mutex<Vec<(Weak<Vec<u8>>, bool)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let Some(bytes) = icc else { return true };
    let cached = |c: &[(Weak<Vec<u8>>, bool)]| c.iter().find(|(w, _)| w.as_ptr() == Arc::as_ptr(bytes)).map(|(_, default)| *default);
    let cache = CACHE.get_or_init(Default::default);
    {
        let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
        c.retain(|(w, _)| w.strong_count() > 0);
        if let Some(default) = cached(&c) {
            return default;
        }
    }
    let default = match craft_cms::Profile::parse(bytes) {
        Ok(p) if p.color_space == craft_cms::ColorSpace::Gray => {
            craft_cms::builtin::default_for(craft_cms::ColorSpace::Gray).is_some_and(|d| p.content_hash() == d.content_hash())
        }
        _ => true,
    };
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    if cached(&c).is_none() {
        c.push((Arc::downgrade(bytes), default));
    }
    default
}

/// A pattern's pixels (straight-alpha RGBA, row-major) as they look painted in `space` (a colour
/// mode, or a document's [`PatternSpace`]). A pattern keeps its own colours (an RGB pattern stays
/// RGB, in the library and in the document), but in a Grayscale or CMYK document it paints that
/// mode's colours: what Edit › Fill writes into the document's pixels, and what Photoshop shows
/// (the pattern in colour in its picker, filled in grey). Empty for a pattern that isn't
/// [paintable](Pattern::is_paintable), or whose full RGBA32F copy exceeds the working
/// budget. Compact paintable patterns can instead be consumed with [`pattern_rgba_bands`].
pub fn pattern_rgba(p: &Pattern, space: impl Into<PatternSpace>) -> Vec<[f32; 4]> {
    let mut px = Vec::new();
    if p.is_paintable() && pattern_rgba_rows(p, space, 0, p.height, &mut px).is_none() {
        px = Vec::new();
    }
    px
}

/// Rows `top..bottom` of [`pattern_rgba`] (of a paintable pattern), replacing `out`: a large
/// pattern is read a band at a time instead of as one copy at 16 bytes per pixel. `None` when the
/// memory for the rows cannot be had (on the web a failed allocation aborts the tab, so it is
/// asked for, not assumed).
pub fn pattern_rgba_rows(p: &Pattern, space: impl Into<PatternSpace>, top: u32, bottom: u32, out: &mut Vec<[f32; 4]>) -> Option<()> {
    pattern_rgba_rows_in(p, space, top, bottom, out, photocraft_doc::pattern::MAX_WORKING_BYTES)
}

/// Stream straight-alpha RGBA rows using at most `max_band_bytes` of pixel scratch.
/// Paintability and a complete row fitting the budget are checked before the callback runs.
/// A callback refusal or allocation failure stops consumption; callers must not publish
/// partially prepared resources as complete.
pub fn pattern_rgba_bands(
    p: &Pattern,
    space: impl Into<PatternSpace>,
    max_band_bytes: u64,
    mut consume: impl FnMut(u32, &[[f32; 4]]) -> Option<()>,
) -> Option<()> {
    if !p.is_paintable() {
        return None;
    }
    let space = space.into();
    let budget = max_band_bytes.min(photocraft_doc::pattern::MAX_WORKING_BYTES);
    let row_bytes = u64::from(p.width).checked_mul(std::mem::size_of::<[f32; 4]>() as u64)?;
    let rows = u32::try_from((budget / row_bytes).min(u64::from(photocraft_doc::pattern::BAND_ROWS))).ok()?;
    if rows == 0 {
        return None;
    }
    let mut band = Vec::new();
    for top in (0..p.height).step_by(rows as usize) {
        pattern_rgba_rows_in(p, space, top, top.saturating_add(rows), &mut band, budget)?;
        consume(top, &band)?;
    }
    Some(())
}

fn pattern_rgba_rows_in(p: &Pattern, space: impl Into<PatternSpace>, top: u32, bottom: u32, out: &mut Vec<[f32; 4]>, max_bytes: u64) -> Option<()> {
    let bottom = bottom.min(p.height);
    let top = top.min(bottom);
    out.clear();
    if !p.is_paintable() {
        return None;
    }
    let pixels = (p.width as usize).checked_mul((bottom - top) as usize)?;
    if pixels.checked_mul(std::mem::size_of::<[f32; 4]>())? as u64 > max_bytes {
        return None;
    }
    out.try_reserve_exact(pixels).ok()?;
    out.resize(pixels, [0.0f32; 4]);
    p.surface.read_rgba_into(Rect::new(0, top as i32, p.width as i32, bottom as i32), out);
    convert_pattern(out, p.surface.format().mode, space.into());
    Some(())
}

fn convert_pattern(out: &mut [[f32; 4]], source: ColorMode, space: PatternSpace) {
    let mode = space.mode();
    let paints_in = matches!(mode, ColorMode::Grayscale | ColorMode::Bitmap | ColorMode::Duotone | ColorMode::Cmyk);
    if paints_in && source != mode {
        if space == PatternSpace::ProfileGray
            && let Some(t) = rgb_to_profile_gray()
        {
            for q in out.iter_mut() {
                let mut g = [0.0f32; 16];
                if t.eval(&[q[0], q[1], q[2]], &mut g).is_ok() && g[0].is_finite() {
                    let g = g[0].clamp(0.0, 1.0);
                    *q = [g, g, g, q[3]];
                }
            }
            return;
        }
        let fmt = PixelFormat::new(mode, SampleType::F32, true);
        let mut v = [0.0f32; 5];
        for q in out.iter_mut() {
            let n = photocraft_raster::from_rgba_into(&fmt, *q, &mut v);
            *q = photocraft_raster::to_rgba(&fmt, v.get(..n).unwrap_or_default());
        }
    }
}

/// The pattern colour (sRGB) to grey transform of [`PatternSpace::ProfileGray`]. `None` when the
/// transform cannot be built, which keeps the luma conversion.
fn rgb_to_profile_gray() -> Option<Arc<craft_cms::Transform>> {
    let opts = craft_cms::TransformOptions { intent: craft_cms::Intent::RelativeColorimetric, bpc: true, ..Default::default() };
    craft_cms::transform::cached(craft_cms::Builtin::Srgb.profile(), craft_cms::Builtin::SGray.profile(), opts).ok()
}

fn quantize_sample(v: f32, depth: SampleType) -> f32 {
    let mut encoded = [0u8; 4];
    photocraft_color::write_sample(&mut encoded, depth, 0, v);
    photocraft_color::read_sample(&encoded, depth, 0)
}

/// The pixels of a paintable pattern as they paint in `space` ([`pattern_rgba`]), rounded
/// to the pattern's own sample grid by `quantize`, read a band of rows at a time: no full-size
/// `f32` copy. A pattern with its own colours comes through exactly (its samples are on that
/// grid); one converted to a grey or CMYK document is rounded to the grid it was drawn on. `None`
/// when the memory cannot be had.
fn quantized_rgba<T>(p: &Pattern, space: impl Into<PatternSpace>, quantize: impl Fn(f32) -> T) -> Option<Vec<[T; 4]>> {
    let space = space.into();
    let mut out = Vec::new();
    out.try_reserve_exact((p.width as usize).checked_mul(p.height as usize)?).ok()?;
    let mut band = Vec::new();
    for top in (0..p.height).step_by(photocraft_doc::pattern::BAND_ROWS as usize) {
        pattern_rgba_rows(p, space, top, top + photocraft_doc::pattern::BAND_ROWS, &mut band)?;
        out.extend(band.iter().map(|c| [quantize(c[0]), quantize(c[1]), quantize(c[2]), quantize(c[3])]));
    }
    Some(out)
}

/// `u8 / 255` as `f32`, for every `u8`: the value an 8-bit sample reads as.
const UNIT8: [f32; 256] = {
    let mut table = [0.0f32; 256];
    let mut i = 0;
    while i < 256 {
        table[i] = i as f32 / 255.0;
        i += 1;
    }
    table
};

/// A pattern's pixels as the sampler holds them.
enum Texels {
    Direct(Box<photocraft_raster::Surface>, PatternSpace, bool),
    /// Premultiplied `f32` RGBA, 16 bytes per pixel: any pattern that fits.
    Premultiplied(Vec<[f32; 4]>),
    /// Straight RGBA8, 4 bytes per pixel, premultiplied as each tap reads it (see [`UNIT8`]): a
    /// large 8-bit pattern, with the values the expanded copy would hold.
    Rgba8(Vec<[u8; 4]>),
    /// Straight RGBA16, 8 bytes per pixel, premultiplied as each tap reads it: a large 16-bit one.
    Rgba16(Vec<[u16; 4]>),
}

/// What a [`Tile`] was made from: pixel state, space and CMYK profile.
type TileSource = (u64, PatternSpace, Option<u64>);

/// The profile CMYK colours convert with on this thread (`None`: the built-in one).
fn active_cmyk_id() -> Option<u64> {
    photocraft_color::convert::active_cmyk_space().map(|s| s.id)
}

/// A pattern converted once for sampling.
pub struct Tile {
    w: usize,
    h: usize,
    texels: Texels,
    /// What the tile was made from: the pattern's pixel state ([`photocraft_raster::Surface::generation`]),
    /// the space it was converted in and the CMYK profile active then ([`active_cmyk_id`]). Names this
    /// tile's blurred copies in [`PREFILTER_CACHE`] across rendering calls. `None` for a tile that is itself a blurred copy.
    source: Option<TileSource>,
    /// This tile's view of its blurred copies for placements below 1 / [`MAX_TAPS`]: entry `i` is
    /// blurred over `2^(i + 1)` tile pixels per axis (see [`Tile::minified`]), taken from
    /// [`PREFILTER_CACHE`] on first use so each pixel's lookup is one atomic load. A tile lives
    /// for one rendering call, so this holds only the levels that call used. `None` inside when
    /// the copy is over [`MAX_PREFILTER_BYTES`] or cannot be allocated.
    minified: [OnceLock<Option<Arc<Tile>>>; PREFILTER_LEVELS],
}

impl Tile {
    pub fn new(p: &Pattern) -> Option<Tile> {
        Tile::new_in(p, ColorMode::Rgb)
    }

    /// The tile of `p` painted in `space`: a colour mode, or a document's [`PatternSpace`] (see
    /// [`pattern_rgba`]). `None` when the pattern isn't [paintable](Pattern::is_paintable).
    pub fn new_in(p: &Pattern, space: impl Into<PatternSpace>) -> Option<Tile> {
        if !p.is_paintable() {
            return None;
        }
        Tile::build(p, space, p.pixel_count().saturating_mul(16) > photocraft_doc::pattern::MAX_WORKING_BYTES)
    }

    /// [`Tile::new_in`], held at the pattern's own depth when `compact` and it has a smaller form.
    fn build(p: &Pattern, space: impl Into<PatternSpace>, compact: bool) -> Option<Tile> {
        let space = space.into();
        let (w, h) = (p.width as usize, p.height as usize);
        let generation = photocraft_raster::spill::read_error_generation();
        let texels = match p.surface.format().sample {
            // A large pattern is held at its own depth (`Pattern::working_bytes`).
            SampleType::U8 if compact => Texels::Rgba8(quantized_rgba(p, space, |v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)?),
            SampleType::U16 if compact => Texels::Rgba16(quantized_rgba(p, space, |v| (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16)?),
            _ => {
                let mut px = pattern_rgba(p, space);
                if px.len() as u64 != p.pixel_count() {
                    return None;
                }
                for q in &mut px {
                    for c in 0..3 {
                        q[c] *= q[3];
                    }
                }
                Texels::Premultiplied(px)
            }
        };
        // Scratch placeholders must not enter either the prepared or blurred tile caches.
        let readable = photocraft_raster::spill::check_since(generation).is_ok() && p.surface.scratch_health().is_ok();
        Some(Tile::with_texels(w, h, texels, readable.then(|| (p.surface.generation(), space, active_cmyk_id()))))
    }

    fn with_texels(w: usize, h: usize, texels: Texels, source: Option<TileSource>) -> Tile {
        Tile { w, h, texels, source, minified: std::array::from_fn(|_| OnceLock::new()) }
    }

    /// The copy of this tile that a placement with inverse scale `inv_scale` samples: below
    /// 1 / [`MAX_TAPS`] the [`MAX_TAPS`] taps per axis sit `inv_scale / MAX_TAPS` tile pixels
    /// apart, so they read the tile box-blurred over at least that spacing (a power of two,
    /// `k`), and together they cover the pixel's whole footprint. `None` at 1 / [`MAX_TAPS`] and
    /// above, and when the copy is too large to hold: the taps then read the tile itself.
    fn minified(&self, inv_scale: f64) -> Option<Arc<Tile>> {
        // Only a small direct tile may build a private prefilter (64 KiB
        // per level). Larger ones filter at the requested taps instead.
        if matches!(self.texels, Texels::Direct(..)) && self.w.saturating_mul(self.h) > 4096 {
            return None;
        }
        let spacing = inv_scale / MAX_TAPS as f64;
        if !spacing.is_finite() || spacing <= 1.0 {
            return None;
        }
        // k = 2^(level + 1) ≥ spacing.
        let level = (spacing.log2().ceil() as usize).saturating_sub(1).min(PREFILTER_LEVELS - 1);
        self.minified[level].get_or_init(|| self.cached_blur(level)).clone()
    }

    /// The copy blurred over `2^(level + 1)` tile pixels, shared through [`PREFILTER_CACHE`] with
    /// every other tile made from the same pixels in the same space, so a rendering call after
    /// the first (a small edit, the next background block) does not blur the pattern again.
    fn cached_blur(&self, level: usize) -> Option<Arc<Tile>> {
        let k = 2usize << level;
        let bytes = self.w.checked_mul(self.h)?.checked_mul(std::mem::size_of::<[f32; 4]>())?;
        let Some((generation, space, cmyk)) = self.source.filter(|_| bytes <= MAX_PREFILTER_BYTES) else {
            return self.box_blurred(k).map(Arc::new);
        };
        let key = PrefilterKey { generation, space, cmyk, w: self.w, h: self.h, level };
        let slot = PREFILTER_CACHE.lock().unwrap_or_else(|e| e.into_inner()).slot(key, bytes, MAX_PREFILTER_CACHE_BYTES);
        let copy = slot.get_or_init(|| self.box_blurred(k).map(Arc::new)).clone();
        if copy.is_none() {
            // Not built (memory): do not keep the failure, a later call may have the room.
            PREFILTER_CACHE.lock().unwrap_or_else(|e| e.into_inner()).forget(&slot);
        }
        copy
    }

    /// This tile box-blurred over `k` tile pixels per axis, wrapping: each texel is the mean of
    /// the `k × k` square centred on it (premultiplied), so the copy tiles as seamlessly as the
    /// tile. `None` above [`MAX_PREFILTER_BYTES`] or when it cannot be allocated.
    fn box_blurred(&self, k: usize) -> Option<Tile> {
        let (w, h) = (self.w, self.h);
        let len = w.checked_mul(h)?;
        if w == 0 || h == 0 || len.checked_mul(std::mem::size_of::<[f32; 4]>())? > MAX_PREFILTER_BYTES {
            return None;
        }
        let read_generation = photocraft_raster::spill::read_error_generation();
        let mut rows: Vec<[f32; 4]> = Vec::new();
        rows.try_reserve_exact(len).ok()?;
        let mut line: Vec<[f32; 4]> = Vec::new();
        line.try_reserve_exact(w.max(h)).ok()?;
        for y in 0..h {
            line.clear();
            line.extend((0..w).map(|x| self.at(x as i64, y as i64)));
            box_line(&line, k, |_, q| rows.push(q));
        }
        if let Texels::Direct(surface, ..) = &self.texels
            && (photocraft_raster::spill::check_since(read_generation).is_err() || surface.scratch_health().is_err())
        {
            return None;
        }
        let mut out = vec_filled(len)?;
        for x in 0..w {
            line.clear();
            line.extend((0..h).map(|y| rows[y * w + x]));
            box_line(&line, k, |y, q| out[y * w + x] = q);
        }
        Some(Tile::with_texels(w, h, Texels::Premultiplied(out), None))
    }

    #[inline]
    fn at(&self, x: i64, y: i64) -> [f32; 4] {
        let xi = x.rem_euclid(self.w as i64) as usize;
        let yi = y.rem_euclid(self.h as i64) as usize;
        let i = yi * self.w + xi;
        match &self.texels {
            Texels::Direct(surface, space, compact) => {
                let mut p = surface.rgba(xi as i32, yi as i32);
                convert_pattern(std::slice::from_mut(&mut p), surface.format().mode, *space);
                if *compact {
                    p = match surface.format().sample {
                        SampleType::U8 => p.map(|v| UNIT8[(v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 as usize]),
                        SampleType::U16 => p.map(|v| f32::from((v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16) / 65535.0),
                        _ => p,
                    };
                }
                [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]]
            }
            Texels::Premultiplied(px) => px.get(i).copied().unwrap_or_default(),
            Texels::Rgba8(px) => {
                let [r, g, b, a] = px.get(i).copied().unwrap_or_default();
                let a = UNIT8[usize::from(a)];
                [UNIT8[usize::from(r)] * a, UNIT8[usize::from(g)] * a, UNIT8[usize::from(b)] * a, a]
            }
            Texels::Rgba16(px) => {
                let [r, g, b, a] = px.get(i).copied().unwrap_or_default();
                let unit = |v: u16| f32::from(v) / 65535.0;
                let a = unit(a);
                [unit(r) * a, unit(g) * a, unit(b) * a, a]
            }
        }
    }

    /// Bilinear, wrapping sample at continuous tile coordinates (pixel centres at `i + 0.5`).
    /// Returns straight alpha.
    pub fn sample(&self, u: f64, v: f64) -> [f32; 4] {
        unpremultiply(self.sample_premul(u, v))
    }

    /// The pattern at the centre `(x, y)` of a document pixel, filtered over the pixel's
    /// footprint in the tile when the placement shrinks it. Returns straight alpha.
    pub fn sample_area(&self, place: &Placement, x: f64, y: f64) -> [f32; 4] {
        let n = pixel_taps(place.inv_scale);
        if n == 1 {
            let (u, v) = place.tile_point(x, y, self.w, self.h);
            return self.sample(u, v);
        }
        let minified = self.minified(place.inv_scale);
        let tile = minified.as_deref().unwrap_or(self);
        let direct_box = if matches!(tile.texels, Texels::Direct(..)) && place.inv_scale > MAX_TAPS as f64 {
            let level = (place.inv_scale / MAX_TAPS as f64).log2().ceil() as usize;
            1usize << level.min(PREFILTER_LEVELS)
        } else {
            0
        };
        let mut acc = [0.0f32; 4];
        for j in 0..n {
            for i in 0..n {
                let (u, v) = place.map(x + tap_offset(i, n), y + tap_offset(j, n));
                let q = if direct_box == 0 { tile.sample_premul(u, v) } else { tile.direct_box_sample(u, v, direct_box) };
                for c in 0..4 {
                    acc[c] += q[c];
                }
            }
        }
        let k = 1.0 / (n * n) as f32;
        unpremultiply([acc[0] * k, acc[1] * k, acc[2] * k, acc[3] * k])
    }

    /// Average the tap's footprint without a full-size converted tile. For
    /// short boxes use the exact half-weight ends of box_line. For wider
    /// boxes sample three equal intervals per axis, avoiding a power-of-two
    /// stride on periodic artwork. Work stays independent of the tile size.
    fn direct_box_sample(&self, u: f64, v: f64, width: usize) -> [f32; 4] {
        let exact = width <= 4;
        let n = if exact { width + 1 } else { 3 };
        let axis = |i| {
            if exact {
                let weight = if i == 0 || i == width { 0.5 } else { 1.0 };
                (i as f64 - width as f64 * 0.5, weight / width as f64)
            } else {
                (tap_offset(i, n) * width as f64, 1.0 / n as f64)
            }
        };
        let mut sum = [0.0f64; 4];
        for j in 0..n {
            let (dy, wy) = axis(j);
            for i in 0..n {
                let (dx, wx) = axis(i);
                let p = self.sample_premul(u + dx, v + dy);
                for c in 0..4 {
                    sum[c] += f64::from(p[c]) * wx * wy;
                }
            }
        }
        sum.map(|v| v as f32)
    }

    /// Bilinear, wrapping sample, premultiplied.
    fn sample_premul(&self, u: f64, v: f64) -> [f32; 4] {
        let (u, v) = (u - 0.5, v - 0.5);
        let (x0, y0) = (u.floor(), v.floor());
        let (fx, fy) = ((u - x0) as f32, (v - y0) as f32);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let mut acc = [0.0f32; 4];
        for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
            if wy == 0.0 {
                continue;
            }
            for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
                if wx == 0.0 {
                    continue;
                }
                let p = self.at(x0.saturating_add(dx), y0.saturating_add(dy));
                let k = wx * wy;
                for c in 0..4 {
                    acc[c] += p[c] * k;
                }
            }
        }
        acc
    }
}

/// Most taps per axis of the minification filter (the WGSL mirror uses the same cap). Below
/// 1 / `MAX_TAPS` the taps read a box-blurred copy of the tile ([`Tile::minified`]), which the
/// GPU compositor does not hold: it leaves such placements to the CPU ([`needs_prefilter`]).
pub const MAX_TAPS: usize = 8;

/// Box-blurred copies a tile may hold: blur widths 2, 4, ... 2^`PREFILTER_LEVELS` tile pixels,
/// which covers the smallest placement scale ([`MIN_PLACEMENT_SCALE`]).
const PREFILTER_LEVELS: usize = 18;
const _: () = assert!(((1u64 << PREFILTER_LEVELS) as f64) * MAX_TAPS as f64 * MIN_PLACEMENT_SCALE >= 1.0);

/// Largest box-blurred copy of a tile ([`Tile::minified`]), in bytes: a larger pattern shown below
/// 1 / [`MAX_TAPS`] keeps sampling the tile itself with [`MAX_TAPS`] taps.
#[cfg(not(target_arch = "wasm32"))]
const MAX_PREFILTER_BYTES: usize = 256 << 20;
/// See the desktop value above.
#[cfg(target_arch = "wasm32")]
const MAX_PREFILTER_BYTES: usize = 64 << 20;

/// Whether a pattern drawn at `scale` (a fraction, as [`Placement::anchored`] takes it) is
/// sampled from a box-blurred copy of its tile ([`Tile::minified`]): below 1 / [`MAX_TAPS`].
pub fn needs_prefilter(scale: f32) -> bool {
    Placement::anchored((0.0, 0.0), false, (0.0, 0.0), scale, 0.0).inv_scale > MAX_TAPS as f64
}

/// Total size of the blurred copies kept across rendering calls ([`PREFILTER_CACHE`]): the two
/// largest copies. A copy in use by a call outlives its eviction until the call ends.
const MAX_PREFILTER_CACHE_BYTES: usize = 2 * MAX_PREFILTER_BYTES;

/// Names one blurred copy: the pixel state and space of the tile it is made from, and the blur.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct PrefilterKey {
    generation: u64,
    space: PatternSpace,
    cmyk: Option<u64>,
    w: usize,
    h: usize,
    level: usize,
}

type PrefilterSlot = Arc<OnceLock<Option<Arc<Tile>>>>;

/// Blurred copies kept across rendering calls, least recently used out first once their sizes
/// pass a budget. A slot is claimed under the lock and filled outside it, so concurrent callers
/// of one copy build it once and a build does not hold up lookups of other copies.
#[derive(Default)]
struct PrefilterCache {
    entries: Vec<(PrefilterKey, PrefilterSlot, usize, u64)>,
    tick: u64,
}

impl PrefilterCache {
    /// The slot of `key`, a copy of `bytes`, making room for it within `budget` first.
    fn slot(&mut self, key: PrefilterKey, bytes: usize, budget: usize) -> PrefilterSlot {
        self.tick += 1;
        let tick = self.tick;
        if let Some(entry) = self.entries.iter_mut().find(|e| e.0 == key) {
            entry.3 = tick;
            return Arc::clone(&entry.1);
        }
        let mut held: usize = self.entries.iter().map(|e| e.2).sum();
        while held.saturating_add(bytes) > budget {
            let Some(oldest) = self.entries.iter().enumerate().min_by_key(|(_, e)| e.3).map(|(i, _)| i) else { break };
            held -= self.entries.swap_remove(oldest).2;
        }
        let slot = PrefilterSlot::default();
        self.entries.push((key, Arc::clone(&slot), bytes, tick));
        slot
    }

    fn forget(&mut self, slot: &PrefilterSlot) {
        self.entries.retain(|e| !Arc::ptr_eq(&e.1, slot));
    }
}

static PREFILTER_CACHE: Mutex<PrefilterCache> = Mutex::new(PrefilterCache { entries: Vec::new(), tick: 0 });

/// `len` transparent texels, or `None` when they cannot be allocated.
fn vec_filled(len: usize) -> Option<Vec<[f32; 4]>> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).ok()?;
    v.resize(len, [0.0; 4]);
    Some(v)
}

/// The box blur of the periodic `line` over `k` samples (`k` even), centred on each sample: the
/// `k + 1` samples from `i - k / 2` to `i + k / 2`, the two ends weighted ½, over `k`. Hands each
/// result to `put` in order.
fn box_line(line: &[[f32; 4]], k: usize, mut put: impl FnMut(usize, [f32; 4])) {
    let n = line.len();
    if n == 0 {
        return;
    }
    // Prefix sums in f64, so a long line does not drift.
    let mut prefix = Vec::with_capacity(n + 1);
    let mut acc = [0.0f64; 4];
    prefix.push(acc);
    for q in line {
        for c in 0..4 {
            acc[c] += f64::from(q[c]);
        }
        prefix.push(acc);
    }
    let total = acc;
    // Sum of samples a..b (b exclusive) of the infinitely repeated line.
    let upto = |i: i64| -> [f64; 4] {
        let (laps, rest) = (i.div_euclid(n as i64), i.rem_euclid(n as i64) as usize);
        let p = prefix[rest];
        std::array::from_fn(|c| laps as f64 * total[c] + p[c])
    };
    let r = (k / 2) as i64;
    let at = |i: i64| line[i.rem_euclid(n as i64) as usize];
    for i in 0..n as i64 {
        let (lo, hi) = (upto(i - r), upto(i + r + 1));
        let (a, b) = (at(i - r), at(i + r));
        let q = std::array::from_fn(|c| ((hi[c] - lo[c] - 0.5 * (f64::from(a[c]) + f64::from(b[c]))) / k as f64) as f32);
        put(i as usize, q);
    }
}

/// The smallest pattern scale a placement draws at (a fraction): keeps tile coordinates finite.
pub const MIN_PLACEMENT_SCALE: f64 = 1e-6;

/// Taps per axis for a placement whose inverse scale is `inv_scale`: one pixel covers
/// `inv_scale` tile pixels, so that many taps (capped) box-filter it. 1 at 100 % and above.
fn pixel_taps(inv_scale: f64) -> usize {
    let s = inv_scale as f32;
    if s.is_finite() && s > 1.0 { (s.ceil() as usize).min(MAX_TAPS) } else { 1 }
}

/// Offset in document pixels of tap `i` of `n`, centred on the pixel.
fn tap_offset(i: usize, n: usize) -> f64 {
    (i as f64 + 0.5) / n as f64 - 0.5
}

fn unpremultiply(acc: [f32; 4]) -> [f32; 4] {
    if acc[3] <= 0.0 {
        return [0.0; 4];
    }
    [acc[0] / acc[3], acc[1] / acc[3], acc[2] / acc[3], acc[3].min(1.0)]
}

/// Where a pattern sits: document point → tile coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    origin: (f64, f64),
    /// Inverse rotation (cos, sin) and inverse scale.
    cs: (f64, f64),
    inv_scale: f64,
    /// The tile axis a quarter-turned Pattern Fill reads backwards ([`Placement::fill`]).
    reversed: Option<TileAxis>,
}

/// An axis of a pattern tile: `U` along its width, `V` along its height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileAxis {
    U,
    V,
}

/// The tile axis a quarter-turned Pattern Fill reads one texel lower ([`lowered_axis`]) in a tile
/// of `w` x `h` texels, given the axis the turn reads backwards (#26332, measured on the reference
/// application). Only an axis of even length is affected: the reversed one when the other side is
/// even too, the forward one when the other side is odd. Every other tile is a plain rotation.
pub fn quarter_turn_lowered_axis(reversed: Option<TileAxis>, w: usize, h: usize) -> Option<TileAxis> {
    let reversed = reversed?;
    let (forward, reversed_len, forward_len) = match reversed {
        TileAxis::U => (TileAxis::V, w, h),
        TileAxis::V => (TileAxis::U, h, w),
    };
    match (reversed_len % 2 == 0, forward_len % 2 == 0) {
        (true, true) => Some(reversed),
        (false, true) => Some(forward),
        _ => None,
    }
}

/// Tile coordinate `t` on an axis of `n` texels that a quarter-turned Pattern Fill reads one texel
/// lower than the plain rotation does (#26332): every texel but the first reads its lower
/// neighbour, so a period shows the tile's first texel twice and never its last one.
#[inline]
fn lowered_axis(t: f64, n: usize) -> f64 {
    let texel = (t.floor() as i64).rem_euclid((n as i64).max(1));
    if texel > 0 { t - 1.0 } else { t }
}

impl Placement {
    /// `frame`: the layer's frame (used when `link`); `phase` in pixels; `scale` as a fraction;
    /// `angle` in degrees counter-clockwise.
    pub fn new(frame: Rect, link: bool, phase: (f32, f32), scale: f32, angle: f32) -> Placement {
        let anchor = if frame.is_empty() { (0.0, 0.0) } else { (f64::from(frame.x0), f64::from(frame.y0)) };
        Self::anchored(anchor, link, phase, scale, angle)
    }

    /// Pattern Fill placement (#25836). At 100%, unlinked and with no phase, a quarter turn
    /// rotates the pixel grid around the centre of its first pixel. The sampler still reads pixel
    /// centres, so move the origin by the difference between that centre and its rotated point.
    /// Such a turn reads one tile axis backwards (the width at 90 degrees, the height at -90), and
    /// by the tile's size one axis follows the measured [`quarter_turn_lowered_axis`] rule instead
    /// of the plain rotation (#26332).
    /// Other placements keep the existing transform, including all shape and effect patterns.
    pub fn fill(frame: Rect, link: bool, phase: (f32, f32), scale: f32, angle: f32) -> Placement {
        let mut place = Self::new(frame, link, phase, scale, angle);
        if !link && phase == (0.0, 0.0) && scale == 1.0 && angle.abs() == 90.0 {
            let sin = f64::from(angle.signum());
            place.origin = ((1.0 - sin) / 2.0, (1.0 + sin) / 2.0);
            place.cs = (0.0, sin);
            place.reversed = Some(if angle > 0.0 { TileAxis::U } else { TileAxis::V });
        }
        place
    }

    /// The tile axis this placement's quarter turn reads backwards, for GPU shaders together with
    /// [`quarter_turn_lowered_axis`]; `None` for every placement that is a plain transform.
    pub fn reversed(&self) -> Option<TileAxis> {
        self.reversed
    }

    /// Tile coordinates of the document point `(x, y)` in a tile of `w` x `h` texels:
    /// [`Placement::map`], then the quarter-turn rule on the axis it lowers.
    #[inline]
    fn tile_point(&self, x: f64, y: f64, w: usize, h: usize) -> (f64, f64) {
        let (u, v) = self.map(x, y);
        match quarter_turn_lowered_axis(self.reversed, w, h) {
            None => (u, v),
            Some(TileAxis::U) => (lowered_axis(u, w), v),
            Some(TileAxis::V) => (u, lowered_axis(v, h)),
        }
    }

    /// Like [`Placement::new`], with the linked origin given as a point. Layer effects anchor
    /// linked patterns at the layer's effects reference point (PSD `fxrp`): Photoshop's
    /// pattern overlays and pattern strokes match pixel-for-pixel tiled from there.
    pub fn anchored(anchor: (f64, f64), link: bool, phase: (f32, f32), scale: f32, angle: f32) -> Placement {
        let base = if link { anchor } else { (0.0, 0.0) };
        let origin = (base.0 + f64::from(phase.0), base.1 + f64::from(phase.1));
        let s = f64::from(scale);
        // Any positive scale draws: a preview at a reduced work scale takes a stored 2 % pattern
        // well below 0.1 %. Only 0, negatives and non-finite values fall back to 100 %.
        let inv_scale = if s.is_finite() && s > 0.0 { 1.0 / s.max(MIN_PLACEMENT_SCALE) } else { 1.0 };
        let a = f64::from(angle).to_radians();
        Placement { origin, cs: (a.cos(), a.sin()), inv_scale, reversed: None }
    }

    /// A Pattern Overlay's placement (#14961). Unlinked and unrotated at 100 % and above, it
    /// rounds the phase half away from zero to a whole pixel, and a
    /// magnified tile is read at each pixel's integer index rather than its centre (texel `i`
    /// lands on document offset `i × scale`), so at 150 % and 200 % the measured edges get one
    /// mixed pixel instead of two. At 100 % with a whole-pixel phase this is
    /// [`Placement::anchored`]. Linked, rotated and minified overlays keep that placement and its
    /// fractional phase.
    pub fn overlay(anchor: (f64, f64), link: bool, phase: (f32, f32), scale: f32, angle: f32) -> Placement {
        let mut place = Self::anchored(anchor, link, phase, scale, angle);
        if link || angle.rem_euclid(360.0) != 0.0 || place.inv_scale > 1.0 {
            return place;
        }
        place.origin = (place.origin.0.round(), place.origin.1.round());
        place.at_texel_index()
    }

    /// This placement reading a magnified tile at each pixel's integer index rather than its
    /// centre (see [`Placement::overlay`]); unchanged at 100 % and below.
    pub fn at_texel_index(mut self) -> Placement {
        if self.inv_scale < 1.0 {
            // The sampler reads the pixel centre `x + 0.5` and puts texel centres at `i + 0.5`;
            // reading index `x` at texel `i` instead moves the origin back by
            // (scale - 1) / 2 document pixels. Only the origin moves, so the GPU mirror reads
            // it through `parts` unchanged.
            // Bilinear interpolation spans one texel, or `scale` document pixels, so the number
            // of mixed output pixels depends on the scale and the edge's position on the grid.
            let shift = 0.5 * (1.0 / self.inv_scale - 1.0);
            self.origin = (self.origin.0 - shift, self.origin.1 - shift);
        }
        self
    }

    /// (origin, inverse rotation (cos, sin), inverse scale), for GPU shaders.
    pub fn parts(&self) -> ((f64, f64), (f64, f64), f64) {
        (self.origin, self.cs, self.inv_scale)
    }

    /// Tile coordinates of the document point `(x, y)`.
    #[inline]
    pub fn map(&self, x: f64, y: f64) -> (f64, f64) {
        let (dx, dy) = (x - self.origin.0, y - self.origin.1);
        // Undo a counter-clockwise rotation (y points down on screen).
        let (c, s) = self.cs;
        let (rx, ry) = (dx * c - dy * s, dx * s + dy * c);
        (rx * self.inv_scale, ry * self.inv_scale)
    }
}

/// Renders `tile` over `rect` (row-major straight RGBA).
pub fn render(tile: &Tile, place: &Placement, rect: Rect) -> Vec<[f32; 4]> {
    let mut out = Vec::with_capacity(rect.width() as usize * rect.height() as usize);
    render_into(tile, place, rect, &mut out);
    out
}

/// Render into caller-owned storage for fallible compositor allocations.
pub(crate) fn render_into(tile: &Tile, place: &Placement, rect: Rect, out: &mut Vec<[f32; 4]>) {
    let len = rect.width() as usize * rect.height() as usize;
    if out.len() != len {
        out.clear();
        out.resize(len, [0.0; 4]);
    }
    let mut i = 0;
    for y in rect.y0..rect.y1 {
        for x in rect.x0..rect.x1 {
            out[i] = tile.sample_area(place, f64::from(x) + 0.5, f64::from(y) + 0.5);
            i += 1;
        }
    }
}

#[cfg(test)]
#[path = "pattern_grayscale_tests.rs"]
mod grayscale_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::{PixelFormat, Surface};

    #[test]
    fn paintable_patterns_stream_when_full_rgba_exceeds_the_scratch_budget() {
        for sample in SampleType::ALL {
            let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
            for y in 0..5 {
                surface.fill_rect(Rect::new(0, y, 3, y + 1), &[y as f32 / 4., 0.25, 0.75, 0.5]);
            }
            let p = Pattern { id: "bands".into(), name: "bands".into(), width: 3, height: 5, source_mode: None, source_table: None, surface };
            let budget = 3 * 2 * 16;
            let mut oversized = Vec::new();
            assert!(pattern_rgba_rows_in(&p, ColorMode::Rgb, 0, p.height, &mut oversized, budget).is_none());
            assert!(oversized.is_empty());
            let mut streamed = Vec::new();
            let mut starts = Vec::new();
            pattern_rgba_bands(&p, ColorMode::Rgb, budget, |top, pixels| {
                starts.push(top);
                assert!(pixels.len() * 16 <= budget as usize);
                streamed.extend_from_slice(pixels);
                Some(())
            })
            .unwrap();
            assert_eq!(starts, [0, 2, 4]);
            assert_eq!(streamed, pattern_rgba(&p, ColorMode::Rgb));
            assert!(pattern_rgba_bands(&p, ColorMode::Rgb, 3 * 16 - 1, |_, _| panic!("a row must fit before consumption")).is_none());
            let mut calls = 0;
            assert!(
                pattern_rgba_bands(&p, ColorMode::Rgb, budget, |_, _| {
                    calls += 1;
                    None
                })
                .is_none()
            );
            assert_eq!(calls, 1);
        }
    }

    #[test]
    /// Reject dense paint expansion of a retained oversized pattern without materializing sparse source tiles.
    fn stored_900_megapixel_pattern_is_not_expanded_for_painting() {
        let pattern = Pattern {
            id: "large".into(),
            name: "large".into(),
            width: 30_000,
            height: 30_000,
            source_mode: None,
            source_table: None,
            surface: Surface::new(PixelFormat::RGBA8),
        };
        assert!(pattern_rgba(&pattern, ColorMode::Rgb).is_empty());
        let mut rows = Vec::new();
        assert!(pattern_rgba_rows(&pattern, ColorMode::Rgb, 0, pattern.height, &mut rows).is_none());
        assert!(rows.is_empty());
        assert!(pattern_rgba_bands(&pattern, ColorMode::Rgb, 1024, |_, _| panic!("unpaintable pattern must never expand")).is_none());
        assert_eq!(pattern.surface.tile_count(), 0);
    }

    fn checker() -> Pattern {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(0, 0, 4, 4), &[1.0, 0.0, 0.0, 1.0]);
        s.fill_rect(Rect::new(0, 0, 2, 2), &[0.0, 0.0, 1.0, 1.0]);
        s.fill_rect(Rect::new(2, 2, 4, 4), &[0.0, 0.0, 1.0, 1.0]);
        Pattern::new("checker", s, 4, 4)
    }

    #[test]
    fn patterns_past_the_budget_stop_converting_after_the_call_cap() {
        let patterns = [checker()];
        let one = patterns[0].working_bytes();
        let mut uncached = PreparedPatterns::new(&patterns, 0);
        uncached.over_budget.cap = 2 * one;
        // Each tile that asks converts again (nothing keeps the copy alive between requests).
        assert!(uncached.get(&patterns[0].id, "").is_some());
        assert!(uncached.get(&patterns[0].id, "").is_some());
        let direct = uncached.get(&patterns[0].id, "").unwrap();
        assert!(matches!(direct.texels, Texels::Direct(..)));
        let weak = Arc::downgrade(&direct);
        drop(direct);
        let direct = uncached.get(&patterns[0].id, "").unwrap();
        assert!(Arc::ptr_eq(&direct, &weak.upgrade().unwrap()));
        assert_eq!(uncached.over_budget.converted.load(Ordering::Relaxed), 2 * one);
        let full = Tile::new(&patterns[0]).unwrap();
        let placement = Placement::new(Rect::EMPTY, false, (0.3, 0.7), 0.045, 45.0);
        assert_eq!(direct.sample_area(&placement, 0.5, 0.5), full.sample_area(&placement, 0.5, 0.5));
        for i in -8..8 {
            assert_eq!(direct.sample(i as f64, 0.5), full.sample(i as f64, 0.5));
        }
    }

    #[test]
    fn identity_placement_tiles_exactly() {
        let patterns = [checker()];
        let prepared = PreparedPatterns::new(&patterns, PREPARED_PATTERN_BYTES);
        let t = prepared.get(&patterns[0].id, "").unwrap();
        let again = prepared.get(&patterns[0].id, "").unwrap();
        assert!(Arc::ptr_eq(&t, &again));
        let uncached = PreparedPatterns::new(&patterns, 0);
        let fallback = uncached.get(&patterns[0].id, "").unwrap();
        let p = Placement::new(Rect::new(0, 0, 10, 10), false, (0.0, 0.0), 1.0, 0.0);
        let px = render(&t, &p, Rect::new(-4, 0, 8, 1));
        assert_eq!(px, render(&fallback, &p, Rect::new(-4, 0, 8, 1)));
        assert_eq!(px[0], [0.0, 0.0, 1.0, 1.0]); // x = -4 wraps to 0
        assert_eq!(px[6], [1.0, 0.0, 0.0, 1.0]); // x = 2
        assert_eq!(px[8], [0.0, 0.0, 1.0, 1.0]); // x = 4
    }

    #[test]
    fn patterns_too_large_to_paint_are_skipped_without_allocating() {
        // Only the size is declared (no tiles): a hostile file can claim any size.
        let p = Pattern {
            id: "big".into(),
            name: "Big".into(),
            width: 9000,
            height: 8000,
            source_mode: None,
            source_table: None,
            surface: Surface::new(PixelFormat::RGBA8),
        };
        assert!(!p.is_paintable());
        assert!(Tile::new(&p).is_none());
        assert!(pattern_rgba(&p, ColorMode::Rgb).is_empty());
        let list = [p];
        assert!(PreparedPatterns::new(&list, 0).get("big", "").is_none());
    }

    /// Review of #8902: what `Pattern::is_paintable` admits, the compositor expands. A pattern that
    /// fits is expanded as before; a large one is held at its own depth, so Define Pattern's
    /// 8000 x 8000 fits at 8 bits. (Only the size is declared: the patterns themselves are empty.)
    #[test]
    fn the_most_paintable_pixels_still_expand() {
        let sparse = |name: &str, (width, height): (u32, u32), format: PixelFormat| Pattern {
            id: name.into(),
            name: name.into(),
            width,
            height,
            source_mode: None,
            source_table: None,
            surface: Surface::new(format),
        };
        let float = PixelFormat::new(ColorMode::Rgb, SampleType::F32, true);
        let list = [
            sparse("max8", (8000, 8000), PixelFormat::RGBA8),
            sparse("max16", (5792, 5792), PixelFormat::RGBA16),
            sparse("max32", (4096, 4096), float),
            sparse("over8", (9000, 8000), PixelFormat::RGBA8),
            sparse("over16", (8000, 8000), PixelFormat::RGBA16),
            sparse("over32", (4097, 4096), float),
        ];
        assert_eq!(list.each_ref().map(|p| p.is_paintable()), [true, true, true, false, false, false]);
        let prepared = PreparedPatterns::new(&list, PREPARED_PATTERN_BYTES);
        let held = |name: &str| prepared.get(name, "").map(|t| (matches!(t.texels, Texels::Rgba8(_)), matches!(t.texels, Texels::Rgba16(_))));
        assert_eq!(held("max8"), Some((true, false)), "an 8-bit 8000 x 8000 pattern expands to 4 bytes a pixel");
        assert_eq!(held("max16"), Some((false, true)), "a 16-bit one to 8");
        for name in ["over8", "over16", "over32"] {
            assert!(prepared.get(name, "").is_none(), "{name} is skipped, not allocated");
        }
        assert!(PreparedPatterns::new(&list, 0).get("max8", "").is_some(), "uncached too, at the cap");
    }

    /// A render that paints with two large patterns (a pattern fill and a pattern overlay, say)
    /// converts each once, not once per output tile: both stay in the call's budget. A third that
    /// does not fit is converted when asked for (correct, just not kept).
    #[test]
    fn two_large_patterns_are_each_converted_once_per_call() {
        let sparse = |name: &str| Pattern {
            id: name.into(),
            name: name.into(),
            width: 5000,
            height: 5000,
            source_mode: None,
            source_table: None,
            surface: Surface::new(PixelFormat::RGBA8),
        };
        let list = [sparse("a"), sparse("b"), sparse("c")];
        assert!(list.iter().all(|p| p.working_bytes() == 100_000_000));
        let prepared = PreparedPatterns::new(&list, 250_000_000);
        let same = |name: &str| {
            let (first, second) = (prepared.get(name, "").unwrap(), prepared.get(name, "").unwrap());
            Arc::ptr_eq(&first, &second)
        };
        assert!(same("a"), "the first is kept");
        assert!(same("b"), "and the second");
        // A third past the budget is converted under one lock and shared while a worker holds it,
        // so concurrent tiles use one copy; it is converted again once nobody holds it.
        assert!(same("c"), "shared while in use");
        let held = prepared.get("c", "").unwrap();
        let other = prepared.get("c", "").unwrap();
        assert!(Arc::ptr_eq(&held, &other), "two workers at once get one copy");
        drop((held, other));
        assert!(prepared.get("c", "").is_some(), "and it converts again after");
        // The real budget holds two of the largest paintable ones.
        assert!(2 * photocraft_doc::pattern::MAX_WORKING_BYTES <= PREPARED_PATTERN_BYTES as u64);
    }

    /// A large pattern's compact copy samples exactly as the expanded one: every 8-bit and 16-bit
    /// value survives the round trip through `f32`, and a tap reads the same premultiplied numbers.
    #[test]
    fn the_compact_copies_read_the_same_as_the_expanded_one() {
        for v in 0..=255u8 {
            assert_eq!(((f32::from(v) / 255.0) * 255.0 + 0.5) as u8, v);
            assert_eq!(UNIT8[usize::from(v)], f32::from(v) / 255.0);
        }
        for v in 0..=u16::MAX {
            assert_eq!(((f32::from(v) / 65535.0) * 65535.0 + 0.5) as u16, v);
        }
        for (format, grid) in [(PixelFormat::RGBA8, 255.0f32), (PixelFormat::RGBA16, 65535.0)] {
            let mut s = Surface::new(format);
            for y in 0..16i32 {
                for x in 0..16i32 {
                    let level = |v: i32| (v as f32 / 255.0 * grid).round() / grid;
                    s.fill_rect(Rect::new(x, y, x + 1, y + 1), &[level(x * 17), level(y * 17), level((x + y) * 8), level(255 - x * 13 - y * 3)]);
                }
            }
            let p = Pattern::new("ramp", s, 16, 16);
            let (expanded, compact) = (Tile::build(&p, ColorMode::Rgb, false).unwrap(), Tile::build(&p, ColorMode::Rgb, true).unwrap());
            assert!(matches!(expanded.texels, Texels::Premultiplied(_)));
            assert!(matches!((&compact.texels, grid as u32), (Texels::Rgba8(_), 255) | (Texels::Rgba16(_), 65535)));
            for y in 0..16 {
                for x in 0..16 {
                    assert_eq!(compact.at(x, y), expanded.at(x, y), "{grid} ({x}, {y})");
                }
            }
            // And rendered, scaled, rotated and shifted across the wrap.
            let place = Placement::new(Rect::new(3, 5, 40, 40), true, (2.0, 1.0), 0.6, 20.0);
            assert_eq!(render(&compact, &place, Rect::new(-9, -7, 30, 25)), render(&expanded, &place, Rect::new(-9, -7, 30, 25)));
        }
    }

    /// Memory for the rows is asked for, not assumed: a pattern whose rows cannot be had (here a
    /// declared size past what any allocation could be) gives `None`, never an aborted allocation.
    #[test]
    fn rows_that_cannot_be_allocated_give_none() {
        let huge = Pattern {
            id: "huge".into(),
            name: "huge".into(),
            width: u32::MAX,
            height: u32::MAX,
            source_mode: None,
            source_table: None,
            surface: Surface::new(PixelFormat::RGBA8),
        };
        let mut out = Vec::new();
        assert!(pattern_rgba_rows(&huge, ColorMode::Rgb, 0, u32::MAX, &mut out).is_none());
        assert!(quantized_rgba(&huge, ColorMode::Rgb, |v| v as u8).is_none());
        assert!(pattern_rgba(&huge, ColorMode::Rgb).is_empty());
        assert!(Tile::new(&huge).is_none());
        let small = Pattern {
            id: "small".into(),
            name: "small".into(),
            width: 3,
            height: 2,
            source_mode: None,
            source_table: None,
            surface: Surface::new(PixelFormat::RGBA8),
        };
        assert_eq!(pattern_rgba_rows(&small, ColorMode::Rgb, 0, 2, &mut out), Some(()));
        assert_eq!(out.len(), 6);
    }

    #[test]
    fn link_phase_scale_and_angle_move_the_origin() {
        let t = Tile::new(&checker()).unwrap();
        let linked = Placement::new(Rect::new(2, 0, 10, 10), true, (0.0, 0.0), 1.0, 0.0);
        assert_eq!(render(&t, &linked, Rect::new(2, 0, 3, 1))[0], [0.0, 0.0, 1.0, 1.0]);
        let phased = Placement::new(Rect::EMPTY, false, (2.0, 0.0), 1.0, 0.0);
        assert_eq!(render(&t, &phased, Rect::new(2, 0, 3, 1))[0], [0.0, 0.0, 1.0, 1.0]);
        let scaled = Placement::new(Rect::EMPTY, false, (0.0, 0.0), 2.0, 0.0);
        let row = render(&t, &scaled, Rect::new(0, 1, 8, 2));
        assert_eq!(row[2], [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(row[6], [1.0, 0.0, 0.0, 1.0]);
        // 90°: x and y swap roles.
        let rot = Placement::new(Rect::EMPTY, false, (0.0, 0.0), 1.0, 90.0);
        let (u, v) = rot.map(1.0, 3.0);
        assert!((u - -3.0).abs() < 1e-9 && (v - 1.0).abs() < 1e-9, "{u},{v}");
    }

    /// A small edit or the next background block renders again with a new set of tiles made from
    /// the same pattern: they share the blurred copy instead of blurring the pattern again, and
    /// an edited pattern does not.
    #[test]
    fn blurred_copies_are_shared_across_rendering_calls() {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(0, 0, 8, 8), &[1.0, 1.0, 1.0, 1.0]);
        let mut p = Pattern::new("dots", s, 8, 8);
        let (first, second) = (Tile::new(&p).unwrap(), Tile::new(&p).unwrap());
        let (a, b) = (first.minified(40.0).unwrap(), second.minified(40.0).unwrap());
        assert!(Arc::ptr_eq(&a, &b));
        assert!(!Arc::ptr_eq(&a, &first.minified(400.0).unwrap()), "another blur width is another copy");
        p.surface.fill_rect(Rect::new(0, 0, 4, 8), &[0.0, 0.0, 0.0, 1.0]);
        let edited = Tile::new(&p).unwrap().minified(40.0).unwrap();
        assert!(!Arc::ptr_eq(&a, &edited));
    }

    #[test]
    fn blurred_copies_of_a_cmyk_pattern_are_kept_per_profile() {
        let mut surface = Surface::new(PixelFormat::new(ColorMode::Cmyk, SampleType::U8, false));
        surface.fill_rect(Rect::new(0, 0, 8, 8), &[1.0, 0.5, 0.0, 0.0]);
        let p = Pattern::new("inks", surface, 8, 8);
        let icc = Arc::new(craft_cms::Builtin::CoatedFogra39.profile().to_bytes().to_vec());
        let space = photocraft_color::convert::CmykSpace::for_profile(Some(&icc));
        let built_in = Tile::new(&p).unwrap().minified(40.0).unwrap();
        let tagged = photocraft_color::convert::with_cmyk_space(space.as_ref(), || Tile::new(&p).unwrap()).minified(40.0).unwrap();
        assert!(!Arc::ptr_eq(&built_in, &tagged));
    }

    #[test]
    fn the_blurred_copy_cache_drops_the_least_recently_used_over_budget() {
        let key = |generation| PrefilterKey { generation, space: PatternSpace::Mode(ColorMode::Rgb), cmyk: None, w: 4, h: 4, level: 0 };
        let mut cache = PrefilterCache::default();
        let first = cache.slot(key(1), 100, 250);
        cache.slot(key(2), 100, 250);
        assert!(Arc::ptr_eq(&first, &cache.slot(key(1), 100, 250)), "a kept copy is found again");
        cache.slot(key(3), 100, 250);
        assert!(Arc::ptr_eq(&first, &cache.slot(key(1), 100, 250)), "the recently used copy stays");
        let kept: Vec<u64> = cache.entries.iter().map(|e| e.0.generation).collect();
        assert!(!kept.contains(&2) && kept.len() == 2, "{kept:?}");
    }

    #[test]
    fn minified_pattern_is_filtered_not_aliased() {
        // 1-px dark / light stripes (mean 0.5), shown at 25 %: every pixel covers 4 tile pixels.
        // The 0.125 px phase puts each pixel centre on a light tile pixel's centre, so a single
        // bilinear tap would return pure white.
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(0, 0, 8, 8), &[1.0, 1.0, 1.0, 1.0]);
        for x in (0..8).step_by(2) {
            s.fill_rect(Rect::new(x, 0, x + 1, 8), &[0.0, 0.0, 0.0, 1.0]);
        }
        let t = Tile::new(&Pattern::new("stripes", s, 8, 8)).unwrap();
        let place = Placement::new(Rect::EMPTY, false, (0.125, 0.0), 0.25, 0.0);
        let (u, _) = place.map(0.5, 0.5);
        assert_eq!(t.sample(u, 0.5)[0], 1.0, "the single tap lands on a light stripe");
        for p in render(&t, &place, Rect::new(0, 0, 8, 1)) {
            assert!((p[0] - 0.5).abs() < 0.05, "{p:?}");
        }
        // 100 % stays exact.
        let one = Placement::new(Rect::EMPTY, false, (0.0, 0.0), 1.0, 0.0);
        let row = render(&t, &one, Rect::new(0, 0, 2, 1));
        assert_eq!((row[0][0], row[1][0]), (0.0, 1.0));
    }

    /// #11304: fine diagonal lines shown below 1 / MAX_TAPS. Each pixel's footprint covers
    /// several whole periods of the lines, so every pixel is their mean (3 of 4 tile pixels
    /// light); eight taps a row spaced further apart than a tile pixel used to land on the lines
    /// in some pixels and between them in others, a moiré wave over the whole overlay.
    #[test]
    fn patterns_below_the_tap_cap_average_their_whole_footprint() {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(0, 0, 16, 16), &[1.0, 1.0, 1.0, 1.0]);
        for y in 0..16 {
            for x in 0..16 {
                if (x + y) % 4 == 0 {
                    s.fill_rect(Rect::new(x, y, x + 1, y + 1), &[0.0, 0.0, 0.0, 1.0]);
                }
            }
        }
        let patterns = [Pattern::new("diagonals", s, 16, 16)];
        let t = Tile::new(&patterns[0]).unwrap();
        let mut uncached = PreparedPatterns::new(&patterns, 0);
        uncached.over_budget.cap = 0;
        let direct = uncached.get(&patterns[0].id, "").unwrap();
        assert!(matches!(direct.texels, Texels::Direct(..)));
        for scale in [0.045, 0.011] {
            for angle in [0.0, 15.0, 45.0] {
                let place = Placement::new(Rect::EMPTY, false, (0.3, 0.7), scale, angle);
                let px = render(&t, &place, Rect::new(0, 0, 64, 64));
                for x in 0..8 {
                    let p = direct.sample_area(&place, x as f64 + 0.5, 0.5);
                    assert!((p[0] - 0.75).abs() < 0.05, "direct tile at {scale}, {angle} degrees");
                }
                let worst = px.iter().map(|p| (p[0] - 0.75).abs()).fold(0.0f32, f32::max);
                assert!(worst < 0.05, "{scale} at {angle} degrees strays {worst} from the lines' mean");
                assert!(px.iter().all(|p| p[3] == 1.0), "an opaque pattern stays opaque");
            }
        }
    }

    /// Review of #9256: a preview at 4 % work scale draws a stored 2 % pattern at 0.08 %, which
    /// used to fall back to 100 % and show the stripes full size.
    #[test]
    fn placement_keeps_scales_below_a_tenth_of_a_percent() {
        let place = Placement::new(Rect::EMPTY, false, (0.0, 0.0), 0.0008, 0.0);
        let (u, v) = place.map(1.0, 2.0);
        assert!((u - 1250.0).abs() < 1e-3 && (v - 2500.0).abs() < 1e-3, "{u},{v}");
        // 1-px dark / light stripes: at 100 % the pixels alternate 0 / 1; at 0.08 % each pixel
        // covers 1250 of them, so every pixel is their mean.
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(0, 0, 8, 8), &[1.0, 1.0, 1.0, 1.0]);
        for x in (0..8).step_by(2) {
            s.fill_rect(Rect::new(x, 0, x + 1, 8), &[0.0, 0.0, 0.0, 1.0]);
        }
        let t = Tile::new(&Pattern::new("stripes", s, 8, 8)).unwrap();
        for p in render(&t, &place, Rect::new(0, 0, 8, 1)) {
            assert!((p[0] - 0.5).abs() < 0.1, "{p:?}");
        }
        // 0, negative and non-finite scales still draw at 100 %.
        for bad in [0.0, -0.5, f32::NAN, f32::INFINITY] {
            let p = Placement::new(Rect::EMPTY, false, (0.0, 0.0), bad, 0.0);
            assert_eq!(p.map(3.0, 0.0).0, 3.0, "{bad}");
        }
    }

    #[test]
    fn sampling_at_hostile_phases_does_not_overflow() {
        let patterns = [checker()];
        let prepared = PreparedPatterns::new(&patterns, PREPARED_PATTERN_BYTES);
        let t = prepared.get(&patterns[0].id, "").unwrap();
        for u in [1.0e30, -1.0e30, f64::INFINITY, f64::NAN] {
            let _ = t.sample(u, u);
        }
    }
}
