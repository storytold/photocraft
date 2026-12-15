//! Float mask inputs meet stored GRAY8 selections at the tile boundary. No dense copy of
//! the previous selection or of the combined result is needed.

use super::{SelectionMode, combine_scaled, coverage8, recover, try_combine, try_zeroed};
use crate::photo_util::try_par_map;
use photocraft_color::PixelFormat;
use photocraft_geom::{Rect, TILE_SIZE, TileCoord};
use photocraft_raster::{AllocationError, Surface, Tile};
use std::sync::Arc;

/// Combines a mask covering only `band` (zero elsewhere). Add and Subtract retain the old
/// selection outside it, including pixels sharing a tile with the band's edges. Replace
/// and Intersect return only the selection inside the band. Missing mask samples read zero.
///
/// Running out of memory aborts, as any allocation does (an unreadable scratch tile does not: the
/// selection is returned as it was); a band the canvas does not bound goes
/// through [`try_combine_band`].
pub fn combine_band(old: Option<&Surface>, mask: &[f32], band: Rect, mode: SelectionMode) -> Option<Surface> {
    try_combine_band(old, mask, band, mode).unwrap_or_else(|e| recover(e, || old.cloned()))
}

/// [`combine_band`] for a band of any size: every buffer and tile of pixels it needs is reserved
/// fallibly, so a band that does not fit is an error and nothing is half built. (The tile index
/// itself, a few dozen bytes per tile, is not.)
pub fn try_combine_band(old: Option<&Surface>, mask: &[f32], band: Rect, mode: SelectionMode) -> Result<Option<Surface>, AllocationError> {
    try_band_with(old, mask, band, mode, Arithmetic::Extremes)
}

/// [`combine_band`] with the channel arithmetic of [`combine_scaled`]: inside `band` it gives
/// what [`combine_scaled`] gives there, and a zero mask leaves the old coverage unchanged under
/// both arithmetics, so Add and Subtract keep it outside the band as before.
pub fn combine_band_scaled(old: Option<&Surface>, mask: &[f32], band: Rect, mode: SelectionMode) -> Option<Surface> {
    try_band_with(old, mask, band, mode, Arithmetic::Scaled).unwrap_or_else(|e| recover(e, || old.cloned()))
}

fn try_band_with(old: Option<&Surface>, mask: &[f32], band: Rect, mode: SelectionMode, arithmetic: Arithmetic) -> Result<Option<Surface>, AllocationError> {
    let combine = |old: Option<&Surface>, new: &[f32], area: Rect, mode: SelectionMode| match arithmetic {
        Arithmetic::Extremes => try_combine(old, new, area, mode),
        Arithmetic::Scaled => Ok(combine_scaled(old, new, area, mode)),
    };
    let keep = matches!(mode, SelectionMode::Add | SelectionMode::Subtract);
    if !keep || old.is_none() {
        return combine(old, mask, band, mode);
    }
    if band.is_empty() {
        return Ok(old.cloned());
    }
    if old.is_none_or(|s| s.format() == PixelFormat::GRAY8) {
        return build(old, band, mode, true, arithmetic, |i| coverage8(mask.get(i).copied().unwrap_or(0.0)));
    }
    // Preserve the format and conversion behavior of unusual selection surfaces. The normal
    // GRAY8 path above never materializes these band-sized buffers.
    let inside = combine(old, mask, band, mode)?;
    let Some(mut out) = old.cloned() else { return Ok(None) };
    let values = match inside {
        Some(s) => s.try_read_region(band)?,
        None => try_zeroed((band.width() as usize).checked_mul(band.height() as usize).ok_or(AllocationError::SizeOverflow)?)?,
    };
    if out.channels() == 1 {
        out.try_write_region(band, &values)?;
    } else {
        // A selection uses its first channel as coverage. Broadcast it when writing back to
        // an unusual multichannel surface, rather than passing a short buffer to write_region.
        let channels = out.channels();
        let len = values.len().checked_mul(channels).ok_or(AllocationError::SizeOverflow)?;
        let mut pixels: Vec<f32> = Vec::new();
        pixels.try_reserve_exact(len).map_err(|_| AllocationError::NotEnoughMemory { bytes: len.saturating_mul(std::mem::size_of::<f32>()) })?;
        pixels.extend(values.iter().flat_map(|v| std::iter::repeat_n(*v, channels)));
        out.try_write_region(band, &pixels)?;
    }
    out.prune();
    Ok(selects_something(&out).then_some(out))
}

