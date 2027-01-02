//! Histograms for the tone editors (Levels, Curves, Threshold) and the Histogram panel.
//!
//! The adjustment editors themselves live in `adjust_editors` and the panel in `histogram_panel`;
//! this module computes and caches the histograms they draw, in the channels of the adjustment's
//! space (RGB, CMYK ink brightness, Lab). The Histogram panel and the Threshold dialog's
//! layer histogram follow the selection. Levels and Curves show the whole input.

use std::sync::Arc;
use std::sync::mpsc::TryRecvError;

use photocraft_doc::adjust::ToneSpace;
use photocraft_doc::{DocId, Document, Layer, LayerContent, LayerId};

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
    /// The panel's Pixels statistic at the counted resolution (exact at level 1). Selected Layer
    /// counts only visible pixels. Entire Image includes transparent ones too.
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
    compute_histograms_at_with(doc, source, space, scope, max_level, true)
}

fn compute_histograms_raw(doc: &Document, source: HistSource, space: ToneSpace, scope: HistScope) -> Histograms {
    compute_histograms_at_with(doc, source, space, scope, MAX_CACHE_LEVEL, false)
}

fn compute_histograms_at_with(doc: &Document, source: HistSource, space: ToneSpace, scope: HistScope, max_level: u32, srgb_f32: bool) -> Histograms {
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
            let surf = match surface {
                photocraft_engine::channel_cmds::GraySurface::LayerMask => doc.layer(layer).and_then(|l| l.mask.as_ref()).map(|m| &m.surface),
                photocraft_engine::channel_cmds::GraySurface::Alpha(i) => doc.channels.get(i).map(|c| &c.surface),
                photocraft_engine::channel_cmds::GraySurface::QuickMask => doc.quick_mask.as_ref().map(|c| &c.surface),
                photocraft_engine::channel_cmds::GraySurface::FilterMask => {
                    doc.layer(layer).and_then(|l| photocraft_engine::mask_view_cmds::viewed_mask(l, true)).map(|m| &m.surface)
                }
            };
            if let Some(s) = surf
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
            (level, pixels) = composite_bins(doc, source, space, scope, max_level, srgb_f32, &mut h);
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
/// count stays at level 1 while its counted region fits within the exact-count limit, and uses
/// the proxy otherwise (see [`composite_bins`]).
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

/// The region of `doc` that can contribute to a composite histogram: a selection whose default
/// reads as unselected (marquee/lasso masks) can only pass the ≥ ½ threshold inside its content
/// bounds, so only that fraction of the canvas needs compositing; an inverted selection (default
/// selected) or no selection scans the whole canvas.
fn selection_region(doc: &Document) -> photocraft_geom::Rect {
    match &doc.selection {
        Some(m) if m.default_pixel().iter().all(|&v| v < 0.5) => m.content_bounds().intersect(&doc.bounds()),
        _ => doc.bounds(),
    }
}

/// Bins of the composited image below (`BelowLayer`), up to (`UpTo`) or of one layer alone
/// (`Layer`), in `space`, then luminosity in the last of `h`, counting the whole input or only
/// the selected pixels per `scope`. Only Selected Layer excludes transparent pixels from the
/// total. Returns the cache level counted (see [`cache_level`]): 1 when every document pixel
/// was counted, higher when a downsampled proxy stood in (like Photoshop's histogram cache
/// levels). A masked count stays exact (level 1) while the selection's counted region fits within
/// the exact-count limit, and otherwise counts the proxy document with its downsampled mask
/// (falling back to level 1 if a sparse selection misses every proxy sample).
///
/// The pixels are counted as they are, never blended: an area-averaged thumbnail invented greys
/// that aren't in the image wherever an edge fell inside one of its cells (#6538). Documents up to
/// [`photocraft_compose::PROXY_THUMBNAIL_PIXELS`] (and those a proxy can't reduce faithfully) are
/// composited in bands and counted exactly, which costs what the thumbnail did (it reduced the
/// same full composite). Larger ones count a nearest-neighbour proxy composite of about the old
/// thumbnail's work: it only holds values the layers have.
fn composite_bins(doc: &Document, source: HistSource, space: ToneSpace, scope: HistScope, max_level: u32, srgb_f32: bool, h: &mut [[u32; 256]]) -> (u32, u64) {
    let mut pixels = 0u64;
    let encode_srgb = srgb_f32 && encodes_srgb(doc);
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
    if scope == HistScope::WholeInput {
        d.selection = None;
    }
    let full_region = selection_region(&d);
    if full_region.is_empty() {
        return (1, pixels);
    }
    // Count at full resolution while the counted region fits within the exact-count limit (so
    // small selections on big documents stay exact). Larger selections use the proxy document,
    // which scales the selection mask alongside the layers.
    let level = if full_region.size().area() > exact_limit() { cache_level(&d, max_level) } else { 1 };
    let d = if level > 1 { photocraft_compose::proxy::proxy_document(&d, proxy_factor(&d, level)) } else { d };
    let region = if level > 1 { selection_region(&d) } else { full_region };
    if region.is_empty() {
        // A sparse selection with large bounds can miss every nearest-neighbour proxy sample;
        // fall back to exact counting so we never report 0 for a non-empty selection.
        if level > 1 && d.selection.is_some() {
            return composite_bins(doc, source, space, scope, 1, srgb_f32, h);
        }
        return (level, pixels);
    }
    let sel = d.selection.as_ref();
    let visible_only = matches!((source, scope), (HistSource::Layer(_), HistScope::Selection));
    let _ = photocraft_compose::render_bands(&d, region, 0, |band| -> Result<(), ()> {
        // Selection coverage per band pixel (≥ ½ counts), sampled in `d`'s coordinate space
        // (document coordinates at level 1, proxy coordinates when `level > 1`).
        let sel_pass: Option<Vec<bool>> = sel.map(|m| {
            let w = band.rect.width().max(1) as usize;
            band.px.iter().enumerate().map(|(i, _)| m.sample_channel(band.rect.x0 + (i % w) as i32, band.rect.y0 + (i / w) as i32, 0) >= 0.5).collect()
        });
        #[cfg(not(target_arch = "wasm32"))]
        let (part, n) = {
            use rayon::prelude::*;
            let count = |px: &[[f32; 4]], mask: Option<&[bool]>| {
                let mut part = vec![[0u32; 256]; h.len()];
                let mut n = 0u64;
                count_pixels(px, mask, space, encode_srgb, visible_only, &mut part, &mut n);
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
            count_pixels(&band.px, sel_pass.as_deref(), space, encode_srgb, visible_only, &mut part, &mut n);
            (part, n)
        };
        pixels = pixels.saturating_add(n);
        for (dst, src) in h.iter_mut().zip(&part) {
            for (a, b) in dst.iter_mut().zip(src) {
                *a = a.saturating_add(*b);
            }
        }
        Ok(())
    });
    // If the proxy sampled only sub-½ mask values (or only transparent pixels on a masked layer),
    // fall back to exact counting; `h` is still untouched because nothing passed.
    if level > 1 && sel.is_some() && pixels == 0 {
        return composite_bins(doc, source, space, scope, 1, srgb_f32, h);
    }
    (level, pixels)
}

/// Whether the Histogram panel counts `doc` as sRGB-encoded levels: a 32-bit RGB document, whose composite is linear.
pub(crate) fn encodes_srgb(doc: &Document) -> bool {
    doc.depth == photocraft_color::SampleType::F32 && doc.mode == photocraft_color::ColorMode::Rgb
}

/// A 32-bit RGB composite channel `v` as the Histogram panel counts it: clamped to 0..1 (NaN reads 0) and
/// sRGB-encoded. The Color Sampler markers use it too, so a marker sits on its histogram bin.
pub(crate) fn srgb_level(v: f32) -> f32 {
    photocraft_color::convert::linear_to_srgb(if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) })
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
/// [`HistScope::Selection`]). Only the total depends on `visible_only`, never the bins.
fn count_pixels(px: &[[f32; 4]], sel: Option<&[bool]>, space: ToneSpace, encode_srgb: bool, visible_only: bool, h: &mut [[u32; 256]], n: &mut u64) {
    let encode = |v: f32| if encode_srgb { srgb_level(v) } else { v.clamp(0.0, 1.0) };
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
        if !visible_only || p[3] > 0.0 {
            *n = n.saturating_add(1);
        }
        // Skips NaN alpha too.
        if p[3].is_nan() || p[3] <= 0.0 {
            continue;
        }
        let rgb = [p[0], p[1], p[2]].map(encode);
        add(lum_at, bin(rgb.iter().zip(LUMINOSITY).map(|(v, w)| v * w).sum()));
        match space {
            ToneSpace::Rgb => {
                let q = rgb.map(bin);
                for (c, v) in q.iter().enumerate() {
                    add(c + 1, *v);
                }
                add(0, (q[0] + q[1] + q[2]) / 3);
            }
            ToneSpace::Cmyk => {
                let ink = photocraft_color::convert::rgb_to_cmyk(rgb);
                for (c, v) in ink.iter().enumerate() {
                    add(c + 1, bin(1.0 - v));
                }
                add(0, bin(1.0 - ink.iter().sum::<f32>() / 4.0));
            }
            ToneSpace::Lab => {
                let l = photocraft_color::convert::srgb_to_lab(rgb);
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

/// Adjustment-layer editors show their whole input, even with a selection.
pub fn histograms(app: &mut PhotocraftApp, source: HistSource, space: ToneSpace) -> Arc<Histograms> {
    histograms_with_scope(app, source, space, HistScope::WholeInput)
}

/// Selection changes keep the pixels (#125), so a masked histogram must also match the
/// current selection before it can be reused across revisions.
pub(crate) fn histograms_with_scope(app: &mut PhotocraftApp, source: HistSource, space: ToneSpace, scope: HistScope) -> Arc<Histograms> {
    if let Some(h) = cached(app, source, space, scope) {
        return h;
    }
    let Some(st) = app.session.active() else { return Arc::new(Histograms::default()) };
    let (doc_id, rev) = (st.doc.id, st.revision);
    let t0 = crate::gpu_canvas::now_ms();
    let h = Arc::new(compute_histograms_raw(&st.doc, source, space, scope));
    app.perf.span("histogram", crate::gpu_canvas::now_ms() - t0);
    app.tone_hist = Some((doc_id, source.layer(), rev, h.clone()));
    h
}

/// The kept histograms, when they are the ones asked for and no pixel changed since.
fn cached(app: &mut PhotocraftApp, source: HistSource, space: ToneSpace, scope: HistScope) -> Option<Arc<Histograms>> {
    let st = app.session.active()?;
    let (doc_id, rev) = (st.doc.id, st.revision);
    let sel = if scope == HistScope::Selection { selection_key(&st.doc) } else { 0 };
    let want = tag(source, space, scope, sel);
    if let Some((d, l, r, h)) = app.tone_hist.as_mut()
        && *d == doc_id
        && *l == source.layer()
        && (*r == rev || pixels_kept_since(st, *r))
        && h.tag == want
    {
        *r = rev;
        return Some(h.clone());
    }
    None
}

/// A count on a worker thread: its document, layer and revision, and the histograms with the
/// milliseconds they took.
pub(crate) type ToneJob = (DocId, LayerId, u64, std::sync::mpsc::Receiver<(Arc<Histograms>, f64)>);

/// [`histograms`] of what `layer` receives, for a panel that is drawn all the time: counted on a
/// worker thread, so a large document doesn't stop the window (#11559). Also returns whether they
/// are current: until the count lands they are the last ones of this layer, or empty.
pub fn input_histograms(app: &mut PhotocraftApp, ctx: &egui::Context, layer: LayerId, space: ToneSpace) -> (Arc<Histograms>, bool) {
    let source = HistSource::BelowLayer(layer);
    let landed = app.tone_hist_job.as_ref().map(|job| job.3.try_recv());
    match landed {
        Some(Ok((h, ms))) => {
            app.perf.span("histogram", ms);
            app.tone_hist = app.tone_hist_job.take().map(|(doc, layer, rev, _)| (doc, layer, rev, h));
        }
        // The worker died: count here, so that its failure shows as it would without a worker.
        Some(Err(TryRecvError::Disconnected)) => {
            app.tone_hist_job = None;
            return (histograms(app, source, space), true);
        }
        _ => {}
    }
    if let Some(h) = cached(app, source, space, HistScope::WholeInput) {
        return (h, true);
    }
    // One count at a time, whichever layer it is for: quick changes don't pile up.
    if app.tone_hist_job.is_none() {
        let job = app.session.active().filter(|_| app.background_jobs).and_then(|st| {
            let (tx, rx) = std::sync::mpsc::channel();
            let doc = st.doc.clone();
            let count = move || {
                let t0 = crate::gpu_canvas::now_ms();
                let h = Arc::new(compute_histograms_raw(&doc, source, space, HistScope::WholeInput));
                let _ = tx.send((h, crate::gpu_canvas::now_ms() - t0));
            };
            std::thread::Builder::new().name("tone-histogram".into()).spawn(count).ok()?;
            Some((st.doc.id, layer, st.revision, rx))
        });
        if job.is_none() {
            return (histograms(app, source, space), true);
        }
        app.tone_hist_job = job;
    }
    // As in the Histogram panel: a worker thread cannot wake one settled region.
    craft::ui::runtime::frame::request_repaint_after(ctx, 0.03);
    let doc = app.session.active().map(|st| st.doc.id);
    let want = tag(source, space, HistScope::WholeInput, 0);
    let last = app.tone_hist.as_ref().filter(|(d, _, _, h)| Some(*d) == doc && h.tag == want);
    (last.map(|(.., h)| h.clone()).unwrap_or_default(), false)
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
    let kept = app.tone_hist.as_mut().map(|(_, l, r, _)| (l, r));
    let counting = app.tone_hist_job.as_mut().map(|(_, l, r, _)| (l, r));
    for (l, r) in kept.into_iter().chain(counting) {
        if *l == layer && *r == before {
            *r = now;
        }
    }
}

#[cfg(test)]
#[path = "panels/histogram_layer_pixels_tests.rs"]
mod histogram_layer_pixels_tests;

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
        let white = landed(&mut app);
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
        // A selection whose region fits within exact_limit stays at level 1 on the same large document.
        let mut sel = doc.as_ref().clone();
        sel.selection = Some(photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[0.0]));
        sel.selection.as_mut().unwrap().try_write_region(photocraft_geom::Rect::new(0, 0, 2001, 3000), &vec![1.0; 2001 * 3000]).unwrap();
        let masked = compute_histograms(&sel, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert_eq!(masked.level, 1, "a masked count samples the mask in document space");
        assert_eq!(masked.pixel_count, 2001 * 3000);
        assert_eq!(masked[0][0], 2001 * 3000, "the selected half is black");
    }

    /// #36105: a selection whose counted region exceeds the exact-count limit uses the proxy
    /// document (level > 1) and its downsampled selection mask, while small selections and
    /// `max_level == 1` requests stay exact (level 1).
    #[test]
    fn large_selection_on_big_document_counts_proxy_while_small_and_exact_stay_level_one() {
        let s = split_doc(6000, 3000, 2001, None);
        let doc = s.active().unwrap().doc.as_ref();

        // Inverted selection: default selected (1.0), black left side unselected (0.0).
        let mut inv = doc.clone();
        let mut inv_mask = photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[1.0]);
        inv_mask.fill_rect(photocraft_geom::Rect::new(0, 0, 2001, 3000), &[0.0]);
        inv.selection = Some(inv_mask);
        let inv_hist = compute_histograms(&inv, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert!(inv_hist.level > 1, "an inverted selection on a big document uses a proxy, level {}", inv_hist.level);
        assert!(inv_hist.pixel_count > 0 && inv_hist.pixel_count < 3999 * 3000, "counted proxy pixels: {}", inv_hist.pixel_count);
        assert!(inv_hist[0][255] > 0 && inv_hist[0][0] == 0, "only the selected white side is counted");

        // Exact request (`max_level == 1`) counts every selected pixel.
        let exact = compute_histograms_at(&inv, IMAGE, ToneSpace::Rgb, HistScope::Selection, 1);
        assert_eq!(exact.level, 1, "max_level 1 stays exact");
        assert_eq!(exact.pixel_count, 3999 * 3000);
        assert_eq!(exact[0][255], 3999 * 3000);
        assert_eq!(exact[0][0], 0);

        // Large non-inverted selection whose content bounds exceed exact_limit.
        let mut large_rect = doc.clone();
        let mut large_mask = photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[0.0]);
        large_mask.fill_rect(photocraft_geom::Rect::new(200, 0, 6000, 3000), &[1.0]);
        large_rect.selection = Some(large_mask);
        let rect_hist = compute_histograms(&large_rect, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert!(rect_hist.level > 1, "a large marquee selection uses a proxy, level {}", rect_hist.level);
        assert!(rect_hist.pixel_count > 0 && rect_hist.pixel_count < 5800 * 3000, "counted proxy pixels: {}", rect_hist.pixel_count);
        assert!(rect_hist[0][0] > 0 && rect_hist[0][255] > 0, "counts both black and white inside the selection");
        let stray: Vec<(usize, u32)> = rect_hist[0].iter().copied().enumerate().filter(|&(i, v)| v > 0 && i != 0 && i != 255).collect();
        assert!(stray.is_empty(), "nearest-neighbour proxy invents no greys: {stray:?}");

        // Small selection on the same big document stays exact.
        let mut small = doc.clone();
        let mut small_mask = photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[0.0]);
        small_mask.fill_rect(photocraft_geom::Rect::new(0, 0, 100, 100), &[1.0]);
        small.selection = Some(small_mask);
        let small_hist = compute_histograms(&small, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert_eq!(small_hist.level, 1, "a small selection stays exact");
        assert_eq!(small_hist.pixel_count, 100 * 100);
        assert_eq!(small_hist[0][0], 100 * 100);
        assert_eq!(small_hist[0][255], 0);
    }

    /// A sparse selection whose bounding box exceeds `exact_limit` can miss every nearest-neighbour
    /// proxy sample (or only hit sub-½ mask pixels on the proxy grid). In both cases the count must
    /// fall back to level 1 instead of returning an empty histogram with 0 pixels.
    #[test]
    fn sparse_large_bounds_selection_falls_back_to_exact_count() {
        let s = split_doc(6000, 3000, 2001, None);
        let doc = s.active().unwrap().doc.as_ref();

        // Case 1: Two 2x2 specks at opposite corners, neither containing a multiple of k = 7
        // (1..3 and 5990..5992, 2990..2992). Bounding box ~17.9 MP > exact_limit, proxy region empty.
        let mut off_grid = doc.clone();
        let mut mask = photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[0.0]);
        mask.fill_rect(photocraft_geom::Rect::from_xywh(1, 1, 2, 2), &[1.0]);
        mask.fill_rect(photocraft_geom::Rect::from_xywh(5990, 2990, 2, 2), &[1.0]);
        off_grid.selection = Some(mask);
        let h1 = compute_histograms(&off_grid, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert_eq!(h1.level, 1, "off-grid sparse selection falls back to exact count");
        assert_eq!(h1.pixel_count, 8, "both 2x2 specks are counted");
        assert_eq!(h1[0][0], 4, "left speck is black");
        assert_eq!(h1[0][255], 4, "right speck is white");

        // Case 2: Same off-grid specks plus an on-grid sub-½ pixel at (0, 0) so the proxy region
        // is non-empty, yet the proxy count still finds 0 pixels passing >= 0.5.
        let mut sub_half = off_grid.clone();
        sub_half.selection.as_mut().unwrap().fill_rect(photocraft_geom::Rect::from_xywh(0, 0, 1, 1), &[0.25]);
        let h2 = compute_histograms(&sub_half, IMAGE, ToneSpace::Rgb, HistScope::Selection);
        assert_eq!(h2.level, 1, "sub-half on-grid proxy sample falls back to exact count");
        assert_eq!(h2.pixel_count, 8, "both 2x2 specks are counted");
        assert_eq!(h2[0][0], 4, "left speck is black");
        assert_eq!(h2[0][255], 4, "right speck is white");
    }
}
