//! PSD/PSB → [`Document`].

use std::sync::Arc;

use craft_psd::layer::{CHANNEL_REAL_USER_MASK, CHANNEL_TRANSPARENCY, CHANNEL_USER_MASK};
use craft_psd::resources::{decode_resource_name, ids};
use craft_psd::tagged::BlockData;
use craft_psd::{ColorMode as PsdMode, LayerNode, LayerRecord, PsdFile, TaggedBlock};
use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{
    AlphaChannel, Document, Effects, FillCache, Group, Layer, LayerContent, LayerMask, PsdGlobalBlock, ShapeLayer, SmartContentsId, SmartObject, SmartSource,
    TextLayer,
};
use photocraft_geom::{Rect, Size, TILE_SIZE};
use photocraft_raster::Surface;

use crate::adjust_map::{self, ADJUSTMENT_KEYS};
use crate::blocks;
use crate::pixels::{max_sample, sample_for_depth, try_interleave, zero_sample};

/// Resources that are mapped to document fields or regenerated on export.
pub(crate) const MAPPED_RESOURCES: [u16; 19] = [
    ids::GLOBAL_ANGLE,
    ids::GLOBAL_ALTITUDE,
    ids::RESOLUTION_INFO,
    ids::ICC_PROFILE,
    ids::XMP,
    ids::EXIF,
    ids::VERSION_INFO,
    ids::THUMBNAIL,
    ids::THUMBNAIL_PS4,
    ids::LAYER_STATE,
    ids::LAYER_GROUP_INFO,
    1032, // grid and guides
    1045, // unicode alpha names
    1006, // pascal alpha names
    1069, // layer selection ids
    1072, // layer group(s) enabled id
    crate::channel_map::DISPLAY_INFO,
    crate::channel_map::DISPLAY_INFO_OLD,
    crate::channel_map::QUICK_MASK_INFO,
];

/// Blocks regenerated from document fields on export; not kept in
/// `Layer::psd_blocks`.
pub(crate) const REGENERATED: [&[u8; 4]; 9] = [b"luni", b"lyid", b"lsct", b"lsdk", b"iOpa", b"lspf", b"lclr", b"lfx2", b"lfxs"];

pub(crate) struct Ctx<'a> {
    pub file: &'a PsdFile,
    /// Global blocks shared with the document.
    pub global: Vec<PsdGlobalBlock>,
    pub fmt: PixelFormat,
    pub mask_fmt: PixelFormat,
    pub cc: usize,
    pub cmyk: bool,
    pub warnings: Vec<String>,
    /// Decoding encountered damaged PSD data; interactive opens ask whether to continue.
    pub damaged: bool,
    /// Source reads and pixel allocation failures must fail the open.
    pub fatal_error: Option<crate::IoError>,
    /// Document resolution (type sizes are converted to points with it).
    pub dpi: f32,
    /// The parsed `Txt2` block (type settings EngineData lacks, e.g. optical kerning).
    pub txt2: Option<photocraft_text::engine_data::Value>,
    /// Smart-filter caches from the global `FEid`/`FXid` blocks (filter masks, by placed id).
    pub filter_effects: Vec<craft_psd::filter_effects::FilterEffectsItem>,
    /// Filter-mask pixels decoded once per placed id. Each layer applies its own switches to a
    /// surface clone, sharing tile storage even when its enabled/linked state differs.
    pub filter_masks: std::collections::HashMap<String, Option<Surface>>,
    /// The same for the unfiltered pixels the mask mixes back in.
    pub unfiltered: std::collections::HashMap<String, Option<Surface>>,
    /// Pixel bytes retained in [`Self::unfiltered`], held under [`MAX_UNFILTERED_BYTES`].
    pub unfiltered_bytes: u64,
    /// Placed layers naming the same source share editable contents, not their placement.
    pub smart_contents: std::collections::HashMap<String, SmartContentsId>,
    /// Source sizes of `PlLd`-only placed layers, by source id (read once per embedded file).
    pub plld_sizes: std::collections::HashMap<String, Option<(f64, f64)>>,
    /// Shared vector previews are hashed/parsed once, under a per-file work budget.
    pub vector_previews: crate::vector_preview::ImportCache,
    /// Cancellation and progress for background opens (checked per layer record).
    pub ctl: photocraft_raster::Interrupt<'a>,
    /// Layer records decoded so far, out of `total` (progress).
    pub done: usize,
    /// Uniform tiles shared across imported layers.
    pub uniform: photocraft_raster::TileInterner,
    pub total: usize,
}

/// Bytes of interleaved pixels a band decoded into tiles at once aims at: whole layers up to this
/// size decode in one band, larger ones in bands of whole tile rows.
const BAND_BYTES: usize = 32 << 20;

/// Maps the few channels of one layer or band in file order. Small reads run on the
/// importing thread to avoid starting workers for each layer.
fn map_channels<T: Sync, R: Send>(channels: &[T], decoded_bytes: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if decoded_bytes <= crate::pixels::INLINE_PIXEL_BYTES {
        return channels.iter().map(f).collect();
    }
    crate::pixels::par_map(channels.iter().collect(), f)
}

/// Row ranges (`0..h`, relative to a layer whose first row is at document row `top`) to decode a
/// layer in: each ends on a tile row boundary, so no tile is written by two bands, and holds
/// about [`BAND_BYTES`] of `row_bytes`-byte rows.
fn band_rows(top: i32, h: usize, row_bytes: usize) -> Vec<(usize, usize)> {
    row_bands(top, h, band_height(row_bytes))
}

/// Rows in a band of a layer with `row_bytes`-byte interleaved rows: a positive multiple of
/// `TILE_SIZE`. The memory budget charges a layer's working buffers for this many rows.
pub(crate) fn band_height(row_bytes: usize) -> usize {
    let tile = TILE_SIZE as usize;
    (BAND_BYTES / row_bytes.max(1)).max(tile) / tile * tile
}

// `rows` is a positive multiple of TILE_SIZE. Mask decoding uses one tile row at a
// time so a narrow but tall mask never needs a whole-plane conversion buffer.
fn row_bands(top: i32, h: usize, rows: usize) -> Vec<(usize, usize)> {
    // The first band ends at the first tile boundary at least `rows` rows in.
    let into_tile = usize::try_from(top.rem_euclid(TILE_SIZE)).unwrap_or(0);
    let mut out = Vec::new();
    let mut r0 = 0;
    let mut r1 = rows - into_tile;
    while r0 < h {
        let end = r1.min(h);
        out.push((r0, end));
        r0 = end;
        r1 = end + rows;
    }
    out
}

pub(crate) fn import_format(file: &PsdFile) -> (ColorMode, bool, bool, SampleType) {
    let mode = doc_mode(file.header.color_mode).unwrap_or(ColorMode::Rgb);
    let layered = matches!(mode, ColorMode::Grayscale | ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab) && file.header.depth != 1;
    let multichannel = mode == ColorMode::Multichannel && file.header.depth != 1;
    let depth = if layered || multichannel { sample_for_depth(file.header.depth) } else { SampleType::U8 };
    (mode, layered, multichannel, depth)
}

fn doc_mode(m: PsdMode) -> Option<ColorMode> {
    Some(match m {
        PsdMode::Bitmap => ColorMode::Bitmap,
        PsdMode::Grayscale => ColorMode::Grayscale,
        PsdMode::Indexed => ColorMode::Indexed,
        PsdMode::Rgb => ColorMode::Rgb,
        PsdMode::Cmyk => ColorMode::Cmyk,
        PsdMode::Multichannel => ColorMode::Multichannel,
        PsdMode::Duotone => ColorMode::Duotone,
        PsdMode::Lab => ColorMode::Lab,
        PsdMode::Unknown(_) => return None,
    })
}

// Real-mask metadata without a -3 channel still selects the synthetic -2 mask.
fn selected_real_mask(rec: &LayerRecord) -> Option<craft_psd::RealMask> {
    rec.channel(CHANNEL_REAL_USER_MASK)?;
    rec.layer_mask()?.real
}

/// A feathered mask fades a solid colour fill layer in past the layer's bounds, where its stored
/// pixels stop: the colour is rendered instead, as a soft pattern shape's fill is. Other fills
/// keep their stored pixels, which may be all the file holds of them (a noise gradient's colours
/// aren't stored), and so does a fill whose pixels could not be decoded, which stays empty.
fn render_feathered_fill(l: &mut Layer) {
    let feathered = l.mask.as_ref().is_some_and(|m| m.enabled && m.feather > 0.0) || l.vector_mask.as_ref().is_some_and(|m| m.enabled && m.feather > 0.0);
    let solid = matches!(l.content, LayerContent::Fill(photocraft_doc::Fill::Solid(_)));
    let decoded = l.fill_cache.as_ref().is_some_and(|c| c.surface.tile_count() != 0);
    if feathered && solid && decoded {
        l.fill_cache = None;
    }
}

/// The (density, feather) a shape layer's mask parameters give its path, which is its vector
/// mask: (1, 0) without them.
fn shape_mask_params(rec: &LayerRecord) -> (f32, f32) {
    let p = rec.layer_mask().and_then(|m| m.parameters);
    let density = p.and_then(|p| p.vector_density).map_or(1.0, |d| f32::from(d) / 255.0);
    let feather = p.and_then(|p| p.vector_feather).filter(|f| f.is_finite()).map_or(0.0, |f| (f as f32).clamp(0.0, 1000.0));
    (density, feather)
}

/// Multiplies a shape layer's stored alpha by the mask rendered from its path when the pixels are
/// opaque all over the layer's `bounds`, the fill alone. Pixels that already hold the shape are left
/// as they are.
fn clip_to_rendered_mask(cache: &mut Surface, bounds: Rect, mask: &Surface) -> Result<(), photocraft_raster::AllocationError> {
    // Transparent pixels fall outside the content bounds, so an opaque layer fills them; this also
    // skips a declared rect that holds no data before any of it is read.
    if bounds.is_empty() || !cache.content_bounds().contains_rect(&bounds) {
        return Ok(());
    }
    let channels = cache.channels();
    let bands = || {
        let next = |top: i32| top.saturating_add(TILE_SIZE - top.rem_euclid(TILE_SIZE));
        std::iter::successors(Some(bounds.y0), move |&top| Some(next(top)).filter(|&t| t < bounds.y1))
            .map(move |top| Rect::new(bounds.x0, top, bounds.x1, next(top).min(bounds.y1)))
    };
    for band in bands() {
        if cache.try_read_region(band)?.chunks_exact(channels).any(|px| px[channels - 1] < 1.0) {
            return Ok(());
        }
    }
    for band in bands() {
        let (mut pixels, coverage) = (cache.try_read_region(band)?, mask.try_read_region(band)?);
        let mut changed = false;
        for (px, &m) in pixels.chunks_exact_mut(channels).zip(&coverage) {
            let alpha = px[channels - 1];
            px[channels - 1] = alpha * m.clamp(0.0, 1.0);
            changed |= px[channels - 1] < alpha;
        }
        // A band the mask leaves whole is not written, so it keeps the tiles it shares.
        if changed {
            cache.try_write_region(band, &pixels)?;
        }
    }
    cache.prune();
    Ok(())
}

/// The fill of a plain shape layer (fill block + vector path, no stroke) to import as a fill layer
/// with a vector mask: when it fills with a pattern, which the shape renderer can't draw (`.1`
/// true when its vector mask is also soft: a density below 100 % or a feather). Other soft
/// shapes stay shapes with that density and feather.
fn soft_shape_fill(rec: &LayerRecord, has_vector: bool, fill_key: Option<&[u8; 4]>) -> Option<(photocraft_doc::Fill, bool)> {
    if !has_vector || rec.block(b"vstk").is_some() || rec.block(b"vscg").is_some() {
        return None;
    }
    let k = fill_key?;
    let fill = rec.block(k).and_then(|b| blocks::parse_fill(k, &b.data))?;
    let p = rec.layer_mask().and_then(|m| m.parameters);
    let soft = p.is_some_and(|p| p.vector_density.is_some_and(|d| d < 255) || p.vector_feather.is_some_and(|f| f > 0.0));
    // A pattern-filled shape can't be rasterized on its own (the compositor resolves the
    // document's patterns for fill layers), and its stored pixels may be the unclipped fill
    // (our own export writes fill layers so, #1907): it is a pattern fill layer seen through
    // its vector mask.
    let pattern = matches!(fill, photocraft_doc::Fill::Pattern { .. });
    pattern.then_some((fill, soft))
}

#[derive(Clone, Copy)]
struct DecodedImport<'a> {
    file: &'a PsdFile,
    merged: &'a Option<craft_psd::Result<Vec<u8>>>,
    sizes: Option<(usize, usize)>,
    canvas: Rect,
    layered: bool,
    multichannel: bool,
    depth: SampleType,
    fmt: PixelFormat,
}

/// Where a placed layer's source goes: read from `SoLd`/`SoLE`, or from a CS2 `PlLd` record.
/// An empty `id` leaves the contents unavailable (the stored pixels stay the rendering).
#[derive(Default)]
struct Placement {
    id: String,
    transform: photocraft_geom::Affine,
    perspective: Option<[f64; 9]>,
    warp: Option<photocraft_geom::warp::Warp>,
}

