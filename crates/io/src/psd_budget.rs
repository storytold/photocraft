//! Conservative preflight for the main PSD pixel paths. This bounds decoded layer/mask/
//! merged and pattern pixels, not parser metadata or smart-filter caches (separate limits).
//!
//! Reserve the sum of all possible retained tiles and the largest workspace, without credit
//! for pruning or tile sharing. Reserving before any worker starts makes scheduling irrelevant.

use craft_psd::{
    Compression, PsdFile,
    layer::{CHANNEL_REAL_USER_MASK, CHANNEL_TRANSPARENCY, CHANNEL_USER_MASK, ChannelData, Rect},
};
use photocraft_geom::TILE_SIZE;

use crate::IoError;

/// Default allowance for PSD layer, mask and merged-image pixels, including conversion
/// workspace and tile padding. Other format/parser limits still apply. Callers may lower it.
pub const DEFAULT_PSD_IMPORT_PIXEL_BYTES: u64 = if cfg!(target_arch = "wasm32") { 1 << 30 } else { 2 << 30 };

/// Structured memory estimate for a PSD/PSB import.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PsdMemoryEstimate {
    /// Bytes required for all possible retained layer, mask, and merged surfaces.
    pub retained_bytes: u64,
    /// Largest scratch/conversion workspace required during decoding.
    pub workspace_bytes: u64,
    /// Total peak requirement (retained + workspace).
    pub total_bytes: u64,
    /// The part of `retained_bytes` that is tile pixels (layer, mask, channel, fallback and
    /// pattern surfaces). Tiles can be spilled to the scratch disk while it is on, so admission
    /// does not bound them by physical RAM; the merged planes, pattern decodes and the workspace
    /// are ordinary memory.
    pub tile_bytes: u64,
}

#[derive(Default)]
struct ImportBudget {
    retained: u64,
    workspace: u64,
    tiles: u64,
}

#[cfg(any(test, feature = "testgen"))]
thread_local! {
    /// Extra bytes added to every estimate on this thread by [`with_test_estimate_charge`].
    static TEST_ESTIMATE_CHARGE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Extra tile-pixel bytes added by [`with_test_tile_charge`].
    static TEST_TILE_CHARGE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Adds `bytes` to every PSD memory estimate made on this thread while `f` runs.
///
/// A test seam: an admission-threshold test can use a tiny fixture, so nothing near a gigabyte
/// is ever allocated, while still exercising the real import path with its approval flags and
/// gate ordering. Scoped to the thread and restored on return or panic.
///
/// The charge lives on the calling thread. A real import that runs on another thread (or a
/// worker the engine starts for it) does not see it unless the caller propagates an explicitly
/// captured scope: [`crate::memory::TestMemoryScope`] captures this charge together with the
/// fixed mock snapshot, so an engine worker that enters that scope makes the same estimates as
/// the test thread. This is the seam engine and UI dev-dependency tests use through the
/// `testgen` feature; it is never process-global.
#[cfg(any(test, feature = "testgen"))]
pub fn with_test_estimate_charge<R>(bytes: u64, f: impl FnOnce() -> R) -> R {
    struct Reset(u64);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_ESTIMATE_CHARGE.with(|c| c.set(self.0));
        }
    }
    let prev = TEST_ESTIMATE_CHARGE.with(|c| c.replace(bytes));
    let _reset = Reset(prev);
    f()
}

/// [`with_test_estimate_charge`] for tile pixels: `bytes` are added to every estimate made on
/// this thread while `f` runs, as spillable tile bytes ([`PsdMemoryEstimate::tile_bytes`]), so a
/// scratch-aware admission test needs no huge fixture. Captured by
/// [`crate::memory::TestMemoryScope`] like the plain charge.
#[cfg(any(test, feature = "testgen"))]
pub fn with_test_tile_charge<R>(bytes: u64, f: impl FnOnce() -> R) -> R {
    struct Reset(u64);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_TILE_CHARGE.with(|c| c.set(self.0));
        }
    }
    let prev = TEST_TILE_CHARGE.with(|c| c.replace(bytes));
    let _reset = Reset(prev);
    f()
}

