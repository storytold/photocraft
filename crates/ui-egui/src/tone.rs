//! Histograms for the tone editors (Levels, Curves, Threshold) and the Histogram panel.
//!
//! The adjustment editors themselves live in `adjust_editors` and the panel in `histogram_panel`;
//! this module computes and caches the histograms they draw, in the channels of the adjustment's
//! space (RGB, CMYK ink brightness, Lab). The Histogram panel and the Threshold dialog's
//! layer histogram follow the selection. Levels and Curves show the whole input.

use std::sync::Arc;
use std::sync::mpsc::TryRecvError;

use photocraft_doc::adjust::ToneSpace;
use photocraft_doc::{BlendMode, DocId, Document, Layer, LayerContent, LayerId};

use crate::PhotocraftApp;

static EMPTY: [u32; 256] = [0; 256];

/// 256-bin histograms: the composite then one per channel of the space (RGB: the channel mean, R, G, B;
/// CMYK: composite, C, M, Y, K as channel brightness; Lab: L, a, b). Native partial selections
/// ([`HistSource::Colors`]) always use combined, then native components, including Lab.
/// `tag` identifies what they were computed from (see [`HistSource`]).
#[derive(Clone, Debug)]
pub struct Histograms {
    pub tag: u64,
    pub ch: Vec<[u32; 256]>,
    /// Luminosity of the composite (0.30 R + 0.59 G + 0.11 B), whatever the space;
    /// empty for a gray plane's.
    pub lum: [u32; 256],
    /// Photoshop's histogram cache level of a composite histogram: 1 when every document pixel
    /// was counted, `n` when a proxy 2^(n-1) times smaller stood in; 0 for a gray plane's.
    pub level: u32,
    /// Every pixel the count kept — with a selection, those the mask covers ≥ ½ — regardless of
    /// transparency, at the counted resolution (exact at level 1). This is what the panel's
    /// Pixels statistic reports; the bins hold only the visible pixels.
    pub pixel_count: u64,
}

impl Default for Histograms {
    fn default() -> Self {
        Self { tag: 0, ch: Vec::new(), lum: [0; 256], level: 0, pixel_count: 0 }
    }
}

impl std::ops::Index<usize> for Histograms {
    type Output = [u32; 256];
    fn index(&self, i: usize) -> &[u32; 256] {
        self.ch.get(i).unwrap_or(&EMPTY)
    }
}

/// What a tone editor's histogram shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistSource {
    /// The image below an adjustment layer (what the adjustment receives).
    BelowLayer(LayerId),
    /// Native histograms of a partial colour selection, combined then individual.
    Colors { layer: LayerId, colors: photocraft_engine::color_channels::ColorChannels },
    /// One layer on its own (the target of a destructive Image › Adjustments command).
    Layer(LayerId),
    /// The gray plane a Curves target edits: a layer mask, a saved channel or the Quick Mask.
    /// The dialog shows this plane's own levels, not the colour layers beneath (#5335).
    Channel { layer: LayerId, surface: photocraft_engine::channel_cmds::GraySurface },
    /// A layer and everything beneath it, the layers above hidden (the Histogram panel's
    /// Adjustment Composite: what an adjustment layer outputs).
    UpTo(LayerId),
}

impl HistSource {
    /// The layer the source is about.
    fn layer(self) -> LayerId {
        match self {
            Self::BelowLayer(l) | Self::Layer(l) | Self::UpTo(l) => l,
            Self::Channel { layer, .. } | Self::Colors { layer, .. } => layer,
        }
    }
}

/// Whether a composite histogram counts the whole input or only the selected pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistScope {
    /// The whole input, unmasked by any selection (Levels and Curves).
    WholeInput,
    /// Only selected pixels, partial coverage counting from ½ up, or the whole input without a selection.
    Selection,
}

/// The whole composited image (the Histogram panel's Entire Image).
pub const IMAGE: HistSource = HistSource::BelowLayer(LayerId(u64::MAX));

/// The highest histogram cache level: a proxy 2^7 = 128 times smaller.
pub const MAX_CACHE_LEVEL: u32 = 8;

pub(crate) fn tag(source: HistSource, space: ToneSpace, scope: HistScope, sel: u64) -> u64 {
    let (k, id) = match source {
        HistSource::BelowLayer(l) => (1u64, l.0),
        HistSource::Colors { layer, colors } => (8, layer.0 ^ colors.indices().fold(0u64, |m, k| m | (1u64 << k))),
        HistSource::Layer(l) => (2, l.0),
        HistSource::Channel { layer, surface } => match surface {
            photocraft_engine::channel_cmds::GraySurface::LayerMask => (3, layer.0),
            photocraft_engine::channel_cmds::GraySurface::Alpha(i) => (4, i as u64),
            photocraft_engine::channel_cmds::GraySurface::QuickMask => (5, layer.0),
            photocraft_engine::channel_cmds::GraySurface::FilterMask => (6, layer.0),
        },
        HistSource::UpTo(l) => (7, l.0),
    };
    let s = match space {
        ToneSpace::Rgb => 0u64,
        ToneSpace::Cmyk => 1,
        ToneSpace::Lab => 2,
    };
    let m = match scope {
        HistScope::WholeInput => 0u64,
        HistScope::Selection => 1,
    };
    id.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (k << 60) ^ (s << 56) ^ (m << 52) ^ sel.rotate_left(31)
}

/// Cache identity of the current selection: the mask's default (what tile-less pixels read as),
/// its bounds, and which tiles it is built from. A clone shares its tiles, so an untouched
/// selection keeps its key across edits (the #125 fast path stays); any command that writes a
/// new mask replaces at least the tiles it touched, or the default (e.g. `select.inverse`'s
/// `prune` leaves a tile-less mask), which changes the key. 0 when nothing is selected.
///
/// Tile identities are pointers, and an allocator can hand a freed tile's address to a new tile
/// (ABA), so two different selections can in principle hash alike. A stale hit needs that
/// collision inside the view-only span the caches promote across — where an identical
/// re-selection re-reads the same pixels anyway, and a different mask must still match the
/// bounds, default and tile set — and selection commands build the new mask before dropping the
/// old one (no free-then-allocate within one command); the default and bounds in the key keep
/// the pointer-less masks (all vs. none) apart regardless.
pub(crate) fn selection_key(doc: &Document) -> u64 {
    use std::hash::{Hash, Hasher};
    let Some(m) = doc.selection.as_ref() else { return 0 };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    1u8.hash(&mut h);
    m.default_bytes().hash(&mut h);
    let b = m.tile_bounds();
    (b.x0, b.y0, b.x1, b.y1).hash(&mut h);
    for (c, t) in m.tiles() {
        (c.tx, c.ty).hash(&mut h);
        std::ptr::hash(Arc::as_ptr(t), &mut h);
    }
    h.finish()
}

/// Shows only the branch of the layer tree holding `id`. Returns whether `id` is in `layers`.
fn isolate(layers: &mut [Layer], id: LayerId) -> bool {
    let mut found = false;
    for l in layers.iter_mut() {
        let here = l.id == id || l.children_mut().is_some_and(|c| isolate(c, id));
        l.visible = here;
        found |= here;
    }
    found
}

/// Hides every layer composited above `id` (later siblings, and the later siblings of each group
/// holding it). Returns whether `id` is in `layers`.
fn hide_above(layers: &mut [Layer], id: LayerId) -> bool {
    let mut found = false;
    for l in layers.iter_mut() {
        if found {
            l.visible = false;
        } else if l.id == id || l.children_mut().is_some_and(|c| hide_above(c, id)) {
            found = true;
        }
    }
    found
}

/// Histograms of `doc` as seen by `source`, in the channels of `space`, at whatever cache level
/// the document's size calls for (up to [`MAX_CACHE_LEVEL`]). [`HistScope`] controls whether
/// composite counts follow the pixel selection.
pub fn compute_histograms(doc: &Document, source: HistSource, space: ToneSpace, scope: HistScope) -> Histograms {
    compute_histograms_at(doc, source, space, scope, MAX_CACHE_LEVEL)
}

/// [`compute_histograms`] at cache level `max_level` or below (Preferences › Performance › Cache
/// Levels; 1 counts every pixel, the Histogram panel's Uncached Refresh).
pub fn compute_histograms_at(doc: &Document, source: HistSource, space: ToneSpace, scope: HistScope, max_level: u32) -> Histograms {
    let (mut level, mut pixels) = (0, 0u64);
    let mut lum = [0u32; 256];
    let mut h = vec![
        [0u32; 256];
        match space {
            ToneSpace::Rgb => 4,
            ToneSpace::Cmyk => 5,
            ToneSpace::Lab => 3,
        }
    ];
    match source {
        HistSource::Colors { layer, colors } => {
            h = vec![[0; 256]; 1 + doc.pixel_format().mode.color_channels()];
            if let Some(surface) = doc.layer(layer).and_then(Layer::surface) {
                for k in colors.indices() {
                    {
                        let bins = component_bins(surface, doc.bounds(), k);
                        if let Some(channel) = h.get_mut(k + 1) {
                            *channel = bins;
                        }
                        if let Some(combined) = h.first_mut() {
                            for (a, b) in combined.iter_mut().zip(bins) {
                                *a = a.saturating_add(b);
                            }
                        }
                    }
                }
            }
        }
        // The gray plane itself: its levels are what the curve edits, whatever the document's
        // colour mode (#5335). A selection does not mask a plane the dialog edits directly.
        HistSource::Channel { layer, surface } => {
            if let Some(s) = channel_surface(doc, layer, surface)
                && let Some(bin) = h.first_mut()
            {
                *bin = gray_bins(s, doc.bounds());
            } else if surface == photocraft_engine::channel_cmds::GraySurface::FilterMask
                && doc.layer(layer).is_some_and(|l| matches!(&l.content, LayerContent::Smart(sm) if !sm.smart_filters.is_empty()))
                && let Some(white) = h.first_mut().and_then(|bin| bin.get_mut(255))
            {
                // An uncreated filter mask is Reveal All. Count its samples without scanning pixels.
                let area = doc.bounds();
                let step = gray_sample_step(area);
                let count = u64::from(area.width().div_ceil(step)) * u64::from(area.height().div_ceil(step));
                *white = count.min(u64::from(u32::MAX)) as u32;
            }
        }
        HistSource::BelowLayer(_) | HistSource::Layer(_) | HistSource::UpTo(_) => {
            // Luminosity rides along as one more histogram after the space's channels.
            h.push([0; 256]);
            let Some(counted) = composite_bins(doc, source, space, scope, max_level, &mut h, &mut pixels) else {
                return Histograms::default();
            };
            level = counted;
            if let Some(l) = h.pop() {
                lum = l;
            }
        }
    }
    let sel_tag = if scope == HistScope::Selection { selection_key(doc) } else { 0 };
    Histograms { tag: tag(source, space, scope, sel_tag), ch: h, lum, level, pixel_count: pixels }
}

/// The largest document counted pixel by pixel at the automatic cache level. The web build counts
/// on the UI thread (it has no worker threads), so it reduces documents a quarter that size.
fn exact_limit() -> u64 {
    if cfg!(target_arch = "wasm32") { photocraft_compose::PROXY_THUMBNAIL_PIXELS / 4 } else { photocraft_compose::PROXY_THUMBNAIL_PIXELS }
}

/// The cache level a histogram of `doc` is counted at: 1 (every pixel) up to the size a proxy
/// would stand in for, else the level whose 2^(n-1) reduction leaves about 768 pixels on the
/// longest side, at most `max_level` (clamped to 1..=[`MAX_CACHE_LEVEL`]). A selection-masked
/// count never uses one (see [`composite_bins`]), so it stays at level 1.
pub fn cache_level(doc: &Document, max_level: u32) -> u32 {
    let longest = doc.size.width.max(doc.size.height);
    let k = longest / 768;
    let auto = if k >= 2 && doc.size.area() > exact_limit() && photocraft_compose::proxy::proxy_faithful(doc) { k.next_power_of_two().ilog2() + 1 } else { 1 };
    auto.min(max_level.clamp(1, MAX_CACHE_LEVEL))
}

/// How many times smaller the proxy counted at `level` (> 1) is: about 768 pixels on the longest
/// side (as at the automatic level), or 2^(level-1) when Cache Levels caps the level below that.
fn proxy_factor(doc: &Document, level: u32) -> u32 {
    let k = doc.size.width.max(doc.size.height) / 768;
    k.min(1 << (level.clamp(1, MAX_CACHE_LEVEL) - 1)).max(1)
}

