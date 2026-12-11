//! `Surface::content_bounds` with the per-tile scan cached by copy-on-write tile identity, so
//! layer bounds cost a hash lookup per tile instead of a pixel scan per render tile (the CPU
//! compositor asks for an effect layer's bounds in every tile; the GPU planner every frame).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use photocraft_geom::Rect;
use photocraft_raster::{Surface, Tile};

struct Entry {
    tile: Weak<Tile>,
    /// Content bounds inside the tile (tile-local), for one default pixel.
    default: Box<[u8]>,
    bounds: Option<(u16, u16, u16, u16)>,
}

/// The entries, and the size past which dead ones are dropped (see [`next_sweep`]).
struct Cache {
    entries: HashMap<usize, Entry>,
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
    let mut out = Rect::EMPTY;
    for (coord, t) in s.tiles() {
        let b = tile_bounds(cache(), t, &dp, || t.content_bounds(&dp));
        if let Some((x0, y0, x1, y1)) = b {
            let o = coord.rect();
            let r = Rect::new(o.x0 + x0 as i32, o.y0 + y0 as i32, o.x0 + x1 as i32, o.y0 + y1 as i32);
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
            Some(t) if part == cell => tile_bounds(cache(), t, &zero, || t.content_bounds(&zero))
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
fn tile_bounds(cache: &Mutex<Cache>, tile: &Arc<Tile>, default: &[u8], scan: impl FnOnce() -> Option<(u16, u16, u16, u16)>) -> Option<(u16, u16, u16, u16)> {
    let key = Arc::as_ptr(tile) as usize;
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
    fn cache_misses_scan_without_holding_the_shared_lock() {
        let mut surface = Surface::new(photocraft_color::PixelFormat::RGBA8);
        surface.fill_rect(Rect::new(1, 2, 30, 40), &[0.2, 0.4, 0.6, 1.0]);
        let (_, tile) = surface.tiles().next().unwrap();
        let cache = Mutex::new(Cache { entries: HashMap::new(), sweep_at: MIN_SWEEP, purge_generation: 0 });
        let default = [0u8; 4];
        let actual = tile_bounds(&cache, tile, &default, || {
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
        let actual = tile_bounds(&cache, tile, &default, || {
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
