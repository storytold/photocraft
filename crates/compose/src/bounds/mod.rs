//! `Surface::content_bounds` with the per-tile scan cached by copy-on-write tile identity, so
//! layer bounds cost a hash lookup per tile instead of a pixel scan per render tile (the CPU
//! compositor asks for an effect layer's bounds in every tile; the GPU planner every frame).
//! [`half_opaque_bounds`] caches the bounds of the pixels at least half opaque the same way.

mod painted;

pub use painted::painted_bounds;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use photocraft_geom::Rect;
use photocraft_raster::{Surface, Tile};

struct Entry {
    tile: Weak<Tile>,
    /// Content bounds inside the tile (tile-local), for one default pixel (for
    /// [`Kind::HalfOpaque`], the pixel size alone).
    default: Box<[u8]>,
    bounds: Option<(u16, u16, u16, u16)>,
}

/// What a cached tile scan measured.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    /// Pixels that differ from the default pixel.
    Content,
    /// 8- and 16-bit pixels with alpha of at least half (128 of 255, 32768 of 65535).
    HalfOpaque,
}

/// The entries, and the size past which dead ones are dropped (see [`next_sweep`]).
struct Cache {
    entries: HashMap<(usize, Kind), Entry>,
    sweep_at: usize,
    purge_generation: u64,
}

const MIN_SWEEP: usize = 1 << 16;

/// The size at which to sweep again after a sweep left `survivors` live entries: twice that (at
/// least [`MIN_SWEEP`]), so a cache full of live tiles isn't swept again on every call.
fn next_sweep(survivors: usize) -> usize {
    survivors.saturating_mul(2).max(MIN_SWEEP)
}

fn cache() -> &'static Mutex<Cache> {
    static C: std::sync::OnceLock<Mutex<Cache>> = std::sync::OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache { entries: HashMap::new(), sweep_at: MIN_SWEEP, purge_generation: 0 }))
}

impl Cache {
    fn purge(&mut self) {
        self.entries.clear();
        self.sweep_at = MIN_SWEEP;
        self.purge_generation = self.purge_generation.wrapping_add(1);
    }
}

pub(crate) fn purge() {
    cache().lock().unwrap_or_else(|e| e.into_inner()).purge();
}

/// Surface content bounds, cached per tile.
pub fn content_bounds(s: &Surface) -> Rect {
    if s.tile_count() == 0 {
        return Rect::EMPTY;
    }
    let fmt = s.format();
    let mut dp = vec![0u8; fmt.bytes_per_pixel()];
    photocraft_raster::encode_pixel(&fmt, &s.default_pixel(), &mut dp);
    cached_bounds(s, Kind::Content, &dp, |t| t.content_bounds(&dp))
}

/// The bounds of an 8- or 16-bit surface's pixels with alpha of at least half (128 of 255, 32768
/// of 65535), cached per tile like [`content_bounds`]: the box a Gradient Overlay aligned with the
/// layer spans in the reference application, at 8 bit (#14910) and 16 bit alike (#16805). `None`
/// where that rule is not measured or cannot hold: 32 bit, a surface without alpha, or a default
/// pixel that is itself half opaque (the box would be unbounded). `Some(Rect::EMPTY)` when no
/// pixel is half opaque.
pub fn half_opaque_bounds(s: &Surface) -> Option<Rect> {
    let fmt = s.format();
    let wide = match fmt.sample {
        photocraft_color::SampleType::U8 => false,
        photocraft_color::SampleType::U16 => true,
        photocraft_color::SampleType::F32 => return None,
    };
    if !fmt.alpha || s.default_pixel().last().is_none_or(|a| *a >= HALF_OPAQUE) {
        return None;
    }
    if s.tile_count() == 0 {
        return Some(Rect::EMPTY);
    }
    let bpp = fmt.bytes_per_pixel();
    let size = vec![0u8; bpp];
    Some(cached_bounds(s, Kind::HalfOpaque, &size, |t| half_opaque_tile_bounds(&t.bytes(), bpp, wide)))
}

/// Normalised alpha at or above this is half opaque. At 8 bit a 50 % fill (127.5, stored as 128)
/// is inside the box and 49 % (125) is not; at 16 bit 50 % stores 32768 (inside) and 49 % 32113.
const HALF_OPAQUE: f32 = 0.5;
/// [`HALF_OPAQUE`] as a stored 8-bit alpha.
const HALF_OPAQUE_U8: u8 = 128;
/// [`HALF_OPAQUE`] as a stored 16-bit alpha.
const HALF_OPAQUE_U16: u16 = 32768;