/// The calling thread's current (plain, tile) estimate charges, for an explicit scope to capture.
#[cfg(any(test, feature = "testgen"))]
pub(crate) fn test_estimate_charge() -> (u64, u64) {
    (TEST_ESTIMATE_CHARGE.with(|c| c.get()), TEST_TILE_CHARGE.with(|c| c.get()))
}

/// Enters captured estimate charges (an explicit [`crate::memory::TestMemoryScope`] worker) and
/// returns the charges they replaced, to restore after the scope ends.
#[cfg(any(test, feature = "testgen"))]
pub(crate) fn enter_test_estimate_charge(bytes: u64, tiles: u64) -> (u64, u64) {
    (TEST_ESTIMATE_CHARGE.with(|c| c.replace(bytes)), TEST_TILE_CHARGE.with(|c| c.replace(tiles)))
}

/// The test seam's extra (plain, tile) charges; zero in every other build.
fn test_estimate_charge_value() -> (u64, u64) {
    #[cfg(any(test, feature = "testgen"))]
    {
        test_estimate_charge()
    }
    #[cfg(not(any(test, feature = "testgen")))]
    {
        (0, 0)
    }
}

fn overflow() -> IoError {
    IoError::Unsupported("PSD import pixel memory estimate overflow".into())
}

// inflate_checked uses at least 8 KiB per stream, even for a one-pixel plane.
fn inflate_scratch(plane_bytes: u64, channels: u64) -> Result<u64, IoError> {
    mul(plane_bytes.saturating_add(1).clamp(8192, 1 << 20), channels)
}

fn mul(a: u64, b: u64) -> Result<u64, IoError> {
    a.checked_mul(b).ok_or_else(overflow)
}

/// Bytes decoding `channel` holds beyond a band: a ZIP stream can't be entered part way, so it is
/// inflated whole, with its encoded bytes read in first when they are still in the source. Raw and
/// RLE channels are read a band of rows at a time.
fn whole_plane_bytes(channel: Option<&ChannelData>, plane: u64) -> u64 {
    match channel {
        Some(c) if is_zip(c) => plane.saturating_add(c.stored.as_ref().map_or(0, |s| s.len)),
        _ => 0,
    }
}

/// Encoded bytes a band of `rows` rows reads in for `channel` when they are still in the source:
/// the decoder copies the band's span out of the source before decoding it. In memory the band is
/// borrowed. An RLE row's byte count is a `u16` in a PSD and a `u32` in a PSB, so padded rows can
/// make the span far larger than the decoded band; the channel's own length bounds it. A channel of
/// an unknown method is read in whole before the decoder refuses it.
fn band_input_bytes(channel: Option<&ChannelData>, rows: u64, row_bytes: u64, psb: bool) -> u64 {
    let Some((c, stored)) = channel.and_then(|c| Some((c, c.stored.as_ref()?))) else {
        return 0;
    };
    match c.compression {
        Some(Compression::Raw) => rows.saturating_mul(row_bytes).min(stored.len),
        Some(Compression::Rle) => rows.saturating_mul(if psb { u64::from(u32::MAX) } else { u64::from(u16::MAX) }).min(stored.len),
        Some(Compression::Unknown(_)) => stored.len,
        _ => 0,
    }
}

fn is_zip(channel: &ChannelData) -> bool {
    matches!(channel.compression, Some(Compression::Zip | Compression::ZipPrediction))
}

impl ImportBudget {
    fn retain(&mut self, bytes: u64) -> Result<(), IoError> {
        self.retained = self.retained.checked_add(bytes).ok_or_else(overflow)?;
        Ok(())
    }

    fn scratch(&mut self, bytes: u64) {
        self.workspace = self.workspace.max(bytes);
    }

    fn required(&self) -> Result<u64, IoError> {
        self.retained.checked_add(self.workspace).ok_or_else(overflow)
    }

