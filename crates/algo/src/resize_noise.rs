//! Original bounded post-resize smoothing for Image Size's Reduce Noise control.
//!
//! This is a native-channel binomial blend, not a fitted Preserve Details model.

use photocraft_color::PixelFormat;
use photocraft_geom::{Rect, TILE_SIZE, TileCoord};
use photocraft_raster::{AllocationError, Interrupt, Surface};

const PATCH: i32 = 64;
// A fixed admission cap, independent of CPU count: never retain image-sized results.
#[cfg(not(target_arch = "wasm32"))]
const BATCH: usize = 4;
#[cfg(target_arch = "wasm32")]
const BATCH: usize = 1;

struct PatchResult {
    patch: Rect,
    result: Result<Option<Vec<f32>>, Error>,
}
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
    // Every admitted worker may retain both read and result buffers at once. Also
    // charge its neighbour/Vec stack and all fixed result records before cloning.
    let scratch_bytes = scratch_bytes
        .checked_add(std::mem::size_of::<[Option<(&[f32], f64)>; 9]>())
        .and_then(|n| n.checked_add(2 * std::mem::size_of::<Vec<f32>>()))
        .and_then(|n| n.checked_mul(BATCH))
        .and_then(|n| n.checked_add(std::mem::size_of::<[PatchResult; BATCH]>()))
        .ok_or(AllocationError::SizeOverflow)?;
    output_tiles
        .checked_mul(tile_bytes.checked_add(TILE_METADATA).ok_or(AllocationError::SizeOverflow)?)
        .and_then(|n| n.checked_add(source_tiles.checked_mul(TILE_METADATA)?))
        .and_then(|n| n.checked_add(coordinate_bytes))
        .and_then(|n| n.checked_add(scratch_bytes))
        .ok_or(AllocationError::SizeOverflow)
}

/// Peak transient packed scratch reads, at most one per worker. Source tile
/// residency and the existing decoded patch samples are separate quantities.
pub fn packed_reload_bytes(source_tiles: usize, _format: PixelFormat) -> Result<u64, AllocationError> {
    #[cfg(target_arch = "wasm32")]
    let per_worker = 0usize; // Image Size does not enable scratch spilling on web.
    #[cfg(not(target_arch = "wasm32"))]
    let per_worker = photocraft_raster::spill::packed_tile_reload_bytes(&_format).ok_or(AllocationError::SizeOverflow)?;
    let bytes = source_tiles.min(BATCH).checked_mul(per_worker).ok_or(AllocationError::SizeOverflow)?;
    u64::try_from(bytes).map_err(|_| AllocationError::SizeOverflow)
}

/// Blend a fixed 3x3 binomial average into already-resampled colour pixels.
///
/// Zero returns the owned surface verbatim, without an allocation or tile walk. Positive
/// amounts read immutable source pixels, copy the original alpha, and retain the hidden
/// colour of fully transparent centre pixels. Channels stay in their native colour model;
/// no profile conversion or float-range clamp is introduced. Edges repeat within `area`.
///
/// Only stored tiles and their immediate neighbours are visited, never the bounding box
/// between distant tiles. Scratch is at most four 66x66 inputs and four 64x64 output patches (one on wasm).
/// `max_extra_bytes` first protects coordinate storage, then admits unique candidate
/// output tiles, scratch and conservative metadata before the Surface COW clone. The underlying
/// raster API's map/Arc metadata allocations remain infallible; pixel buffers are fallible.
/// This worker limit covers the plan, COW output/metadata and decoded patch/read/result
/// buffers, not source tile residency or packed scratch reload buffers. Image Size
/// forecasts those separately; on native this is not a memory reservation.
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
    let mut batch: [PatchResult; BATCH] = std::array::from_fn(|_| PatchResult { patch: Rect::new(0, 0, 0, 0), result: Ok(None) });
    let mut count = 0;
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
                    let slot = batch.get_mut(count).ok_or(AllocationError::SizeOverflow)?;
                    slot.patch = patch;
                    count += 1;
                    if count == BATCH {
                        run_batch(&source, &mut output, &mut batch, area, f64::from(amount) / 100.0, interrupt)?;
                        count = 0;
                    }
                }
                x = x1;
            }
            y = y1;
        }
    }
    if count > 0 {
        let pending = batch.get_mut(..count).ok_or(AllocationError::SizeOverflow)?;
        run_batch(&source, &mut output, pending, area, f64::from(amount) / 100.0, interrupt)?;
    }
    Ok(output)
}

fn run_batch(source: &Surface, output: &mut Surface, batch: &mut [PatchResult], area: Rect, mix: f64, interrupt: &Interrupt<'_>) -> Result<(), Error> {
    if interrupt.cancelled() {
        return Err(Error::Cancelled);
    }
    crate::par::chunks_mut(batch, 1, true, |_, chunk| {
        if let Some(slot) = chunk.first_mut() {
            slot.result = compute_patch(source, slot.patch, area, mix, interrupt);
        }
    });
    if interrupt.cancelled() {
        return Err(Error::Cancelled);
    }
    // Reject the entire batch before publishing anything if any worker failed.
    for slot in batch.iter_mut() {
        if slot.result.is_err() {
            return std::mem::replace(&mut slot.result, Ok(None)).map(|_| ());
        }
    }
    // Only this thread mutates the COW tile map. Preserve serial patch order and
    // quantization; all workers read the same immutable pre-smoothing source.
    for slot in batch {
        if interrupt.cancelled() {
            return Err(Error::Cancelled);
        }
        if let Some(samples) = std::mem::replace(&mut slot.result, Ok(None))? {
            output.try_write_region(slot.patch, &samples)?;
        }
    }
    Ok(())
}

fn compute_patch(source: &Surface, patch: Rect, area: Rect, mix: f64, interrupt: &Interrupt<'_>) -> Result<Option<Vec<f32>>, Error> {
    if interrupt.cancelled() {
        return Err(Error::Cancelled);
    }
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
        if interrupt.cancelled() {
            return Err(Error::Cancelled);
        }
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
    Ok(changed.then_some(result))
}

#[cfg(test)]
#[path = "resize_noise_tests.rs"]
mod tests;