impl Ctx<'_> {
    fn allocation_failed(&mut self, error: impl std::fmt::Display) {
        let message = format!("PSD pixel allocation failed: {error}");
        self.warn(message.clone());
        self.fatal_error.get_or_insert(crate::IoError::OutOfMemory(message));
    }

    fn warn(&mut self, s: impl Into<String>) {
        self.warnings.push(s.into());
    }

    /// Records a PSD decoding failure and marks the import as potentially incomplete.
    /// Unlike compatibility warnings, this requires interactive confirmation.
    fn warn_unreadable_data(&mut self, s: impl Into<String>) {
        self.damaged = true;
        self.warn(s);
    }

    /// A channel that failed to decode: a failed read of the file is kept to fail the open
    /// (`true`); damaged data is warned about, its layer left empty (`false`).
    fn channel_failed(&mut self, name: &str, id: i16, e: &craft_psd::PsdError) -> bool {
        if let craft_psd::PsdError::Read(msg) = e {
            self.fatal_error.get_or_insert_with(|| crate::IoError::Read(format!("layer \"{name}\": {msg}")));
            return true;
        }
        if let craft_psd::PsdError::OutOfMemory(_) = e {
            self.allocation_failed(format!("layer \"{name}\" channel {id}: {e}"));
            return true;
        }
        self.warn_unreadable_data(format!("layer \"{name}\": channel {id} could not be decoded ({e}); treated as empty"));
        false
    }

    /// Source id, transform, (Distort/Perspective) projective placement and warp of a placed
    /// layer that has only a `PlLd` block, as Photoshop CS2 and older write it (#2465). `PlLd`
    /// stores the placed corners but not the source size, which comes from the embedded file.
    fn plld_placement(&mut self, data: &[u8], name: &str) -> Placement {
        let Some((id, p)) = blocks::parse_plld(data) else {
            self.warn(format!("layer \"{name}\": its placed-layer data (PlLd) could not be read; the smart object's contents are unavailable"));
            return Placement::default();
        };
        let warp = match blocks::parse_plld_warp(data) {
            blocks::PlldWarp::None => None,
            blocks::PlldWarp::Warp(w) => Some(w),
            blocks::PlldWarp::Unreadable => {
                // Re-rendering from the source would unwarp the layer: keep it as saved (its
                // warped pixels), as before PlLd was read.
                self.warn(format!(
                    "layer \"{name}\": its smart object warp (PlLd) could not be read; the layer keeps its warped pixels but its contents are unavailable"
                ));
                return Placement::default();
            }
        };
        let (global, ctl) = (&self.global, self.ctl);
        let size = *self
            .plld_sizes
            .entry(id.clone())
            .or_insert_with(|| crate::linked::source_size_in_blocks(global.iter().map(|(_, k, d)| (k, d.as_slice())), &id, &ctl));
        // Without the source (missing or unreadable), it is taken as placed at 100 %.
        let (transform, perspective) = blocks::plld_transform(&p, size, warp.as_ref());
        Placement { id, transform, perspective, warp }
    }

    /// Builds a raster surface from the layer channels, leaving the surface empty if
    /// any present channel fails to decode rather than inventing replacement pixels.
    fn record_surface(&mut self, rec: &LayerRecord, name: &str) -> Surface {
        let r = rec.rect;
        // Once the file couldn't be read the open fails: nothing more is decoded.
        if r.is_empty() || r.size().is_err() || self.fatal_error.is_some() {
            return Surface::new(self.fmt);
        }
        let (w, h) = r.size().unwrap_or((0, 0));
        let s = self.fmt.sample;
        let (depth, version) = (self.file.header.depth, self.file.header.version);
        let ids: Vec<i16> = (0..self.cc as i16).chain([CHANNEL_TRANSPARENCY]).collect();
        // A decoder per channel present (a ZIP channel is inflated here, the channels side by
        // side); the rows are then decoded and interleaved a band at a time straight into the
        // tiles, so no buffer of the whole layer (planes or interleaved) is ever held.
        let row_bytes = w * (self.cc + 1) * s.bytes();
        let decoders: Vec<Option<craft_psd::Result<craft_psd::RowDecoder<'_>>>> =
            map_channels(&ids, h.saturating_mul(row_bytes), |&id| rec.channel(id).map(|ch| ch.row_decoder(w, h, depth, version)));
        let mut failed = false;
        for (&id, d) in ids.iter().zip(&decoders) {
            if let Some(Err(e)) = d {
                self.channel_failed(name, id, e);
                failed = true;
            }
        }
        // A channel that is in the file but could not be decoded leaves the layer empty, as the
        // warning says. Filling in for it would paint an opaque black layer over the document.
        if failed {
            return Surface::new(self.fmt);
        }
        // Only decoded channel data justifies a buffer: the decoders bound their output by the
        // bytes in the file, but a bare rectangle can declare 300000² pixels in a few bytes (#755).
        if decoders.iter().all(Option::is_none) {
            self.warn_unreadable_data(format!("layer \"{name}\": no channel data for its {w}x{h} bounds; treated as empty"));
            return Surface::new(self.fmt);
        }
        let mut fill: Vec<Vec<u8>> = vec![zero_sample(s); self.cc];
        fill.push(max_sample(s));
        let mut invert = vec![self.cmyk; self.cc];
        invert.push(false);
        let mut surf = Surface::new(self.fmt);
        // Per channel, the rows recovered and the strict decoder's first refusal (#24132). Said once
        // the whole layer is read: a later channel that fails still empties it.
        let mut clipped: Vec<Option<(usize, String)>> = vec![None; ids.len()];
        for (b0, b1) in band_rows(r.top, h, row_bytes) {
            let mut planes: Vec<Option<craft_psd::Result<Vec<u8>>>> =
                map_channels(&decoders, (b1 - b0).saturating_mul(row_bytes), |d| d.as_ref().and_then(|d| d.as_ref().ok()).map(|d| d.rows(b0, b1)));
            // A band the strict decoder refused is decoded again by the recovery decoder, only its
            // own rows, so it needs no more memory than the strict band.
            for ((&id, p), seen) in ids.iter().zip(&mut planes).zip(&mut clipped) {
                let Some(Err(e)) = p else { continue };
                let band = rec
                    .channel(id)
                    .filter(|ch| ch.compression == Some(craft_psd::Compression::Rle))
                    .map(|ch| recover_rle_rows(ch, w, h, b0..b1, depth, version));
                match band {
                    Some(Ok((band, rows))) if rows > 0 => {
                        seen.get_or_insert_with(|| (0, e.to_string())).0 += rows;
                        *p = Some(Ok(band));
                    }
                    // Running out of memory or failing to read while recovering is reported as
                    // such, not as damage.
                    Some(Err(re @ (craft_psd::PsdError::OutOfMemory(_) | craft_psd::PsdError::Read(_)))) => {
                        self.channel_failed(name, id, &re);
                        return Surface::new(self.fmt);
                    }
                    _ => {
                        self.channel_failed(name, id, e);
                        return Surface::new(self.fmt);
                    }
                }
            }
            let mut refs: Vec<Option<&[u8]>> = Vec::with_capacity(planes.len());
            for (&id, p) in ids.iter().zip(&planes) {
                match p {
                    Some(Err(e)) => {
                        self.channel_failed(name, id, e);
                        return Surface::new(self.fmt);
                    }
                    Some(Ok(p)) => refs.push(Some(p)),
                    None => refs.push(None),
                }
            }
            let mut bytes = match try_interleave(&refs, &fill, w * (b1 - b0), s, &invert) {
                Ok(bytes) => bytes,
                Err(error) => {
                    self.allocation_failed(format!("layer \"{name}\": {error}"));
                    return Surface::new(self.fmt);
                }
            };
            if self.fmt.mode == ColorMode::Lab && s == SampleType::U16 {
                crate::pixels::lab16_chroma(&mut bytes, self.cc + 1, true);
            }
            if let Err(error) = surf.try_write_interleaved(Rect::new(r.left, r.top + b0 as i32, r.right, r.top + b1 as i32), &bytes) {
                self.allocation_failed(format!("layer \"{name}\": {error}"));
                return Surface::new(self.fmt);
            }
            // The interleaved band goes back to the scratch pool for the next band (and the next
            // import): it is a fresh page-faulted mmap otherwise. The decoded planes don't: the
            // decoder allocates its own, so pooled ones would only sit there.
            drop(refs);
            photocraft_raster::scratch::give(bytes);
            drop(planes);
        }
        for (&id, seen) in ids.iter().zip(clipped) {
            if let Some((rows, e)) = seen {
                self.warn_unreadable_data(format!(
                    "layer \"{name}\": channel {id} has {rows} row{} whose PackBits data doesn't fit the row ({e}); clipped to the row, the rest of the layer is as saved",
                    if rows == 1 { "" } else { "s" }
                ));
            }
        }
        surf.prune();
        // A white background, a solid fill's cache: one tile per value, shared across layers.
        surf.share_uniform_tiles(&mut self.uniform);
        surf
    }

    /// Restores the selected user mask from its channel and metadata, recording an
    /// integrity failure if the mask channel cannot be decoded.
    fn record_mask(&mut self, rec: &LayerRecord, name: &str) -> Option<LayerMask> {
        let m = rec.layer_mask()?;
        let (id, rect, default, flags) = match selected_real_mask(rec) {
            Some(real) => (CHANNEL_REAL_USER_MASK, real.rect, real.background, real.flags),
            _ => {
                rec.channel(CHANNEL_USER_MASK)?;
                (CHANNEL_USER_MASK, m.rect, m.default_color, m.flags)
            }
        };
        let mut surface = Surface::with_default(self.mask_fmt, &[f32::from(default) / 255.0]);
        if !rect.is_empty()
            && self.fatal_error.is_none()
            && let Ok((w, h)) = rect.size()
        {
            let decoder = rec.channel(id)?.row_decoder(w, h, self.file.header.depth, self.file.header.version);
            match decoder {
                Err(error) => {
                    self.channel_failed(name, id, &error);
                }
                Ok(decoder) => {
                    for (b0, b1) in row_bands(rect.top, h, TILE_SIZE as usize) {
                        let mut bytes = match decoder.rows(b0, b1) {
                            Ok(bytes) => bytes,
                            Err(error) => {
                                self.channel_failed(name, id, &error);
                                // Discard bands already written: damaged mask data must not
                                // leave a plausible but incomplete mask on the layer.
                                surface = Surface::with_default(self.mask_fmt, &[f32::from(default) / 255.0]);
                                break;
                            }
                        };
                        // A mask is one channel: convert its big-endian samples in place.
                        // Preserve float bits, including NaN payloads, without a float round trip.
                        #[cfg(target_endian = "little")]
                        for sample in bytes.chunks_exact_mut(self.mask_fmt.sample.bytes()) {
                            sample.reverse();
                        }
                        let band = Rect::new(rect.left, rect.top + b0 as i32, rect.right, rect.top + b1 as i32);
                        if let Err(error) = surface.try_write_interleaved(band, &bytes) {
                            self.allocation_failed(format!("layer \"{name}\" mask: {error}"));
                            return None;
                        }
                    }
                    surface.prune();
                    surface.share_uniform_tiles(&mut self.uniform);
                }
            }
        }
        let params = m.parameters;
        Some(LayerMask {
            surface,
            enabled: flags & 2 == 0,
            linked: flags & 1 == 0,
            density: params.and_then(|p| p.user_density).map_or(1.0, |d| f32::from(d) / 255.0),
            feather: params.and_then(|p| p.user_feather).map_or(0.0, |f| f as f32),
        })
    }

    /// The filter mask of the smart object whose `placed` id is `placed`, from the `FEid` cache:
    /// document coordinates, white beyond its bounds (`filterMaskExtendWithWhite`). An all-white
    /// mask with default enabled/unlinked switches is no mask.
    fn filter_mask(&mut self, placed: &str, stack: &crate::smart_map::FilterStack, name: &str) -> Option<LayerMask> {
        let surface = if let Some(done) = self.filter_masks.get(placed) {
            done.clone()
        } else {
            let item = self.filter_effects.iter().find(|i| i.id == placed);
            let surface = match item.map(|item| crate::smart_map::mask_surface_from_item(item, self.mask_fmt.sample)).transpose() {
                Ok(surface) => surface.flatten(),
                Err(e) => {
                    self.warn(format!("layer \"{name}\": {e}; the filter mask was ignored"));
                    None
                }
            };
            self.filter_masks.insert(placed.to_string(), surface.clone());
            surface
        };
        crate::smart_map::mask_from_surface(surface, self.mask_fmt.sample, stack)
    }

    fn apply_common(&mut self, l: &mut Layer, rec: &LayerRecord, blend_override: Option<craft_psd::BlendMode>) {
        if l.is_group()
            && let Some(data) = rec.block(b"pcFr").filter(|b| b.data.len() <= 8 << 20)
        {
            let end = data.data.iter().rposition(|b| *b != 0).map_or(0, |n| n.saturating_add(1));
            l.frame = data
                .data
                .get(..end)
                .and_then(|bytes| serde_json::from_slice::<photocraft_doc::Frame>(bytes).ok())
                .filter(photocraft_doc::Frame::valid)
                .map(Box::new);
        }
        l.visible = rec.is_visible();
        l.opacity = f32::from(rec.opacity) / 255.0;
        l.fill_opacity = f32::from(rec.fill_opacity()) / 255.0;
        l.clipped = rec.clipping != 0;
        let key = blend_override.unwrap_or(rec.blend_mode).key();
        l.blend = match BlendMode::from_psd_key(key) {
            Some(b) => b,
            None => {
                self.warn(format!("layer \"{}\": unknown blend mode {:?}; using Normal", l.name, String::from_utf8_lossy(&key)));
                BlendMode::Normal
            }
        };
        if let Some(Ok(BlockData::Protection(v))) = rec.block(b"lspf").and_then(TaggedBlock::parsed) {
            l.locks = blocks::locks_from_lspf(v);
        }
        if rec.flags.transparency_protected() {
            l.locks.transparency = true;
        }
        if let Some(Ok(BlockData::SheetColor(v))) = rec.block(b"lclr").and_then(TaggedBlock::parsed) {
            l.label = blocks::label_from_index(v);
        }
        // `lmfx` (multiple instances per kind) supersedes `lfx2` when present;
        // it stays in `psd_blocks`, `lfx2` in `Effects::psd_raw`.
        // Groups store their effects under `lfxs` (same layout as `lfx2`).
        let single = rec.block(b"lfx2").or_else(|| rec.block(b"lfxs"));
        if let Some(fx) = rec.block(b"lmfx").or(single) {
            let (enabled, items) = crate::effects_map::parse_lfx2(&fx.data).unwrap_or_else(|| (blocks::effects_enabled(&fx.data), Vec::new()));
            l.effects = Effects { enabled, items, psd_raw: single.map(|b| Arc::new(b.data.clone())), reference: None };
            // Groups use only their modern style. A non-group layer can carry the legacy
            // block alongside it for an unchanged export.
            if rec.section_type().is_folder() {
                l.psd_blocks.retain(|(key, _)| key != b"lrFX");
            }
        } else if let Some(fx) = rec.block(b"lrFX")
            && !rec.section_type().is_folder()
            && let Some((enabled, items)) = crate::effects_map::parse_lrfx(&fx.data)
        {
            // Legacy effects only on non-group layers (Photoshop ignores
            // them on groups, see psd-tools effects/shape-fx.psd).
            l.effects = Effects { enabled, items, psd_raw: None, reference: None };
        }
        // Effects reference point (`fxrp`: two f64, x then y); also left in `psd_blocks`, where
        // export overwrites it from the field.
        if let Some(b) = rec.block(b"fxrp")
            && let (Some(x), Some(y)) = (b.data.get(..8), b.data.get(8..16))
        {
            let f = |s: &[u8]| f64::from_be_bytes(s.try_into().unwrap_or([0; 8]));
            l.effects.reference = Some((f(x), f(y)));
        }
        // Advanced Blending channel restrictions (`brst`: the u32 ids of channels left out);
        // also kept in `psd_blocks`, where export rewrites it from the field.
        if let Some(b) = rec.block(b"brst") {
            l.excluded_channels = craft_psd::tagged::channel_restrictions(&b.data);
        }
        // Advanced Blending (`knko`, `infx`, `clbl`, `tsly`, `lmgm`, `vmgm`); the blocks stay in
        // `psd_blocks`, where export rewrites them from the field in place.
        l.advanced = crate::blocks::advanced_from_blocks(|k| rec.block(k).map(|b| b.data.as_slice()));
        // Blend If lives in the layer record's blending ranges.
        l.blend_if = crate::blocks::blend_if_from_ranges(&rec.blending_ranges);
        l.psd_id = rec.layer_id();
        let r = rec.rect;
        l.psd_rect = (!r.is_empty()).then(|| Rect::new(r.left, r.top, r.right, r.bottom));
        // The layer's XMP packet (`shmd` › `cust` › `layerXMP`) becomes the field; the rest of
        // `shmd` stays in `psd_blocks`, where export puts the packet back.
        if let Some(i) = l.psd_blocks.iter().position(|(k, _)| k == b"shmd")
            && let Some((xmp, rest)) = craft_psd::metadata::take_layer_xmp(&l.psd_blocks[i].1)
        {
            l.xmp = Some(Arc::from(xmp));
            match rest {
                Some(data) => l.psd_blocks[i].1 = Arc::new(data),
                None => {
                    l.psd_blocks.remove(i);
                }
            }
        }
        let name = l.name.clone();
        l.mask = self.record_mask(rec, &name);
    }

    /// A generative layer's prompt and variations (`pcGn`, #17243) become the field and leave
    /// `psd_blocks`, where export writes them back from the field. Only a pixel layer has them. A
    /// block that can't be read leaves the layer as the pixels it shows, with a warning: a later
    /// version's block stays in `psd_blocks` as it is, so saving keeps it, and a damaged one is
    /// dropped. Variations that don't fit in memory fail the open, as the layers' pixels do.
    fn generative_block(&mut self, l: &mut Layer) {
        use crate::generative_map::{PSD_KEY, ReadError};
        let LayerContent::Raster(shown) = &l.content else { return };
        let Some(data) = l.psd_blocks.iter().find(|(k, _)| *k == PSD_KEY).map(|(_, data)| Arc::clone(data)) else { return };
        let format = shown.format();
        let decoded = crate::generative_map::read(data.as_slice(), format, &self.ctl);
        if !matches!(decoded, Err(ReadError::Newer(_))) {
            l.psd_blocks.retain(|(k, _)| *k != PSD_KEY);
        }
        match decoded {
            Ok(g) => l.generative = Some(Arc::new(g)),
            Err(ReadError::Memory(e)) => self.allocation_failed(format!("layer \"{}\" generative variations: {e}", l.name)),
            // The open checks its interrupt again before it returns a document.
            Err(ReadError::Cancelled) => {}
            Err(e) => self.warn(format!("layer \"{}\": its generative variations could not be read ({e}); it opens as the pixels it shows", l.name)),
        }
    }

    /// Tells that a layer's Dynamic Text layout is kept and saved but not drawn: `drawn`
    /// says whether the layer shows the file's pixels (else it is drawn as ordinary type).
    fn warn_dynamic_layout(&mut self, name: &str, t: &TextLayer, drawn: bool) {
        use photocraft_doc::text::DynamicLayout;
        let Some(d) = t.dynamic else { return };
        if photocraft_text::TextEngine::fits_block(t) || t.text.is_empty() {
            return;
        }
        let layout = match d.layout {
            DynamicLayout::Block => "block",
            DynamicLayout::Circle => "circle",
            DynamicLayout::Arch => "arch",
            DynamicLayout::Bow => "bow",
        };
        let shown =
            if drawn { "the text shows the file's pixels until it is edited" } else { "the file has no pixels for it, so it is drawn as ordinary type" };
        let not_drawn = if layout == "block" { "drawn only in a text box, and not for very long text" } else { "not drawn yet" };
        self.warn(format!("layer \"{name}\": its {layout} layout is kept and saved, but {not_drawn}; {shown}"));
    }

    /// Tells which settings of a Light layer the document does not apply: only 8 and 16-bit RGB documents draw
    /// Light; elsewhere it shows as Brightness/Contrast with the layer's Contrast. The settings are kept and saved.
    fn warn_light_not_drawn(&mut self, name: &str, adj: &photocraft_doc::Adjustment) {
        let photocraft_doc::Adjustment::Light { exposure, contrast, highlights, shadows, whites, blacks } = adj else { return };
        if photocraft_doc::Adjustment::holds_light(self.fmt.mode, self.fmt.sample) {
            return;
        }
        let others = [exposure, highlights, shadows, whites, blacks].iter().any(|v| **v != 0.0);
        let clipped = matches!(
            photocraft_doc::Adjustment::light_as_brightness_contrast(*contrast),
            photocraft_doc::Adjustment::BrightnessContrast { contrast: kept, .. } if kept != *contrast
        );
        let mut lost = Vec::new();
        if others {
            lost.push("exposure, highlights, shadows, whites and blacks are not applied");
        }
        if clipped {
            lost.push("the contrast is held within Brightness/Contrast's range there");
        }
        if !lost.is_empty() {
            self.warn(format!(
                "layer \"{name}\": Light needs an 8 or 16-bit RGB document, so this one is shown as Brightness/Contrast with the contrast: {}; the settings are kept and saved",
                lost.join(", and ")
            ));
        }
    }

    fn layer_from_record(&mut self, rec: &LayerRecord) -> Layer {
        let name = rec.name();
        let fill_key = [b"SoCo", b"GdFl", b"PtFl"].into_iter().find(|k| rec.block(k).is_some());
        let vector_key = [b"vsms", b"vmsk"].into_iter().find(|k| rec.block(k).is_some());
        let adj_key = ADJUSTMENT_KEYS.into_iter().find(|k| rec.block(k).is_some());
        // `SoLE` (a linked smart object) before `PlLd`: a `PlLd` alone is Photoshop CS2's record.
        let smart_key = [b"SoLd", b"SoLE", b"PlLd"].into_iter().find(|k| rec.block(k).is_some());
        let blocks = preserved_blocks(rec);
        // `psd_raw` shares the Arc of the matching `psd_blocks` entry.
        let principal = |k: &[u8; 4]| blocks.iter().find(|(bk, _)| bk == k).map(|(_, d)| d.clone());
        let mut fill_cache = None;
        let mut stored_shape = false;

        let content = if let Some(k) = adj_key {
            let data = rec.block(k).map(|b| b.data.clone()).unwrap_or_default();
            let cged = rec.block(b"CgEd").map(|b| &b.data[..]);
            let adj = adjust_map::parse(
                k,
                &data,
                cged,
                match self.fmt.mode {
                    ColorMode::Rgb => adjust_map::Channels::Rgb,
                    ColorMode::Grayscale => adjust_map::Channels::Gray,
                    ColorMode::Cmyk => adjust_map::Channels::Cmyk,
                    ColorMode::Lab => adjust_map::Channels::Lab,
                    _ => adjust_map::Channels::Other,
                },
            );
            // Kept verbatim for saving, but it renders as nothing: say so rather than open the
            // layer silently without its effect (#1763).
            if matches!(adj, photocraft_doc::Adjustment::Unsupported { .. }) {
                // A Light adjustment shares the Brightness/Contrast key (#6542); `adjust_map` reads
                // the usual form (#6543), so this one is in another brightness mode or lacks a setting.
                let light = k == b"brit" && adjust_map::is_extended_brit(cged);
                let why = if light {
                    " (a setting is missing, or it is in a form PhotoCraft doesn't know)".to_string()
                } else {
                    adjust_map::unreadable_reason(k, &data).map(|r| format!(" ({r})")).unwrap_or_default()
                };
                self.warn(format!(
                    "layer \"{name}\": its {} settings could not be read{why}; the layer is kept as saved but has no effect",
                    if light { "Light" } else { adjust_map::label(k) }
                ));
            }
            // Light is read in every mode, but only 8 and 16-bit RGB documents draw it: elsewhere the
            // compositor shows Brightness/Contrast with its Contrast. Unedited, the block is saved as read.
            self.warn_light_not_drawn(&name, &adj);
            // Photoshop's CMYK Channel Mixer is checked against its own files, but not yet with
            // Monochrome on (#8047): say so. Unedited, its block is saved back as it was read.
            if matches!(adj, photocraft_doc::Adjustment::ChannelMixer { cmyk: Some(_), monochrome: true, .. }) {
                self.warn(format!(
                    "layer \"{name}\": a monochrome CMYK Channel Mixer may not render as in Photoshop yet; unless edited, it is saved back unchanged"
                ));
            }
            LayerContent::Adjustment(adj)
        } else if let Some(block) = rec.block(b"TySh") {
            // Only canonical type data with a safe transform can become a text layer. A retained
            // foreign-order block must never be handed to the big-endian reader (#4758). Canonical
            // data the typed reader can't decode stays a type layer as before (usually without
            // text), so its TySh is saved back verbatim instead of being dropped with the raster.
            if let Some(mut t) = text_layer_of(block, self.dpi) {
                let mut path_error = None;
                if let Some(txt2) = &self.txt2 {
                    photocraft_text::psd::apply_txt2(&mut t, &block.data, txt2);
                    // Type on a path keeps its path only in its `Txt2` frame (#7962).
                    path_error = photocraft_text::psd::apply_txt2_path(&mut t, &block.data, txt2).err();
                    photocraft_text::psd::apply_txt2_frame(&mut t, &block.data, txt2);
                }
                if let Some(e) = path_error {
                    let shape = if matches!(t.shape, photocraft_doc::text::TextShape::Box { .. }) { "paragraph" } else { "point" };
                    self.warn(format!("layer \"{name}\": its type path could not be read ({e}); it opens as {shape} text"));
                }
                // Photoshop's pixels stay until edited. Writers without type pixels are
                // rendered by text_import::prepare instead of retaining an empty cache.
                let cache = self.record_surface(rec, &name);
                let drawn = !cache.content_bounds().is_empty() || photocraft_text::psd::engine_text_is_blank(&block.data);
                t.cache = drawn.then_some(cache);
                self.warn_dynamic_layout(&name, &t, drawn);
                t.cache_from_file = Some(drawn);
                t.psd_raw = principal(b"TySh");
                LayerContent::Text(t)
            } else {
                self.warn(format!("layer \"{name}\": type data in another byte order or with unsafe type geometry; kept as pixels"));
                LayerContent::Raster(self.record_surface(rec, &name))
            }
        } else if let Some(k) = smart_key {
            self.smart_content(rec, &name, k, &principal)
        } else if let Some((f, soft)) = soft_shape_fill(rec, vector_key.is_some(), fill_key) {
            // A pattern-filled shape is a pattern fill layer seen through its vector mask (soft
            // or not). Unless that mask is soft, the stored pixels stay its rendering (a soft
            // mask's pixels lack the fill beyond the path).
            if !soft && matches!(f, photocraft_doc::Fill::Pattern { .. }) && !rec.rect.is_empty() {
                fill_cache = Some(FillCache { fill: f.clone(), surface: self.record_surface(rec, &name) });
            }
            LayerContent::Fill(f)
        } else if (vector_key.is_some() && (fill_key.is_some() || rec.block(b"vstk").is_some())) || rec.block(b"vscg").is_some() {
            let fill = fill_key.and_then(|k| rec.block(k).and_then(|b| blocks::parse_fill(k, &b.data)));
            let mut sh = ShapeLayer { fill, cache: Some(self.record_surface(rec, &name)), psd_raw: vector_key.and_then(principal), ..Default::default() };
            let lookup = |k: &[u8; 4]| rec.block(k).map(|b| b.data.clone());
            crate::vector_map::shape_from_blocks(&mut sh, &lookup, self.file.header.width, self.file.header.height, self.dpi);
            (sh.density, sh.feather) = shape_mask_params(rec);
            // No stored pixels (32-bit documents, files saved without layer pixels): render the
            // shape from its path and fill, as Photoshop does when it opens the file. A soft
            // shape's stored pixels hold the shape alone, without the fill its density and feather
            // show beyond the path: render it too.
            let soft = sh.has_soft_mask() && sh.fill.is_some();
            if self.fatal_error.is_none() && (soft || ((rec.rect.is_empty() || rec.rect.size().is_err()) && (!sh.path.subpaths.is_empty() || sh.path.inverted)))
            {
                let canvas = Rect::new(0, 0, self.file.header.width as i32, self.file.header.height as i32);
                sh.cache = Some(photocraft_vector::render_shape(&sh, self.fmt, canvas));
            } else {
                stored_shape = true;
            }
            LayerContent::Shape(sh)
        } else if let Some(k) = fill_key {
            match rec.block(k).and_then(|b| blocks::parse_fill(k, &b.data)) {
                Some(f) => {
                    // Keep Photoshop's rendering of the fill so it composites exactly.
                    if !rec.rect.is_empty() {
                        fill_cache = Some(FillCache { fill: f.clone(), surface: self.record_surface(rec, &name) });
                    }
                    LayerContent::Fill(f)
                }
                None => {
                    self.warn(format!("layer \"{name}\": unreadable {} fill; imported as pixels", String::from_utf8_lossy(k)));
                    LayerContent::Raster(self.record_surface(rec, &name))
                }
            }
        } else if let Some(k) = unknown_adjustment_key(rec) {
            // An adjustment type no mapper knows: kept verbatim like an unreadable one, not
            // opened as an empty pixel layer without a word (#6575).
            let key = String::from_utf8_lossy(&k).into_owned();
            self.warn(format!(
                "layer \"{name}\": its adjustment settings could not be read (unknown adjustment type \"{key}\"); the layer is kept as saved but has no effect"
            ));
            let raw = rec.block(&k).map(|b| b.data.as_slice()).unwrap_or_default().into();
            LayerContent::Adjustment(photocraft_doc::Adjustment::Unsupported { psd_key: key, raw })
        } else {
            LayerContent::Raster(self.record_surface(rec, &name))
        };
        let rendered = matches!(content, LayerContent::Shape(_) | LayerContent::Text(_) | LayerContent::Smart(_));
        let mut l = Layer::new(name, content);
        self.warn_unreadable_placed_warp(&l, rec, smart_key);
        l.psd_blocks = blocks;
        l.fill_cache = fill_cache;
        self.apply_common(&mut l, rec, None);
        self.generative_block(&mut l);
        if rendered {
            self.drop_rendered_mask(&mut l, rec, stored_shape);
        }
        if !matches!(l.content, LayerContent::Shape(_)) {
            self.apply_vector_mask(&mut l, rec);
        }
        render_feathered_fill(&mut l);
        self.pattern_phase_from_mask(&mut l);
        l
    }

    /// Mask flag bit 3: the user mask was rendered from vector data. For shape/text/smart layers
    /// the cached pixels usually include that coverage, so applying it again would double-mask.
    fn drop_rendered_mask(&mut self, l: &mut Layer, rec: &LayerRecord, stored_shape: bool) {
        if selected_real_mask(rec).is_some() || rec.layer_mask().is_none_or(|m| m.flags & 8 == 0) {
            return;
        }
        let mask = l.mask.take();
        // Photoshop 7-era shape layers store their fill over the whole layer: the shape is only in that mask (#21673).
        // Files that old hold no shape stroke; a stroked shape's pixels hold its stroke, past the path the mask is made from.
        let bounds = Rect::new(rec.rect.left, rec.rect.top, rec.rect.right, rec.rect.bottom);
        if let (LayerContent::Shape(ShapeLayer { cache: Some(cache), stroke: None, .. }), Some(mask)) =
            (&mut l.content, mask.filter(|m| m.enabled && stored_shape))
            && let Err(error) = clip_to_rendered_mask(cache, bounds, &mask.surface)
        {
            self.allocation_failed(format!("layer \"{}\": {error}", l.name));
        }
    }

    /// The file measures a pattern fill's phase from the document origin; the layer from the
    /// corner of its hide-all mask, so this runs once the masks are in place (#19990). The stored
    /// pixels stay the rendering of the fill they were read with.
    fn pattern_phase_from_mask(&self, l: &mut Layer) {
        let canvas = Rect::new(0, 0, self.file.header.width as i32, self.file.header.height as i32);
        if let Some((dx, dy)) = blocks::pattern_phase_shift(l, canvas)
            && let LayerContent::Fill(f) = &mut l.content
        {
            let read = f.clone();
            blocks::shift_pattern_phase(f, (-dx, -dy));
            if let Some(cache) = l.fill_cache.as_mut().filter(|c| c.fill == read) {
                cache.fill = f.clone();
            }
        }
    }

    /// Warns for a smart object whose placed-layer warp can't be read. The stored pixels are the
    /// reference application's warped render; only a re-render loses it. The layer id tells
    /// same-named copies apart.
    fn warn_unreadable_placed_warp(&mut self, l: &Layer, rec: &LayerRecord, smart_key: Option<&[u8; 4]>) {
        if matches!(l.content, LayerContent::Smart(_))
            && let Some(k) = smart_key
            && rec.block(k).is_some_and(|b| blocks::placed_warp_unreadable(k, &b.data))
        {
            self.warn(format!(
                "layer \"{}\" (id {}): its smart object warp could not be read; the layer keeps its warped pixels, but Replace Contents and other re-renders draw its contents without the warp",
                l.name, l.id.0
            ));
        }
    }

    fn smart_content(&mut self, rec: &LayerRecord, name: &str, k: &[u8; 4], principal: &impl Fn(&[u8; 4]) -> Option<Arc<Vec<u8>>>) -> LayerContent {
        let Placement { id, transform, perspective, warp } = match rec.block(k) {
            Some(b) if k == b"PlLd" => self.plld_placement(&b.data, name),
            Some(b) => {
                let (id, transform) = blocks::parse_smart(k, &b.data);
                // Distort / Perspective: the fourth corner (the affine `transform` drops it).
                let perspective = blocks::parse_smart_perspective(k, &b.data);
                Placement { id, transform, perspective, warp: blocks::parse_placed_warp(k, &b.data) }
            }
            None => Placement::default(),
        };
        let contents_id = if id.is_empty() { SmartContentsId::fresh() } else { *self.smart_contents.entry(id.clone()).or_insert_with(SmartContentsId::fresh) };
        // Smart filters (`filterFX` in the placed-layer data) and their mask (`FEid`).
        let placed = rec.block(b"SoLd").or_else(|| rec.block(b"SoLE")).and_then(|b| crate::smart_map::parse_sold(&b.data));
        let stack = placed.as_ref().and_then(|p| p.stack.clone()).unwrap_or_default();
        let filter_mask = match &placed {
            Some(p) if !stack.filters.is_empty() => self.filter_mask(&p.placed, &stack, name),
            _ => None,
        };
        // Photoshop stores the filtered pixels without the filter mask and mixes the unfiltered
        // ones (`FEid`) back in through it; our smart objects hold the mixed result.
        let stored = self.record_surface(rec, name);
        let shown = stack.enabled && stack.filters.iter().any(|f| f.visible);
        // A pruned white mask leaves the stored filtered pixels unchanged and needs no source.
        let cache = match (&placed, filter_mask.as_ref().filter(|m| m.enabled && shown && m.surface.tile_count() != 0)) {
            (Some(p), Some(m)) => {
                let unfiltered = match self.unfiltered.get(&p.placed) {
                    Some(done) => done.clone(),
                    None => {
                        // Every distinct source is kept until the import ends, so what they add up to is
                        // bounded: past the limit the layer keeps its stored pixels, unmixed.
                        let item = self.filter_effects.iter().find(|i| i.id == p.placed);
                        // The surface keeps whole tiles over the item's rect, not its logical pixels.
                        let cost = item
                            .map_or(0, |i| photocraft_raster::tile_storage_bytes(Rect::new(i.rect.left, i.rect.top, i.rect.right, i.rect.bottom), &self.fmt));
                        let fits = self.unfiltered_bytes.saturating_add(cost) <= MAX_UNFILTERED_BYTES;
                        let made = item.filter(|_| fits).and_then(|i| crate::smart_map::unfiltered_from_item(i, self.fmt));
                        if made.is_some() {
                            self.unfiltered_bytes += cost;
                        }
                        self.unfiltered.insert(p.placed.clone(), made.clone());
                        made
                    }
                };
                match unfiltered {
                    Some(u) => photocraft_compose::filter_mask::mix(&u, &stored, m),
                    None => stored,
                }
            }
            _ => stored,
        };
        // The global blocks' data lives in `self.global` (an owned open moves it out of the file).
        let vector_preview = rec.block(&crate::vector_preview::PSD_KEY).and_then(|block| {
            let global = &self.global;
            self.vector_previews.decode(&id, &block.data, || {
                crate::linked::embedded_payload_in_blocks(global.iter().map(|(_, key, data)| (key, data.as_slice())), &id).map(|(_, source)| source)
            })
        });
        let mut sm = SmartObject {
            contents_id,
            // The uuid of the file in the linked-layer blocks, embedded (`liFD`) or not: the bytes stay
            // in the preserved block, and `linked::is_embedded` tells the two kinds apart.
            source: SmartSource::Linked { path: id },
            source_size: None,
            vector_preview,
            // Any `pcVz` block may be the marker: an unknown payload can be stored ahead of it.
            svgz_as_vector: rec.blocks.iter().any(|b| b.key == crate::svg::PSD_VECTOR_SVGZ && b.data.as_slice() == crate::svg::PSD_VECTOR_SVGZ_V1),
            transform,
            smart_filters: stack.filters,
            cache: Some(cache),
            psd_raw: principal(k),
            filters_enabled: stack.enabled,
            filter_mask,
            filter_mask_deleted: false,
            warp,
            stack_mode: None,
            interpolation: None,
            drawn_interpolation: None,
            perspective,
        };
        crate::smart_map::pin_puppet_meshes(&mut sm);
        LayerContent::Smart(sm)
    }

    /// Typed vector mask from `vsms`/`vmsk` (non-shape layers). A user mask that Photoshop
    /// rendered from the vector data (flag bit 3, no separate real mask) is dropped: the
    /// compositor rasterizes the vector mask itself.
    fn apply_vector_mask(&mut self, l: &mut Layer, rec: &LayerRecord) {
        let Some(b) = rec.block(b"vsms").or_else(|| rec.block(b"vmsk")) else { return };
        let Some(mut vm) = crate::vector_map::vector_mask_from_block(&b.data, self.file.header.width, self.file.header.height) else { return };
        if let Some(m) = rec.layer_mask() {
            if let Some(p) = m.parameters {
                vm.density = p.vector_density.map_or(1.0, |d| f32::from(d) / 255.0);
                vm.feather = p.vector_feather.map_or(0.0, |f| f as f32);
            }
            if m.flags & 8 != 0 && selected_real_mask(rec).is_none() {
                l.mask = None;
            }
        }
        l.vector_mask = Some(vm);
    }

    fn build(&mut self, nodes: &[LayerNode], depth: usize) -> Vec<Layer> {
        let layers = self.file.layers();
        let ctl = self.ctl;
        nodes
            .iter()
            // A cancelled open stops decoding; the caller discards the partial document.
            .take_while(|_| !ctl.cancelled())
            .map(|n| match n {
                LayerNode::Layer { index } => {
                    let l = self.layer_from_record(&layers[*index]);
                    self.done += 1;
                    // Layers are 10–95 % of an open (the merged image and channels the rest).
                    self.ctl.progress(0.1 + 0.85 * self.done as f32 / self.total.max(1) as f32);
                    l
                }
                LayerNode::Group { index, children, .. } => {
                    let rec = &layers[*index];
                    // The recursion here (and in every later consumer of the tree) is bounded by
                    // the document model's nesting cap; a deeper subtree is not imported.
                    let children = if depth >= photocraft_doc::MAX_GROUP_DEPTH {
                        self.warn(format!(
                            "group `{}` nests deeper than {} groups; its contents were not imported",
                            rec.name(),
                            photocraft_doc::MAX_GROUP_DEPTH
                        ));
                        Vec::new()
                    } else {
                        self.build(children, depth + 1)
                    };
                    let sd = rec.section_divider();
                    let expanded = sd.is_none_or(|s| s.kind != craft_psd::SectionType::ClosedFolder);
                    let artboard = crate::comps_map::ARTBOARD_KEYS.iter().find_map(|k| rec.block(k)).and_then(|b| crate::comps_map::parse_artboard(&b.data));
                    // A Photoshop Frame's stroke: `vstk` on the frame group, in a shape's layout.
                    let frame_stroke = rec.block(b"vstk").and_then(|b| crate::vector_map::parse_vstk(&b.data, self.dpi)).and_then(|v| v.stroke);
                    let mut l = Layer::new(rec.name(), LayerContent::Group(Group { children, expanded, artboard, frame_stroke }));
                    l.psd_blocks = preserved_blocks(rec);
                    self.apply_common(&mut l, rec, sd.and_then(|s| s.blend_mode));
                    self.apply_vector_mask(&mut l, rec);
                    if l.frame.is_some() {
                        let clip =
                            l.children().and_then(|children| children.first()).filter(|child| child.psd_blocks.iter().any(|(k, _)| k == b"pcFc")).cloned();
                        if let Some(mut clip) = clip {
                            if let (Some(target), Some(children)) = (l.children_mut(), clip.children_mut()) {
                                *target = std::mem::take(children);
                            }
                            l.mask = clip.mask;
                            l.vector_mask = clip.vector_mask;
                        }
                    }
                    l
                }
            })
            .collect()
    }
}

