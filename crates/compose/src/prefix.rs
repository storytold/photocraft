//! The composite of a document's lowest root layers, kept tile by tile, so that a redraw after an
//! edit high in the stack composites only the layers from the edit up (#6533). Hiding the top
//! adjustment layer of 150 full-canvas layers, or changing its settings, then costs a copy of the
//! cached tiles and that one layer, not the whole stack.
//!
//! It works as the wgpu compositor's prefix cache does (`photocraft-gpu` `prefix.rs`): the cache
//! remembers the root layers of the last render, and each render finds the lowest root layer that
//! changed since (layer equality is cheap: tiles are `Arc`-shared). Tiles holding the composite
//! of layers below it stay valid; the others are dropped. A render resumes each tile from the
//! highest valid composite it has, and captures it again just below the edit, so the cache
//! follows an edit up the stack. Anything else about the document (its size, mode, depth,
//! patterns, ...) changing clears it.
//!
//! Entries are keyed by the exact tile rectangle, so they hit for renders on the same tile grid:
//! a whole-document refresh, or the background redraw's 1024 px blocks. A small damage rect of a
//! brush stroke misses, and only adds entries while the budget has room. The result is bit for
//! bit the one [`crate::render`] gives: a tile resumed from a cached composite runs the same
//! per-pixel steps as one drawn from its backdrop.
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use photocraft_doc::{DocId, Document, Layer};
use photocraft_geom::Rect;

use super::Buffer;
use super::cmyk::{CmykBuffer, Cmyka};

/// Most memory a [`PrefixCache`] may hold (f32 RGBA: 16 bytes a pixel, 32 MP; f32 CMYKA: 20 bytes
/// a pixel); the canvas lowers it to what Memory Usage leaves.
#[cfg(not(target_arch = "wasm32"))]
pub const PREFIX_CACHE_BYTES: u64 = 512 << 20;
/// Most memory a [`PrefixCache`] may hold in the web build's 4 GB address space (4 MP).
#[cfg(target_arch = "wasm32")]
pub const PREFIX_CACHE_BYTES: u64 = 64 << 20;

/// Composites of a document's lowest root layers, tile by tile (see the module docs). Shared by
/// the threads of a render: each tile takes the lock only to look up or store its entry.
pub struct PrefixCache {
    inner: Mutex<Inner>,
}

struct Inner {
    /// The document of the last render without its layers: any other change clears the cache.
    context: Option<Document>,
    /// Whether the cached tiles hold CMYK ink composites (`CmykBuffer`) rather than display RGBA.
    inks: bool,
    /// Bits of `psblend::text_gamma()` when the cached tiles were rendered.
    text_gamma: u32,
    /// Bits of `multichannel::spot_dot_gain()` when the cached tiles were rendered.
    spot_dot_gain: u32,
    /// The root layers of the last render.
    layers: Vec<Layer>,
    /// Where renders capture: a root layer index, the tiles then holding layers `..checkpoint`.
    checkpoint: Option<usize>,
    tiles: HashMap<Rect, Entry>,
    bytes: u64,
    budget: u64,
    /// Documents [`PrefixCache::release`] turned the cache off for.
    released: HashSet<DocId>,
    /// Bumped whenever the layers change or the cache is cleared: entries carry the generation of the render that stored
    /// them, so a render still running on an older document (a background redraw an edit
    /// restarted) can't hand its tiles to a newer one.
    generation: u64,
    /// The scratch read-error generation the entries were stored under: a scratch tile failing
    /// or recovering since clears them, as the other pixel caches are discarded then.
    scratch: u64,
    /// Tiles served from a cached composite since the cache was made.
    hits: u64,
}

/// What [`PrefixCache::prepare`] readies a render with: where it captures and its generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Prepared {
    pub at: usize,
    generation: u64,
    /// The scratch read-error generation when the render prepared.
    scratch: u64,
    /// Whether this render caches CMYK ink composites rather than display RGBA.
    inks: bool,
    /// Bits of `psblend::text_gamma()` when the render prepared.
    text_gamma: u32,
    /// Bits of `multichannel::spot_dot_gain()` when the render prepared.
    spot_dot_gain: u32,
}