/// True when any pixel of `s` is selected. A selection whose default pixel is selected (an
/// inverted one, or a full one with no tiles) covers everything outside its tiles, so it is
/// not empty even with no tiles and empty `content_bounds()` (#13183).
/// Only call it on pruned surfaces: an unpruned tile may hold nothing but unselected pixels.
pub(super) fn selects_something(s: &Surface) -> bool {
    s.tile_count() > 0 || default_selected(s)
}

/// True when pixels outside the tiles of `s` are selected.
pub(super) fn default_selected(s: &Surface) -> bool {
    s.default_pixel().first().is_some_and(|v| coverage8(*v) > 0)
}

/// How two 8-bit coverages meet where both are partial. Fully selected and unselected pixels
/// combine the same way under both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Arithmetic {
    /// The selection tools': Add keeps the larger coverage, Subtract takes the clipped
    /// difference and Intersect keeps the smaller.
    Extremes,
    /// A channel loaded as a selection (Photoshop's channel arithmetic): Add screens
    /// (`a + b − a·b`), Subtract keeps what the new coverage leaves (`a·(1 − b)`) and Intersect
    /// multiplies (`a·b`). Intersecting a partial selection with itself narrows it.
    Scaled,
}

impl Arithmetic {
    pub(super) fn apply(self, mode: SelectionMode, prev: u8, new: u8) -> u8 {
        match (self, mode) {
            (_, SelectionMode::Replace) => new,
            (Arithmetic::Extremes, SelectionMode::Add) => prev.max(new),
            (Arithmetic::Extremes, SelectionMode::Subtract) => prev.saturating_sub(new),
            (Arithmetic::Extremes, SelectionMode::Intersect) => prev.min(new),
            (Arithmetic::Scaled, SelectionMode::Add) => u8::MAX - mul8(u8::MAX - prev, u8::MAX - new),
            (Arithmetic::Scaled, SelectionMode::Subtract) => mul8(prev, u8::MAX - new),
            (Arithmetic::Scaled, SelectionMode::Intersect) => mul8(prev, new),
        }
    }
}

/// `a·b / 255` rounded to the nearest byte, exactly, for every pair of bytes.
pub(super) fn mul8(a: u8, b: u8) -> u8 {
    let t = u32::from(a) * u32::from(b) + 128;
    u8::try_from((t + (t >> 8)) >> 8).unwrap_or(u8::MAX)
}

pub(super) fn try_gray8(old: Option<&Surface>, mask: &[f32], area: Rect, mode: SelectionMode, keep_outside: bool) -> Result<Option<Surface>, AllocationError> {
    build(old, area, mode, keep_outside, Arithmetic::Extremes, |i| coverage8(mask.get(i).copied().unwrap_or(0.0)))
}

pub(super) fn gray8_with(old: Option<&Surface>, mask: &[f32], area: Rect, mode: SelectionMode, keep_outside: bool, arithmetic: Arithmetic) -> Option<Surface> {
    build(old, area, mode, keep_outside, arithmetic, |i| coverage8(mask.get(i).copied().unwrap_or(0.0))).unwrap_or_else(|e| recover(e, || old.cloned()))
}

pub(super) fn gray8_bytes(old: Option<&Surface>, mask: &[u8], area: Rect, mode: SelectionMode) -> Option<Surface> {
    let keep = matches!(mode, SelectionMode::Add | SelectionMode::Subtract);
    if area.is_empty() {
        return if keep { old.cloned().filter(|s| default_selected(s) || !s.content_bounds().is_empty()) } else { None };
    }
    build(old, area, mode, keep, Arithmetic::Extremes, |i| mask.get(i).copied().unwrap_or(0)).unwrap_or_else(|e| recover(e, || old.cloned()))
}

