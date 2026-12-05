//! The bounds of the pixels a layer shows: those with any opacity (#15494).
//!
//! The Eraser only lowers alpha, so an erased pixel keeps its colour bytes, and
//! `content_bounds` (which compares whole pixels with the surface's default) still counts it.
//! The Move tool's transform controls and Free Transform's box then kept the erased area, while
//! Ctrl+click on the thumbnail (which reads alpha) framed what was left. Cut and Delete reset the
//! pixels they take, so for them both bounds agree.
//!
//! The alpha scan is cached per tile like `content_bounds`: snapping asks for every layer's
//! bounds per Move drag. The cache holds a `Weak` to each tile, so a tile edited in place moves to
//! a new allocation (`Arc::make_mut` with weak references) and is scanned again.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use photocraft_color::SampleType;
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::{Surface, Tile};

type TileBounds = Option<(u16, u16, u16, u16)>;

/// Tile pointer, bytes per pixel and sample type: a shared uniform tile may serve surfaces of
/// different formats with the same pixel size.
type Key = (usize, usize, SampleType);

struct Cache {
    entries: HashMap<Key, (Weak<Tile>, TileBounds)>,
    sweep_at: usize,
}

const MIN_SWEEP: usize = 1 << 14;

fn cache() -> &'static Mutex<Cache> {
    static C: std::sync::OnceLock<Mutex<Cache>> = std::sync::OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache { entries: HashMap::new(), sweep_at: MIN_SWEEP }))
}

/// Document-space bounds of the pixels of `s` with alpha above 0. A surface without alpha, or
/// whose default pixel is not transparent, keeps its byte-wise content bounds.
pub(crate) fn painted_bounds(s: &Surface) -> Rect {
    let content = photocraft_compose::bounds::content_bounds(s);
    let fmt = s.format();
    if content.is_empty() || !fmt.alpha || s.default_pixel().last().is_none_or(|a| *a > 0.0) {
        return content;
    }
    let bpp = fmt.bytes_per_pixel();
    let mut out = Rect::EMPTY;
    for (coord, t) in s.tiles() {
        let origin = coord.rect();
        // Every tile with content lies within `content`; one wholly inside the bounds found so
        // far cannot extend them.
        if !out.is_empty() && out.contains_rect(&origin) {
            continue;
        }
        if let Some((x0, y0, x1, y1)) = tile_bounds(t, bpp, fmt.sample) {
            let r = Rect::new(x0.into(), y0.into(), x1.into(), y1.into()).translate(origin.x0, origin.y0);
            out = if out.is_empty() { r } else { out.union(&r) };
        }
    }
    out
}

/// The cached alpha bounds of one tile. The scan runs without the lock, and a scan that may have
/// read placeholder pixels (a scratch read failed meanwhile) is not cached.
fn tile_bounds(tile: &Arc<Tile>, bpp: usize, sample: SampleType) -> TileBounds {
    let key = (Arc::as_ptr(tile) as usize, bpp, sample);
    {
        let mut c = cache().lock().unwrap_or_else(PoisonError::into_inner);
        if c.entries.len() > c.sweep_at {
            c.entries.retain(|_, (w, _)| w.strong_count() > 0);
            c.sweep_at = c.entries.len().saturating_mul(2).max(MIN_SWEEP);
        }
        if let Some((_, b)) = c.entries.get(&key).filter(|(w, _)| w.upgrade().is_some_and(|u| Arc::ptr_eq(&u, tile))) {
            return *b;
        }
    }
    let generation = photocraft_raster::spill::read_error_generation();
    let Ok(bytes) = tile.try_bytes() else {
        // Unreadable pixels: frame the whole tile rather than drop it.
        return Some((0, 0, TILE_SIZE as u16, TILE_SIZE as u16));
    };
    let bounds = scan(&bytes, bpp, sample);
    drop(bytes);
    if photocraft_raster::spill::check_since(generation).is_ok() && tile.scratch_health().is_ok() {
        let mut c = cache().lock().unwrap_or_else(PoisonError::into_inner);
        c.entries.insert(key, (Arc::downgrade(tile), bounds));
    }
    bounds
}