    fn surface(&mut self, rect: Rect, channels: u64, sample: u64) -> Result<(), IoError> {
        if rect.is_empty() {
            return Ok(());
        }
        let tile = i64::from(TILE_SIZE);
        // Division must round down for negative offsets: even a 2x2 rect straddling the
        // origin occupies four tiles. Widen first, including the exclusive right/bottom edge.
        let nx = (i64::from(rect.right) - 1).div_euclid(tile) - i64::from(rect.left).div_euclid(tile) + 1;
        let ny = (i64::from(rect.bottom) - 1).div_euclid(tile) - i64::from(rect.top).div_euclid(tile) + 1;
        let bytes = mul(mul(mul(nx as u64, ny as u64)?, (TILE_SIZE as u64).pow(2))?, mul(channels, sample)?)?;
        self.tile(bytes)
    }

    /// Retained tile pixels: spillable to the scratch disk.
    fn tile(&mut self, bytes: u64) -> Result<(), IoError> {
        self.retain(bytes)?;
        self.tiles = self.tiles.checked_add(bytes).ok_or_else(overflow)?;
        Ok(())
    }
}

/// A generative layer's variations (`pcGn`, #17243), each kept as a surface of its own beside the
/// layer's pixels, whichever one the layer shows. Each is inflated whole into a buffer of its
/// samples before it is copied into its tiles. A block the importer won't decode (a later
/// version, a damaged header, variations in another format than the layer's `format`) costs
/// nothing.
fn generative_variations(budget: &mut ImportBudget, data: &[u8], format: photocraft_color::PixelFormat) -> Result<(), IoError> {
    let Ok(layout) = crate::generative_map::layout(data) else { return Ok(()) };
    if !crate::generative_map::fits_format(&layout, format) {
        return Ok(());
    }
    let sample = layout.bytes_per_pixel as u64;
    for v in &layout.variations {
        let b = v.bounds;
        budget.surface(Rect { top: b.y0, left: b.x0, bottom: b.y1, right: b.x1 }, 1, sample)?;
        let samples = v.inflated_bytes(layout.bytes_per_pixel);
        budget.scratch(samples.checked_add(inflate_scratch(samples, 1)?).ok_or_else(overflow)?);
    }
    Ok(())
}

/// The merged image of a file opened as its layers, read for its extra (alpha, spot, Quick Mask)
/// channels. It is never expanded to floats whole: each extra plane is copied into its tiles as
/// bytes.
fn merged_beside_layers(budget: &mut ImportBudget, h: &craft_psd::Header, cc: u64, sample: u64, encoded: u64) -> Result<(), IoError> {
    let pixels = mul(u64::from(h.width), u64::from(h.height))?;
    let channels = u64::from(h.channels);
    let canvas = Rect::from_xywh(0, 0, h.width, h.height);
    budget.surface(canvas, channels.saturating_sub(cc), sample)?;
    // The surface made from the merged image when no layer record gives a layer.
    budget.surface(canvas, cc + 1, sample)?;
    // The decoded planes and the encoded bytes both stay alive while layers and channels are built.
    let decoded = mul(mul(h.row_bytes() as u64, u64::from(h.height))?, channels)?;
    budget.retain(decoded)?;
    budget.retain(encoded)?;
    // Decoding: a file read from its source holds a second copy of the encoded bytes, beside the
    // RLE row index or the inflate buffer.
    let row_index = mul(mul(u64::from(h.height), channels)?, size_of::<usize>() as u64)?;
    let inflate = inflate_scratch(decoded, 1)?;
    budget.scratch(encoded.checked_add(row_index).and_then(|b| b.checked_add(inflate)).ok_or_else(overflow)?);
    // Building: that fallback surface's interleaved pixels, one tile row of them as floats (to
    // take the white matte out), and one extra plane in native byte order.
    let interleaved = mul(pixels, mul(cc + 2, sample)?)?;
    let band = mul(mul(u64::from(h.width), u64::from(h.height).min(TILE_SIZE as u64))?, mul(cc + 1, sample * 3 + 12)?)?;
    budget.scratch(interleaved.checked_add(band).ok_or_else(overflow)?);
    Ok(())
}