/// Tile-local bounds of the pixels of a tile (`bpp` bytes each, alpha last; 16-bit native-endian
/// samples when `wide`, else 8-bit) whose alpha is at least [`HALF_OPAQUE`].
fn half_opaque_tile_bounds(bytes: &[u8], bpp: usize, wide: bool) -> Option<(u16, u16, u16, u16)> {
    if bpp == 0 {
        return None;
    }
    let ts = photocraft_geom::TILE_SIZE as usize;
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for (y, row) in bytes.chunks_exact(ts * bpp).enumerate() {
        let opaque = |px: &[u8]| {
            if wide { px.last_chunk::<2>().is_some_and(|a| u16::from_ne_bytes(*a) >= HALF_OPAQUE_U16) } else { px.last().is_some_and(|a| *a >= HALF_OPAQUE_U8) }
        };
        let Some(first) = row.chunks_exact(bpp).position(opaque) else { continue };
        let last = row.chunks_exact(bpp).rposition(opaque).unwrap_or(first);
        x0 = x0.min(first);
        x1 = x1.max(last + 1);
        y0 = y0.min(y);
        y1 = y + 1;
    }
    (x0 != usize::MAX).then_some((x0 as u16, y0 as u16, x1 as u16, y1 as u16))
}

/// The union over `s`'s tiles of `scan` (tile-local bounds), each looked up by tile identity,
/// `kind` and `default` before scanning.
fn cached_bounds(s: &Surface, kind: Kind, default: &[u8], scan: impl Fn(&Tile) -> Option<(u16, u16, u16, u16)>) -> Rect {
    let mut out = Rect::EMPTY;
    // Start at opposite ends of the tile map. Once their union encloses a whole
    // tile, nothing inside that tile can extend the exact bounds.
    let mut tiles = s.tiles();
    let far = tiles.next_back();
    for (coord, t) in far.into_iter().chain(tiles) {
        let o = coord.rect();
        if !out.is_empty() && out.contains_rect(&o) {
            continue;
        }
        let b = tile_bounds(cache(), t, kind, default, || scan(t));
        if let Some((x0, y0, x1, y1)) = b {
            // Saturating: a tile at the far edge of the 32-bit range must not overflow (a panic).
            let r = Rect::new(
                o.x0.saturating_add(i32::from(x0)),
                o.y0.saturating_add(i32::from(y0)),
                o.x0.saturating_add(i32::from(x1)),
                o.y0.saturating_add(i32::from(y1)),
            );
            out = if out.is_empty() { r } else { out.union(&r) };
        }
    }
    out
}

/// Most tiles [`nonzero_bounds`] looks at: a rect past it (a soft shape's frame reaching over the
/// whole plane) is not scanned.
const MAX_NONZERO_TILES: u64 = 1 << 16;

/// Bounds within `within` of the pixels that differ from zero (where a layer mask shows its
/// layer), from the cached per-tile scans; tiles cut by `within` are read for the part inside it.
/// `None` when `within` spans too many tiles to look at each.
pub fn nonzero_bounds(s: &Surface, within: Rect) -> Option<Rect> {
    if within.tile_count() > MAX_NONZERO_TILES {
        return None;
    }
    let fmt = s.format();
    let mut zero = vec![0u8; fmt.bytes_per_pixel()];
    photocraft_raster::encode_pixel(&fmt, &vec![0.0; s.channels()], &mut zero);
    let default_shows = s.default_pixel().iter().any(|v| *v != 0.0);
    let mut out = Rect::EMPTY;
    let mut buf = Vec::new();
    for c in within.tiles() {
        let cell = c.rect();
        let part = cell.intersect(&within);
        let r = match s.tile(c) {
            None if default_shows => part,
            None => Rect::EMPTY,
            Some(t) if part == cell => tile_bounds(cache(), t, Kind::Content, &zero, || t.content_bounds(&zero))
                .map_or(Rect::EMPTY, |(x0, y0, x1, y1)| Rect::new(cell.x0 + x0 as i32, cell.y0 + y0 as i32, cell.x0 + x1 as i32, cell.y0 + y1 as i32)),
            Some(_) => {
                s.read_region_into(part, &mut buf);
                let (ch, w) = (s.channels().max(1), part.width() as usize);
                let mut r = Rect::EMPTY;
                for (i, _) in buf.chunks_exact(ch).enumerate().filter(|(_, px)| px.iter().any(|v| *v != 0.0)) {
                    let (x, y) = (part.x0 + (i % w) as i32, part.y0 + (i / w) as i32);
                    r = r.union(&Rect::new(x, y, x + 1, y + 1));
                }
                r
            }
        };
        out = out.union(&r);
    }
    Some(out)
}