/// Tile-local bounds of the pixels whose alpha (the last sample) is above 0.
fn scan(bytes: &[u8], bpp: usize, sample: SampleType) -> TileBounds {
    let ts = TILE_SIZE as usize;
    let a = bpp.checked_sub(sample.bytes())?;
    if bpp == 0 {
        return None;
    }
    let shows = |px: &[u8]| -> bool {
        match sample {
            SampleType::U8 => px.get(a).is_some_and(|v| *v != 0),
            SampleType::U16 => px.get(a..a + 2).is_some_and(|v| v.iter().any(|b| *b != 0)),
            SampleType::F32 => px.get(a..a + 4).and_then(|v| <[u8; 4]>::try_from(v).ok()).is_some_and(|v| f32::from_ne_bytes(v) > 0.0),
        }
    };
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for (y, row) in bytes.chunks_exact(ts * bpp).enumerate() {
        let Some(first) = row.chunks_exact(bpp).position(shows) else { continue };
        let last = row.chunks_exact(bpp).rposition(shows).unwrap_or(first);
        x0 = x0.min(first);
        x1 = x1.max(last + 1);
        y0 = y0.min(y);
        y1 = y + 1;
    }
    let narrow = |v: usize| u16::try_from(v).ok();
    (x0 != usize::MAX).then(|| Some((narrow(x0)?, narrow(y0)?, narrow(x1)?, narrow(y1)?))).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, PixelFormat};

    fn formats() -> Vec<PixelFormat> {
        let mut v = Vec::new();
        for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
            for sample in SampleType::ALL {
                v.push(PixelFormat::new(mode, sample, true));
            }
        }
        v
    }

    /// An opaque block with its right half at alpha 0 but its colour kept (what the Eraser leaves).
    fn erased_block(fmt: PixelFormat) -> Surface {
        let mut s = Surface::new(fmt);
        let n = fmt.channels();
        let mut px = vec![0.7; n];
        px[n - 1] = 1.0;
        s.fill_rect(Rect::new(250, 20, 350, 120), &px);
        px[n - 1] = 0.0;
        s.fill_rect(Rect::new(300, 20, 350, 120), &px);
        s
    }

    #[test]
    fn pixels_at_alpha_zero_are_not_painted_in_any_format() {
        for fmt in formats() {
            let s = erased_block(fmt);
            assert_eq!(photocraft_compose::bounds::content_bounds(&s), Rect::new(250, 20, 350, 120), "{fmt:?}: the bytes still differ");
            assert_eq!(painted_bounds(&s), Rect::new(250, 20, 300, 120), "{fmt:?}");
        }
    }

    #[test]
    fn a_faint_pixel_counts() {
        for fmt in formats() {
            let mut s = erased_block(fmt);
            let n = fmt.channels();
            let mut px = vec![0.7; n];
            // The least alpha each depth stores.
            px[n - 1] = match fmt.sample {
                SampleType::U8 => 1.0 / 255.0,
                SampleType::U16 => 1.0 / 65535.0,
                SampleType::F32 => 1e-6,
            };
            s.fill_rect(Rect::new(340, 110, 341, 111), &px);
            assert_eq!(painted_bounds(&s), Rect::new(250, 20, 341, 120), "{fmt:?}");
        }
    }

    #[test]
    fn negative_or_nan_alpha_in_32_bit_is_not_painted() {
        for a in [-1.0, f32::NAN, -0.0] {
            let mut s = Surface::new(PixelFormat::RGBA32F);
            s.fill_rect(Rect::new(0, 0, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
            s.fill_rect(Rect::new(10, 0, 20, 10), &[1.0, 0.0, 0.0, a]);
            assert_eq!(painted_bounds(&s), Rect::new(0, 0, 10, 10), "alpha {a}");
        }
    }

    #[test]
    fn an_erased_layer_and_an_empty_one_have_no_bounds() {
        let mut s = Surface::new(PixelFormat::RGBA16);
        assert!(painted_bounds(&s).is_empty());
        s.fill_rect(Rect::new(-40, -40, 600, 30), &[0.2, 0.3, 0.4, 0.0]);
        assert!(!photocraft_compose::bounds::content_bounds(&s).is_empty());
        assert!(painted_bounds(&s).is_empty());
    }

    #[test]
    fn surfaces_without_alpha_or_with_an_opaque_default_keep_their_content_bounds() {
        let mut gray = Surface::new(PixelFormat::GRAY8);
        gray.fill_rect(Rect::new(3, 4, 30, 40), &[0.5]);
        assert_eq!(painted_bounds(&gray), photocraft_compose::bounds::content_bounds(&gray));
        let mut white = Surface::with_default(PixelFormat::RGBA8, &[1.0, 1.0, 1.0, 1.0]);
        white.fill_rect(Rect::new(3, 4, 30, 40), &[0.0, 0.0, 0.0, 0.0]);
        assert_eq!(painted_bounds(&white), Rect::new(3, 4, 30, 40));
    }

    #[test]
    fn an_edit_in_place_is_scanned_again() {
        let mut s = erased_block(PixelFormat::RGBA8);
        assert_eq!(painted_bounds(&s), Rect::new(250, 20, 300, 120));
        // The tile is held by this surface alone, so the write may happen in place.
        s.fill_rect(Rect::new(250, 20, 260, 120), &[0.7, 0.7, 0.7, 0.0]);
        assert_eq!(painted_bounds(&s), Rect::new(260, 20, 300, 120));
        s.fill_rect(Rect::new(340, 20, 350, 30), &[0.7, 0.7, 0.7, 0.5]);
        assert_eq!(painted_bounds(&s), Rect::new(260, 20, 350, 120));
    }

    #[test]
    fn a_short_or_empty_tile_reads_as_no_content() {
        assert_eq!(scan(&[], 4, SampleType::U8), None);
        assert_eq!(scan(&[1, 2, 3], 4, SampleType::U8), None);
        assert_eq!(scan(&[1; 64], 0, SampleType::U8), None);
        assert_eq!(scan(&[1; 64], 1, SampleType::F32), None);
    }
}