/// The merged image of a file opened from it alone: one without layers, or in a mode whose layers
/// are not read.
fn merged_as_document(budget: &mut ImportBudget, h: &craft_psd::Header, cc: u64, sample: u64) -> Result<(), IoError> {
    let pixels = mul(u64::from(h.width), u64::from(h.height))?;
    let channels = u64::from(h.channels);
    let canvas = Rect::from_xywh(0, 0, h.width, h.height);
    // Multichannel and extra channels become individual grayscale surfaces. Reserving
    // their tiles separately matters for images smaller than a tile.
    budget.surface(canvas, channels.max(cc + 1), sample.max(1))?;
    // A fallback surface can coexist with the layers when none produced usable pixels.
    budget.surface(canvas, cc + 1, sample.max(1))?;
    // The merged planes stay alive while layers are built.
    let merged = mul(mul(h.row_bytes() as u64, u64::from(h.height))?, channels)?;
    budget.retain(merged)?;
    // Include float expansion/readback and RGBA fallback, even for packed bitmap input.
    let converted = mul(pixels, mul(channels.max(cc + 1), sample * 3 + 12)?)?;
    budget.scratch(converted.checked_add(inflate_scratch(merged, 1)?).ok_or_else(overflow)?);
    Ok(())
}

/// Computes the conservative preflight pixel memory and workspace estimate for `file`.
///
/// No decoding here: even a compact ZIP stream must be refused before inflation. Layers and masks
/// are decoded into their tiles a band of rows at a time, so their workspace is one band's
/// buffers plus the whole planes of any ZIP channels. The merged image is still decoded whole.
pub fn estimate(file: &PsdFile) -> Result<PsdMemoryEstimate, IoError> {
    estimate_with_merged(file, file.image_data.encoded_len())
}

