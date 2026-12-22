//! A small process-wide cache for procedural brush textures.
//!
//! A stroke (and every symmetry mirror of it) used to regenerate its procedural texture in
//! [`crate::BrushContext::new`], although the image is a pure function of the style, size, seed and
//! level adjustments. A bitmap texture was converted anew the same way. The cache is bounded in
//! entries and bytes and evicts the least recently used entry first. Sampled-tip mip pyramids are
//! not handled here (see PR #9617).
//!
//! The key holds every input of the generator, or the bitmap's immutable sample allocation (as in
//! [`crate::mip_cache`]), plus the level adjustments (brightness, contrast, invert) and the scale
//! below 100 % that are baked into the cached image, so a hit is always the image a rebuild would give.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use crate::brush::{PatternStyle, Texture};
use crate::tile::{GrayTile, PatternImage};

const PATTERN_MAX_ENTRIES: usize = 4;
/// One 4096 px bitmap texture with its source samples (96 MiB) and a few small ones.
const PATTERN_MAX_BYTES: usize = 128 << 20;

enum PatternSource {
    Procedural {
        style: PatternStyle,
        size: u32,
        seed: u32,
    },
    /// A weak key keeps the allocation from being reused for another bitmap, and an in-place edit
    /// (`Arc::make_mut`) leaves it dangling.
    Bitmap {
        width: u32,
        height: u32,
        samples: Weak<[u16]>,
    },
}

impl PartialEq for PatternSource {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Procedural { style, size, seed }, Self::Procedural { style: s, size: z, seed: d }) => (style, size, seed) == (s, z, d),
            (Self::Bitmap { width, height, samples }, Self::Bitmap { width: w, height: h, samples: s }) => (width, height) == (w, h) && samples.ptr_eq(s),
            _ => false,
        }
    }
}

#[derive(PartialEq)]
struct PatternKey {
    source: PatternSource,
    brightness: u32,
    contrast: u32,
    invert: bool,
    scale: u32,
}

struct PatternEntry {
    key: PatternKey,
    image: Arc<PatternImage>,
}

impl PatternEntry {
    /// Buffer bytes the entry keeps allocated: the image, and the samples its weak key holds.
    fn bytes(&self) -> usize {
        let source = match &self.key.source {
            PatternSource::Procedural { .. } => 0,
            PatternSource::Bitmap { .. } => size_of::<u16>(),
        };
        self.image.data.len().saturating_mul(size_of::<f32>() + source)
    }

    /// Whether the pattern can still be asked for: its bitmap has not been dropped.
    fn is_live(&self) -> bool {
        match &self.key.source {
            PatternSource::Procedural { .. } => true,
            PatternSource::Bitmap { samples, .. } => samples.strong_count() > 0,
        }
    }
}

/// The entries, least recently used first.
struct PatternCache(Vec<PatternEntry>);

impl PatternCache {
    const fn new() -> Self {
        Self(Vec::new())
    }

    /// The image cached for `key`, which is then the most recently used entry.
    fn get(&mut self, key: &PatternKey) -> Option<Arc<PatternImage>> {
        let i = self.0.iter().position(|e| e.key == *key)?;
        let e = self.0.remove(i);
        let image = Arc::clone(&e.image);
        self.0.push(e);
        Some(image)
    }

    /// Caches `image` for `key` (unless it is too big) and evicts the oldest entries past the limits.
    fn insert(&mut self, key: PatternKey, image: &Arc<PatternImage>) {
        self.0.retain(PatternEntry::is_live);
        // Another thread may have built the same key meanwhile: keep its image, but it was just asked for.
        match self.0.iter().position(|e| e.key == key) {
            Some(i) => {
                let e = self.0.remove(i);
                self.0.push(e);
            }
            None => {
                let entry = PatternEntry { key, image: Arc::clone(image) };
                if entry.bytes() > PATTERN_MAX_BYTES {
                    return;
                }
                self.0.push(entry);
            }
        }
        while self.0.len() > PATTERN_MAX_ENTRIES || self.bytes() > PATTERN_MAX_BYTES {
            self.0.remove(0);
        }
    }