/// The type layer a `TySh` block opens as, before the document's shared text data is applied; `None` when the layer is
/// kept as pixels instead (type data in another byte order or with an unsafe transform).
pub(crate) fn text_layer_of(block: &TaggedBlock, dpi: f32) -> Option<TextLayer> {
    if block.is_foreign_order() {
        return None;
    }
    photocraft_text::psd::text_layer_from_tysh(&block.data, dpi).or_else(|| {
        let (text, transform) = blocks::parse_tysh(&block.data)?;
        photocraft_text::psd::transform_is_safe(&transform).then(|| TextLayer { text, transform, ..Default::default() })
    })
}

/// Sets `Layer::link_group` from resource 1026's per-record ids (`nodes` and `layers` correspond,
/// except that a frame holds its `pcFc` clip group's children, as `build` adopted them).
fn apply_link_groups(nodes: &[LayerNode], layers: &mut [Layer], records: &[LayerRecord], ids: &[u16]) {
    fn rec(nodes: &[LayerNode], layers: &mut [Layer], records: &[LayerRecord], ids: &[u16], depth: usize) {
        for (n, l) in nodes.iter().zip(layers.iter_mut()) {
            let index = match n {
                LayerNode::Layer { index } => *index,
                LayerNode::Group { index, children, .. } => {
                    // The frame's children are its clip group's, one level further down.
                    let clip = match children.first() {
                        Some(LayerNode::Group { index, children, .. })
                            if l.frame.is_some() && records.get(*index).is_some_and(|r| r.block(b"pcFc").is_some()) =>
                        {
                            Some(children)
                        }
                        _ => None,
                    };
                    let (children, depth) = match clip {
                        Some(c) => (c, depth + 1),
                        None => (children, depth),
                    };
                    // Matches the importer's nesting cap: deeper children were not imported.
                    if depth < photocraft_doc::MAX_GROUP_DEPTH
                        && let LayerContent::Group(g) = &mut l.content
                    {
                        rec(children, &mut g.children, records, ids, depth + 1);
                    }
                    *index
                }
            };
            l.link_group = ids.get(index).copied().filter(|&g| g != 0).map(u64::from);
        }
    }
    rec(nodes, layers, records, ids, 0);
}