enum CachedBuffer {
    Rgba(Arc<Buffer>),
    Cmyk(Arc<CmykBuffer>),
}

impl CachedBuffer {
    fn bytes(&self) -> u64 {
        match self {
            Self::Rgba(buf) => bytes_of(buf.rect, false),
            Self::Cmyk(buf) => bytes_of(buf.rect, true),
        }
    }
}

struct Entry {
    generation: u64,
    /// The tile holds the composite of root layers `..at`.
    at: usize,
    buf: CachedBuffer,
}

impl Default for PrefixCache {
    fn default() -> Self {
        Self::with_budget(PREFIX_CACHE_BYTES)
    }
}

/// Bytes of a buffer of `rect`'s pixels (16 B/px for RGBA, 20 B/px for CMYKA).
fn bytes_of(rect: Rect, inks: bool) -> u64 {
    let pixel = if inks { std::mem::size_of::<Cmyka>() as u64 } else { std::mem::size_of::<[f32; 4]>() as u64 };
    u64::from(rect.width()).saturating_mul(u64::from(rect.height())).saturating_mul(pixel)
}

/// Whether the root stack may be split before layer `k`: not inside a clipping group, whose
/// layers composite with their base.
fn boundary(layers: &[Layer], k: usize) -> bool {
    k > 0 && (k == layers.len() || layers.get(k).is_some_and(|l| !l.clipped))
}

