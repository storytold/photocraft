//! Original bounded post-resize smoothing for Image Size's Reduce Noise control.
//!
//! This is a native-channel binomial blend, not a fitted Preserve Details model.

use photocraft_color::PixelFormat;
use photocraft_geom::{Rect, TILE_SIZE, TileCoord};
use photocraft_raster::{AllocationError, Interrupt, Surface};

const PATCH: i32 = 64;
// Conservative allowance for the existing Surface BTreeMap and Arc bookkeeping.
const TILE_METADATA: usize = 256;

#[derive(Debug)]
pub enum Error {
    InvalidAmount,
    Cancelled,
    BudgetExceeded { required: usize, limit: usize },
    Allocation(AllocationError),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidAmount => f.write_str("Reduce Noise must be an integer from 0 to 100"),
            Self::Cancelled => f.write_str("Reduce Noise cancelled"),
            Self::BudgetExceeded { required, limit } => write!(f, "Reduce Noise needs up to {required} additional bytes; the limit is {limit}"),
            Self::Allocation(error) => std::fmt::Display::fmt(error, f),
        }
    }
}

impl std::error::Error for Error {}

impl From<AllocationError> for Error {
    fn from(error: AllocationError) -> Self {
        Self::Allocation(error)
    }
}

/// Checked additional workspace for a source tile count and a bound on unique output tiles.
/// An engine can admit this before resizing, using the scaled domain's tile count for both
/// bounds; the worker uses its actual source count and deduplicated candidate count.
pub fn workspace_bytes(source_tiles: usize, output_tiles: usize, format: PixelFormat) -> Result<usize, AllocationError> {
    let coordinate_bytes = source_tiles.checked_mul(9).and_then(|n| n.checked_mul(std::mem::size_of::<TileCoord>())).ok_or(AllocationError::SizeOverflow)?;
    let tile_bytes = (TILE_SIZE as usize).checked_pow(2).and_then(|n| n.checked_mul(format.bytes_per_pixel())).ok_or(AllocationError::SizeOverflow)?;
    let scratch_bytes = ((PATCH + 2).pow(2) + PATCH.pow(2)) as usize;
    let scratch_bytes =
        scratch_bytes.checked_mul(format.channels()).and_then(|n| n.checked_mul(std::mem::size_of::<f32>())).ok_or(AllocationError::SizeOverflow)?;
    let scratch_bytes = scratch_bytes.checked_add(std::mem::size_of::<[Option<(&[f32], f64)>; 9]>()).ok_or(AllocationError::SizeOverflow)?;
    output_tiles
        .checked_mul(tile_bytes.checked_add(TILE_METADATA).ok_or(AllocationError::SizeOverflow)?)
        .and_then(|n| n.checked_add(source_tiles.checked_mul(TILE_METADATA)?))
        .and_then(|n| n.checked_add(coordinate_bytes))
        .and_then(|n| n.checked_add(scratch_bytes))
        .ok_or(AllocationError::SizeOverflow)
}

/// Blend a fixed 3x3 binomial average into already-resampled colour pixels.
///
/// Zero returns the owned surface verbatim, without an allocation or tile walk. Positive
/// amounts read immutable source pixels, copy the original alpha, and retain the hidden
/// colour of fully transparent centre pixels. Channels stay in their native colour model;
/// no profile conversion or float-range clamp is introduced. Edges repeat within `area`.
///
/// Only stored tiles and their immediate neighbours are visited, never the bounding box
/// between distant tiles. Scratch is at most one 66x66 input and one 64x64 output patch.
/// `max_extra_bytes` first protects coordinate storage, then admits unique candidate
/// output tiles, scratch and conservative metadata before the Surface COW clone. The underlying
/// raster API's map/Arc metadata allocations remain infallible; pixel buffers are fallible.
/// Callers must use this inside their existing transactional edit/memory admission.
pub fn reduce_noise(source: Surface, area: Rect, amount: u8, max_extra_bytes: usize, interrupt: &Interrupt<'_>) -> Result<Surface, Error> {
    if amount > 100 {
        return Err(Error::InvalidAmount);
    }
    if amount == 0 || area.is_empty() || source.tile_count() == 0 {
        return Ok(source);
    }
    if interrupt.cancelled() {
        return Err(Error::Cancelled);
    }
    let capacity = source.tile_count().checked_mul(9).ok_or(AllocationError::SizeOverflow)?;
    let coordinate_bytes = capacity.checked_mul(std::mem::size_of::<TileCoord>()).ok_or(AllocationError::SizeOverflow)?;
    // Protect the plan itself before reserving it. Neighbouring dense tiles overlap:
    // the upper bound for this scratch is not the number of output tile allocations.
    if coordinate_bytes > max_extra_bytes {
        return Err(Error::BudgetExceeded { required: coordinate_bytes, limit: max_extra_bytes });
    }
    let mut coordinates = Vec::new();
    coordinates.try_reserve_exact(capacity).map_err(|_| AllocationError::NotEnoughMemory { bytes: coordinate_bytes })?;
    for (coordinate, _) in source.tiles() {
        if interrupt.cancelled() {
            return Err(Error::Cancelled);
        }
        // A one-pixel kernel can affect an adjacent missing tile, but no further tile.
        coordinates.extend(coordinate.rect().inflate(1).intersect(&area).tiles());
    }
    coordinates.sort_unstable();
    coordinates.dedup();
    if coordinates.is_empty() {
        return Ok(source);
    }
    let required = workspace_bytes(source.tile_count(), coordinates.len(), source.format())?;
    if required > max_extra_bytes {
        return Err(Error::BudgetExceeded { required, limit: max_extra_bytes });
    }
    let mut output = source.clone();
    for coordinate in coordinates {
        let region = coordinate.rect().intersect(&area);
        let mut y = region.y0;
        while y < region.y1 {
            let y1 = y.saturating_add(PATCH).min(region.y1);
            let mut x = region.x0;
            while x < region.x1 {
                if interrupt.cancelled() {
                    return Err(Error::Cancelled);
                }
                let x1 = x.saturating_add(PATCH).min(region.x1);
                let patch = Rect::new(x, y, x1, y1);
                // Missing tiles are constant. Only a patch whose halo reaches stored
                // pixels can differ, even when two stored tiles are very far apart.
                if patch.inflate(1).intersect(&area).tiles().any(|tile| source.tile(tile).is_some()) {
                    smooth_patch(&source, &mut output, patch, area, f64::from(amount) / 100.0)?;
                }
                x = x1;
            }
            y = y1;
        }
    }
    Ok(output)
}