/// Bins of the composited image below (`BelowLayer`), up to (`UpTo`) or of one layer alone
/// (`Layer`), in `space`, then luminosity in the last of `h`, counting the whole input or only
/// the selected pixels per `scope`; `pixels` counts every pixel the count kept, transparent ones
/// included. Returns the cache level counted (see [`cache_level`]): 1 when every document pixel
/// was counted, higher when a downsampled proxy stood in (like Photoshop's histogram cache
/// levels). A masked count samples the mask in document space and stays exact (level 1).
///
/// The pixels are counted as they are, never blended: an area-averaged thumbnail invented greys
/// that aren't in the image wherever an edge fell inside one of its cells (#6538). Documents up to
/// [`photocraft_compose::PROXY_THUMBNAIL_PIXELS`] (and those a proxy can't reduce faithfully) are
/// composited in bands and counted exactly, which costs what the thumbnail did (it reduced the
/// same full composite). Larger ones count a nearest-neighbour proxy composite of about the old
/// thumbnail's work: it only holds values the layers have.
fn composite_bins(
    doc: &Document,
    source: HistSource,
    space: ToneSpace,
    scope: HistScope,
    max_level: u32,
    h: &mut [[u32; 256]],
    pixels: &mut u64,
) -> Option<u32> {
    let mut d = doc.clone();
    match source {
        HistSource::BelowLayer(hide) => {
            if let Some(l) = d.layer_mut(hide) {
                l.visible = false;
            }
        }
        HistSource::Layer(id) => {
            isolate(&mut d.layers, id);
        }
        HistSource::UpTo(id) => {
            hide_above(&mut d.layers, id);
        }
        HistSource::Channel { .. } | HistSource::Colors { .. } => {}
    }
    // An adjustment layer's masks limit what the adjustment touches, so only the pixels they reveal
    // are counted: any effective value that visibly blends the adjustment in ([`reveals`]), since
    // the compositor applies it wherever the mask is not (practically) black. They are read the
    // way the compositor reads them: a feather blurs across the canvas, so a feathered layer reads
    // the compositor's (cached) canvas-wide combined mask; otherwise each band takes the pixel
    // mask (with density) times the vector mask rendered for that band.
    let below = match source {
        HistSource::BelowLayer(id) => doc.layer(id),
        _ => None,
    };
    let sel = match scope {
        HistScope::WholeInput => None,
        HistScope::Selection => d.selection.clone(),
    };
    // A proxy can stand in only when there is no selection mask to sample.
    let level = if sel.is_some() { 1 } else { cache_level(&d, max_level) };
    let k = if level > 1 { proxy_factor(&d, level) } else { 1 };
    let d = if k > 1 { photocraft_compose::proxy::proxy_document(&d, k) } else { d };
    // A selection whose default reads as unselected (marquee/lasso masks) can only pass the
    // ≥ ½ threshold inside its content bounds, so composite just that region: a fraction of
    // the canvas for a small selection. An inverted selection (default selected) still scans
    // the whole canvas; an empty selection counts nothing.
    let region = match &sel {
        Some(m) if m.default_pixel().iter().all(|&v| v < 0.5) => m.content_bounds().intersect(&d.bounds()),
        _ => d.bounds(),
    };
    if region.is_empty() {
        return Some(level);
    }
    // On the proxy every mask is reduced the way its pixels are, so band and mask agree: the
    // combined and pixel masks with the proxy's own nearest-neighbour sampling, and the vector
    // mask (which the proxy leaves as it is) read at exactly the document pixels the proxy sampled.
    // A pixel mask that reveals everything is skipped, unless an enabled vector mask multiplies it.
    let combined = below.filter(|l| photocraft_compose::masks::has_feather(l)).and_then(|l| photocraft_compose::masks::combined_mask(l, doc.bounds()));
    // The cached feathered mask is outside the document. Check it before a proxy can
    // copy unreadable tiles as ordinary zeros, even if the failure predates this count.
    if let Some(mask) = &combined {
        mask.scratch_health().ok()?;
    }
    let combined = combined.map(|s| if k > 1 { photocraft_compose::proxy::downsample(&s, k) } else { s });
    let min = reveal_min(doc.depth);
    let dissolve = below.filter(|l| l.blend == BlendMode::Dissolve).map(|l| l.opacity * l.fill_opacity);
    let boundary = below
        .filter(|_| matches!(doc.pixel_format().mode, photocraft_doc::ColorMode::Rgb | photocraft_doc::ColorMode::Grayscale | photocraft_doc::ColorMode::Cmyk))
        .and_then(|l| photocraft_compose::adjustment_quantum(doc.depth).map(|q| (l.blend, q)));
    let pixel = match (source, &combined) {
        (HistSource::BelowLayer(id), None) => d
            .layer(id)
            .and_then(|l| l.mask.as_ref())
            .filter(|m| m.enabled && (dissolve.is_some() || !reveals_all(m, min) || below.and_then(|l| l.vector_mask.as_ref()).is_some_and(|v| v.enabled))),
        _ => None,
    };
    let vector = match &combined {
        None => below.and_then(|l| l.vector_mask.as_ref()).filter(|v| v.enabled).map(photocraft_vector::CompiledVectorMask::new),
        Some(_) => None,
    };
    let mut revealed = Vec::new();
    let _ = photocraft_compose::render_bands(&d, region, 0, |band| -> Result<(), ()> {
        // Selection coverage per band pixel (≥ ½ counts), sampled from the mask in document
        // coordinates: each band pixel is one document pixel at `rect` + index (a masked
        // count is never proxied).
        let mut sel_pass: Option<Vec<bool>> = sel.as_ref().map(|m| {
            let w = band.rect.width().max(1) as usize;
            band.px.iter().enumerate().map(|(i, _)| m.sample_channel(band.rect.x0 + (i % w) as i32, band.rect.y0 + (i / w) as i32, 0) >= 0.5).collect()
        });
        let masked = if let Some(s) = &combined {
            s.read_region_into(band.rect, &mut revealed);
            true
        } else {
            let vector = vector.as_ref().map(|v| sampled_vector_values(v, band.rect, k));
            match (pixel, vector) {
                (Some(m), vector) => {
                    m.values_into(band.rect, &mut revealed);
                    for (a, b) in revealed.iter_mut().zip(vector.iter().flatten()) {
                        *a *= b;
                    }
                    true
                }
                (None, Some(v)) => {
                    revealed = v;
                    true
                }
                (None, None) => false,
            }
        };
        // Keep pixels in both scopes. Masked-out pixels also stay out of the total count,
        // which still includes transparent pixels inside the counted area.
        if masked || dissolve.is_some() {
            let w = band.rect.width().max(1) as usize;
            // Display RGB cannot recover the four backing inks. Render them at most once
            // per band, only when a faint mask needs the rounding check.
            let inks = std::cell::OnceCell::new();
            let keep_mask = |i: usize| {
                let value = if masked { revealed[i] } else { 1.0 };
                if let Some(opacity) = dissolve {
                    let x = (band.rect.x0 + (i % w) as i32).saturating_mul(k as i32);
                    let y = (band.rect.y0 + (i / w) as i32).saturating_mul(k as i32);
                    photocraft_compose::adjustment_dissolves(opacity * value, x, y)
                } else {
                    reveals(value, min)
                        || (value >= FEATHER_RESIDUE
                            && boundary.is_some_and(|(mode, q)| {
                                if doc.mode == photocraft_doc::ColorMode::Cmyk
                                    && let Some(ink) = inks.get_or_init(|| photocraft_compose::cmyk::render_cmyk(&d, band.rect))
                                {
                                    return could_cross_ink_step(&ink.px[i], value, mode, q);
                                }
                                could_cross_sample_step(&band.px[i], value, mode, q)
                            }))
                }
            };
            if let Some(pass) = &mut sel_pass {
                for (i, keep) in pass.iter_mut().enumerate() {
                    *keep &= keep_mask(i);
                }
            } else {
                sel_pass = Some((0..band.px.len()).map(keep_mask).collect());
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let (part, n) = {
            use rayon::prelude::*;
            let count = |px: &[[f32; 4]], mask: Option<&[bool]>| {
                let mut part = vec![[0u32; 256]; h.len()];
                let mut n = 0u64;
                count_pixels(px, mask, space, &mut part, &mut n);
                (part, n)
            };
            match sel_pass.as_deref() {
                Some(mask) => band
                    .px
                    .par_chunks(64 * 1024)
                    .zip(mask.par_chunks(64 * 1024))
                    .map(|(px, m)| count(px, Some(m)))
                    .reduce(|| (vec![[0u32; 256]; h.len()], 0), add_bins),
                None => band.px.par_chunks(64 * 1024).map(|px| count(px, None)).reduce(|| (vec![[0u32; 256]; h.len()], 0), add_bins),
            }
        };
        #[cfg(target_arch = "wasm32")]
        let (part, n) = {
            let mut part = vec![[0u32; 256]; h.len()];
            let mut n = 0u64;
            count_pixels(&band.px, sel_pass.as_deref(), space, &mut part, &mut n);
            (part, n)
        };
        *pixels = pixels.saturating_add(n);
        for (dst, src) in h.iter_mut().zip(&part) {
            for (a, b) in dst.iter_mut().zip(src) {
                *a = a.saturating_add(*b);
            }
        }
        Ok(())
    });
    // Validate the same inputs the isolated layer count sampled. A selection can skip
    // unreadable tiles elsewhere on the canvas. A proxy still samples the full document.
    if let HistSource::Layer(id) = source
        && photocraft_raster::spill::any_failed()
        && let Some(layer) = doc.layer(id)
    {
        let area = if k > 1 { doc.bounds() } else { region };
        if let Some(selection) = sel {
            // Its content bounds determined the area, so check the selection itself first.
            selection.region_health(doc.bounds()).ok()?;
        }
        // Effect maps can sample beyond the selected output, even beyond the canvas.
        // Check the full source, including a mask that shapes those effects.
        let effects = photocraft_compose::effects::has_effects(layer);
        if let Some(surface) = layer.surface() {
            if effects { surface.scratch_health() } else { surface.region_health(area) }.ok()?;
        }
        // The compositor reads the combined mask of the rendered document (which
        // may be a proxy). Its cached tiles are not covered by document health.
        if let Some(rendered) = d.layer(id)
            && photocraft_compose::masks::has_feather(rendered)
            && let Some(mask) = photocraft_compose::masks::combined_mask(rendered, d.bounds())
        {
            if effects { mask.scratch_health() } else { mask.region_health(region) }.ok()?;
        }
        if let Some(mask) = layer.mask.as_ref().filter(|m| m.enabled) {
            if effects && !layer.advanced.layer_mask_hides_effects {
                mask.surface.scratch_health().ok()?;
            } else {
                let reach = photocraft_compose::masks::pixel_feather_reach(layer);
                mask.surface.region_health(area.inflate(reach).intersect(&doc.bounds())).ok()?;
            }
        }
    }
    Some(level)
}

/// The vector mask's values for the proxy pixels in `rect`: each is the value at the document
/// pixel `k` times its coordinates, which is the one the nearest-neighbour proxy sampled. Only
/// the sampled document rows are rendered (one row per proxy row), so a mask edge between
/// samples moves no proxy pixel, as it would if the path were scaled and its coverage averaged.
fn sampled_vector_values(mask: &photocraft_vector::CompiledVectorMask, rect: photocraft_geom::Rect, k: u32) -> Vec<f32> {
    if k <= 1 {
        return mask.render(rect);
    }
    let (w, k) = (rect.width() as usize, k as i32);
    let mut out = Vec::with_capacity(w * rect.height() as usize);
    for y in rect.y0..rect.y1 {
        let x0 = rect.x0.saturating_mul(k);
        // The last proxy column samples x0 + (w - 1)·k: render up to it, not k - 1 past it.
        let span = (w.saturating_sub(1) as u32).saturating_mul(k as u32).saturating_add(1);
        let row = mask.render(photocraft_geom::Rect::from_xywh(x0, y.saturating_mul(k), span, 1));
        out.extend(row.iter().step_by(k as usize).copied().chain(std::iter::repeat(0.0)).take(w));
    }
    out
}

/// Whether mask coverage reaches the usual visibility threshold ([`reveal_min`]).
fn reveals(value: f32, min: f32) -> bool {
    value >= min
}

/// The weakest mask value [`reveals`] counts at `depth`: half the level the compositor rounds an
/// adjustment's result to ([`photocraft_compose::adjustment_quantum`]). A fractional backdrop can
/// cross a rounding boundary with less coverage. A 32-bit float document is not rounded, so any value past the f32
/// residue a feather blur leaves beyond its edge (about 1e-8) counts.
fn reveal_min(depth: photocraft_doc::SampleType) -> f32 {
    photocraft_compose::adjustment_quantum(depth).map_or(FEATHER_RESIDUE, |q| 0.5 / q)
}

/// Bound possible crossings without depending on the adjustment settings. At integer
/// depths the normalized blend result lies in [0, 1]. One-way modes tighten that bound
/// to the backdrop on one side. Darker/Lighter Color compare whole colours, so a single
/// channel can still move in either direction.
fn could_cross_sample_step(px: &[f32; 4], coverage: f32, mode: BlendMode, quantum: f32) -> bool {
    px[..3].iter().any(|&value| {
        let base = value * (1.0 - coverage);
        let (low, high) = blend_bounds(mode, value, base, base + coverage);
        (high * quantum + 0.5).floor() != (low * quantum + 0.5).floor()
    })
}

/// CMYK mixes ink first and rounds its brightness afterwards. Preserve that
/// operation order at half steps, including the independent black channel.
fn could_cross_ink_step(px: &[f32; 5], coverage: f32, mode: BlendMode, quantum: f32) -> bool {
    px[..4].iter().any(|&ink| {
        let brightness = 1.0 - ink;
        let low = 1.0 - (ink + (1.0 - ink) * coverage);
        let high = 1.0 - (ink + (0.0 - ink) * coverage);
        let (low, high) = blend_bounds(mode, brightness, low, high);
        (high * quantum + 0.5).floor() != (low * quantum + 0.5).floor()
    })
}

fn blend_bounds(mode: BlendMode, value: f32, base: f32, top: f32) -> (f32, f32) {
    match mode {
        // Photoshop pins near-black Dodge to zero and near-white Burn to one.
        BlendMode::ColorDodge if value <= photocraft_compose::psblend::EDGE => (base, value),
        BlendMode::ColorBurn if value >= 1.0 - photocraft_compose::psblend::EDGE => (value, top),
        BlendMode::Darken | BlendMode::Multiply | BlendMode::ColorBurn | BlendMode::PaintNetColorBurn | BlendMode::LinearBurn | BlendMode::Subtract => {
            (base, value)
        }
        BlendMode::Lighten | BlendMode::Screen | BlendMode::ColorDodge | BlendMode::PaintNetColorDodge | BlendMode::LinearDodge | BlendMode::Divide => {
            (value, top)
        }
        _ => (base, top),
    }
}

/// Above the f32 drift of a feather blur's running sums, far below any visible blend.
const FEATHER_RESIDUE: f32 = 1e-6;

/// Whether a pixel mask reveals every pixel: no painted tiles and a default that [`reveals`] after
/// density (counting it then changes nothing, so the per-band pass is skipped).
fn reveals_all(m: &photocraft_doc::LayerMask, min: f32) -> bool {
    let d = m.surface.default_pixel().first().copied().unwrap_or(1.0);
    m.surface.tile_count() == 0 && reveals(1.0 - m.density * (1.0 - d), min)
}

/// Bin- and pixel-wise sum of two partial counts (saturating: a hostile canvas can exceed
/// `u32`).
#[cfg(not(target_arch = "wasm32"))]
fn add_bins(mut a: (Vec<[u32; 256]>, u64), b: (Vec<[u32; 256]>, u64)) -> (Vec<[u32; 256]>, u64) {
    for (dst, src) in a.0.iter_mut().zip(&b.0) {
        for (x, y) in dst.iter_mut().zip(src) {
            *x = x.saturating_add(*y);
        }
    }
    a.1 = a.1.saturating_add(b.1);
    a
}

/// Luminosity weights (the Histogram panel's Luminosity channel).
pub const LUMINOSITY: [f32; 3] = [0.30, 0.59, 0.11];

/// Counts straight-alpha composite pixels into `h` (one histogram per channel of `space`, then
/// luminosity when `h` has room for it); transparent pixels stay out of the bins. `sel`, when
/// given, keeps only the pixels whose mask coverage is ≥ ½ (the Histogram panel's
/// [`HistScope::Selection`]); `n` counts every kept pixel — the transparent ones too, which is
/// what the panel's Pixels statistic reports.
fn count_pixels(px: &[[f32; 4]], sel: Option<&[bool]>, space: ToneSpace, h: &mut [[u32; 256]], n: &mut u64) {
    let bin = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as usize;
    let lum_at = match space {
        ToneSpace::Rgb => 4,
        ToneSpace::Cmyk => 5,
        ToneSpace::Lab => 3,
    };
    let mut add = |c: usize, b: usize| {
        if let Some(n) = h.get_mut(c).and_then(|ch| ch.get_mut(b)) {
            *n = n.saturating_add(1);
        }
    };
    for (i, p) in px.iter().enumerate() {
        if sel.is_some_and(|s| !s.get(i).copied().unwrap_or(true)) {
            continue;
        }
        *n = n.saturating_add(1);
        // Skips NaN alpha too.
        if p[3].is_nan() || p[3] <= 0.0 {
            continue;
        }
        let rgb = [p[0], p[1], p[2]].map(|v| v.clamp(0.0, 1.0));
        add(lum_at, bin(rgb.iter().zip(LUMINOSITY).map(|(v, w)| v * w).sum()));
        match space {
            ToneSpace::Rgb => {
                let q = [p[0], p[1], p[2]].map(bin);
                for (c, v) in q.iter().enumerate() {
                    add(c + 1, *v);
                }
                add(0, (q[0] + q[1] + q[2]) / 3);
            }
            ToneSpace::Cmyk => {
                let ink = photocraft_color::convert::rgb_to_cmyk([p[0], p[1], p[2]].map(|v| v.clamp(0.0, 1.0)));
                for (c, v) in ink.iter().enumerate() {
                    add(c + 1, bin(1.0 - v));
                }
                add(0, bin(1.0 - ink.iter().sum::<f32>() / 4.0));
            }
            ToneSpace::Lab => {
                let l = photocraft_color::convert::srgb_to_lab([p[0], p[1], p[2]].map(|v| v.clamp(0.0, 1.0)));
                add(0, bin(l[0] / 100.0));
                add(1, bin((l[1] + 128.0) / 255.0));
                add(2, bin((l[2] + 128.0) / 255.0));
            }
        }
    }
}

/// Sampling interval shared by stored gray planes and implicit constant filter masks.
fn gray_sample_step(area: photocraft_geom::Rect) -> u32 {
    ((u64::from(area.width()) * u64::from(area.height())) / 1_000_000).max(1).isqrt().max(1) as u32
}

/// 256-bin histogram of a gray plane: its levels in 0–255, sampled like the engine's auto-tone
/// histograms so a big canvas costs no more than about a megapixel here (#5335).
fn component_bins(surface: &photocraft_raster::Surface, area: photocraft_geom::Rect, component: usize) -> [u32; 256] {
    let mut bins = [0u32; 256];
    let format = surface.format();
    let step = ((u64::from(area.width()) * u64::from(area.height())) / 1_000_000).max(1).isqrt().max(1) as usize;
    for y in (area.y0..area.y1).step_by(step) {
        for x in (area.x0..area.x1).step_by(step) {
            if format.alpha {
                let alpha = surface.sample_channel(x, y, format.mode.color_channels());
                if alpha.is_nan() || alpha <= 0.0 {
                    continue;
                }
            }
            let v = surface.sample_channel(x, y, component);
            let v = if surface.format().mode == photocraft_doc::ColorMode::Cmyk { 1.0 - v } else { v };
            let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
            if let Some(bin) = bins.get_mut((v * 255.0).round() as usize) {
                *bin = bin.saturating_add(1);
            }
        }
    }
    bins
}

fn gray_bins(surf: &photocraft_raster::Surface, area: photocraft_geom::Rect) -> [u32; 256] {
    let mut h = [0u32; 256];
    let step = gray_sample_step(area) as i32;
    let mut y = area.y0;
    while y < area.y1 {
        let mut x = area.x0;
        while x < area.x1 {
            let v = (surf.sample_channel(x, y, 0).clamp(0.0, 1.0) * 255.0).round() as usize;
            if let Some(bin) = h.get_mut(v) {
                *bin += 1;
            }
            x += step;
        }
        y += step;
    }
    h
}

/// The tone editors' cached histograms: what they count, the revision they are valid for, and
/// the fingerprint of the masks they read.
pub(crate) struct ToneHist {
    doc: photocraft_doc::DocId,
    layer: LayerId,
    rev: u64,
    scratch: u64,
    hist: Arc<Histograms>,
    masks: u64,
    // The fingerprint holds the tile addresses of the layer mask or gray plane counted. A weak
    // reference to each keeps its allocation (a few bytes, not the pixels) from being reused for
    // another tile, so equal fingerprints mean equal planes, without keeping the pixels alive. (A
    // write to a tile nothing else holds, such as history, then copies it while the counts are
    // cached.)
    _tiles: Vec<std::sync::Weak<photocraft_raster::Tile>>,
}

/// The gray plane a channel source counts (#5335).
fn channel_surface(doc: &Document, layer: LayerId, surface: photocraft_engine::channel_cmds::GraySurface) -> Option<&photocraft_raster::Surface> {
    use photocraft_engine::channel_cmds::GraySurface;
    match surface {
        GraySurface::LayerMask => doc.layer(layer).and_then(|l| l.mask.as_ref()).map(|m| &m.surface),
        GraySurface::Alpha(i) => doc.channels.get(i).map(|c| &c.surface),
        GraySurface::QuickMask => doc.quick_mask.as_ref().map(|c| &c.surface),
        GraySurface::FilterMask => doc.layer(layer).and_then(|l| photocraft_engine::mask_view_cmds::viewed_mask(l, true)).map(|m| &m.surface),
    }
}

/// What a source reads besides the composite: the layer whose masks limit the counts, or the gray
/// plane counted. Composite damage is the only other guard of the cached counts, and it describes
/// the composite, not these masks and planes (it is clipped to the canvas, for one), so every one
/// of them is fingerprinted alike rather than trusting that an edit to it always damages
/// something. Counts of the composite or a layer's own pixels rely on the damage alone.
enum MaskInput<'a> {
    Masks(&'a Layer),
    Plane(&'a photocraft_raster::Surface),
    None,
}

fn mask_input(doc: &Document, source: HistSource) -> MaskInput<'_> {
    let input = match source {
        HistSource::BelowLayer(id) => doc.layer(id).map(MaskInput::Masks),
        HistSource::Channel { layer, surface } => channel_surface(doc, layer, surface).map(MaskInput::Plane),
        HistSource::Layer(_) | HistSource::UpTo(_) | HistSource::Colors { .. } => None,
    };
    input.unwrap_or(MaskInput::None)
}

/// Fingerprint of [`mask_input`] (tile addresses: see [`ToneHist::_tiles`]).
fn mask_fingerprint(doc: &Document, source: HistSource) -> u64 {
    use std::hash::{Hash, Hasher};
    match mask_input(doc, source) {
        MaskInput::Masks(l) => {
            let key = photocraft_compose::masks::mask_key(l, doc.bounds());
            let mut h = std::collections::hash_map::DefaultHasher::new();
            let opacity = (l.blend == BlendMode::Dissolve).then(|| (l.opacity * l.fill_opacity).to_bits());
            (key, l.blend, opacity).hash(&mut h);
            h.finish()
        }
        // The plane is counted over the canvas, so the canvas is part of what was counted.
        MaskInput::Plane(s) => {
            let b = doc.bounds();
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (photocraft_compose::masks::surface_key(s), b.x0, b.y0, b.x1, b.y1).hash(&mut h);
            h.finish()
        }
        MaskInput::None => 0,
    }
}

/// Weak references to the tiles [`mask_fingerprint`] hashed, so their addresses stay unique.
fn fingerprint_tiles(doc: &Document, source: HistSource) -> Vec<std::sync::Weak<photocraft_raster::Tile>> {
    let surface = match mask_input(doc, source) {
        MaskInput::Masks(l) => l.mask.as_ref().map(|m| &m.surface),
        MaskInput::Plane(s) => Some(s),
        MaskInput::None => None,
    };
    surface.map_or_else(Vec::new, |s| s.tiles().map(|(_, t)| Arc::downgrade(t)).collect())
}

/// Adjustment-layer editors show their whole input, even with a selection.
pub fn histograms(app: &mut PhotocraftApp, source: HistSource, space: ToneSpace) -> Arc<Histograms> {
    histograms_with_scope(app, source, space, HistScope::WholeInput)
}

/// Selection changes keep the pixels (#125), so a masked histogram must also match the
/// current selection before it can be reused across revisions.
pub(crate) fn histograms_with_scope(app: &mut PhotocraftApp, source: HistSource, space: ToneSpace, scope: HistScope) -> Arc<Histograms> {
    histograms_since(app, source, space, scope, crate::scratch_reads::generation())
}

fn histograms_since(app: &mut PhotocraftApp, source: HistSource, space: ToneSpace, scope: HistScope, scratch: u64) -> Arc<Histograms> {
    if let Some(h) = cached(app, source, space, scope, scratch) {
        return h;
    }
    let Some(st) = app.session.active() else { return Arc::default() };
    let (doc_id, rev) = (st.doc.id, st.revision);
    let layer = source.layer();
    let t0 = crate::gpu_canvas::now_ms();
    let hist = Arc::new(compute_histograms(&st.doc, source, space, scope));
    app.perf.span("histogram", crate::gpu_canvas::now_ms() - t0);
    let masks = mask_fingerprint(&st.doc, source);
    let tiles = fingerprint_tiles(&st.doc, source);
    // Never cache an unreliable count. Properties can retry on the next frame, so keep
    // partial adjustment-mask samples away from Auto. Image > Adjustments instead takes
    // one snapshot of its target: an unrelated tile failure must not erase those bins.
    if hist.ch.is_empty() || st.doc.scratch_health().is_err() || crate::scratch_reads::generation() != scratch {
        app.tone_hist = None;
        let target = match source {
            HistSource::BelowLayer(_) => return Arc::default(),
            HistSource::Colors { layer: id, .. } => st.doc.layer(id).and_then(Layer::surface),
            HistSource::Channel { layer, surface } => channel_surface(&st.doc, layer, surface),
            HistSource::Layer(_) | HistSource::UpTo(_) => None,
        };
        return if target.is_some_and(|s| s.region_health(st.doc.bounds()).is_err()) { Arc::default() } else { hist };
    }
    app.tone_hist = Some(ToneHist { doc: doc_id, layer, rev, scratch, hist: hist.clone(), masks, _tiles: tiles });
    hist
}

/// The kept histograms, when they are the ones asked for and no pixel changed since.
fn cached(app: &mut PhotocraftApp, source: HistSource, space: ToneSpace, scope: HistScope, scratch: u64) -> Option<Arc<Histograms>> {
    let st = app.session.active()?;
    let (doc_id, rev) = (st.doc.id, st.revision);
    let sel = if scope == HistScope::Selection { selection_key(&st.doc) } else { 0 };
    let want = tag(source, space, scope, sel);
    if let Some(c) = app.tone_hist.as_mut()
        && c.doc == doc_id
        && c.layer == source.layer()
        && c.hist.tag == want
        && c.scratch == scratch
        // A pixel-free revision can still edit a counted mask or gray plane. Fingerprint
        // only when reusing the count across revisions, never on every frame.
        && (c.rev == rev || (pixels_kept_since(st, c.rev) && mask_fingerprint(&st.doc, source) == c.masks))
    {
        c.rev = rev;
        return Some(c.hist.clone());
    }
    None
}

/// A count on a worker thread: its document, layer and revision, and the histograms with the
/// milliseconds they took.
pub(crate) type ToneJob = (DocId, LayerId, u64, std::sync::mpsc::Receiver<(Option<ToneHist>, f64)>);

// A lost worker must not move a cold canvas-wide blur onto the window thread. Retry
// only after a delay, while letting a different document, layer or revision start at once.
fn worker_unavailable(app: &mut PhotocraftApp, ctx: &egui::Context, layer: LayerId, space: ToneSpace) -> (Arc<Histograms>, bool) {
    if app.background_jobs
        && let Some(st) = app.session.active()
        && st.doc.layer(layer).is_some_and(photocraft_compose::masks::has_feather)
    {
        let delay = 1.0;
        app.tone_hist_retry = Some((st.doc.id, layer, st.revision, ctx.input(|i| i.time) + delay));
        craft::ui::runtime::frame::request_repaint_after(ctx, delay);
        return (Arc::default(), false);
    }
    (histograms(app, HistSource::BelowLayer(layer), space), true)
}

/// [`histograms`] of what `layer` receives, for a panel that is drawn all the time: counted on a
/// worker thread, so a large document doesn't stop the window (#11559). Also returns whether they
/// are current: until the count lands they are the last ones of this layer, or empty.
pub fn input_histograms(app: &mut PhotocraftApp, ctx: &egui::Context, layer: LayerId, space: ToneSpace) -> (Arc<Histograms>, bool) {
    let source = HistSource::BelowLayer(layer);
    let landed = app.tone_hist_job.as_ref().map(|job| job.3.try_recv());
    match landed {
        Some(Ok((h, ms))) => {
            app.perf.span("histogram", ms);
            app.tone_hist = app.tone_hist_job.take().and_then(|(_, _, rev, _)| {
                h.map(|mut count| {
                    count.rev = rev;
                    count
                })
            });
        }
        Some(Err(TryRecvError::Disconnected)) => {
            if let Some((doc, target, rev, _)) = app.tone_hist_job.take()
                && target == layer
                && app.session.active().is_some_and(|st| st.doc.id == doc && st.revision == rev)
            {
                return worker_unavailable(app, ctx, layer, space);
            }
        }
        _ => {}
    }
    if let Some(h) = cached(app, source, space, HistScope::WholeInput, crate::scratch_reads::generation()) {
        return (h, true);
    }
    // One count at a time, whichever layer it is for: quick changes don't pile up.
    if app.tone_hist_job.is_none() {
        if let Some((doc, target, rev, deadline)) = app.tone_hist_retry
            && app.background_jobs
            && target == layer
            && app.session.active().is_some_and(|st| st.doc.id == doc && st.revision == rev)
        {
            let remaining = deadline - ctx.input(|i| i.time);
            if remaining > 0.0 {
                craft::ui::runtime::frame::request_repaint_after(ctx, remaining);
                return (Arc::default(), false);
            }
        }
        app.tone_hist_retry = None;
        let job = app.session.active().filter(|_| app.background_jobs).and_then(|st| {
            let (tx, rx) = std::sync::mpsc::channel();
            let doc = st.doc.clone();
            let scratch = crate::scratch_reads::generation();
            let rev = st.revision;
            let count = move || {
                let t0 = crate::gpu_canvas::now_ms();
                let h = Arc::new(compute_histograms(&doc, source, space, HistScope::WholeInput));
                // Fingerprint the snapshot that supplied the bins, never the live document.
                // The cache check also rejects scratch transitions while the job was running.
                let count = (!h.ch.is_empty() && doc.scratch_health().is_ok()).then(|| ToneHist {
                    doc: doc.id,
                    layer,
                    rev,
                    scratch,
                    hist: h,
                    masks: mask_fingerprint(&doc, source),
                    _tiles: fingerprint_tiles(&doc, source),
                });
                let _ = tx.send((count, crate::gpu_canvas::now_ms() - t0));
            };
            std::thread::Builder::new().name("tone-histogram".into()).spawn(count).ok()?;
            Some((st.doc.id, layer, st.revision, rx))
        });
        if job.is_none() {
            return worker_unavailable(app, ctx, layer, space);
        }
        app.tone_hist_job = job;
    }
    // As in the Histogram panel: a worker thread cannot wake one settled region.
    craft::ui::runtime::frame::request_repaint_after(ctx, 0.03);
    let doc = app.session.active().map(|st| st.doc.id);
    let want = tag(source, space, HistScope::WholeInput, 0);
    let last = app.tone_hist.as_ref().filter(|c| Some(c.doc) == doc && c.hist.tag == want && c.scratch == crate::scratch_reads::generation());
    (last.map(|c| c.hist.clone()).unwrap_or_default(), false)
}

/// Whether no pixels changed since revision `seen` (selecting a layer, say): cached histograms of
/// that revision still hold (#125).
pub(crate) fn pixels_kept_since(st: &photocraft_engine::DocState, seen: u64) -> bool {
    seen >= st.damage_from() && seen < st.revision && st.last_damage.is_some_and(|r| r.is_empty())
}

/// After an editor commits its own adjustment layer, the image below it is unchanged: keep the
/// cached histogram valid for the new revision. Call with the revision seen before the commit.
pub fn keep_after_commit(app: &mut PhotocraftApp, layer: LayerId, before: Option<u64>) {
    let (Some(before), Some(now)) = (before, app.session.active().map(|s| s.revision)) else { return };
    let kept = app.tone_hist.as_mut().map(|c| (&mut c.layer, &mut c.rev));
    let counting = app.tone_hist_job.as_mut().map(|(_, l, r, _)| (l, r));
    for (l, r) in kept.into_iter().chain(counting) {
        if *l == layer && *r == before {
            *r = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn subset_histograms_skip_transparent_unstored_and_nan_alpha_pixels() {
        let mut surface = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
        let area = photocraft_geom::Rect::new(0, 0, 32, 24);
        surface.fill_rect(photocraft_geom::Rect::new(0, 0, 16, 24), &[0.5, 0.4, 0.3, 1.0]);
        let bins = component_bins(&surface, area, 0);
        assert_eq!(bins.iter().sum::<u32>(), 16 * 24);
        assert_eq!(bins[0], 0);
        let nan = photocraft_raster::Surface::with_default(
            photocraft_color::PixelFormat::new(photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::F32, true),
            &[0.5, 0.4, 0.3, f32::NAN],
        );
        assert_eq!(component_bins(&nan, area, 0), [0; 256]);
    }

    #[test]
    fn histogram_ignores_the_edited_adjustment() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 64, "height": 64})).unwrap(); // white
        s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
        let st = s.active().unwrap();
        let h = compute_histograms(&st.doc, HistSource::BelowLayer(st.active_layer.unwrap()), ToneSpace::Rgb, HistScope::WholeInput);
        assert!(h[0][255] > 0 && h[0][0] == 0, "sees the white image, not the inverted result");
        assert_eq!(h[9], [0; 256], "out-of-range channels are empty, not a panic");
    }

    /// #11559: Properties gets the last histogram, marked as not current, while a worker counts,
    /// and a count that an edit overtook never passes for current.
    #[test]
    fn a_panels_histogram_is_counted_off_the_ui_thread_and_follows_the_pixels() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = true;
        let ctx = egui::Context::default();
        app.session.execute("file.new", json!({"width": 64, "height": 64})).unwrap(); // white
        app.session.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
        let st = app.session.active().unwrap();
        let (background, levels) = (st.doc.layers[0].id, st.active_layer.unwrap());
        app.session.execute("layer.select", json!({"layer": background.0})).unwrap();
        let landed = |app: &mut PhotocraftApp| {
            for _ in 0..2000 {
                if let (h, true) = input_histograms(app, &ctx, levels, ToneSpace::Rgb) {
                    return h;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("the count never landed");
        };
        let (first, current) = input_histograms(&mut app, &ctx, levels, ToneSpace::Rgb);
        assert!(!current && first.ch.is_empty(), "nothing counted yet");
        // A scratch transition while the count is in flight invalidates its snapshot.
        crate::scratch_reads::tests::simulate_read_error_transition();
        let white = landed(&mut app);
        assert_eq!(app.tone_hist.as_ref().unwrap().scratch, crate::scratch_reads::generation());
        assert!(white[0][255] > 0 && white[0][0] == 0);

        app.session.execute("edit.fill", json!({"color": "#808080"})).unwrap();
        let (meanwhile, current) = input_histograms(&mut app, &ctx, levels, ToneSpace::Rgb);
        assert!(!current && Arc::ptr_eq(&meanwhile, &white), "the last one shows while the gray image is counted");
        app.session.execute("edit.fill", json!({"color": "#000000"})).unwrap();
        let black = landed(&mut app);
        assert!(black[0][0] > 0 && black[0][128] == 0, "the overtaken count of the gray image is not current");
    }

    #[test]
    fn layer_histogram_sees_only_that_layer_and_spaces_have_their_channels() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap(); // white background
        let bg = s.active().unwrap().doc.layers[0].id;
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 32, "height": 32})).unwrap();
        s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
        let st = s.active().unwrap();
        let h = compute_histograms(&st.doc, HistSource::Layer(bg), ToneSpace::Rgb, HistScope::WholeInput);
        assert!(h[0][255] > 0 && h[0][0] == 0, "the black layer above is hidden");
        assert_eq!(compute_histograms(&st.doc, HistSource::Layer(bg), ToneSpace::Cmyk, HistScope::WholeInput).ch.len(), 5);
        assert_eq!(compute_histograms(&st.doc, HistSource::Layer(bg), ToneSpace::Lab, HistScope::WholeInput).ch.len(), 3);
    }

    #[test]
    fn a_selection_restricts_the_panel_histogram_but_not_the_editors() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap(); // white background
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 32})).unwrap();
        s.execute("edit.fill", json!({"color": "#000000"})).unwrap(); // left half black
        s.execute("select.deselect", json!({})).unwrap();
        let st = s.active().unwrap();
        let whole = compute_histograms(&st.doc, IMAGE, ToneSpace::Rgb, HistScope::WholeInput);
        assert!(whole[0][0] > 0 && whole[0][255] > 0, "black and white both count");
        assert_eq!(whole[1].iter().map(|v| *v as u64).sum::<u64>(), 32 * 32, "no selection: the whole canvas");
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 32})).unwrap();
        let st = s.active().unwrap();
        let left = compute_histograms(&st.doc, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert!(left[0][0] > 0 && left[0][255] == 0, "the panel counts only the selected black half");
        assert_eq!(left.pixel_count, 16 * 32, "Pixels counts the selection, transparent or not");
        let editor = compute_histograms(&st.doc, IMAGE, ToneSpace::Rgb, HistScope::WholeInput);
        assert!(editor[0][255] > 0, "the editors show the adjustment's whole input (Photoshop)");
        assert_eq!(left[1].iter().map(|v| *v as u64).sum::<u64>(), 16 * 32, "Pixels counts the selection");
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 12, "y": 0, "width": 8, "height": 32, "feather": 2})).unwrap();
        let st = s.active().unwrap();
        let soft = compute_histograms(&st.doc, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert!(soft[0][0] > 0 && soft[0][255] > 0, "a feathered mask keeps its ≥ ½ core on both sides");
    }

    #[test]
    fn the_selection_cache_key_tracks_the_selection() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        assert_eq!(selection_key(&s.active().unwrap().doc), 0, "no selection");
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
        let a = s.active().unwrap().doc.clone();
        let k = selection_key(&a);
        assert_ne!(k, 0);
        assert_eq!(selection_key(&a), k, "a clone keeps the key");
        s.execute("select.rect", json!({"x": 8, "y": 8, "width": 8, "height": 8})).unwrap();
        assert_ne!(selection_key(&s.active().unwrap().doc), k, "a new mask is a new key");
    }

    /// Two masks with no tiles at all differ only in their default (what every pixel reads as):
    /// the key must tell an all-selected mask from a none-selected one, or the panel's histogram
    /// goes stale between them.
    #[test]
    fn tile_less_selection_masks_differ_by_their_default() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        let mut doc = s.active().unwrap().doc.as_ref().clone();
        doc.selection = Some(photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[1.0]));
        let all = selection_key(&doc);
        doc.selection = Some(photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[0.0]));
        let none = selection_key(&doc);
        assert_ne!(all, 0);
        assert_ne!(none, 0, "a mask selecting nothing is still a selection, not `None`");
        assert_ne!(all, none, "tile-less masks differ by their default");
    }

    /// A tile-less mask that selects nothing (default 0; the engine's marquee deselects instead,
    /// but Quick Mask and scripted documents can leave one) composites over an empty region:
    /// every bin stays 0. A default-selected mask (inverse of a selection) counts everything.
    #[test]
    fn a_selection_outside_the_canvas_counts_nothing() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        let mut doc = s.active().unwrap().doc.as_ref().clone();
        doc.selection = Some(photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[0.0]));
        let h = compute_histograms(&doc, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert!(h.ch.iter().all(|b| b.iter().all(|&v| v == 0)), "nothing passes the threshold");
        assert_eq!(h.level, 1);
        doc.selection = Some(photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[1.0]));
        let all = compute_histograms(&doc, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert!(all.ch.iter().all(|b| b.iter().sum::<u32>() > 0), "a default-selected mask scans the whole canvas");
        assert_eq!(all.level, 1);
    }

    /// Photoshop's Pixels statistic counts the pixels the selection covers, transparent ones
    /// included, while the histogram bins keep skipping them: a selection over a transparent
    /// canvas must report the selection's size with an empty histogram.
    #[test]
    fn the_pixels_count_keeps_transparent_selected_pixels() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 32, "height": 32, "background": "transparent"})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 32})).unwrap();
        let st = s.active().unwrap();
        let h = compute_histograms(&st.doc, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert!(h.ch.iter().all(|b| b.iter().all(|&v| v == 0)), "nothing visible is selected");
        assert_eq!(h.pixel_count, 16 * 32, "the transparent selected pixels still count");
    }

    /// The key's tile identities are pointers, so two masks may only hash alike if a write kept a
    /// tile's pointer while changing its bytes. Commands edit a staged clone whose tiles are
    /// shared until written, and a COW write allocates a new tile (`raster` pins that). This test
    /// pins the consequence the cache relies on: masks differing only in tile *content* — same
    /// default, same bounds, same tile coordinates — get different keys.
    #[test]
    fn selection_key_distinguishes_content_only_changes() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        let mut doc = s.active().unwrap().doc.as_ref().clone();
        let mut mask = photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[0.0]);
        mask.try_write_region(photocraft_geom::Rect::new(0, 0, 64, 64), &vec![1.0; 64 * 64]).unwrap();
        doc.selection = Some(mask.clone());
        let before = selection_key(&doc);
        // A staged edit writes through the shared tiles: same default, same bounds, same tile
        // coordinates, different content in the first quarter only.
        let mut staged = doc.clone();
        staged.selection.as_mut().unwrap().try_write_region(photocraft_geom::Rect::new(0, 0, 16, 64), &vec![0.5; 16 * 64]).unwrap();
        let after = selection_key(&staged);
        assert_ne!(before, 0);
        assert_ne!(after, 0);
        assert_ne!(before, after, "a content-only mask change must change the key");
    }

    /// #5335: the Curves histogram of a targeted gray plane describes that plane, not the
    /// colour layers beneath it: a channel filled with 25% grey over a black layer shows a
    /// spike at 25% grey, not at black.
    #[test]
    fn channel_histogram_describes_the_gray_plane() {
        use photocraft_engine::channel_cmds::GraySurface;
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap(); // white background
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 32, "height": 32})).unwrap();
        s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
        s.execute("channel.new", json!({"name": "Sky sel", "fill": "white"})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        let b = photocraft_geom::Rect::from_xywh(0, 0, 32, 32);
        s.edit("fill-planes", |doc, active| {
            doc.channels[0].surface.fill_rect(b, &[0.25]);
            doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap().surface.fill_rect(b, &[0.0]);
            Ok(())
        })
        .unwrap();
        let st = s.active().unwrap();
        let layer = st.active_layer.unwrap();
        let h = compute_histograms(&st.doc, HistSource::Channel { layer, surface: GraySurface::Alpha(0) }, ToneSpace::Rgb, HistScope::WholeInput);
        assert!(h[0][64] > 0, "a spike at 25% grey, got {:?}", &h[0][0..80]);
        assert_eq!(h[0][0], 0, "not the black layer beneath");
        let m = compute_histograms(&st.doc, HistSource::Channel { layer, surface: GraySurface::LayerMask }, ToneSpace::Rgb, HistScope::WholeInput);
        assert!(m[0][0] > 0, "the hidden mask is black");
        // Each plane keeps its own cache entry: switching targets recomputes.
        assert_ne!(
            tag(HistSource::Channel { layer, surface: GraySurface::Alpha(0) }, ToneSpace::Rgb, HistScope::WholeInput, 0),
            tag(HistSource::Channel { layer, surface: GraySurface::LayerMask }, ToneSpace::Rgb, HistScope::WholeInput, 0)
        );
        assert_ne!(
            tag(HistSource::Channel { layer, surface: GraySurface::LayerMask }, ToneSpace::Rgb, HistScope::WholeInput, 0),
            tag(HistSource::Layer(layer), ToneSpace::Rgb, HistScope::WholeInput, 0)
        );
        // Every source of one layer has its own tag (the filter mask and the Adjustment
        // Composite once shared one), and so does each scope of one source.
        let sources = [
            HistSource::BelowLayer(layer),
            HistSource::Layer(layer),
            HistSource::UpTo(layer),
            HistSource::Colors { layer, colors: photocraft_engine::color_channels::ColorChannels::from_indices([0, 2], 3).unwrap() },
            HistSource::Channel { layer, surface: GraySurface::LayerMask },
            HistSource::Channel { layer, surface: GraySurface::QuickMask },
            HistSource::Channel { layer, surface: GraySurface::FilterMask },
        ];
        for (i, a) in sources.iter().enumerate() {
            for b in &sources[i + 1..] {
                assert_ne!(tag(*a, ToneSpace::Rgb, HistScope::WholeInput, 0), tag(*b, ToneSpace::Rgb, HistScope::WholeInput, 0), "{a:?} and {b:?}");
            }
        }
        for source in sources {
            assert_ne!(
                tag(source, ToneSpace::Rgb, HistScope::WholeInput, 0),
                tag(source, ToneSpace::Rgb, HistScope::Selection, 0),
                "{source:?}: each scope has its own tag"
            );
        }
    }

    /// A white document with black filled over columns `0..split` (a layer above the background).
    fn split_doc(w: u32, h: u32, split: u32, depth: Option<u32>) -> photocraft_engine::Session {
        let mut s = photocraft_engine::Session::new();
        let mut p = json!({"width": w, "height": h});
        if let Some(bits) = depth {
            p["depth"] = json!(bits);
        }
        s.execute("file.new", p).unwrap(); // white
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": split, "height": h})).unwrap();
        s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s
    }

    fn panel_histograms(s: &photocraft_engine::Session) -> Histograms {
        compute_histograms(&s.active().unwrap().doc, IMAGE, ToneSpace::Rgb, HistScope::Selection)
    }

    fn mean(h: &[u32; 256]) -> f64 {
        let n: u64 = h.iter().map(|v| u64::from(*v)).sum();
        h.iter().enumerate().map(|(i, v)| i as f64 * u64::from(*v) as f64).sum::<f64>() / n as f64
    }

    /// #6538: a black/white split counts only black and white, wherever the edge falls (the old
    /// 384 px area-averaged thumbnail turned the cell holding the edge mid-grey), and counts
    /// every pixel: cache level 1.
    #[test]
    fn split_image_histogram_counts_only_black_and_white() {
        for (w, h, split) in [(1000, 1000, 334), (1000, 1000, 500), (1000, 600, 1), (777, 333, 389), (2000, 50, 1999), (64, 64, 32)] {
            let s = split_doc(w, h, split, None);
            let hist = panel_histograms(&s);
            assert_eq!(hist.level, 1, "{w}x{h}: every pixel is counted");
            assert_eq!(hist.pixel_count, u64::from(w) * u64::from(h), "{w}x{h}: Pixels counts the whole canvas");
            for c in 0..4 {
                let stray: Vec<(usize, u32)> = hist[c].iter().copied().enumerate().filter(|&(i, v)| v > 0 && i != 0 && i != 255).collect();
                assert!(stray.is_empty(), "{w}x{h} split {split}, channel {c}: invented values {stray:?}");
                assert_eq!(u64::from(hist[c][0]), u64::from(split) * u64::from(h), "{w}x{h} split {split}: black pixels");
                assert_eq!(u64::from(hist[c][255]), u64::from(w - split) * u64::from(h), "{w}x{h} split {split}: white pixels");
            }
        }
        let half = panel_histograms(&split_doc(1000, 1000, 500, None));
        assert!((mean(&half[0]) - 127.5).abs() < 1e-9, "a 50/50 split has mean 127.5, got {}", mean(&half[0]));
    }

    /// The same at 16 and 32 bits per channel: the count does not go through an 8-bit thumbnail.
    #[test]
    fn split_image_histogram_is_exact_at_high_bit_depths() {
        for bits in [16, 32] {
            let s = split_doc(1000, 400, 334, Some(bits));
            assert_eq!(s.active().unwrap().doc.depth.bits(), bits, "the document is {bits}-bit");
            let hist = panel_histograms(&s);
            for c in 0..4 {
                let stray: Vec<(usize, u32)> = hist[c].iter().copied().enumerate().filter(|&(i, v)| v > 0 && i != 0 && i != 255).collect();
                assert!(stray.is_empty(), "{bits}-bit channel {c}: invented values {stray:?}");
                assert_eq!(hist[c][0], 334 * 400);
                assert_eq!(hist[c][255], 666 * 400);
            }
        }
    }

    /// Above the exact-count size a nearest-neighbour proxy stands in (cache level > 1): it is
    /// smaller, yet still only holds black and white. It stands in whenever no selection mask is
    /// sampled — the editors always, the panel while nothing is selected — and a
    /// selection-masked count stays exact (level 1).
    #[test]
    fn large_split_image_counts_a_nearest_proxy_without_inventing_greys() {
        let s = split_doc(6000, 3000, 2001, None);
        let doc = &s.active().unwrap().doc;
        for scope in [HistScope::WholeInput, HistScope::Selection] {
            let hist = compute_histograms(doc, IMAGE, ToneSpace::Rgb, scope);
            assert!(hist.level > 1, "{scope:?}: a proxy stood in, level {}", hist.level);
            let n: u64 = hist[0].iter().map(|v| u64::from(*v)).sum();
            assert!(n > 0 && n < 6000 * 3000, "{scope:?}: counted {n} proxy pixels");
            for c in 0..4 {
                let stray: Vec<(usize, u32)> = hist[c].iter().copied().enumerate().filter(|&(i, v)| v > 0 && i != 0 && i != 255).collect();
                assert!(stray.is_empty(), "{scope:?} channel {c}: invented values {stray:?}");
            }
            assert!((mean(&hist[0]) - 255.0 * 3999.0 / 6000.0).abs() < 1.0, "{scope:?} mean {}", mean(&hist[0]));
        }
        // A selection forces the exact count back on the same large document.
        let mut sel = doc.as_ref().clone();
        sel.selection = Some(photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[0.0]));
        sel.selection.as_mut().unwrap().try_write_region(photocraft_geom::Rect::new(0, 0, 2001, 3000), &vec![1.0; 2001 * 3000]).unwrap();
        let masked = compute_histograms(&sel, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert_eq!(masked.level, 1, "a masked count samples the mask in document space");
        assert_eq!(masked.pixel_count, 2001 * 3000);
        assert_eq!(masked[0][0], 2001 * 3000, "the selected half is black");
    }

    /// `split_doc` (black columns `0..split`, white after) plus an Invert adjustment layer whose mask
    /// reveals only columns `split..w`. Returns the session and the adjustment layer.
    fn masked_adjustment(w: u32, h: u32, split: u32, mask_enabled: bool) -> (photocraft_engine::Session, LayerId) {
        let mut s = split_doc(w, h, split, None);
        s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("hide-left", |doc, active| {
            let m = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
            m.surface.fill_rect(photocraft_geom::Rect::new(0, 0, split as i32, h as i32), &[0.0]);
            m.enabled = mask_enabled;
            Ok(())
        })
        .unwrap();
        (s, id)
    }

    /// #12247: the histogram of the image below an adjustment layer counts only what its mask reveals.
    #[test]
    fn masked_adjustment_histogram_counts_only_the_revealed_area() {
        let (s, id) = masked_adjustment(64, 64, 32, true);
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(hist.level, 1);
        assert_eq!(hist[0][255], 32 * 64, "the white half");
        assert_eq!(hist[0][0], 0, "the hidden black half is not counted");
    }

    #[test]
    fn selection_and_adjustment_mask_intersect_for_histogram_counts() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.execute("select.rect", json!({"x": 16, "y": 0, "width": 32, "height": 64})).unwrap();
        let doc = &s.active().unwrap().doc;
        let source = HistSource::BelowLayer(id);
        let selected = compute_histograms(doc, source, ToneSpace::Rgb, HistScope::Selection);
        assert_eq!(selected.pixel_count, 16 * 64);
        assert_eq!((selected[0][0], selected[0][255]), (0, 16 * 64));

        let whole = compute_histograms(doc, source, ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(whole.pixel_count, 32 * 64);
        assert_eq!((whole[0][0], whole[0][255]), (0, 32 * 64));
    }

    #[test]
    fn disabled_mask_counts_everything() {
        let (s, id) = masked_adjustment(64, 64, 32, false);
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!((hist[0][0], hist[0][255]), (32 * 64, 32 * 64));
    }

    #[test]
    fn masked_adjustment_histogram_counts_only_the_revealed_area_on_the_proxy_path() {
        let (s, id) = masked_adjustment(6000, 3000, 3000, true);
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert!(hist.level > 1, "a proxy stood in, level {}", hist.level);
        assert!(hist[0][255] > 0, "the revealed white half is counted");
        assert_eq!(hist[0][0], 0, "the hidden black half is not counted");
    }

    #[test]
    fn fully_hidden_mask_gives_empty_bins() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("hide-all", |doc, active| {
            let m = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
            m.surface.fill_rect(photocraft_geom::Rect::new(0, 0, 64, 64), &[0.0]);
            Ok(())
        })
        .unwrap();
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(hist[0], [0; 256]);
    }

    /// An adjustment whose pixel mask reveals all and whose vector mask covers only the white right half.
    fn vector_masked_adjustment(w: u32, h: u32, split: u32) -> (photocraft_engine::Session, LayerId) {
        let (mut s, id) = masked_adjustment(w, h, split, false);
        s.edit("vector-right", |doc, active| {
            let l = doc.layer_mut(active.unwrap()).unwrap();
            l.mask = None;
            let path = photocraft_vector::shapes::rect(f64::from(split), 0.0, f64::from(w - split), f64::from(h));
            l.vector_mask = Some(photocraft_doc::vector::VectorMask::new(path));
            Ok(())
        })
        .unwrap();
        (s, id)
    }

    /// #12325 review: a pixel mask that reveals on its own (0.6) is still multiplied by an enabled
    /// vector mask: one reading 0.6 outside its path leaves 0.36, which the compositor still blends
    /// in, so everything counts; one at full density reads 0 outside its path and hides everything.
    #[test]
    fn a_pixel_mask_that_reveals_alone_still_counts_with_an_enabled_vector_mask() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("faint-pixel-mask", |doc, active| {
            let l = doc.layer_mut(active.unwrap()).unwrap();
            let m = l.mask.as_mut().unwrap();
            m.surface = photocraft_doc::Surface::with_default(photocraft_doc::PixelFormat::GRAY8, &[0.6]);
            Ok(())
        })
        .unwrap();
        let source = HistSource::BelowLayer(id);
        let alone = compute_histograms(&s.active().unwrap().doc, source, ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(alone.pixel_count, 64 * 64, "the pixel mask alone reveals everything");
        s.edit("faint-vector-mask", |doc, active| {
            let l = doc.layer_mut(active.unwrap()).unwrap();
            let mut v = photocraft_doc::vector::VectorMask::new(photocraft_vector::shapes::rect(1000.0, 1000.0, 1.0, 1.0));
            v.density = 0.4; // outside its path a vector mask reads 1 - density = 0.6
            l.vector_mask = Some(v);
            Ok(())
        })
        .unwrap();
        let both = compute_histograms(&s.active().unwrap().doc, source, ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(both.pixel_count, 64 * 64, "0.6 x 0.6 = 0.36 still blends the adjustment in");
        s.edit("opaque-vector-mask", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().vector_mask.as_mut().unwrap().density = 1.0;
            Ok(())
        })
        .unwrap();
        let hidden = compute_histograms(&s.active().unwrap().doc, source, ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(hidden.pixel_count, 0, "0.6 x 0 is hidden");
    }

    /// #12325 review: each mask alone reveals (0.02 is above the 8-bit cutoff of 0.5/255), but the
    /// compositor multiplies them: 0.02 x 0.02 = 0.0004 is below it, so nothing is blended in and
    /// nothing counts. The pixel mask must not be skipped as "reveals all" next to a vector mask.
    #[test]
    fn two_faint_masks_whose_product_is_below_the_cutoff_count_nothing() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("faint-masks", |doc, active| {
            let l = doc.layer_mut(active.unwrap()).unwrap();
            l.mask.as_mut().unwrap().surface = photocraft_doc::Surface::with_default(photocraft_doc::PixelFormat::GRAY8, &[0.02]);
            let mut v = photocraft_doc::vector::VectorMask::new(photocraft_vector::shapes::rect(1000.0, 1000.0, 1.0, 1.0));
            v.density = 0.98; // outside its path a vector mask reads 1 - density = 0.02
            l.vector_mask = Some(v);
            Ok(())
        })
        .unwrap();
        let source = HistSource::BelowLayer(id);
        let both = compute_histograms(&s.active().unwrap().doc, source, ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(both.pixel_count, 0, "0.02 x 0.02 is below the cutoff, so the adjustment is not blended in");
        s.edit("no-vector-mask", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().vector_mask = None;
            Ok(())
        })
        .unwrap();
        let alone = compute_histograms(&s.active().unwrap().doc, source, ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(alone.pixel_count, 64 * 64, "the 0.02 pixel mask alone still reveals everything");
    }
    #[test]
    fn vector_mask_limits_the_counted_area() {
        let (s, id) = vector_masked_adjustment(64, 64, 32);
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(hist.level, 1);
        assert_eq!((hist[0][0], hist[0][255]), (0, 32 * 64));
    }

    /// A large document is still counted on the proxy, with the vector mask scaled to it: only the
    /// revealed right half counts (a canvas-wide mask would exceed its budget on huge documents
    /// and fall back to a constant that hides everything).
    #[test]
    fn vector_mask_on_a_large_document_is_scaled_to_the_proxy() {
        let (s, id) = vector_masked_adjustment(6000, 3000, 3000);
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert!(hist.level > 1);
        // Factor 7: an 858 × 429 proxy whose columns 429..=857 sample the white half; the mask is
        // read at the sampled pixels, so it reveals exactly those columns.
        assert_eq!((hist[0][0], hist[0][255]), (0, 429 * 429));
    }

    /// The vector mask lines up with the pixel each proxy pixel samples: an edge just past a
    /// multiple of the factor hides the proxy column whose sampled pixel it hides.
    #[test]
    fn a_proxied_vector_mask_edge_follows_the_sampled_pixels() {
        // Black left of 3000, white right; the mask reveals from 2997, so black 2997..3000 shows
        // at full size, but no proxy column samples it (column 428 samples 2996, 429 samples 3003).
        let (mut s, id) = vector_masked_adjustment(6000, 3000, 3000);
        s.edit("from-2997", |doc, _| {
            let path = photocraft_vector::shapes::rect(2997.0, 0.0, 3003.0, 3000.0);
            doc.layer_mut(id).unwrap().vector_mask = Some(photocraft_doc::vector::VectorMask::new(path));
            Ok(())
        })
        .unwrap();
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert!(hist.level > 1);
        assert_eq!(hist[0][0], 0, "column 428 samples hidden pixel 2996");
        assert_eq!(hist[0][255], 429 * 429);
    }

    /// A feather is read from the compositor's combined mask, reduced onto the proxy: a large
    /// document keeps its cache level and still counts only what is revealed.
    #[test]
    fn a_feathered_mask_on_a_large_document_is_counted_on_the_proxy() {
        let (mut s, id) = masked_adjustment(6000, 3000, 3000, true);
        s.edit("feather", |doc, _| {
            doc.layer_mut(id).unwrap().mask.as_mut().unwrap().feather = 2.0;
            Ok(())
        })
        .unwrap();
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert!(hist.level > 1, "level {}", hist.level);
        // Factor 7 (858 × 429 proxy): a 2-pixel feather reaches at most the proxy column at the
        // edge on the black side, which the compositor faintly adjusts too.
        assert!(hist[0][0] <= 429, "only the edge column of the black half: {}", hist[0][0]);
        assert!(hist[0][255] >= 429 * 429, "the whole white half: {}", hist[0][255]);
    }

    #[test]
    fn a_lost_worker_retries_a_cold_feather_off_the_ui_thread() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("feather", |doc, _| {
            doc.layer_mut(id).unwrap().mask.as_mut().unwrap().feather = 2.0;
            Ok(())
        })
        .unwrap();
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        app.background_jobs = true;
        let ctx = egui::Context::default();
        let st = app.session.active().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        app.tone_hist_job = Some((st.doc.id, id, st.revision, rx));
        drop(tx);
        for time in [0.0, 0.01, 0.02] {
            ctx.begin_pass(egui::RawInput { time: Some(time), ..Default::default() });
            let (hist, current) = input_histograms(&mut app, &ctx, id, ToneSpace::Rgb);
            assert!(!current && hist.ch.is_empty(), "Auto must wait for a worker");
            assert!(app.tone_hist_job.is_none(), "do not spawn on every frame");
            ctx.end_pass().textures_delta.clear();
        }
        ctx.begin_pass(egui::RawInput { time: Some(60.0), ..Default::default() });
        assert!(!input_histograms(&mut app, &ctx, id, ToneSpace::Rgb).1);
        assert!(app.tone_hist_job.is_some(), "resume on a worker after backoff");
        ctx.end_pass().textures_delta.clear();
        for _ in 0..2000 {
            if let (h, true) = input_histograms(&mut app, &ctx, id, ToneSpace::Rgb) {
                assert!(h[0][0] > 0 && h[0][0] < h[0][255], "the feather reveals only the black edge");
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the retry never landed");
    }

    #[test]
    fn a_background_count_keeps_the_mask_of_its_snapshot() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("hide", |doc, _| {
            doc.layer_mut(id).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        app.background_jobs = true;
        let ctx = egui::Context::default();
        assert!(!input_histograms(&mut app, &ctx, id, ToneSpace::Rgb).1);
        // Edit before polling the first count. It must not be tagged with the new mask.
        app.session
            .edit("reveal all", |doc, _| {
                doc.layer_mut(id).unwrap().mask.as_mut().unwrap().surface.fill_rect(photocraft_geom::Rect::new(0, 0, 64, 64), &[1.0]);
                Ok(())
            })
            .unwrap();
        app.session.active_mut().unwrap().last_damage = Some(photocraft_geom::Rect::EMPTY);
        for _ in 0..2000 {
            if let (h, true) = input_histograms(&mut app, &ctx, id, ToneSpace::Rgb) {
                assert_eq!((h[0][0], h[0][255]), (32 * 64, 32 * 64));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the updated mask count never landed");
    }

    /// Editing the mask of a hidden adjustment changes no pixels, yet changes what is counted.
    #[test]
    fn a_hidden_adjustment_does_not_keep_the_histogram_on_no_damage() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("hide", |doc, _| {
            doc.layer_mut(id).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        let first = histograms(&mut app, HistSource::BelowLayer(id), ToneSpace::Rgb);
        assert_eq!((first[0][0], first[0][255]), (0, 32 * 64));
        app.session
            .edit("reveal all", |doc, _| {
                doc.layer_mut(id).unwrap().mask.as_mut().unwrap().surface.fill_rect(photocraft_geom::Rect::new(0, 0, 64, 64), &[1.0]);
                Ok(())
            })
            .unwrap();
        app.session.active_mut().unwrap().last_damage = Some(photocraft_geom::Rect::EMPTY);
        let after = histograms(&mut app, HistSource::BelowLayer(id), ToneSpace::Rgb);
        assert_eq!((after[0][0], after[0][255]), (32 * 64, 32 * 64));
    }

    /// The same holds when the counted channel is a hidden layer's mask: editing it changes no
    /// pixels, but the mask's histogram is counted again.
    #[test]
    fn a_hidden_layer_mask_channel_is_recounted_on_no_damage() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("hide", |doc, _| {
            doc.layer_mut(id).unwrap().visible = false;
            Ok(())
        })
        .unwrap();
        let source = HistSource::Channel { layer: id, surface: photocraft_engine::channel_cmds::GraySurface::LayerMask };
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        let first = histograms(&mut app, source, ToneSpace::Rgb);
        // A revision that changes neither pixels nor the mask keeps the counts.
        app.session
            .edit("rename", |doc, _| {
                doc.layer_mut(id).unwrap().name = "renamed".into();
                Ok(())
            })
            .unwrap();
        app.session.active_mut().unwrap().last_damage = Some(photocraft_geom::Rect::EMPTY);
        let first = {
            let kept = histograms(&mut app, source, ToneSpace::Rgb);
            assert!(Arc::ptr_eq(&first, &kept), "an unchanged mask keeps the cached counts");
            kept
        };
        assert_eq!(first[0][0], 32 * 64, "the hidden half of the mask");
        app.session
            .edit("reveal all", |doc, _| {
                doc.layer_mut(id).unwrap().mask.as_mut().unwrap().surface.fill_rect(photocraft_geom::Rect::new(0, 0, 64, 64), &[1.0]);
                Ok(())
            })
            .unwrap();
        app.session.active_mut().unwrap().last_damage = Some(photocraft_geom::Rect::EMPTY);
        let after = histograms(&mut app, source, ToneSpace::Rgb);
        assert_eq!((after[0][0], after[0][255]), (0, 64 * 64));
        // An unchanged revision keeps the counts without fingerprinting the mask again.
        assert!(Arc::ptr_eq(&after, &histograms(&mut app, source, ToneSpace::Rgb)));
    }

    /// Every counted plane kind is fingerprinted, even an alpha channel or the quick mask, whose
    /// edits today always damage the composite: forced empty damage shows the fingerprint alone
    /// keeps or drops the counts.
    #[test]
    fn an_alpha_channel_edited_with_no_damage_is_recounted() {
        use photocraft_engine::channel_cmds::GraySurface;
        plane_edited_with_no_damage_is_recounted(GraySurface::Alpha(0), |doc| &mut doc.channels[0].surface);
        plane_edited_with_no_damage_is_recounted(GraySurface::QuickMask, |doc| &mut doc.quick_mask.as_mut().unwrap().surface);
    }

    fn plane_edited_with_no_damage_is_recounted(
        surface: photocraft_engine::channel_cmds::GraySurface,
        plane: fn(&mut Document) -> &mut photocraft_raster::Surface,
    ) {
        let (s, id) = masked_adjustment(64, 64, 32, true);
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        app.session
            .edit("planes", |doc, _| {
                let mut sf = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(
                    photocraft_color::ColorMode::Grayscale,
                    photocraft_color::SampleType::U8,
                    false,
                ));
                sf.fill_rect(photocraft_geom::Rect::new(0, 0, 64, 64), &[0.0]);
                doc.channels.push(photocraft_doc::AlphaChannel::new("Alpha 1", sf.clone()));
                doc.quick_mask = Some(photocraft_doc::AlphaChannel::new("Quick Mask", sf));
                Ok(())
            })
            .unwrap();
        let source = HistSource::Channel { layer: id, surface };
        let first = histograms(&mut app, source, ToneSpace::Rgb);
        assert_eq!(first[0][0], 64 * 64);
        app.session
            .edit("rename", |doc, _| {
                doc.layer_mut(id).unwrap().name = "renamed".into();
                Ok(())
            })
            .unwrap();
        app.session.active_mut().unwrap().last_damage = Some(photocraft_geom::Rect::EMPTY);
        assert!(Arc::ptr_eq(&first, &histograms(&mut app, source, ToneSpace::Rgb)), "an unchanged plane keeps the counts");
        app.session
            .edit("fill plane", |doc, _| {
                plane(doc).fill_rect(photocraft_geom::Rect::new(0, 0, 64, 64), &[1.0]);
                Ok(())
            })
            .unwrap();
        app.session.active_mut().unwrap().last_damage = Some(photocraft_geom::Rect::EMPTY);
        let after = histograms(&mut app, source, ToneSpace::Rgb);
        assert_eq!((after[0][0], after[0][255]), (0, 64 * 64));
    }

    /// A feathered mask is counted as the compositor blurs it: a two-pixel revealed stripe is
    /// counted as painted, and a feather spreads it over more pixels, each partly revealed.
    #[test]
    fn feathered_mask_is_counted_as_rendered() {
        let stripe = |feather: f32| {
            let (mut s, id) = masked_adjustment(64, 64, 32, true);
            s.edit("stripe", |doc, active| {
                let m = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
                m.surface.fill_rect(photocraft_geom::Rect::new(0, 0, 64, 64), &[0.0]);
                m.surface.fill_rect(photocraft_geom::Rect::new(40, 0, 42, 64), &[1.0]);
                m.feather = feather;
                Ok(())
            })
            .unwrap();
            compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput)
        };
        let sharp = stripe(0.0);
        assert_eq!((sharp[0][0], sharp[0][255]), (0, 2 * 64));
        let soft = stripe(8.0);
        assert_eq!(soft.level, 1);
        assert!(soft.pixel_count < 64 * 64, "far from the stripe the mask still hides: {}", soft.pixel_count);
        assert!(soft[0][255] > 2 * 64, "the feather widens the stripe: {}", soft[0][255]);
    }

    /// Partial coverage still counts: the compositor applies the adjustment at a quarter strength
    /// under a 25% mask, so Auto must measure that area, not treat it as hidden.
    #[test]
    fn a_partly_revealing_mask_counts_its_area() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("quarter", |doc, active| {
            let m = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
            m.surface.fill_rect(photocraft_geom::Rect::new(32, 0, 64, 64), &[0.25]);
            Ok(())
        })
        .unwrap();
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!((hist[0][0], hist[0][255]), (0, 32 * 64), "the 25% white half counts, the black half stays hidden");
    }

    /// A feather blur leaves f32 residue past its edge; downstream of a revealed stripe on the
    /// black half, the white half the mask hides stays uncounted.
    #[test]
    fn hidden_pixels_past_a_feathered_edge_stay_uncounted() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("left-stripe", |doc, active| {
            let m = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
            m.surface.fill_rect(photocraft_geom::Rect::new(0, 0, 64, 64), &[0.0]);
            m.surface.fill_rect(photocraft_geom::Rect::new(8, 0, 10, 64), &[1.0]);
            m.feather = 2.0;
            Ok(())
        })
        .unwrap();
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert!(hist[0][0] > 0, "the feathered stripe counts");
        assert_eq!(hist[0][255], 0, "22 pixels past the edge the white half stays hidden");
    }

    /// A black mask at 99.9% density blends in 0.1%, which no 8-bit output shows: nothing counts.
    #[test]
    fn a_practically_black_mask_counts_nothing() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("near-black", |doc, active| {
            let m = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
            m.surface = photocraft_doc::Surface::with_default(photocraft_doc::PixelFormat::GRAY8, &[0.0]);
            m.density = 0.999;
            Ok(())
        })
        .unwrap();
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(hist.pixel_count, 0);
    }

    #[test]
    fn a_faint_dissolve_mask_counts_exactly_the_pixels_the_compositor_inverts() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("faint-dissolve", |doc, _| {
            let l = doc.layer_mut(id).unwrap();
            l.blend = BlendMode::Dissolve;
            let mut mask = photocraft_doc::LayerMask::hide_all();
            mask.density = 0.999;
            l.mask = Some(mask);
            Ok(())
        })
        .unwrap();
        let doc = &s.active().unwrap().doc;
        let output = photocraft_compose::render(doc, doc.bounds());
        let (rows, _) = output.px.as_chunks::<64>();
        let black = rows.iter().flat_map(|r| &r[..32]).filter(|p| p[0] == 1.0).count();
        let white = rows.iter().flat_map(|r| &r[32..]).filter(|p| p[0] == 0.0).count();
        assert!(black + white > 0, "Dissolve inverts some pixels through the faint mask");
        let hist = compute_histograms(doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!((hist[0][0], hist[0][255]), (black as u32, white as u32));
    }

    #[test]
    fn dissolves_count_the_same_input_with_or_without_a_reveal_all_mask() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("partial-dissolve", |doc, _| {
            let layer = doc.layer_mut(id).unwrap();
            layer.blend = BlendMode::Dissolve;
            layer.opacity = 0.5;
            layer.mask = Some(photocraft_doc::LayerMask::reveal_all());
            Ok(())
        })
        .unwrap();
        let source = HistSource::BelowLayer(id);
        let before = compute_histograms(&s.active().unwrap().doc, source, ToneSpace::Rgb, HistScope::WholeInput);
        assert!(before.pixel_count > 0 && before.pixel_count < 64 * 64, "Dissolve applies to part of the canvas");
        s.edit("remove-mask", |doc, _| {
            doc.layer_mut(id).unwrap().mask = None;
            Ok(())
        })
        .unwrap();
        let after = compute_histograms(&s.active().unwrap().doc, source, ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(before.ch, after.ch, "removing an all-white mask leaves the input bins unchanged");
        assert_eq!(before.pixel_count, after.pixel_count);
    }

    #[test]
    fn masked_histograms_are_recounted_after_scratch_read_transitions() {
        let (s, id) = masked_adjustment(64, 64, 32, true);
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        let source = HistSource::BelowLayer(id);
        let first = histograms(&mut app, source, ToneSpace::Rgb);
        crate::scratch_reads::tests::simulate_read_error_transition();
        let failed = histograms(&mut app, source, ToneSpace::Rgb);
        assert!(!Arc::ptr_eq(&first, &failed));
        crate::scratch_reads::tests::simulate_read_error_transition();
        let recovered = histograms(&mut app, source, ToneSpace::Rgb);
        assert!(!Arc::ptr_eq(&failed, &recovered));
        assert!(Arc::ptr_eq(&recovered, &histograms(&mut app, source, ToneSpace::Rgb)));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_unreadable_target_gives_the_dialog_no_samples() {
        use photocraft_raster::spill;

        // Scratch configuration is process-wide. Damage only this child's temporary file.
        const CHILD: &str = "PHOTOCRAFT_TONE_SCRATCH_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tone::tests::an_unreadable_target_gives_the_dialog_no_samples"])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success(), "isolated scratch test failed: {status}");
            return;
        }

        use photocraft_geom::{Rect, TILE_SIZE};
        let s = split_doc(TILE_SIZE as u32 * 2, 64, TILE_SIZE as u32, None);
        let id = s.active().unwrap().active_layer.unwrap();
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        let doc = Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
        let dir = tempfile::tempdir().unwrap();
        spill::use_test_volume_space();
        spill::configure_for_tests(dir.path(), 64 << 20).unwrap();
        // Tiles spilled during session setup retain their original backing file. Create
        // both inputs under this test's scratch directory before forcing them to disk.
        let mut paint = photocraft_raster::Surface::new(photocraft_doc::PixelFormat::RGBA8);
        paint.fill_rect(Rect::new(0, 0, TILE_SIZE, 64), &[0.0, 0.0, 0.0, 1.0]);
        *doc.layer_mut(id).unwrap().surface_mut().unwrap() = paint;
        let bg = doc.layers[0].id;
        let mut mask = photocraft_doc::LayerMask::reveal_all();
        mask.surface.fill_rect(Rect::new(0, 0, 32, 64), &[0.0]);
        let background = doc.layer_mut(bg).unwrap();
        *background.surface_mut().unwrap() = photocraft_raster::Surface::with_default(photocraft_doc::PixelFormat::RGBA8, &[1.0; 4]);
        background.mask = Some(mask);
        spill::evict_all_for_tests();
        assert_eq!(spill::stats().resident_bytes, 0);
        use std::io::{Read, Seek, Write};
        let mut file = spill::scratch_handle_for_tests().unwrap();
        file.rewind().unwrap();
        let mut original = Vec::new();
        file.read_to_end(&mut original).unwrap();
        file.set_len(0).unwrap();
        // The selection stays resident in the healthy right tile.
        let mut selection = photocraft_raster::Surface::new(photocraft_doc::PixelFormat::GRAY8);
        selection.fill_rect(Rect::new(TILE_SIZE, 0, TILE_SIZE + 32, 64), &[1.0]);
        Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).selection = Some(selection);
        let hist = histograms(&mut app, HistSource::Layer(id), ToneSpace::Rgb);
        let doc = &app.session.active().unwrap().doc;
        assert!(doc.layer(id).unwrap().surface().unwrap().region_health(doc.bounds()).is_err());
        assert_eq!(hist.pixel_count, 0, "placeholder pixels are not samples");
        assert_eq!(hist[0], [0; 256]);
        let masked = histograms(&mut app, HistSource::Layer(bg), ToneSpace::Rgb);
        let doc = &app.session.active().unwrap().doc;
        let layer = doc.layer(bg).unwrap();
        assert!(layer.surface().unwrap().scratch_health().is_ok());
        assert!(layer.mask.as_ref().unwrap().surface.scratch_health().is_err());
        assert_eq!(masked.pixel_count, 0, "an unreadable mask invalidates the count");
        for target in [id, bg] {
            let selected = histograms_with_scope(&mut app, HistSource::Layer(target), ToneSpace::Rgb, HistScope::Selection);
            assert_eq!(selected.pixel_count, 32 * 64, "the unreadable tile is outside the selection");
            assert!(app.tone_hist.is_none());
        }
        let doc = Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
        doc.layer_mut(id).unwrap().effects.items.push(photocraft_doc::Effect::default_drop_shadow());
        let shadow = histograms_with_scope(&mut app, HistSource::Layer(id), ToneSpace::Rgb, HistScope::Selection);
        assert_eq!(shadow.pixel_count, 0, "a shadow can reach the selection from the unreadable adjacent tile");
        let doc = Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
        doc.layer_mut(bg).unwrap().mask.as_mut().unwrap().enabled = false;
        let unmasked = histograms(&mut app, HistSource::Layer(bg), ToneSpace::Rgb);
        assert_eq!(unmasked[0][255], TILE_SIZE as u32 * 2 * 64, "a disabled mask is not an input");

        // A failed opening snapshot can recover without retargeting or reopening Levels.
        let doc = Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
        doc.layer_mut(id).unwrap().effects.items.clear();
        let dialog = crate::adjust_dialog::open(&mut app, "image.adjustments.levels").unwrap();
        let setup = app.adjust_open.as_ref().unwrap().setup.clone();
        assert_eq!(setup.lock().unwrap().histograms[0], [0; 256]);
        let params = crate::adjust_dialog::command_params(&app, dialog);
        file.rewind().unwrap();
        file.write_all(&original).unwrap();
        file.sync_all().unwrap();
        let doc = &app.session.active().unwrap().doc;
        for (_, tile) in doc.layer(id).unwrap().surface().unwrap().tiles() {
            tile.try_bytes().unwrap();
        }
        let ctx = app.ctx().clone();
        crate::adjust_dialog::take(&mut app, &ctx);
        assert_eq!(setup.lock().unwrap().histograms[0][0], TILE_SIZE as u32 * 64);
        assert_eq!(crate::adjust_dialog::command_params(&app, dialog), params);
        // A combined feather mask lives in the compositor cache, outside the document.
        // Keep the source tile readable and fail only the derived mask before the count.
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        let doc = Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
        let mut mask = photocraft_doc::LayerMask::reveal_all();
        mask.surface.fill_rect(Rect::new(0, 0, 32, 64), &[0.0]);
        mask.feather = 2.0;
        let layer = doc.layer_mut(id).unwrap();
        *layer.surface_mut().unwrap() = photocraft_raster::Surface::with_default(photocraft_doc::PixelFormat::RGBA8, &[1.0; 4]);
        layer.mask = Some(mask);
        let layer = doc.layer(id).unwrap();
        let combined = photocraft_compose::masks::combined_mask(layer, doc.bounds()).unwrap();
        spill::evict_all_for_tests();
        for (_, tile) in layer.mask.as_ref().unwrap().surface.tiles() {
            tile.try_bytes().unwrap();
        }
        file.set_len(0).unwrap();
        assert!(combined.tiles().any(|(_, tile)| tile.try_bytes().is_err()));
        assert!(doc.scratch_health().is_ok());
        let counted = histograms(&mut app, HistSource::Layer(id), ToneSpace::Rgb);
        assert!(counted.ch.is_empty() && app.tone_hist.is_none(), "a failed combined mask is not a valid snapshot");
        spill::configure(None, 0).unwrap();
    }

    #[test]
    fn a_document_scratch_transition_keeps_the_dialogs_healthy_layer_snapshot() {
        let s = split_doc(64, 64, 32, None);
        let source = HistSource::Layer(s.active().unwrap().active_layer.unwrap());
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        let scratch = crate::scratch_reads::generation();
        crate::scratch_reads::tests::simulate_read_error_transition();
        let snapshot = histograms_since(&mut app, source, ToneSpace::Rgb, HistScope::WholeInput, scratch);
        assert_eq!(snapshot[0][0], 32 * 64, "the dialog keeps the painted half of its target");
        let retry = histograms(&mut app, source, ToneSpace::Rgb);
        assert!(!Arc::ptr_eq(&snapshot, &retry), "a later request must recount");
        assert_eq!(retry.ch, snapshot.ch);
    }

    #[test]
    fn a_scratch_transition_during_a_count_leaves_auto_no_samples_until_retry() {
        let (s, id) = masked_adjustment(64, 64, 32, true);
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        let source = HistSource::BelowLayer(id);
        let scratch = crate::scratch_reads::generation();
        crate::scratch_reads::tests::simulate_read_error_transition();
        let interrupted = histograms_since(&mut app, source, ToneSpace::Rgb, HistScope::WholeInput, scratch);
        assert_eq!(interrupted[0], [0; 256]);
        assert_eq!(interrupted.pixel_count, 0);
        let retry = histograms(&mut app, source, ToneSpace::Rgb);
        assert_eq!(retry[0][255], 32 * 64);
    }

    #[test]
    fn a_faint_multiply_mask_can_round_a_fractional_backdrop_down() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("fractional-backdrop", |doc, _| {
            let paint = doc.layers.iter_mut().rev().find(|l| l.id != id).unwrap();
            paint.opacity = 1.0 - (63.5 + 0.01) / 255.0;
            let mut mask = photocraft_doc::LayerMask::hide_all();
            mask.density = 0.999;
            let adjustment = doc.layer_mut(id).unwrap();
            adjustment.blend = BlendMode::Multiply;
            adjustment.mask = Some(mask);
            Ok(())
        })
        .unwrap();
        let doc = &s.active().unwrap().doc;
        let output = photocraft_compose::render(doc, doc.bounds());
        assert_eq!(output.px[0][0], 63.0 / 255.0, "Multiply rounds the backdrop down");
        let hist = compute_histograms(doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!(hist[0][64], 32 * 64, "count the input, not the blended result");
        assert_eq!(hist.pixel_count, 32 * 64);
    }

    #[test]
    fn faint_dodge_and_burn_masks_follow_the_compositors_pinned_edges() {
        let half_step = 0.5 / 32768.0;
        for (mode, opacity, rendered, count) in [(BlendMode::ColorDodge, 1.0 - half_step, 0.0, 32 * 64), (BlendMode::ColorBurn, half_step, 1.0, 0)] {
            let mut s = split_doc(64, 64, 32, Some(16));
            s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
            let id = s.active().unwrap().active_layer.unwrap();
            s.edit("fractional-backdrop", |doc, _| {
                let paint = doc.layers.iter_mut().rev().find(|l| l.id != id).unwrap();
                paint.opacity = opacity;
                let mut mask = photocraft_doc::LayerMask::hide_all();
                mask.density = 0.99999;
                let adjustment = doc.layer_mut(id).unwrap();
                adjustment.blend = mode;
                adjustment.mask = Some(mask);
                Ok(())
            })
            .unwrap();
            let doc = &s.active().unwrap().doc;
            let output = photocraft_compose::render(doc, doc.bounds());
            assert_eq!(output.px[0][0], rendered, "{mode:?}");
            let hist = compute_histograms(doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
            assert_eq!(hist.pixel_count, count, "{mode:?}");
        }
    }

    #[test]
    fn a_faint_mask_can_cross_a_black_ink_step_in_cmyk() {
        for mode in [BlendMode::Normal, BlendMode::Screen] {
            let mut s = photocraft_engine::Session::new();
            s.execute("file.new", json!({"width": 64, "height": 64, "mode": "cmyk"})).unwrap();
            s.execute("layer.new.layer", json!({})).unwrap();
            let paint = s.active().unwrap().active_layer.unwrap();
            s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
            let id = s.active().unwrap().active_layer.unwrap();
            s.edit("fractional black ink", |doc, _| {
                let layer = doc.layer_mut(paint).unwrap();
                layer.opacity = 1.0 - (63.5 - 0.01) / 255.0;
                layer.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 32, 64), &[0.0, 0.0, 0.0, 1.0, 1.0]);
                let mut mask = photocraft_doc::LayerMask::hide_all();
                mask.density = 0.999;
                let adjustment = doc.layer_mut(id).unwrap();
                adjustment.blend = mode;
                adjustment.mask = Some(mask);
                Ok(())
            })
            .unwrap();
            let doc = &s.active().unwrap().doc;
            let output = photocraft_compose::cmyk::render_cmyk(doc, doc.bounds()).unwrap();
            assert_eq!(output.px[0][3], 191.0 / 255.0, "{mode:?} crosses the black ink boundary");
            let hist = compute_histograms(doc, HistSource::BelowLayer(id), ToneSpace::Cmyk, HistScope::WholeInput);
            assert_eq!(hist.pixel_count, 32 * 64, "only the fractional half can cross a sample boundary");
        }
    }

    #[test]
    fn faint_normal_and_screen_masks_can_round_a_fractional_backdrop_up() {
        for mode in [BlendMode::Normal, BlendMode::Screen] {
            let (mut s, id) = masked_adjustment(64, 64, 32, true);
            s.edit("fractional-backdrop", |doc, _| {
                let paint = doc.layers.iter_mut().rev().find(|l| l.id != id).unwrap();
                paint.opacity = 1.0 - (63.5 - 0.01) / 255.0;
                let mut mask = photocraft_doc::LayerMask::hide_all();
                mask.density = 0.999;
                let adjustment = doc.layer_mut(id).unwrap();
                adjustment.blend = mode;
                adjustment.mask = Some(mask);
                Ok(())
            })
            .unwrap();
            let doc = &s.active().unwrap().doc;
            let output = photocraft_compose::render(doc, doc.bounds());
            assert_eq!(output.px[0][0], 64.0 / 255.0, "{mode:?} crosses the 63-to-64 boundary");
            let hist = compute_histograms(doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
            assert_eq!(hist[0][63], 32 * 64, "count the input before the blend");
            assert_eq!(hist.pixel_count, 32 * 64, "only the fractional half can cross a sample boundary");
        }
    }

    /// #12325 review: the threshold follows the document's depth. The same 0.1% blend that no 8-bit
    /// output shows moves a 16-bit level (rounded to 1/32768) and any 32-bit float value, so there
    /// every pixel counts.
    #[test]
    fn a_faint_mask_counts_only_where_the_depth_shows_it() {
        for (bits, expected) in [(8, 0), (16, 64 * 64), (32, 64 * 64)] {
            let mut s = split_doc(64, 64, 32, Some(bits));
            s.execute("layer.newAdjustmentLayer.levels", json!({})).unwrap();
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            let id = s.active().unwrap().active_layer.unwrap();
            s.edit("faint", |doc, active| {
                let m = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
                m.surface = photocraft_doc::Surface::with_default(photocraft_doc::PixelFormat::GRAY8, &[0.0]);
                m.density = 0.999;
                Ok(())
            })
            .unwrap();
            assert_eq!(s.active().unwrap().doc.depth.bits(), bits);
            let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
            assert_eq!(hist.pixel_count, expected, "{bits}-bit");
        }
    }

    #[test]
    fn a_mask_revealing_everything_counts_everything() {
        let (mut s, id) = masked_adjustment(64, 64, 32, true);
        s.edit("reveal", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().mask = Some(photocraft_doc::LayerMask::reveal_all());
            Ok(())
        })
        .unwrap();
        let hist = compute_histograms(&s.active().unwrap().doc, HistSource::BelowLayer(id), ToneSpace::Rgb, HistScope::WholeInput);
        assert_eq!((hist[0][0], hist[0][255]), (32 * 64, 32 * 64));
    }

    #[test]
    fn image_source_counts_every_pixel() {
        let (s, _) = masked_adjustment(64, 64, 32, true);
        let hist = panel_histograms(&s);
        // The whole composite (no such layer to take a mask from): every pixel counted, here all black.
        assert_eq!(hist[0].iter().sum::<u32>(), 64 * 64);
        assert_eq!(hist[0][0], 64 * 64);
    }
}