impl PrefixCache {
    /// A cache holding at most `bytes` of composites (0 turns it off).
    pub fn with_budget(bytes: u64) -> Self {
        let inner = Inner {
            context: None,
            inks: false,
            text_gamma: super::psblend::text_gamma().to_bits(),
            spot_dot_gain: super::multichannel::spot_dot_gain().to_bits(),
            layers: Vec::new(),
            checkpoint: None,
            tiles: HashMap::new(),
            bytes: 0,
            budget: bytes,
            released: HashSet::new(),
            generation: 0,
            scratch: photocraft_raster::spill::read_error_generation(),
            hits: 0,
        };
        Self { inner: Mutex::new(inner) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drops every cached composite.
    pub fn clear(&self) {
        self.lock().clear();
    }

    /// Drops the cache when it holds document `doc` (closed, say).
    pub fn forget(&self, doc: DocId) {
        super::forget_haze(doc);
        let mut inner = self.lock();
        if inner.context.as_ref().is_some_and(|d| d.id == doc) {
            inner.clear();
        }
    }

    /// Drops the cache unless it holds a document `keep` accepts (the open ones).
    pub fn retain(&self, keep: impl Fn(DocId) -> bool) {
        super::retain_haze(&keep);
        let mut inner = self.lock();
        inner.released.retain(|&d| keep(d));
        if inner.context.as_ref().is_some_and(|d| !keep(d.id)) {
            inner.clear();
        }
    }

    /// The CPU compositor stopped drawing `doc`: drops its composites and keeps nothing of it until the
    /// next [`PrefixCache::set_budget`] for it, so a cancelled render still finishing can't fill the
    /// cache again. Other documents' composites and renders are left alone.
    pub fn release(&self, doc: DocId) {
        let mut inner = self.lock();
        if inner.context.as_ref().is_some_and(|d| d.id == doc) {
            inner.clear();
        }
        inner.released.insert(doc);
    }

    /// The document whose composites are held.
    pub fn owner(&self) -> Option<DocId> {
        let inner = self.lock();
        inner.context.as_ref().filter(|_| inner.bytes > 0).map(|d| d.id)
    }

    /// Bytes of composites held.
    pub fn bytes(&self) -> u64 {
        self.lock().bytes
    }

    /// Tiles a render resumed from a cached composite, since the cache was made.
    pub fn hits(&self) -> u64 {
        self.lock().hits
    }

    /// Caps the memory held at `bytes` for drawing `doc`, dropping everything when more is held already.
    pub fn set_budget(&self, doc: DocId, bytes: u64) {
        let mut inner = self.lock();
        inner.released.remove(&doc);
        inner.budget = bytes;
        if inner.bytes > bytes {
            inner.clear();
        }
    }

    /// Readies the cache for a render of `doc` (`inks` selects CMYK ink buffers instead of
    /// display RGBA): drops the tiles an edit since the last render invalidated and returns the
    /// root layer index this render captures at, if any.
    pub(crate) fn prepare(&self, doc: &Document, inks: bool) -> Option<Prepared> {
        let mut inner = self.lock();
        if inner.released.contains(&doc.id) {
            return None;
        }
        if inner.budget == 0 {
            inner.clear();
            return None;
        }
        // Composites stored before a scratch tile failed or recovered may not match what the
        // layers read now.
        let scratch = photocraft_raster::spill::read_error_generation();
        if inner.scratch != scratch {
            inner.clear();
            inner.scratch = scratch;
        }
        // Every non-layer field the compositor reads stays in the comparison, so any other change
        // to the document clears the cache. The marquee, guides, paths, notes, measurements and
        // name never reach a composite: editing them leaves the cached tiles valid.
        let mut context = doc.clone();
        context.selection = None;
        context.guides = Default::default();
        context.paths = Vec::new();
        context.notes = Vec::new();
        context.measurement = Default::default();
        context.name = String::new();
        let layers: Vec<Layer> = std::mem::take(&mut context.layers).into_iter().collect();
        let text_gamma = super::psblend::text_gamma().to_bits();
        let spot_dot_gain = super::multichannel::spot_dot_gain().to_bits();
        let same = inner.context.as_ref() == Some(&context) && inner.inks == inks && inner.text_gamma == text_gamma && inner.spot_dot_gain == spot_dot_gain;
        // The lowest root layer changed since the last render (a layer added or removed changes
        // the stack from where the counts part).
        let changed = inner
            .layers
            .iter()
            .zip(&layers)
            .position(|(a, b)| a != b)
            .or_else(|| (layers.len() != inner.layers.len()).then_some(layers.len().min(inner.layers.len())));
        if same && changed.is_none() {
            // The same document again: every entry of this generation stays valid.
        } else if same {
            // Entries of an older generation were stored by a render of another document than
            // the last one prepared: what they hold below the edit is not known to match.
            let current = inner.generation;
            let next = current.wrapping_add(1);
            let mut freed = 0u64;
            inner.tiles.retain(|_, e| {
                let keep = e.generation == current && changed.is_none_or(|ch| e.at <= ch) && boundary(&layers, e.at);
                e.generation = next;
                if !keep {
                    freed = freed.saturating_add(e.buf.bytes());
                }
                keep
            });
            inner.bytes = inner.bytes.saturating_sub(freed);
            inner.generation = next;
        } else {
            inner.clear();
        }
        let kept = inner.checkpoint.filter(|&k| same && changed.is_none() && boundary(&layers, k));
        // Just below the edit; on a first render, below the top layer (and its clipping group),
        // where the next edit most likely is.
        let below = |top: usize| (1..=top.min(layers.len())).rev().find(|&k| boundary(&layers, k) && k < layers.len());
        let checkpoint = kept.or_else(|| match changed {
            Some(ch) if same => below(ch),
            _ => below(layers.len()),
        });
        inner.context = Some(context);
        inner.inks = inks;
        inner.text_gamma = text_gamma;
        inner.spot_dot_gain = spot_dot_gain;
        inner.layers = layers;
        inner.checkpoint = checkpoint;
        checkpoint.map(|at| Prepared { at, generation: inner.generation, scratch, inks, text_gamma, spot_dot_gain })
    }

    /// The cached RGBA composite of tile `t` for render `p` and the root layer index it holds the
    /// stack up to.
    pub(crate) fn lookup(&self, t: Rect, p: Prepared) -> Option<(usize, Arc<Buffer>)> {
        let mut inner = self.lock();
        let hit = inner.tiles.get(&t).filter(|e| e.generation == p.generation).and_then(|e| match &e.buf {
            CachedBuffer::Rgba(buf) => Some((e.at, Arc::clone(buf))),
            CachedBuffer::Cmyk(_) => None,
        });
        if hit.is_some() {
            inner.hits = inner.hits.saturating_add(1);
        }
        hit
    }

    /// The cached CMYK ink composite of tile `t` for render `p` and the root layer index it holds
    /// the stack up to.
    pub(crate) fn lookup_cmyk(&self, t: Rect, p: Prepared) -> Option<(usize, Arc<CmykBuffer>)> {
        let mut inner = self.lock();
        let hit = inner.tiles.get(&t).filter(|e| e.generation == p.generation).and_then(|e| match &e.buf {
            CachedBuffer::Cmyk(buf) => Some((e.at, Arc::clone(buf))),
            CachedBuffer::Rgba(_) => None,
        });
        if hit.is_some() {
            inner.hits = inner.hits.saturating_add(1);
        }
        hit
    }

    /// Whether every tile of `tiles` is cached for render `p` at its capture point or above.
    pub(crate) fn covers(&self, tiles: impl IntoIterator<Item = Rect>, p: Prepared) -> bool {
        let inner = self.lock();
        tiles.into_iter().all(|t| inner.tiles.get(&t).is_some_and(|e| e.generation == p.generation && e.at >= p.at))
    }

    /// Keeps `buf`, tile `t`'s composite of root layers `..at`: replacing the tile's entry, or as
    /// a new one while the budget has room (evicting others for it would let a refresh larger
    /// than the budget evict its own next hits). Not while a scratch tile is unreadable, or when
    /// one failed or recovered since `p` prepared: `buf` may hold its placeholder pixels.
    pub(crate) fn store(&self, t: Rect, p: Prepared, buf: &Buffer) {
        if p.inks {
            return;
        }
        self.store_entry(t, p, || buf.try_clone().ok().map(|copy| CachedBuffer::Rgba(Arc::new(copy))));
    }

    /// [`store`] for a CMYK ink composite.
    pub(crate) fn store_cmyk(&self, t: Rect, p: Prepared, buf: &CmykBuffer) {
        if !p.inks {
            return;
        }
        self.store_entry(t, p, || buf.try_clone().ok().map(|copy| CachedBuffer::Cmyk(Arc::new(copy))));
    }

    fn store_entry(&self, t: Rect, p: Prepared, make: impl FnOnce() -> Option<CachedBuffer>) {
        let mut inner = self.lock();
        if p.generation != inner.generation
            || p.inks != inner.inks
            || p.text_gamma != super::psblend::text_gamma().to_bits()
            || p.spot_dot_gain != super::multichannel::spot_dot_gain().to_bits()
            || photocraft_raster::spill::any_failed()
            || photocraft_raster::spill::read_error_generation() != p.scratch
        {
            return;
        }
        let size = bytes_of(t, p.inks);
        let old = inner.tiles.get(&t).map(|e| e.buf.bytes());
        let after = inner.bytes.saturating_sub(old.unwrap_or(0)).saturating_add(size);
        if after > inner.budget {
            return;
        }
        // The cache is optional: without memory for the copy the tile is just not kept.
        let Some(buf) = make() else { return };
        inner.tiles.insert(t, Entry { generation: p.generation, at: p.at, buf });
        inner.bytes = after;
    }
}

impl Inner {
    /// Drops everything and starts a new generation, so a render prepared before can't store
    /// its tiles afterwards (they would outlive the document `forget` or `retain` dropped).
    fn clear(&mut self) {
        self.context = None;
        self.inks = false;
        self.layers.clear();
        self.checkpoint = None;
        self.tiles.clear();
        self.bytes = 0;
        self.generation = self.generation.wrapping_add(1);
    }
}