fn smooth_patch(source: &Surface, output: &mut Surface, patch: Rect, area: Rect, mix: f64) -> Result<(), AllocationError> {
    let read = patch.inflate(1).intersect(&area);
    let samples = source.try_read_region(read)?;
    let channels = source.channels();
    let colours = source.format().mode.color_channels();
    let alpha = source.format().alpha.then_some(colours);
    let len = (patch.width() as usize).checked_mul(patch.height() as usize).and_then(|n| n.checked_mul(channels)).ok_or(AllocationError::SizeOverflow)?;
    let mut result = Vec::new();
    let mut changed = false;
    result.try_reserve_exact(len).map_err(|_| AllocationError::NotEnoughMemory { bytes: len.saturating_mul(std::mem::size_of::<f32>()) })?;
    let pixel = |x: i32, y: i32| -> Result<&[f32], AllocationError> {
        let x = x.clamp(read.x0, read.x1 - 1).abs_diff(read.x0) as usize;
        let y = y.clamp(read.y0, read.y1 - 1).abs_diff(read.y0) as usize;
        let start =
            y.checked_mul(read.width() as usize).and_then(|n| n.checked_add(x)).and_then(|n| n.checked_mul(channels)).ok_or(AllocationError::SizeOverflow)?;
        samples.get(start..start.checked_add(channels).ok_or(AllocationError::SizeOverflow)?).ok_or(AllocationError::SizeOverflow)
    };
    for y in patch.y0..patch.y1 {
        for x in patch.x0..patch.x1 {
            let centre = pixel(x, y)?;
            let centre_alpha = alpha.and_then(|a| centre.get(a)).copied().unwrap_or(1.0);
            if centre_alpha <= 0.0 || !centre_alpha.is_finite() || !centre.iter().take(colours).any(|value| value.is_finite()) {
                result.extend_from_slice(centre);
                continue;
            }
            // Reuse the checked pixel slice and coverage across native colour channels.
            // Keep the original row-major accumulation order and channel-specific exclusion
            // of non-finite values: one invalid colour must not discard its other channels.
            let mut neighbours = [None; 9];
            for (slot, (dx, dy, kernel)) in neighbours.iter_mut().zip([
                (-1, -1, 1.0),
                (0, -1, 2.0),
                (1, -1, 1.0),
                (-1, 0, 2.0),
                (0, 0, 4.0),
                (1, 0, 2.0),
                (-1, 1, 1.0),
                (0, 1, 2.0),
                (1, 1, 1.0),
            ]) {
                let neighbour = pixel(x.saturating_add(dx), y.saturating_add(dy))?;
                let coverage = alpha.and_then(|a| neighbour.get(a)).copied().unwrap_or(1.0);
                if coverage > 0.0 && coverage.is_finite() {
                    *slot = Some((neighbour, kernel * f64::from(coverage)));
                }
            }
            for (channel, &original) in centre.iter().enumerate() {
                if Some(channel) == alpha || !original.is_finite() {
                    result.push(original);
                    continue;
                }
                let mut weighted = 0.0f64;
                let mut weight = 0.0f64;
                for &(neighbour, w) in neighbours.iter().flatten() {
                    let value = neighbour.get(channel).copied().ok_or(AllocationError::SizeOverflow)?;
                    if value.is_finite() {
                        weighted += f64::from(value) * w;
                        weight += w;
                    }
                }
                let value = if weight > 0.0 { (f64::from(original) * (1.0 - mix) + weighted / weight * mix) as f32 } else { original };
                changed |= value.to_bits() != original.to_bits();
                result.push(value);
            }
        }
    }
    if changed { output.try_write_region(patch, &result) } else { Ok(()) }
}

#[cfg(test)]
#[path = "resize_noise_tests.rs"]
mod tests;