/// [`estimate`] while the merged image is still unread and `file.image_data` empty, as an import's
/// preflight sees the file: `merged_len` is the length of its encoded bytes.
pub(crate) fn estimate_with_merged(file: &PsdFile, merged_len: u64) -> Result<PsdMemoryEstimate, IoError> {
    let mut budget = ImportBudget::default();
    let h = &file.header;
    h.validate()?;
    let sample = u64::from(h.depth.div_ceil(8));
    let psb = h.version.is_psb();
    let cc = match h.color_mode {
        // Unknown modes use the RGB fallback, including its alpha channel.
        craft_psd::ColorMode::Unknown(_) => 3,
        mode => u64::from(mode.color_channels().unwrap_or(3)),
    };
    if super::psd_import::can_recover_layers(file) {
        // The format the importer gives a pixel layer, which a generative layer's variations must
        // share to be read.
        let layer_format = {
            let (mode, _, _, depth) = super::psd_import::import_format(file);
            photocraft_doc::Document::pixel_format_for(mode, depth)
        };
        for rec in file.layers() {
            if !rec.rect.is_empty() && rec.channels.iter().any(|c| c.id >= 0 || c.id == -1) {
                let (w, hh) = rec.rect.size()?;
                let pixels = mul(w as u64, hh as u64)?;
                budget.surface(rec.rect, cc + 1, sample)?;
                // One band's planes + interleave + temporary float pixels, as the importer's
                // `band_rows` cuts them, even for a single very wide row.
                let row_bytes = usize::try_from(mul(w as u64, mul(cc + 1, sample)?)?).unwrap_or(usize::MAX);
                let band_rows = (super::psd_import::band_height(row_bytes) as u64).min(hh as u64);
                let band = mul(mul(w as u64, band_rows)?, mul(cc + 1, sample * 3 + 4)?)?;
                // The ZIP channels' planes are inflated side by side and live until the layer ends.
                let plane = mul(pixels, sample)?;
                let ids = || (0..cc as i16).chain([CHANNEL_TRANSPARENCY]);
                // Only ZIP channels inflate, so only they need the inflate scratch.
                let zip = ids().filter(|&id| rec.channel(id).is_some_and(is_zip)).count() as u64;
                let scratch = if zip == 0 { 0 } else { inflate_scratch(plane, zip)? };
                // Every channel's band is decoded at once, each with its encoded input.
                let workspace = ids().try_fold(band.checked_add(scratch).ok_or_else(overflow)?, |sum, id| {
                    let channel = rec.channel(id);
                    sum.checked_add(whole_plane_bytes(channel, plane))
                        .and_then(|sum| sum.checked_add(band_input_bytes(channel, band_rows, w as u64 * sample, psb)))
                        .ok_or_else(overflow)
                })?;
                // RLE row indexes live beside decoded planes.
                budget.scratch(workspace.checked_add(mul(hh as u64 + 1, (cc + 1) * 8)?).ok_or_else(overflow)?);
            }
            if let Some(mask) = rec.layer_mask() {
                for (id, rect) in [(CHANNEL_USER_MASK, mask.rect), (CHANNEL_REAL_USER_MASK, mask.real.map_or(mask.rect, |m| m.rect))] {
                    if rec.channel(id).is_none() || rect.is_empty() {
                        continue;
                    }
                    let (w, hh) = rect.size()?;
                    budget.surface(rect, 1, sample)?;
                    // The layer's ZIP decoders have been dropped before record_mask runs.
                    let pixels = mul(w as u64, hh as u64)?;
                    let band_rows = (hh as u64).min(TILE_SIZE as u64);
                    let band = mul(mul(w as u64, band_rows)?, sample * 3 + 4)?
                        .checked_add(band_input_bytes(rec.channel(id), band_rows, w as u64 * sample, psb))
                        .ok_or_else(overflow)?;
                    let plane = mul(pixels, sample)?;
                    // A ZIP mask is inflated whole, with the inflate scratch beside it; an RLE one
                    // keeps its row index (the layer's RLE row indexes are charged likewise).
                    let extra = match rec.channel(id) {
                        Some(c) if is_zip(c) => inflate_scratch(plane, 1)?,
                        Some(c) if c.compression == Some(Compression::Rle) => mul(hh as u64 + 1, 8)?,
                        _ => 0,
                    };
                    budget.scratch(band.checked_add(whole_plane_bytes(rec.channel(id), plane)).and_then(|b| b.checked_add(extra)).ok_or_else(overflow)?);
                }
            }
            if let Some(block) = rec.block(&crate::generative_map::PSD_KEY) {
                generative_variations(&mut budget, &block.data, layer_format)?;
            }
        }
    }
    if super::psd_import::merged_needed(file) {
        if super::psd_import::can_recover_layers(file) {
            merged_beside_layers(&mut budget, h, cc, sample, merged_len)?;
        } else {
            merged_as_document(&mut budget, h, cc, sample)?;
        }
    }
    let mut patterns = craft_psd::patterns::PatternBudget::default();
    for block in file.global_blocks.iter().filter(|b| crate::pattern_map::PATTERN_KEYS.contains(&b.key)) {
        // Earlier records can decode before a malformed later record discards the block.
        let items = craft_psd::patterns::pattern_block_memory(&block.data, &mut patterns);
        for p in items {
            let pixels = mul(u64::from(p.width), u64::from(p.height))?;
            let sample = u64::from(p.depth.div_ceil(8));
            let color = if p.mode == 2 { 3 } else { craft_psd::patterns::mode_channels(p.mode) as u64 };
            let alpha = u64::from(p.planes > craft_psd::patterns::mode_channels(p.mode));
            budget.surface(Rect::from_xywh(0, 0, p.width, p.height), color + alpha, sample)?;
            // The block parser returns all planes together. Count them as retained so
            // previous converted patterns and later blocks cannot reuse this allowance.
            budget.retain(p.decoded_bytes)?;
            // Channel clones/bitmap expansion, indexed RGB expansion and interleave.
            // Include a source plane during padded channel placement as well.
            let converted = mul(pixels, mul((p.planes as u64).max(color + alpha) + color + alpha + 3, sample)?)?;
            budget.scratch(converted.checked_add(p.decoded_bytes).ok_or_else(overflow)?);
        }
    }
    let (charge, tile_charge) = test_estimate_charge_value();
    budget.retain(charge)?;
    budget.tile(tile_charge)?;
    let total_bytes = budget.required()?;
    Ok(PsdMemoryEstimate { retained_bytes: budget.retained, workspace_bytes: budget.workspace, total_bytes, tile_bytes: budget.tiles })
}

/// Checks that `file`'s estimate does not exceed `limit`.
pub fn check(file: &PsdFile, limit: u64) -> Result<PsdMemoryEstimate, IoError> {
    let est = estimate(file)?;
    if est.total_bytes > limit {
        return Err(IoError::PsdImportBudget { required: est.total_bytes, limit, free_memory: None });
    }
    Ok(est)
}

#[cfg(test)]
mod tests;