/// Pixel scans and spill reads must not hold the cache lock used by input handling.
fn tile_bounds(
    cache: &Mutex<Cache>,
    tile: &Arc<Tile>,
    kind: Kind,
    default: &[u8],
    scan: impl FnOnce() -> Option<(u16, u16, u16, u16)>,
) -> Option<(u16, u16, u16, u16)> {
    let key = (Arc::as_ptr(tile) as usize, kind);
    let purge_generation = {
        let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
        if c.entries.len() > c.sweep_at {
            c.entries.retain(|_, e| e.tile.strong_count() > 0);
            c.sweep_at = next_sweep(c.entries.len());
        }
        if let Some(hit) = c.entries.get(&key).filter(|e| e.tile.upgrade().is_some_and(|u| Arc::ptr_eq(&u, tile)) && *e.default == *default) {
            return hit.bounds;
        }
        c.purge_generation
    };
    let generation = photocraft_raster::spill::read_error_generation();
    let bounds = scan();
    if photocraft_raster::spill::check_since(generation).is_ok() && tile.scratch_health().is_ok() {
        let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
        if c.purge_generation == purge_generation {
            c.entries.insert(key, Entry { tile: Arc::downgrade(tile), default: default.into(), bounds });
        }
    }
    bounds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_cached_bounds_include_extrema_off_the_diagonal() {
        let mut surface = Surface::new(photocraft_color::PixelFormat::RGBA8);
        let mut content = Rect::EMPTY;
        let mut opaque = Rect::EMPTY;
        for (x, y, alpha) in [(-800, -600, 1.0), (800, 600, 1.0), (12, 8, 0.7), (-16, 950, 0.4), (400, -850, 0.9)] {
            surface.write_pixel(x, y, &[0.3, 0.1, 0.7, alpha]);
            let point = Rect::new(x, y, x + 1, y + 1);
            content = content.union(&point);
            if alpha >= 0.5 {
                opaque = opaque.union(&point);
            }
            assert_eq!(content_bounds(&surface), content);
            assert_eq!(half_opaque_bounds(&surface), Some(opaque));
        }
    }

    #[test]
    fn cache_misses_scan_without_holding_the_shared_lock() {
        let mut surface = Surface::new(photocraft_color::PixelFormat::RGBA8);
        surface.fill_rect(Rect::new(1, 2, 30, 40), &[0.2, 0.4, 0.6, 1.0]);
        let (_, tile) = surface.tiles().next().unwrap();
        let cache = Mutex::new(Cache { entries: HashMap::new(), sweep_at: MIN_SWEEP, purge_generation: 0 });
        let default = [0u8; 4];
        let actual = tile_bounds(&cache, tile, Kind::Content, &default, || {
            assert!(cache.try_lock().is_ok(), "pixel scanning must not hold the shared bounds-cache lock");
            tile.content_bounds(&default)
        });
        assert_eq!(actual, tile.content_bounds(&default));
    }

    #[test]
    fn purging_during_a_scan_does_not_repopulate_the_cache() {
        let mut surface = Surface::new(photocraft_color::PixelFormat::RGBA8);
        surface.fill_rect(Rect::new(1, 2, 30, 40), &[0.2, 0.4, 0.6, 1.0]);
        let (_, tile) = surface.tiles().next().unwrap();
        let cache = Mutex::new(Cache { entries: HashMap::new(), sweep_at: MIN_SWEEP, purge_generation: 0 });
        let default = [0u8; 4];
        let actual = tile_bounds(&cache, tile, Kind::Content, &default, || {
            cache.lock().unwrap().purge();
            tile.content_bounds(&default)
        });
        assert_eq!(actual, tile.content_bounds(&default), "an in-flight caller still gets its bounds");
        assert!(cache.lock().unwrap().entries.is_empty(), "Purge also discards in-flight cache fills");
    }

    #[test]
    fn sweeps_again_only_past_twice_the_survivors() {
        // A cache of live tiles past the minimum isn't swept on every call (it used to be).
        assert_eq!(next_sweep(0), MIN_SWEEP);
        assert_eq!(next_sweep(MIN_SWEEP / 2), MIN_SWEEP);
        assert_eq!(next_sweep(MIN_SWEEP), 2 * MIN_SWEEP);
        assert_eq!(next_sweep(usize::MAX), usize::MAX);
    }

    #[test]
    fn a_shared_tile_reads_the_same_bounds_at_every_coordinate() {
        let mut s = Surface::new(photocraft_color::PixelFormat::RGBA8);
        s.fill_rect(Rect::new(-300, 10, 1300, 900), &[0.2, 0.4, 0.6, 1.0]);
        assert_eq!(content_bounds(&s), Rect::new(-300, 10, 1300, 900));
        assert_eq!(content_bounds(&s), s.content_bounds(), "cached");
    }

    #[test]
    fn half_opaque_bounds_start_at_alpha_128() {
        use photocraft_color::PixelFormat;
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(10, 10, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
        s.fill_rect(Rect::new(300, 5, 310, 15), &[1.0, 0.0, 0.0, 127.0 / 255.0]);
        assert_eq!(half_opaque_bounds(&s), Some(Rect::new(10, 10, 20, 20)));
        assert_eq!(half_opaque_bounds(&s), Some(Rect::new(10, 10, 20, 20)), "cached");
        // Editing the faint pixels to 128 splits their tile off: the box follows.
        s.fill_rect(Rect::new(300, 5, 310, 15), &[1.0, 0.0, 0.0, 128.0 / 255.0]);
        assert_eq!(half_opaque_bounds(&s), Some(Rect::new(10, 5, 310, 20)));
        // Gray with alpha: the alpha is the second channel.
        let mut g = Surface::new(PixelFormat::GRAYA8);
        g.fill_rect(Rect::new(-40, 0, -30, 3), &[0.2, 0.6]);
        g.fill_rect(Rect::new(0, 0, 5, 5), &[0.9, 0.3]);
        assert_eq!(half_opaque_bounds(&g), Some(Rect::new(-40, 0, -30, 3)));
        assert_eq!(half_opaque_bounds(&Surface::new(PixelFormat::RGBA8)), Some(Rect::EMPTY));
    }

    #[test]
    fn half_opaque_bounds_start_at_half_alpha_at_16_bit() {
        use photocraft_color::PixelFormat;
        let mut s = Surface::new(PixelFormat::RGBA16);
        s.fill_rect(Rect::new(10, 10, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
        // 49 % stays out; 50 % (stored as 32768) is in.
        s.fill_rect(Rect::new(300, 5, 310, 15), &[1.0, 0.0, 0.0, 0.49]);
        assert_eq!(half_opaque_bounds(&s), Some(Rect::new(10, 10, 20, 20)));
        s.fill_rect(Rect::new(300, 5, 310, 15), &[1.0, 0.0, 0.0, 0.5]);
        assert_eq!(half_opaque_bounds(&s), Some(Rect::new(10, 5, 310, 20)));
        let mut g = Surface::new(PixelFormat::new(photocraft_color::ColorMode::Grayscale, photocraft_color::SampleType::U16, true));
        g.fill_rect(Rect::new(-40, 0, -30, 3), &[0.2, 0.6]);
        g.fill_rect(Rect::new(0, 0, 5, 5), &[0.9, 0.3]);
        assert_eq!(half_opaque_bounds(&g), Some(Rect::new(-40, 0, -30, 3)));
    }

    #[test]
    fn half_opaque_bounds_are_unmeasured_at_32_bit_or_without_alpha() {
        use photocraft_color::PixelFormat;
        for fmt in
            [PixelFormat::RGBA32F, PixelFormat::GRAY8, PixelFormat::new(photocraft_color::ColorMode::Grayscale, photocraft_color::SampleType::U16, false)]
        {
            let mut s = Surface::new(fmt);
            s.fill_rect(Rect::new(0, 0, 4, 4), &[1.0, 1.0, 1.0, 1.0]);
            assert_eq!(half_opaque_bounds(&s), None, "{fmt:?}");
        }
    }

    #[test]
    fn nonzero_bounds_find_shown_pixels_in_whole_and_cut_tiles() {
        let gray = photocraft_color::PixelFormat::GRAY8;
        // Hides by default: only the painted pixels show, wherever `within` cuts their tiles.
        let mut hide = Surface::with_default(gray, &[0.0]);
        hide.fill_rect(Rect::new(100, 300, 700, 400), &[1.0]);
        assert_eq!(nonzero_bounds(&hide, Rect::new(-50, -50, 1000, 1000)), Some(Rect::new(100, 300, 700, 400)));
        assert_eq!(nonzero_bounds(&hide, Rect::new(0, 0, 600, 350)), Some(Rect::new(100, 300, 600, 350)));
        // Shows by default: what is painted black is left out, tiles never painted show.
        let mut show = Surface::with_default(gray, &[1.0]);
        show.fill_rect(Rect::new(0, 0, 300, 1000), &[0.0]);
        assert_eq!(nonzero_bounds(&show, Rect::new(0, 0, 800, 1000)), Some(Rect::new(300, 0, 800, 1000)));
        assert_eq!(nonzero_bounds(&show, Rect::new(10, 10, 290, 990)), Some(Rect::EMPTY), "all of it hidden");
        assert_eq!(nonzero_bounds(&show, Rect::new(i32::MIN / 4, 0, i32::MAX / 4, 10)), None, "too far to scan");
    }
}