    fn bytes(&self) -> usize {
        self.0.iter().map(PatternEntry::bytes).sum()
    }
}

static PATTERNS: Mutex<PatternCache> = Mutex::new(PatternCache::new());

/// The key of `source` with `t`'s levels and scale. Brightness and contrast are keyed on the values
/// [`Texture::level`] uses (clamped, non-finite as 0, `-0.0` as `0.0`), so equal levels share an entry,
/// and so do all scales that leave the pattern as is ([`PatternImage::averaged_for_scale`]).
fn key_of(source: PatternSource, t: &Texture) -> PatternKey {
    let level_bits = |v: f32| (if v.is_finite() { v.clamp(-1.0, 1.0) + 0.0 } else { 0.0 }).to_bits();
    // As `averaged_for_scale` bounds it (NaN included).
    let scale = t.scale.max(0.01).clamp(0.01, 1.0).to_bits();
    PatternKey { source, brightness: level_bits(t.brightness), contrast: level_bits(t.contrast), invert: t.invert, scale }
}

/// The key of the procedural pattern `(style, size, seed)`.
fn pattern_key(style: PatternStyle, size: u32, seed: u32, t: &Texture) -> PatternKey {
    key_of(PatternSource::Procedural { style, size: size.clamp(8, 1024), seed }, t)
}

/// The image cached for `key`, or `build`'s with `t`'s levels and scale applied.
fn prepared(key: PatternKey, t: &Texture, build: impl FnOnce() -> PatternImage) -> Arc<PatternImage> {
    if let Some(image) = PATTERNS.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
        return image;
    }
    let mut img = build();
    for v in &mut img.data {
        *v = t.level(*v);
    }
    let image = Arc::new(img.averaged_for_scale(t.scale));
    PATTERNS.lock().unwrap_or_else(PoisonError::into_inner).insert(key, &image);
    image
}

/// The procedural pattern `(style, size, seed)` with `t`'s levels and scale applied, from the cache
/// when it was built recently.
pub fn procedural_pattern(style: PatternStyle, size: u32, seed: u32, t: &Texture) -> Arc<PatternImage> {
    prepared(pattern_key(style, size, seed, t), t, || crate::procedural::pattern(style, size, seed))
}

/// The bitmap pattern `g` (a valid tile) with `t`'s levels and scale applied, from the cache when it
/// was built recently.
pub fn bitmap_pattern(g: &GrayTile, t: &Texture) -> Arc<PatternImage> {
    let source = PatternSource::Bitmap { width: g.width, height: g.height, samples: Arc::downgrade(&g.data) };
    prepared(key_of(source, t), t, || PatternImage { width: g.width as usize, height: g.height as usize, data: g.to_f32() })
}

/// Buffer bytes the cache holds.
pub(crate) fn bytes() -> usize {
    PATTERNS.lock().unwrap_or_else(PoisonError::into_inner).bytes()
}