/// One tile's outcome: its coordinate and the tile to keep there (`None`: leave it out).
type Built = Result<Option<(TileCoord, Option<Arc<Tile>>)>, AllocationError>;

/// Every tile of pixels is reserved fallibly (`Err` before anything is returned); the tile index
/// and the `Arc` headers are not.
fn build(
    old: Option<&Surface>,
    area: Rect,
    mode: SelectionMode,
    keep_outside: bool,
    arithmetic: Arithmetic,
    sample: impl Fn(usize) -> u8 + Sync,
) -> Result<Option<Surface>, AllocationError> {
    let mut out = if keep_outside { old.cloned().unwrap_or_else(|| Surface::new(PixelFormat::GRAY8)) } else { Surface::new(PixelFormat::GRAY8) };
    let default = old.and_then(|s| s.default_bytes().first()).copied().unwrap_or(0);
    let out_default = out.default_bytes().first().copied().unwrap_or(0);
    // Counted before any tile is visited: a band of any size is refused here, not walked.
    let count = usize::try_from(area.tile_count()).map_err(|_| AllocationError::SizeOverflow)?;
    let mut coords: Vec<TileCoord> = Vec::new();
    coords.try_reserve_exact(count).map_err(|_| AllocationError::NotEnoughMemory { bytes: count.saturating_mul(std::mem::size_of::<TileCoord>()) })?;
    coords.extend(area.tiles());
    let (blank, full) = (out.try_solid_tile(&[0.0])?, out.try_solid_tile(&[1.0])?);
    let untouched = out.try_solid_tile(&[f32::from(out_default) / 255.0])?;
    let width = area.width() as usize;
    let ts = TILE_SIZE as usize;
    let built = try_par_map(coords.len(), |k| -> Built {
        let Some(&tc) = coords.get(k) else { return Ok(None) };
        let rect = tc.rect();
        let cut = rect.intersect(&area);
        let previous = old.and_then(|s| s.tile(tc));
        let mut tile = Tile::try_clone(if keep_outside { previous.unwrap_or(&untouched) } else { &blank })?;
        for y in cut.y0..cut.y1 {
            let offset = y.abs_diff(rect.y0) as usize * ts + cut.x0.abs_diff(rect.x0) as usize;
            let len = cut.width() as usize;
            let mut data = tile.bytes_mut();
            let Some(dst) = data.get_mut(offset..offset + len) else { continue };
            let previous_bytes = previous.map(|t| t.bytes());
            let src = previous_bytes.as_ref().and_then(|t| t.get(offset..offset + len));
            let start = (y.abs_diff(area.y0) as usize).checked_mul(width).and_then(|i| i.checked_add(cut.x0.abs_diff(area.x0) as usize));
            for (i, d) in dst.iter_mut().enumerate() {
                let new = start.and_then(|j| j.checked_add(i)).map(&sample).unwrap_or(0);
                let prev = src.and_then(|s| s.get(i)).copied().unwrap_or(default);
                *d = arithmetic.apply(mode, prev, new);
            }
        }
        let (lo, hi) = tile.bytes().iter().fold((u8::MAX, 0u8), |(lo, hi), b| (lo.min(*b), hi.max(*b)));
        let tile = if lo == out_default && hi == out_default {
            None
        } else if previous.is_some_and(|p| *p.bytes() == *tile.bytes()) {
            previous.cloned()
        } else if lo == u8::MAX {
            Some(Arc::clone(&full))
        } else {
            Some(Arc::new(tile))
        };
        Ok(Some((tc, tile)))
    })?;
    if let Some(error) = built.iter().find_map(|tile| tile.as_ref().err()) {
        return Err(error.clone());
    }
    for (tc, tile) in built.into_iter().flatten().flatten() {
        match tile {
            Some(tile) => out.put_tiles([(tc, tile)]),
            None if keep_outside && out.tile(tc).is_some() => drop(out.take_tiles(tc.rect())),
            None => {}
        }
    }
    if keep_outside {
        out.prune();
    }
    Ok(selects_something(&out).then_some(out))
}

#[cfg(test)]
mod tests;