/// Rejects a file whose groups nest deeper than the document model's cap, with the actionable
/// limit error. Nesting past the cap could never be saved (.pcraft refuses it).
pub(crate) fn check_group_depth(file: &PsdFile) -> Result<(), crate::IoError> {
    if group_depth(file) > photocraft_doc::MAX_GROUP_DEPTH {
        return Err(crate::IoError::Unsupported(format!("layer groups nested deeper than {}", photocraft_doc::MAX_GROUP_DEPTH)));
    }
    Ok(())
}

/// Deepest group nesting of the file's layer records (a layer inside this many groups is the
/// deepest), computed like `layer_tree`'s stack — iteratively, so no file can make it recurse.
pub(crate) fn group_depth(file: &PsdFile) -> usize {
    use craft_psd::tagged::SectionType;
    let (mut open, mut depth) = (0usize, 0usize);
    for rec in file.layers() {
        match rec.section_type() {
            SectionType::BoundingDivider => {
                open += 1;
                depth = depth.max(open);
            }
            SectionType::OpenFolder | SectionType::ClosedFolder => open = open.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

/// Additional-layer-information keys (Adobe PSD spec, plus `cust`, `vowv` and `SoLE` seen in
/// Photoshop's files) that are not an adjustment of their own: names, ids, locks, effects,
/// masks, metadata, and the fill, type, placed and shape content read before.
/// Most pixel bytes the smart-filter `FEid` sources may keep decoded across one import.
const MAX_UNFILTERED_BYTES: u64 = 1 << 30;

const LAYER_INFO_KEYS: [&[u8; 4]; 50] = [
    b"luni", b"lyid", b"lnsr", b"lsct", b"lsdk", b"lspf", b"lclr", b"iOpa", b"clbl", b"infx", b"knko", b"tsly", b"lmgm", b"vmgm", b"brst", b"shmd", b"fxrp",
    b"lfx2", b"lfxs", b"lmfx", b"lrFX", b"lyvr", b"sn2P", b"cust", b"CgEd", b"vmsk", b"vsms", b"vogk", b"vowv", b"vstk", b"vscg", b"artb", b"artd", b"abdd",
    b"FMsk", b"PxSc", b"PxSD", b"cinf", b"ffxi", b"shpa", b"anFX", b"SoCo", b"GdFl", b"PtFl", b"TySh", b"tySh", b"SoLd", b"SoLE", b"PlLd", b"plLd",
];

/// Rows `band` of a layer channel's `h`-row RLE plane decoded row by row for recovery (#24132): a
/// row the strict PackBits decoder refuses because a complete packet runs past the row's end is
/// decoded by craft-psd's recovery decoder, which clips the packet. Returns the band and how many
/// rows were clipped. A row that ends short (a packet cut short, or too few samples), or data that
/// isn't there, is still an error. Only the band's bytes are read and only its rows are held.
fn recover_rle_rows(
    ch: &craft_psd::ChannelData,
    w: usize,
    h: usize,
    band: std::ops::Range<usize>,
    depth: u16,
    version: craft_psd::Version,
) -> craft_psd::Result<(Vec<u8>, usize)> {
    use craft_psd::PsdError;
    use craft_psd::compression::packbits;
    use std::borrow::Cow;
    let row_bytes = if depth == 1 { w.div_ceil(8) } else { w * usize::from(depth / 8) };
    let read = |at: usize, len: usize| match &ch.stored {
        Some(stored) => stored.read_part(at as u64, len as u64).map(Cow::Owned),
        None => at.checked_add(len).and_then(|end| ch.data.get(at..end)).map(Cow::Borrowed).ok_or(PsdError::UnexpectedEof { offset: at, needed: len }),
    };
    let size = if version.is_psb() { 4 } else { 2 };
    let table_len = h.checked_mul(size).ok_or(PsdError::LimitExceeded("RLE row table size overflows"))?;
    // The counts up to the band's end: the earlier ones say where the band starts.
    let table = read(0, band.end.min(h) * size)?;
    let count = |count: &[u8]| match *count {
        [a, b] => usize::from(u16::from_be_bytes([a, b])),
        [a, b, c, d] => usize::try_from(u32::from_be_bytes([a, b, c, d])).unwrap_or(usize::MAX),
        _ => 0,
    };
    let (before, counts) = table.split_at_checked(band.start * size).ok_or(PsdError::LimitExceeded("RLE band outside its plane"))?;
    let start = before.chunks_exact(size).map(count).fold(table_len, usize::saturating_add);
    let len = counts.chunks_exact(size).map(count).fold(0, usize::saturating_add);
    let data = read(start, len)?;
    let plane_len = row_bytes.checked_mul(band.len()).ok_or(PsdError::LimitExceeded("band size overflows"))?;
    let mut plane = Vec::new();
    plane.try_reserve_exact(plane_len).map_err(|_| PsdError::OutOfMemory("not enough memory to recover the channel"))?;
    let mut clipped = 0;
    let mut at = 0_usize;
    for n in counts.chunks_exact(size).map(count) {
        let end = at.checked_add(n).filter(|&end| end <= data.len()).ok_or(PsdError::UnexpectedEof { offset: at, needed: n })?;
        let src = &data[at..end];
        at = end;
        // A row with fewer samples than it is wide was cut, not overflowed: padding it would
        // make pixels up, so it stays an error.
        if !packbits_samples(src).is_some_and(|n| n >= row_bytes) {
            return Err(PsdError::Decompress("PackBits row ended early".into()));
        }
        let start = plane.len();
        plane.resize(start + row_bytes, 0);
        if packbits::decode_to_slice(src, &mut plane[start..]).is_err() {
            plane.truncate(start);
            packbits::decode_padded_into(src, row_bytes, row_bytes, &mut plane)?;
            clipped += 1;
        }
    }
    Ok((plane, clipped))
}

/// How many samples the PackBits packets of `src` hold, before any clipping to the row; `None`
/// when a packet is cut short, which clipping would not notice once the row is full.
fn packbits_samples(src: &[u8]) -> Option<usize> {
    let (mut at, mut n) = (0usize, 0usize);
    while let Some(&h) = src.get(at) {
        at += 1;
        match h {
            0..=127 => {
                let len = usize::from(h) + 1;
                if src.len() - at < len {
                    return None;
                }
                n = n.saturating_add(len);
                at += len;
            }
            128 => {}
            _ => {
                if at >= src.len() {
                    return None;
                }
                n = n.saturating_add(257 - usize::from(h));
                at += 1;
            }
        }
    }
    Some(n)
}

/// The key of an adjustment layer whose type no mapper knows (#6575), e.g. Photoshop 4's
/// `hue ` or a type newer than PhotoCraft. Photoshop writes every adjustment layer without
/// pixels and with "pixel data irrelevant" set (every one in the corpus; pixel, type and smart
/// layers never have it). Such a record that is not a group and carries exactly one block that
/// is neither a known layer-information key nor a known adjustment is that adjustment. More than
/// one candidate is a guess, so the layer stays an (empty) pixel layer, as before; either way no
/// pixels can be lost and the block is saved back verbatim.
fn unknown_adjustment_key(rec: &LayerRecord) -> Option<[u8; 4]> {
    let marked = rec.flags.bit4_useful() && rec.flags.pixel_data_irrelevant();
    if !marked || !rec.rect.is_empty() || rec.block(b"lsct").is_some() || rec.block(b"lsdk").is_some() {
        return None;
    }
    let mut unknown = rec.blocks.iter().filter(|b| !LAYER_INFO_KEYS.contains(&&b.key) && !ADJUSTMENT_KEYS.contains(&&b.key));
    let only = unknown.next()?;
    // A key that isn't four printable ASCII bytes names no adjustment (nor saves back as one).
    (unknown.next().is_none() && only.key.iter().all(|c| c.is_ascii_graphic() || *c == b' ')).then_some(only.key)
}

fn preserved_blocks(rec: &LayerRecord) -> Vec<([u8; 4], Arc<Vec<u8>>)> {
    rec.blocks.iter().filter(|b| !REGENERATED.contains(&&b.key)).map(|b| (b.key, Arc::new(b.data.clone()))).collect()
}

fn be_to_ne_plane(plane: &[u8], s: SampleType, n: usize) -> craft_psd::Result<Vec<u8>> {
    crate::pixels::try_interleave(&[Some(plane)], &[zero_sample(s)], n, s, &[false])
}

pub(crate) fn unicode_names(data: &[u8]) -> Vec<String> {
    craft_psd::unicode_names::records(data)
        .map(|b| {
            let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
            String::from_utf16_lossy(&units).trim_end_matches('\0').to_string()
        })
        .collect()
}

/// Plane `i` of a decoded merged image whose planes are `plane` bytes each, or `None` when it is
/// short or the offsets overflow.
fn merged_plane(all: &[u8], i: usize, plane: usize) -> Option<&[u8]> {
    all.get(i.checked_mul(plane)?..i.checked_add(1)?.checked_mul(plane)?)
}

/// The merged image of a file the layered path does not open (Bitmap, Indexed, Duotone; 1-bit
/// files) as RGBA8. What `composite_rgba8` can't read (Multichannel) shows its first channels as
/// RGB. An output over `cap` bytes is refused, never allocated (#5200).
fn flat_composite(file: &PsdFile, merged: Option<&Result<Vec<u8>, craft_psd::PsdError>>, cap: u64) -> Result<craft_psd::RgbaImage, craft_psd::PsdError> {
    use craft_psd::PsdError;
    match file.composite_rgba8() {
        Ok(img) => return Ok(img),
        // Over the output budget: the fallback below would make the same allocation.
        Err(e @ (PsdError::LimitExceeded(_) | PsdError::OutOfMemory(_))) => return Err(e),
        Err(_) => {}
    }
    let all = match merged {
        Some(Ok(all)) => all,
        Some(Err(e)) => return Err(e.clone()),
        None => return Err(PsdError::Invalid("no merged image".into())),
    };
    let h = &file.header;
    let (w, hh) = (h.width as usize, h.height as usize);
    let len = w
        .checked_mul(hh)
        .and_then(|n| n.checked_mul(4))
        .filter(|&len| len as u64 <= cap)
        .ok_or(PsdError::LimitExceeded("RGBA output exceeds MAX_DECODED_BYTES"))?;
    let plane = h.row_bytes().checked_mul(hh).ok_or(PsdError::LimitExceeded("plane size overflow"))?;
    let mut data = Vec::new();
    data.try_reserve_exact(len).map_err(|_| PsdError::OutOfMemory("not enough memory for RGBA output"))?;
    data.resize(len, 255u8);
    for c in 0..3.min(usize::from(h.channels)) {
        let bytes = merged_plane(all, c, plane).ok_or_else(|| PsdError::Invalid("channel size mismatch".into()))?;
        let p = craft_psd::pixels::plane_to_u8(bytes, h.depth, w, hh)?;
        for (px, v) in data.as_chunks_mut::<4>().0.iter_mut().zip(&p) {
            px[c] = *v;
        }
    }
    Ok(craft_psd::RgbaImage { left: 0, top: 0, width: h.width, height: h.height, data })
}

/// Writes RGBA8 `data` covering `canvas` into `s`, a band of tile rows at a time (no full-size
/// float copy of the image).
fn write_rgba8(s: &mut Surface, canvas: Rect, data: &[u8]) -> Result<(), String> {
    let fmt = s.format();
    let row = (canvas.width() as usize).saturating_mul(4);
    let mut vals: Vec<f32> = Vec::new();
    let mut y = canvas.y0;
    while y < canvas.y1 {
        let band = Rect::new(canvas.x0, y, canvas.x1, y.saturating_add(TILE_SIZE).min(canvas.y1));
        let start = ((y - canvas.y0) as usize).saturating_mul(row);
        let Some(rows) = data.get(start..start.saturating_add((band.height() as usize).saturating_mul(row))) else { break };
        vals.clear();
        vals.try_reserve(rows.len().saturating_mul(fmt.channels()) / 4).map_err(|e| e.to_string())?;
        for p in rows.as_chunks::<4>().0 {
            vals.extend(photocraft_raster::from_rgba(&fmt, p.map(|x| f32::from(x) / 255.0)));
        }
        s.try_write_region(band, &vals).map_err(|e| e.to_string())?;
        y = band.y1;
    }
    Ok(())
}

pub(crate) fn parse_guides(data: &[u8], doc: &mut Document) {
    for g in craft_psd::guides::parse_v1_prefix(data) {
        let pos = f64::from(g.location) / 32.0;
        if g.direction == 1 {
            doc.guides.horizontal.push(pos);
        } else {
            doc.guides.vertical.push(pos);
        }
    }
}

/// Converts a parsed PSD into a document. Never fails: problems become warnings.
/// A flattened file's merged image as its layer: like Photoshop, an opaque one is the locked
/// Background (Photoshop 27.11 opens psd-tools' flat Bitmap and Indexed files that way), so it is
/// written back as one.
fn flat_background(s: Surface) -> Layer {
    // A band of tile rows at a time (no full-size float copy), stopping at the first
    // transparent pixel.
    let opaque = {
        let r = s.content_bounds();
        let n = s.channels();
        let mut vals = Vec::new();
        let mut y = r.y0;
        let mut opaque = !r.is_empty();
        while opaque && y < r.y1 {
            let band = Rect::new(r.x0, y, r.x1, y.saturating_add(TILE_SIZE).min(r.y1));
            s.read_region_into(band, &mut vals);
            opaque = vals.chunks_exact(n).all(|p| p.last().is_some_and(|a| *a >= 1.0));
            y = band.y1;
        }
        opaque
    };
    let mut l = Layer::new("Background", LayerContent::Raster(s));
    l.locks.transparency = opaque;
    l.locks.position = opaque;
    l
}

/// Photoshop opens a file's bottom layer as its Background when that layer's record has no
/// transparency (`-1`) channel, whatever its name and lock flags say: it is then locked and shown
/// as "Background" (measured on Photoshop 27.11 with files from psd-tools and ag-psd whose bottom
/// layer is called "Фон", "bg" or "Layer 1" and carries no locks).
fn mark_background(file: &PsdFile, layers: &mut [Layer]) {
    let Some(rec) = file.layers().first() else { return };
    let Some(bottom) = layers.first_mut() else { return };
    let opaque_record = !rec.channels.is_empty() && rec.channels.iter().all(|c| c.id >= 0);
    if opaque_record && matches!(bottom.content, LayerContent::Raster(_)) && !bottom.clipped {
        bottom.locks.transparency = true;
        bottom.locks.position = true;
    }
}

/// Layer Mask Display Options from the global layer mask info: colour space 0 (RGB) with 16-bit
/// components, and the opacity in percent. Another colour space, or a short or out-of-range record,
/// gives `None`: the document then opens with the value last confirmed.
fn mask_overlay(file: &PsdFile) -> Option<photocraft_doc::MaskOverlay> {
    let m = file.global_layer_mask.as_ref()?;
    if m.overlay_color_space()? != 0 {
        return None;
    }
    let [r, g, b, _] = m.color_components()?;
    let opacity = m.opacity().filter(|&o| o <= 100)?;
    // The kind byte ends the required record; one cut before it is short.
    m.kind()?;
    let c = |v: u16| f32::from(v) / 65535.0;
    Some(photocraft_doc::MaskOverlay { color: photocraft_doc::Color::rgb(c(r), c(g), c(b)), opacity: f32::from(opacity) / 100.0 })
}

/// Converts a parsed PSD into a document, preserving best-effort recovery warnings.
pub fn psd_to_document(file: &PsdFile) -> (Document, Vec<String>) {
    // Never cancelled, so always `Some`; the fallback is unreachable.
    psd_to_document_with(file, &photocraft_raster::Interrupt::NONE)
        .unwrap_or_else(|| (Document::new("Untitled", Size::new(1, 1), ColorMode::Rgb, SampleType::U8), Vec::new()))
}

/// [`psd_to_document`] for a background open: checks `ctl` per layer record and reports
/// progress. `None` when cancelled.
pub fn psd_to_document_with(file: &PsdFile, ctl: &photocraft_raster::Interrupt) -> Option<(Document, Vec<String>)> {
    psd_to_document_decoded(file, ctl, None)
}

/// [`psd_to_document_decoded_integrity`] taking the file: its global blocks move into the
/// document rather than being copied (an embedded smart object's `lnk2` block can be most of a
/// file). The file's channel data may still be in its source ([`PsdFile::from_source`]): the
/// fourth value is a failure to read it, which fails the open (a layer is never left empty
/// because its file became unreadable while it opened).
pub(crate) fn psd_to_document_owned(
    mut file: PsdFile,
    ctl: &photocraft_raster::Interrupt,
    decoded: Option<craft_psd::Result<Vec<u8>>>,
) -> Option<(Document, Vec<String>, bool, Option<crate::IoError>)> {
    let global = file
        .global_blocks
        .iter_mut()
        .map(|b| {
            // A layer block is still read by `unreadable_layer_block` (to say why it failed).
            let data = if matches!(&b.key, b"Lr16" | b"Lr32" | b"Layr") { b.data.clone() } else { std::mem::take(&mut b.data) };
            (b.signature, b.key, Arc::new(data))
        })
        .collect();
    psd_to_document_global(&file, ctl, decoded, global, true)
}

/// Whether `file` stores spot planes the way earlier PhotoCraft versions (releases 0.1.0 to
/// 0.16.0) wrote them: straight (the maximum = solid ink), the opposite of Photoshop, which
/// stores 0 = solid ink in every PSD and TIFF it saves. Their files are recognised by three
/// things together:
///
/// - DisplayInfo (1077) marks at least one spot channel;
/// - there is no Alpha Identifiers resource (1053), or one that lists fewer channels than the
///   file has ([`photoshop_identified_channels`]). Photoshop has written it, one identifier per
///   extra channel, in every file with an extra channel since version 6, and PhotoCraft writes it
///   now. No earlier PhotoCraft wrote one of its own, but each kept the 1053 of a Photoshop file
///   it opened (a transparent document's `[0]`, for one) and wrote it back unchanged, after the
///   channels added in it, which it stored straight;
/// - the version info (1057) is byte for byte what those versions wrote: writer "Adobe Photoshop"
///   with reader "Adobe Photoshop CS6", both NUL-terminated (0.1.0 to 0.7.0), or reader "Adobe
///   Photoshop 2026" without a NUL (0.8.2 on), with either merged-data flag.
///
/// Any other file is read in Photoshop's polarity. psd-tools' `cmyk-spot.psd`, for one, also has
/// spots and no 1053, but names psd-tools in 1057 and stores Photoshop's polarity. A Photoshop
/// file that an earlier PhotoCraft opened and saved again kept Photoshop's 1053 and its planes as
/// Photoshop stored them, so it is read in Photoshop's polarity too; when channels were added
/// there, only the planes after the ones the kept 1053 lists are read straight.
///
/// Keeping these files' ink is the only reason this exists: deleting it (and its one caller)
/// reads every file in Photoshop's polarity, at the cost of inverting the spot ink of PSDs saved
/// by those versions.
pub(crate) fn earlier_photocraft_spot_planes(file: &PsdFile) -> bool {
    use craft_psd::descriptor::UnicodeString;
    use craft_psd::resources::VersionInfo;

    let marks_spot = file.resource(crate::channel_map::DISPLAY_INFO).is_some_and(|r| crate::channel_map::display_info_marks_spot(&r.data));
    let identifies_every_channel = match file.header.color_mode.color_channels() {
        Some(color) => {
            let channels = file.header.channels.saturating_sub(color).saturating_sub(u16::from(file.merged_has_alpha()));
            photoshop_identified_channels(file) >= usize::from(channels)
        }
        // Multichannel has no fixed number of colour channels to count from.
        None => file.resource(crate::channel_map::ALPHA_IDENTIFIERS).is_some(),
    };
    if !marks_spot || identifies_every_channel {
        return false;
    }
    let Some(r) = file.resource(ids::VERSION_INFO) else { return false };
    // Byte for byte: a resource with anything after the fields is someone else's.
    let Ok(v) = VersionInfo::from_bytes(&r.data) else { return false };
    if v.to_bytes() != r.data {
        return false;
    }
    let writers = [
        (UnicodeString::new_nul("Adobe Photoshop"), UnicodeString::new_nul("Adobe Photoshop CS6")),
        (UnicodeString::new("Adobe Photoshop"), UnicodeString::new("Adobe Photoshop 2026")),
    ];
    v.version == 1 && v.file_version == 1 && writers.iter().any(|(writer, reader)| v.writer == *writer && v.reader == *reader)
}

/// How many extra channels, after the merged transparency, the Alpha Identifiers resource (1053)
/// lists: its identifiers other than 0, which Photoshop gives the merged transparency (first, and
/// in some files with no transparency plane at all). 0 without a 1053. In a file from an earlier
/// PhotoCraft ([`earlier_photocraft_spot_planes`]) these are the channels of the Photoshop file
/// it opened, stored as Photoshop stored them; the channels after them were added there.
pub(crate) fn photoshop_identified_channels(file: &PsdFile) -> usize {
    file.resource(crate::channel_map::ALPHA_IDENTIFIERS).map_or(0, |r| r.data.as_chunks::<4>().0.iter().filter(|id| **id != [0; 4]).count())
}

/// Whether the import reads the merged composite: for a flattened or multichannel file (it *is*
/// the image), a file without layers, or extra alpha/spot channels behind the colour ones.
pub(crate) fn merged_needed(file: &PsdFile) -> bool {
    let h = &file.header;
    let mode = doc_mode(h.color_mode).unwrap_or(ColorMode::Rgb);
    // A layered mode is its own pixel format, so these are the document's colour channels.
    let layered = matches!(mode, ColorMode::Grayscale | ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab) && h.depth != 1;
    !layered || file.layers().is_empty() || usize::from(h.channels) > mode.color_channels() + usize::from(file.merged_has_alpha())
}

/// A damaged merged preview need not prevent opening independently stored layers (#6152).
/// Other modes are imported flattened, so their merged image cannot be discarded. This is also
/// the decision the memory budget makes about layer pixels, so it follows [`import_format`]
/// (an unknown mode imports as RGB) rather than listing modes a second time.
pub(crate) fn can_recover_layers(file: &PsdFile) -> bool {
    import_format(file).1 && !file.layers().is_empty()
}

/// The largest encoded merged image kept to be written back (#4089). A larger one is rendered
/// again on save, as before, rather than held in memory for the whole session.
const MAX_KEPT_MERGED_BYTES: u64 = 256 << 20;

/// The bytes of the merged image read from the file between two checks for a cancel.
const KEPT_MERGED_READ_CHUNK: usize = 4 << 20;

/// The opened file's merged image, which a PSD save writes back while the document still shows
/// what it showed when opened (#4089); the returned function records that state. Only a layered
/// file with a real merged image (not the white placeholder) keeps one: in any other file the
/// merged image is the document's own pixels, and writing those gives it back.
///
/// The kept copy is not in the import's memory estimate, which admits the file without it: it
/// takes what the import's allowance has left (`psd_max_pixel_bytes` included), and when that is
/// too little nothing is kept and a save renders the merged image as before.
///
/// Bytes left in the file are read in pieces of [`KEPT_MERGED_READ_CHUNK`], checking `ctl` between
/// them, so a cancel during a slow read is seen; it fails with [`IoError::Cancelled`].
pub(crate) fn merged_to_keep(
    file: &PsdFile,
    ctl: &photocraft_raster::Interrupt,
) -> Result<Option<impl FnOnce(&Document) -> photocraft_doc::PsdMergedImage + use<>>, crate::IoError> {
    use crate::IoError;
    let (_, layered, multichannel, _) = import_format(file);
    let image = &file.image_data;
    let known = !matches!(image.compression, craft_psd::compression::Compression::Unknown(_));
    // An unassigned colour mode opens as RGB, which a save never writes the stored image for.
    let known_mode = doc_mode(file.header.color_mode).is_some();
    if !layered || multichannel || !known_mode || file.layers().is_empty() || file.has_real_merged_data() != Some(true) || !known {
        return Ok(None);
    }
    let len = image.encoded_len();
    // Bytes left in the source are read into a buffer that is kept as it is, and bytes in memory
    // are copied once: either way the extra memory is the encoded length.
    if len > MAX_KEPT_MERGED_BYTES || crate::psd_gate::consume_attempt_allowance(len).is_err() {
        return Ok(None);
    }
    let mut data = Vec::new();
    match &image.stored {
        // Read in pieces straight into the kept buffer, so a cancel is seen between them on slow
        // storage and no second buffer is held. A failed read keeps nothing; the save then renders
        // the merged image as before.
        Some(stored) => {
            let Ok(total) = usize::try_from(stored.len) else {
                return Ok(None);
            };
            if data.try_reserve_exact(total).is_err() {
                return Ok(None);
            }
            data.resize(total, 0);
            let mut at = 0;
            while at < total {
                ctl.check().map_err(|_| IoError::Cancelled)?;
                let end = total.min(at.saturating_add(KEPT_MERGED_READ_CHUNK));
                let Some(part) = data.get_mut(at..end) else {
                    return Ok(None);
                };
                if stored.source.get().read_at(stored.offset.saturating_add(at as u64), part).is_err() {
                    return Ok(None);
                }
                at = end;
            }
        }
        None => {
            if data.try_reserve_exact(image.data.len()).is_err() {
                return Ok(None);
            }
            data.extend_from_slice(&image.data);
        }
    }
    let h = &file.header;
    let (compression, version, channels, depth, mode, has_alpha) =
        (image.compression.as_u16(), h.version.as_u16(), h.channels, h.depth, h.color_mode.as_u16(), file.merged_has_alpha());
    Ok(Some(move |doc: &Document| photocraft_doc::PsdMergedImage {
        compression,
        data: Arc::new(data),
        version,
        channels,
        depth,
        mode,
        has_alpha,
        shows: Arc::new(photocraft_doc::CompositeState::of(doc)),
    }))
}

/// The clipping path name that resource 2999's `data` stands for, looked up among the full names
/// the opened file's paths block lists, so edits to the document don't change the answer. The same
/// name wins. Otherwise it is the one name whose characters fit the bytes: `?` stands for any
/// character outside ASCII, and so does a byte outside ASCII, whose meaning depends on the writer's
/// code page; read as Latin-1 it only tells several such names apart. Such a byte may also be half
/// of a two-byte character, so it does not stand for a character when the bytes may spell another
/// name that way. With no such name, or several, the bytes are read as UTF-8.
pub(crate) fn clipping_path_name(data: &[u8], doc: &Document) -> String {
    let raw = craft_psd::path::clipping_path_name(data).unwrap_or_default();
    let read = String::from_utf8_lossy(raw).into_owned();
    let opened = crate::path_symmetry_map::opened_names(&doc.metadata.psd_global_blocks);
    if opened.contains(&read) {
        return read;
    }
    let find = |any_byte: bool| {
        let fits = |c: char, b: u8| c == char::from(b) || (!c.is_ascii() && (b == b'?' || (any_byte && !b.is_ascii())));
        let mut found = opened.iter().filter(|name| {
            // A short name holds at most 255 characters.
            let chars = name.chars().take(255);
            chars.clone().count() == raw.len() && chars.zip(raw).all(|(c, &b)| fits(c, b))
        });
        found.next().filter(|_| found.next().is_none()).cloned()
    };
    find(false).or_else(|| find(true).filter(|found| !opened.iter().any(|other| other != found && may_spell(other, raw)))).unwrap_or(read)
}

/// Whether `raw` may be `name` in a code page that gives a character one or two bytes.
fn may_spell(name: &str, raw: &[u8]) -> bool {
    // A writer cuts a longer name at 255 bytes, or at 254 so as not to split a character.
    let cut = raw.len() >= 254;
    // The byte positions at which the characters so far can end.
    let mut ends = vec![0];
    for c in name.chars() {
        if cut && ends.contains(&raw.len()) {
            return true;
        }
        let mut next = Vec::new();
        for &at in &ends {
            let (first, second) = (raw.get(at).copied(), raw.get(at + 1).copied());
            if first.is_some_and(|b| c == char::from(b) || (!c.is_ascii() && (b == b'?' || !b.is_ascii()))) {
                next.push(at + 1);
            }
            if !c.is_ascii() && matches!((first, second), (Some(0x81..=0xfe), Some(0x40..=0xfe))) {
                next.push(at + 2);
            }
        }
        next.sort_unstable();
        next.dedup();
        ends = next;
    }
    ends.contains(&raw.len())
}

/// Reads the document-level metadata; the second value is the allocation failure that stopped a
/// pattern from being read, which fails the open.
fn read_initial_metadata(
    file: &PsdFile,
    global: &[PsdGlobalBlock],
    doc: &mut Document,
    layered: bool,
    multichannel: bool,
    warnings: &mut Vec<String>,
) -> (bool, Option<String>) {
    let header = &file.header;
    // An unusable resolution is reported after the loop, once no later resource can set one.
    let (mut resolution_set, mut unusable_resolution) = (false, None);
    // Each opened saved path's position among the file's saved path resources: the `pths` block
    // lists them in that order.
    let (mut saved_paths, mut path_ordinals) = (0usize, Vec::new());
    for resource in &file.resources {
        match resource.id {
            ids::RESOLUTION_INFO => {
                if let Ok(info) = craft_psd::ResolutionInfo::from_bytes(&resource.data) {
                    let (x, y) = (info.h_res(), info.v_res());
                    // Below 1 ppi (the low end of the document range) the field is not a usable
                    // resolution: some converters write the raw integer 1, 1/65536 ppi, and type
                    // sized in points then lays out under a pixel (#21255). Keep the default.
                    if x.is_finite() && x >= 1.0 {
                        doc.resolution_dpi = x as f32;
                        resolution_set = true;
                        warnings.extend(crate::unequal_resolution_warning(x, y));
                    } else {
                        unusable_resolution = Some((x, y));
                    }
                }
            }
            ids::ICC_PROFILE => doc.icc_profile = Some(Arc::new(resource.data.clone())),
            ids::XMP => doc.metadata.xmp = Some(String::from_utf8_lossy(&resource.data).into()),
            ids::EXIF => doc.metadata.exif = Some(Arc::new(resource.data.clone())),
            1032 => parse_guides(&resource.data, doc),
            ids::GLOBAL_ANGLE | ids::GLOBAL_ALTITUDE => {
                if let Some(bytes) = resource.data.get(..4) {
                    let value = i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f32;
                    if resource.id == ids::GLOBAL_ANGLE {
                        doc.global_light.angle = value;
                    } else {
                        doc.global_light.altitude = value;
                    }
                }
            }
            id if crate::vector_map::SAVED_PATHS.contains(&id) => {
                match crate::vector_map::path_from_resource(&resource.data, header.width, header.height) {
                    Some(path) => {
                        path_ordinals.push(saved_paths);
                        doc.paths.push(photocraft_doc::NamedPath {
                            name: String::from_utf8_lossy(&resource.name).into_owned(),
                            path,
                            psd_raw: Some(Arc::new(resource.data.clone())),
                            symmetry: None,
                        });
                    }
                    None => doc.metadata.psd_resources.push((id, decode_resource_name(&resource.name), Arc::new(resource.data.clone()))),
                }
                saved_paths += 1;
            }
            crate::vector_map::WORK_PATH => doc.work_path = crate::vector_map::path_from_resource(&resource.data, header.width, header.height),
            crate::vector_map::CLIPPING_PATH => {
                let name = String::from_utf8_lossy(craft_psd::path::clipping_path_name(&resource.data).unwrap_or_default()).into_owned();
                doc.clipping_path = Some(photocraft_doc::ClippingPath { name, flatness: crate::vector_map::clipping_flatness(&resource.data) });
                doc.metadata.psd_resources.push((resource.id, decode_resource_name(&resource.name), Arc::new(resource.data.clone())));
            }
            crate::channel_map::ALPHA_IDENTIFIERS if !multichannel => {}
            id if MAPPED_RESOURCES.contains(&id) => {}
            id => doc.metadata.psd_resources.push((id, decode_resource_name(&resource.name), Arc::new(resource.data.clone()))),
        }
    }
    if let (false, Some((x, y))) = (resolution_set, unusable_resolution) {
        warnings.push(format!(
            "the stored resolution ({x} ppi horizontal, {y} ppi vertical) is below 1 ppi; the document opens at {} ppi for both",
            doc.resolution_dpi
        ));
    }
    crate::guides_map::apply_colors(doc);
    let first_path = doc.paths.len().saturating_sub(path_ordinals.len());
    if let Some(opened) = doc.paths.get_mut(first_path..) {
        crate::path_symmetry_map::apply(global, &path_ordinals, opened);
    }
    doc.metadata.psd_global_blocks.extend(global.iter().cloned());
    // The clipping path is stored as a short name only: find the saved path it stands for, now
    // that the paths have their full names. As in the loop above, the last resource wins.
    let clipping_name = file.resources.iter().rfind(|r| r.id == crate::vector_map::CLIPPING_PATH).map(|r| clipping_path_name(&r.data, doc));
    if let (Some(name), Some(clipping)) = (clipping_name, doc.clipping_path.as_mut()) {
        clipping.name = name;
    }
    // A 16/32-bit file whose layer block can't be parsed would otherwise open as a flattened
    // file without a word (#2700). The raw block is kept, but a PSD save writes the document's
    // own layers in its place (see `psd_export`).
    let mut damaged = false;
    if let Some((block, error)) = file.unreadable_layer_block() {
        damaged = true;
        warnings.push(format!(
            "the layers ({} block) could not be read ({error}); only the merged image was opened. Saving as PSD replaces the unreadable layer data",
            block.key_str()
        ));
    }
    let mut alloc_error = None;
    match crate::pattern_map::try_from_global_blocks(doc) {
        Ok(patterns) => doc.patterns = patterns,
        Err(error) => alloc_error = Some(format!("patterns: {error}")),
    }
    warnings.extend(crate::pattern_map::unpaintable_warnings(&doc.patterns));
    doc.notes = crate::annotations_map::notes_from_blocks(doc);
    if crate::annotations_map::anno_unreadable(doc) {
        warnings.push("the notes (Anno block) could not be read; they are kept unchanged on PSD save unless a note is added".into());
    }
    if let Some(scale) = crate::annotations_map::raw_scale(doc) {
        doc.measurement.scale = scale;
    }
    crate::annotations_map::import_count_resource(doc);
    let _ = layered;
    (damaged, alloc_error)
}

/// [`psd_to_document_with`] with the merged image already decoded (by
/// [`PsdFile::from_bytes_and_merged`] with [`merged_needed`]), so it is not decoded again.
pub(crate) fn psd_to_document_decoded(
    file: &PsdFile,
    ctl: &photocraft_raster::Interrupt,
    decoded: Option<craft_psd::Result<Vec<u8>>>,
) -> Option<(Document, Vec<String>)> {
    psd_to_document_decoded_integrity(file, ctl, decoded).map(|(document, warnings, _)| (document, warnings))
}

/// Also reports whether unrecoverable channel, layer or merged-image data was discarded.
/// Interactive opens use this to ask whether to continue. Both ordinary imports and
/// the low-level conversion API retain their existing best-effort behaviour.
pub(crate) fn psd_to_document_decoded_integrity(
    file: &PsdFile,
    ctl: &photocraft_raster::Interrupt,
    decoded: Option<craft_psd::Result<Vec<u8>>>,
) -> Option<(Document, Vec<String>, bool)> {
    let global = file.global_blocks.iter().map(|b| (b.signature, b.key, Arc::new(b.data.clone()))).collect();
    psd_to_document_global(file, ctl, decoded, global, false).map(|(doc, warnings, damaged, _)| (doc, warnings, damaged))
}

/// Admission for a legacy conversion.
///
/// A nested conversion spends the enclosing attempt's remaining allowance and never resets it.
/// A standalone conversion refuses an ineligible file before waiting for the decode gate and
/// rechecks the fresh measurement once admitted, so a refused file never waits behind an active
/// decode and a memory drop during the wait is seen before any pixel is decoded.
fn legacy_admission(est: &crate::psd_budget::PsdMemoryEstimate, ctl: &photocraft_raster::Interrupt) -> Result<crate::psd_gate::AdmissionGuard, crate::IoError> {
    if crate::psd_gate::in_enclosing_attempt() {
        // Cancellation is checked before the charge and admission is reentrant here, so a
        // cancelled or refused nested conversion never spends its parent's allowance.
        ctl.check().map_err(|_| crate::IoError::Cancelled)?;
        let guard = crate::psd_gate::acquire_decode_admission(ctl)?;
        crate::psd_gate::consume_attempt_allowance(est.total_bytes)?;
        return Ok(guard);
    }
    let snapshot = || crate::memory::MemorySnapshot::current();
    // Legacy standalone is unconfirmed: it cannot silently auto allow an estimate above S.
    crate::memory::evaluate_psd_admission(est.total_bytes, est.tile_bytes, 0, false, None, snapshot())?;
    let guard = crate::psd_gate::acquire_decode_admission(ctl)?;
    let outcome = crate::memory::evaluate_psd_admission(est.total_bytes, est.tile_bytes, 0, false, None, snapshot())?;
    crate::psd_gate::set_active_attempt_budget(outcome.authorized_total.saturating_sub(est.total_bytes));
    Ok(guard)
}

fn psd_to_document_global(
    file: &PsdFile,
    ctl: &photocraft_raster::Interrupt,
    decoded: Option<craft_psd::Result<Vec<u8>>>,
    global: Vec<PsdGlobalBlock>,
    preflighted: bool,
) -> Option<(Document, Vec<String>, bool, Option<crate::IoError>)> {
    // Legacy conversion APIs return warnings rather than Result. Reject before metadata or
    // pixels are decoded, and retain the fatal error for the ordinary import path. An import
    // that checked the file against its own limit first (`preflighted`) does not estimate twice.
    let _guard = if !preflighted || !crate::psd_gate::is_holding_admission() {
        let est = match crate::psd_budget::estimate(file) {
            Ok(e) => e,
            Err(error) => {
                let message = error.to_string();
                let doc = Document::new("Untitled", Size::new(1, 1), ColorMode::Rgb, SampleType::U8);
                return Some((doc, vec![message], true, Some(error)));
            }
        };
        match legacy_admission(&est, ctl) {
            Ok(guard) => Some(guard),
            Err(error) => {
                let message = error.to_string();
                let doc = Document::new("Untitled", Size::new(1, 1), ColorMode::Rgb, SampleType::U8);
                return Some((doc, vec![message], true, Some(error)));
            }
        }
    } else {
        None
    };
    let (mode, layered, multichannel, depth) = import_format(file);
    let h = &file.header;
    let mut warnings = Vec::new();
    if doc_mode(h.color_mode).is_none() {
        warnings.push(format!("unknown color mode {}; importing as RGB", h.color_mode.as_u16()));
    }
    let mut doc = Document::new("Untitled", Size::new(h.width, h.height), mode, depth);
    doc.mask_overlay = mask_overlay(file);
    let (damaged, pattern_error) = read_initial_metadata(file, &global, &mut doc, layered, multichannel, &mut warnings);

    let fmt = doc.pixel_format();
    let cc = fmt.mode.color_channels();
    let mut cx = Ctx {
        file,
        global: global.clone(),
        fmt,
        mask_fmt: PixelFormat::new(ColorMode::Grayscale, depth, false),
        cc,
        cmyk: fmt.mode == ColorMode::Cmyk,
        warnings,
        damaged,
        fatal_error: None,
        dpi: doc.resolution_dpi,
        txt2: global.iter().find(|(_, k, _)| k == b"Txt2").and_then(|(_, _, d)| photocraft_text::psd::parse_txt2(d)),
        filter_effects: Vec::new(),
        filter_masks: Default::default(),
        unfiltered: Default::default(),
        unfiltered_bytes: 0,
        smart_contents: Default::default(),
        plld_sizes: Default::default(),
        vector_previews: Default::default(),
        ctl: *ctl,
        done: 0,
        uniform: Default::default(),
        total: file.layers().len(),
    };
    if let Some(error) = pattern_error {
        cx.allocation_failed(error);
    }
    for (_, key, data) in cx.global.clone().iter().filter(|(_, key, _)| matches!(key, b"FEid" | b"FXid")) {
        // Smart-filter caches can be large: a cancelled open stops between blocks.
        if ctl.cancelled() {
            return None;
        }
        match craft_psd::filter_effects::FilterEffects::parse(data) {
            Ok(fx) => cx.filter_effects.extend(fx.items),
            Err(e) => cx.warn(format!("smart filter masks ({}) could not be read: {e}", String::from_utf8_lossy(key))),
        }
    }
    if ctl.cancelled() {
        return None;
    }

    let (w, hh) = (h.width as usize, h.height as usize);
    // Pixels per plane and bytes per merged plane, checked: a 1-bit plane can decode within the
    // budget while `w * hh` does not fit a 32-bit `usize` (wasm32).
    let sizes = w.checked_mul(hh).zip(h.row_bytes().checked_mul(hh));
    let canvas = Rect::new(0, 0, h.width as i32, h.height as i32);
    let merged = decode_merged(file, decoded, ctl, &mut cx)?;
    import_decoded_content(DecodedImport { file, merged: &merged, sizes, canvas, layered, multichannel, depth, fmt }, &mut doc, &mut cx);
    finish_import(doc, cx, ctl)
}

fn finish_import(mut doc: Document, mut cx: Ctx<'_>, ctl: &photocraft_raster::Interrupt) -> Option<(Document, Vec<String>, bool, Option<crate::IoError>)> {
    let raw_comps = doc.metadata.psd_resources.iter().find(|(id, _, _)| *id == crate::comps_map::LAYER_COMPS).map(|(_, _, data)| data.clone());
    let (comps, applied, state, warnings) = crate::comps_map::decode_comps(raw_comps.as_deref().map(Vec::as_slice), &doc);
    (doc.layer_comps, doc.last_applied_comp, doc.last_document_state) = (comps, applied, state);
    cx.warnings.extend(warnings);
    crate::slices_map::import(&mut doc);
    cx.warnings.extend(crate::text_styles_map::import(&mut doc));
    cx.warnings.extend(crate::timeline_map::import(&mut doc));
    if ctl.cancelled() {
        return None;
    }
    ctl.progress(1.0);
    Some((doc, cx.warnings, cx.damaged, cx.fatal_error))
}

fn decode_merged(
    file: &PsdFile,
    decoded: Option<craft_psd::Result<Vec<u8>>>,
    ctl: &photocraft_raster::Interrupt,
    cx: &mut Ctx<'_>,
) -> Option<Option<craft_psd::Result<Vec<u8>>>> {
    if merged_needed(file) {
        let merged = decoded.unwrap_or_else(|| file.decode_merged());
        if ctl.cancelled() {
            return None;
        }
        ctl.progress(0.1);
        if let Err(error) = &merged {
            if matches!(error, craft_psd::PsdError::OutOfMemory(_)) {
                cx.allocation_failed(format!("merged image: {error}"));
            }
            cx.warn_unreadable_data(format!("merged image could not be decoded: {error}"));
            if can_recover_layers(file) {
                cx.warn_unreadable_data("extra alpha/spot channels in the merged image could not be recovered");
            }
        }
        Some(Some(merged))
    } else {
        if let Some(Err(error)) = decoded {
            cx.warn_unreadable_data(format!("merged image could not be decoded; opened the available layers instead: {error}"));
        }
        Some(None)
    }
}

/// Fill `doc` from a decoded PSD: its Multichannel planes, its layers, or its flattened
/// composite, whichever the file holds, then the alpha and spot channels beside them.
fn import_decoded_content(import: DecodedImport<'_>, doc: &mut Document, cx: &mut Ctx<'_>) {
    if cx.fatal_error.is_some() {
        return;
    }
    if import.multichannel {
        import_multichannel(import.file, import.merged, doc, cx);
    } else if import.layered {
        import_layered(import, doc, cx);
    } else {
        import_flattened(import.file, import.merged, import.sizes, import.canvas, import.fmt, doc, cx);
    }
    // A layer allocation that failed above makes the whole import fail: more full-size
    // planes here would only risk the abort the failure was reported to avoid.
    if cx.fatal_error.is_none() {
        import_extra_channels(import, doc, cx);
    }
}

/// Fill `doc` from a Multichannel PSD's merged planes, with the channel names the file carries.
/// A plane size that overflows `usize` fails the import with an error; a missing plane is a warning.
fn import_multichannel(file: &PsdFile, merged: &Option<craft_psd::Result<Vec<u8>>>, doc: &mut Document, cx: &mut Ctx<'_>) {
    if let Some(Ok(all)) = merged {
        let names = file.alpha_channel_names();
        if let Err(error) = crate::multichannel_map::import(file, all, doc, &names, &mut cx.warnings) {
            cx.fatal_error.get_or_insert(error);
        }
    }
    if !file.layers().is_empty() {
        cx.warn(format!("Multichannel documents have no layers: {} layer records were not imported", file.layers().len()));
    }
}

fn import_layered(import: DecodedImport<'_>, doc: &mut Document, cx: &mut Ctx<'_>) {
    let DecodedImport { file, merged, sizes, canvas, depth, fmt, .. } = import;
    let cc = fmt.mode.color_channels();
    let tree = file.layer_tree_max_depth(photocraft_doc::MAX_GROUP_DEPTH);
    let space = photocraft_compose::cmyk_space(doc);
    doc.layers = photocraft_color::convert::with_cmyk_space(space.as_ref(), || cx.build(&tree, 0)).into();
    mark_background(file, &mut doc.layers);
    if let Some(Ok(craft_psd::resources::ResourceData::LayerGroupInfo(groups))) =
        file.resources.iter().find(|r| r.id == ids::LAYER_GROUP_INFO).and_then(craft_psd::resources::ImageResource::parsed)
    {
        apply_link_groups(&tree, &mut doc.layers, file.layers(), &groups);
    }
    let Some((n, plane)) = sizes else { return };
    let Some(Ok(all)) = merged else { return };
    if !doc.layers.is_empty() {
        return;
    }
    let alpha_idx = file.merged_has_alpha().then_some(cc);
    let mut planes: Vec<Option<&[u8]>> = (0..cc).map(|c| merged_plane(all, c, plane)).collect();
    planes.push(alpha_idx.and_then(|a| merged_plane(all, a, plane)));
    let mut fill = vec![zero_sample(depth); cc];
    fill.push(max_sample(depth));
    let mut inv = vec![cx.cmyk; cc];
    inv.push(false);
    let mut bytes = match crate::pixels::try_interleave(&planes, &fill, n, depth, &inv) {
        Ok(bytes) => bytes,
        Err(error) => return cx.allocation_failed(format!("merged image: {error}")),
    };
    if fmt.mode == ColorMode::Lab && depth == SampleType::U16 {
        crate::pixels::lab16_chroma(&mut bytes, cc + 1, true);
    }
    let mut surface = Surface::new(fmt);
    if let Err(error) = surface.try_write_interleaved(canvas, &bytes) {
        return cx.allocation_failed(format!("merged image: {error}"));
    }
    photocraft_raster::scratch::give(bytes);
    if alpha_idx.is_some() {
        let white = photocraft_raster::from_rgba(&fmt, [1.0, 1.0, 1.0, 1.0]);
        let mut vals = Vec::new();
        let mut y = canvas.y0;
        while y < canvas.y1 {
            let band = Rect::new(canvas.x0, y, canvas.x1, y.saturating_add(TILE_SIZE).min(canvas.y1));
            surface.read_region_into(band, &mut vals);
            for px in vals.chunks_exact_mut(cc + 1) {
                let a = px[cc];
                for c in 0..cc {
                    px[c] = if a <= 0.0 { 0.0 } else { crate::pixels::unmatte(px[c], a, white[c]) };
                }
            }
            if let Err(error) = surface.try_write_region(band, &vals) {
                return cx.allocation_failed(format!("merged image: {error}"));
            }
            y = band.y1;
        }
    }
    surface.prune();
    let mut bg = Layer::new("Background", LayerContent::Raster(surface));
    if alpha_idx.is_none() {
        bg.locks.transparency = true;
        bg.locks.position = true;
    }
    doc.layers.push(bg);
}

fn import_flattened(
    file: &PsdFile,
    merged: &Option<craft_psd::Result<Vec<u8>>>,
    sizes: Option<(usize, usize)>,
    canvas: Rect,
    fmt: PixelFormat,
    doc: &mut Document,
    cx: &mut Ctx<'_>,
) {
    let h = &file.header;
    if !file.layers().is_empty() {
        cx.warn(format!("{:?} documents are imported flattened: {} layer records were not imported", h.color_mode, file.layers().len()));
    } else {
        cx.warn(format!("{:?} {}-bit document converted to {:?} 8-bit for editing", h.color_mode, h.depth, fmt.mode));
    }
    if h.color_mode == PsdMode::Indexed && file.color_mode_data.len() >= 768 {
        let m = &file.color_mode_data;
        let u16_of = |id: u16| file.resource(id).and_then(|r| r.data.get(..2)).map(|b| u16::from_be_bytes([b[0], b[1]]));
        let count = u16_of(crate::palette_map::COLOR_TABLE_COUNT).map_or(256, usize::from).clamp(1, 256);
        let colors = (0..count).map(|i| [m[i], m[256 + i], m[512 + i]]).collect();
        let transparent = u16_of(crate::palette_map::TRANSPARENCY_INDEX).filter(|&i| usize::from(i) < count).map(|i| i as u8);
        doc.color_table = Some(photocraft_doc::ColorTable { colors, transparent });
    } else if h.color_mode == PsdMode::Duotone && !file.color_mode_data.is_empty() {
        let mut unknown = false;
        let alternate = file.resource(crate::duotone_map::ALTERNATE_DUOTONE_COLORS).map(|r| r.data.as_slice());
        let inks = crate::duotone_map::parse(&file.color_mode_data, alternate, &mut unknown).filter(|_| !unknown);
        if inks.is_none() {
            cx.warn("duotone inks are not interpreted (shown as grayscale)");
        }
        let inks = inks.unwrap_or_else(|| vec![photocraft_doc::DuotoneInk::new("Black", [0.0; 3])]);
        doc.duotone = Some(photocraft_doc::Duotone { inks, psd_raw: Some(file.color_mode_data.as_slice().into()) });
    } else if !file.color_mode_data.is_empty() {
        cx.warn("color mode data is not preserved");
    }
    match flat_composite(file, merged.as_ref(), craft_psd::compression::MAX_DECODED_BYTES) {
        Ok(mut img) => {
            if h.color_mode == PsdMode::Indexed
                && let Some(t) = doc.color_table.as_ref().and_then(|t| t.transparent)
                && let Some(Ok(all)) = merged
                && let Some(indices) = sizes.and_then(|(_, plane)| merged_plane(all, 0, plane))
            {
                for (px, &i) in img.data.as_chunks_mut::<4>().0.iter_mut().zip(indices) {
                    if i == t {
                        px[3] = 0;
                    }
                }
            }
            let mut surface = Surface::new(fmt);
            let written = write_rgba8(&mut surface, canvas, &img.data);
            drop(img);
            match written {
                Ok(()) => {
                    surface.prune();
                    doc.layers.push(flat_background(surface));
                }
                Err(error) => cx.allocation_failed(format!("flattened image: {error}")),
            }
        }
        Err(error @ craft_psd::PsdError::OutOfMemory(_)) => cx.allocation_failed(format!("flattened image: {error}")),
        // A flattened file has nothing but its merged image: a failed source read fails the open
        // rather than opening it without the image.
        Err(craft_psd::PsdError::Read(message)) => {
            cx.fatal_error.get_or_insert(crate::IoError::Read(message));
        }
        Err(_) if matches!(merged, Some(Err(_))) => {}
        Err(error) => cx.warn_unreadable_data(format!("the image could not be read: {error}")),
    }
    if h.color_mode == PsdMode::Indexed && cx.fatal_error.is_none() {
        import_indexed_quick_mask(file, merged, sizes, canvas, doc, cx);
    }
}

/// The Quick Mask of an Indexed file: the extra channel resource 1022 names, past the index
/// plane, with its DisplayInfo record (colour, opacity, kind). Other extra channels of these
/// files are not read.
fn import_indexed_quick_mask(
    file: &PsdFile,
    merged: &Option<craft_psd::Result<Vec<u8>>>,
    sizes: Option<(usize, usize)>,
    canvas: Rect,
    doc: &mut Document,
    cx: &mut Ctx<'_>,
) {
    let (Some(r), Some(Ok(all)), Some((_, plane))) = (file.resource(crate::channel_map::QUICK_MASK_INFO), merged, sizes) else { return };
    let Some(&[hi, lo]) = r.data.get(..2) else { return };
    let idx = usize::from(u16::from_be_bytes([hi, lo]));
    if idx < 1 || idx >= usize::from(file.header.channels) || file.header.depth != 8 {
        return;
    }
    let Some(p) = merged_plane(all, idx, plane) else {
        return cx.warn_unreadable_data(format!("merged extra channel {idx} is incomplete and was not imported"));
    };
    let mut s = Surface::new(cx.mask_fmt);
    if let Err(error) = s.try_write_interleaved(canvas, p) {
        return cx.allocation_failed(format!("extra channel {idx}: {error}"));
    }
    s.prune();
    let name = file.alpha_channel_names().get(idx - 1).cloned().unwrap_or_else(|| "Quick Mask".into());
    let mut channel = [AlphaChannel::new(name, s)];
    if let Some(r) = file.resource(crate::channel_map::DISPLAY_INFO) {
        crate::channel_map::apply_display_info(&r.data, true, idx - 1, &mut channel);
    } else if let Some(r) = file.resource(crate::channel_map::DISPLAY_INFO_OLD) {
        crate::channel_map::apply_display_info(&r.data, false, idx - 1, &mut channel);
    }
    let [mut channel] = channel;
    channel.spot = None;
    doc.quick_mask = Some(channel);
}

/// Spot inks whose DisplayInfo colour is in a space PhotoCraft doesn't read take their colour
/// from the Alternate Spot Colors (1067), matched by the identifiers of 1053. `ids_from` is the
/// first imported channel's position in 1053 (1 past a merged transparency), `skip` the
/// DisplayInfo records before it.
pub(crate) fn alternate_spot_inks(file: &PsdFile, ids_from: usize, skip: usize, channels: &mut [AlphaChannel]) {
    let (Some(alt), Some(info), Some(ids)) = (
        file.resource(crate::channel_map::ALTERNATE_SPOT_COLORS),
        file.resource(crate::channel_map::DISPLAY_INFO).map(|r| (r, true)).or_else(|| file.resource(crate::channel_map::DISPLAY_INFO_OLD).map(|r| (r, false))),
        file.resource(crate::channel_map::ALPHA_IDENTIFIERS),
    ) else {
        return;
    };
    let alt = crate::channel_map::alternate_spot_colors(&alt.data);
    let spaces = crate::channel_map::display_spaces(&info.0.data, info.1, skip);
    let ids: Vec<u32> = ids.data.as_chunks::<4>().0.iter().map(|c| u32::from_be_bytes(*c)).skip(ids_from).collect();
    for ((ch, space), id) in channels.iter_mut().zip(spaces).zip(ids) {
        let Some((_, solidity)) = ch.spot else { continue };
        if crate::channel_map::decode_known_color(space, [0; 4]).is_some() {
            continue;
        }
        if let Some((_, ink)) = alt.iter().find(|(alt_id, _)| *alt_id == id) {
            ch.spot = Some((*ink, solidity));
        }
    }
}

fn import_extra_channels(import: DecodedImport<'_>, doc: &mut Document, cx: &mut Ctx<'_>) {
    // Extra (alpha / spot) channels of the merged image.
    if !import.layered {
        return;
    }
    let DecodedImport { file, merged, sizes, canvas, depth, .. } = import;
    let Some(Ok(all)) = merged else { return };
    let Some((n, plane)) = sizes else { return };
    let cc = cx.cc;
    let first = cc + usize::from(file.merged_has_alpha());
    let names = file.alpha_channel_names();
    // Photoshop lists every extra channel, the merged transparency first when there is one.
    let skip = usize::from(file.merged_has_alpha() && names.len() == usize::from(file.header.channels).saturating_sub(cc));
    let names = names.get(skip..).unwrap_or_default();
    // Which planes hold spot ink in Photoshop's polarity (0 = solid): the DisplayInfo records
    // the channel options are read from below, the transparency's first when `skip` is 1.
    // A file from an earlier PhotoCraft stores them straight as it was written,
    // past the channels of the Photoshop file it opened, if any.
    let straight_from = if earlier_photocraft_spot_planes(file) { photoshop_identified_channels(file) } else { usize::MAX };
    let photoshop_spots = if let Some(r) = file.resource(crate::channel_map::DISPLAY_INFO) {
        crate::channel_map::spot_flags(&r.data, true, skip)
    } else if let Some(r) = file.resource(crate::channel_map::DISPLAY_INFO_OLD) {
        crate::channel_map::spot_flags(&r.data, false, skip)
    } else {
        Vec::new()
    };
    for (k, idx) in (first..usize::from(file.header.channels)).enumerate() {
        let Some(p) = merged_plane(all, idx, plane) else {
            cx.warn_unreadable_data(format!("merged extra channel {idx} is incomplete and was not imported"));
            break;
        };
        let mut raw = match be_to_ne_plane(p, depth, n) {
            Ok(raw) => raw,
            Err(error) => return cx.allocation_failed(format!("extra channel {idx}: {error}")),
        };
        if k < straight_from && photoshop_spots.get(k).copied().unwrap_or(false) {
            crate::channel_map::photoshop_spot_plane(&mut raw, depth);
        }
        let mut s = Surface::new(cx.mask_fmt);
        if let Err(error) = s.try_write_interleaved(canvas, &raw) {
            return cx.allocation_failed(format!("extra channel {idx}: {error}"));
        }
        photocraft_raster::scratch::give(raw);
        s.prune();
        let name = names.get(k).cloned().unwrap_or_else(|| format!("Alpha {}", k + 1));
        doc.channels.push(AlphaChannel::new(name, s));
    }
    if let Some(r) = file.resource(crate::channel_map::DISPLAY_INFO) {
        crate::channel_map::apply_display_info(&r.data, true, skip, &mut doc.channels);
    } else if let Some(r) = file.resource(crate::channel_map::DISPLAY_INFO_OLD) {
        crate::channel_map::apply_display_info(&r.data, false, skip, &mut doc.channels);
    }
    alternate_spot_inks(file, first.saturating_sub(cc), skip, &mut doc.channels);
    if let Some(r) = file.resource(crate::channel_map::QUICK_MASK_INFO)
        && r.data.len() >= 2
        && let Some(k) = usize::from(u16::from_be_bytes([r.data[0], r.data[1]])).checked_sub(first)
        && k < doc.channels.len()
    {
        doc.quick_mask = Some(doc.channels.remove(k));
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "psd_clipping_path_name_tests.rs"]
mod clipping_path_name_tests;

#[cfg(test)]
#[path = "psd_import_embedded_smart_source_tests.rs"]
mod embedded_smart_source_tests;

#[cfg(test)]
#[path = "psd_import_library_link_tests.rs"]
mod library_link_tests;