/// Empty the cache and return the bytes it held. Active strokes keep their shared images.
pub(crate) fn purge() -> usize {
    let mut cache = PATTERNS.lock().unwrap_or_else(PoisonError::into_inner);
    let bytes = cache.bytes();
    cache.0.clear();
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pattern_cache_keys_on_every_input() {
        let base = Texture::default();
        let a = procedural_pattern(PatternStyle::Noise, 64, 3, &base);
        assert!(Arc::ptr_eq(&a, &procedural_pattern(PatternStyle::Noise, 64, 3, &base)));
        let mut fresh = crate::procedural::pattern(PatternStyle::Noise, 64, 3);
        fresh.data.iter_mut().for_each(|v| *v = base.level(*v));
        assert_eq!(a.data, fresh.data);
        let variants = [
            (PatternStyle::Canvas, 64, 3, base.clone()),
            (PatternStyle::Noise, 32, 3, base.clone()),
            (PatternStyle::Noise, 64, 4, base.clone()),
            (PatternStyle::Noise, 64, 3, Texture { invert: true, ..base.clone() }),
            (PatternStyle::Noise, 64, 3, Texture { brightness: 0.5, ..base.clone() }),
            (PatternStyle::Noise, 64, 3, Texture { contrast: 0.5, ..base.clone() }),
            (PatternStyle::Noise, 64, 3, Texture { scale: 0.5, ..base.clone() }),
        ];
        for (style, size, seed, texture) in variants {
            // Look the base up again so it is the newest entry and still cached when the variant is
            // asked for; a key that ignored the changed input would then hand back the base image.
            procedural_pattern(PatternStyle::Noise, 64, 3, &base);
            let other = procedural_pattern(style, size, seed, &texture);
            assert!(!Arc::ptr_eq(&a, &other) && other.data != a.data, "{style:?} {size} {seed}");
        }
    }

    /// The cache holds a few entries: the oldest one goes first. Runs on a cache this test owns, so
    /// no other test can evict or refresh an entry.
    #[test]
    fn pattern_cache_evicts_the_oldest_entry_past_its_limit() {
        let base = Texture::default();
        let mut cache = PatternCache::new();
        let key = |seed| pattern_key(PatternStyle::Noise, 16, seed, &base);
        let image = |seed| Arc::new(crate::procedural::pattern(PatternStyle::Noise, 16, seed));
        let first = image(0);
        cache.insert(key(0), &first);
        assert!(Arc::ptr_eq(&first, &cache.get(&key(0)).unwrap()));
        for seed in 1..=PATTERN_MAX_ENTRIES as u32 {
            cache.insert(key(seed), &image(seed));
        }
        assert!(cache.get(&key(0)).is_none());
        assert!(cache.get(&key(1)).is_some());
    }

    /// A bitmap texture is prepared once for the strokes that share its samples; edited samples
    /// are another texture, even in place. Runs on a cache this test owns.
    #[test]
    fn a_bitmap_is_known_by_its_samples() {
        let t = Texture::default();
        let key = |g: &GrayTile| key_of(PatternSource::Bitmap { width: g.width, height: g.height, samples: Arc::downgrade(&g.data) }, &t);
        let image = |g: &GrayTile| Arc::new(PatternImage { width: g.width as usize, height: g.height as usize, data: g.to_f32() });
        let mut tile = GrayTile::from_fn(8, 4, |x, _| x as f32 / 7.0);
        let mut cache = PatternCache::new();
        let first = image(&tile);
        cache.insert(key(&tile), &first);
        assert!(cache.get(&key(&tile.clone())).is_some_and(|hit| Arc::ptr_eq(&hit, &first)));
        Arc::make_mut(&mut tile.data)[0] = u16::MAX;
        assert!(cache.get(&key(&tile)).is_none());
        // The edit dropped the old samples, so its entry leaves with the next insert.
        cache.insert(key(&tile), &image(&tile));
        assert_eq!(cache.0.len(), 1);
    }

    #[test]
    fn pattern_cache_shares_an_entry_between_equal_levels() {
        let tex = |brightness, contrast| Texture { brightness, contrast, ..Texture::default() };
        let pairs = [
            (tex(2.0, 0.0), tex(1.0, 0.0)),
            (tex(-7.5, 0.0), tex(-1.0, 0.0)),
            (tex(0.0, 3.0), tex(0.0, 1.0)),
            (tex(f32::NAN, 0.0), tex(0.0, 0.0)),
            (tex(0.0, f32::INFINITY), tex(0.0, 0.0)),
            (tex(-0.0, -0.0), tex(0.0, 0.0)),
        ];
        for (a, b) in pairs {
            assert!(pattern_key(PatternStyle::Noise, 64, 5, &a) == pattern_key(PatternStyle::Noise, 64, 5, &b));
            let (ia, ib) = (procedural_pattern(PatternStyle::Noise, 64, 5, &a), procedural_pattern(PatternStyle::Noise, 64, 5, &b));
            assert_eq!(ia.data, ib.data);
        }
        assert!(pattern_key(PatternStyle::Noise, 64, 5, &tex(0.5, 0.0)) != pattern_key(PatternStyle::Noise, 64, 5, &tex(1.0, 0.0)));
    }
}
