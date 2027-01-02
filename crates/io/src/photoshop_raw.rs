//! Photoshop Raw (`*.RAW`, File › Open As): any file read as nothing but pixel bytes, laid out
//! as the Raw Options dialog describes them. Nothing in the file says how wide it is or how many
//! channels it holds, so the reader never sniffs: the caller passes a [`RawLayout`].
//!
//! Measured at 8 bits (#14051, #29358):
//! - 1 channel: Grayscale, locked Background.
//! - 2 channels: Multichannel (`Alpha 1`, `Alpha 2`, empty locked Background), or with
//!   `transparency` on, Grayscale with a normal `Layer 0` whose alpha is channel 2.
//! - 3 channels: RGB, locked Background, or with `transparency` on, Multichannel (`Alpha 1` to
//!   `Alpha 3`, empty locked Background, no transparency).
//! - 4 channels: CMYK (ink = `255 - byte`), locked Background, or with `transparency` on, RGB with
//!   a normal `Layer 0` whose alpha is channel 4.
//! - 16 channels (`transparency` off): RGB, locked Background, plus 13 alpha channels (`Alpha 1`
//!   to `Alpha 13`).
//!
//! Layouts whose result was not measured (5..=15 or > 16 channels, 1 or 16 channels with
//! transparency, 16 or 32 bits) and sizes that don't match the file are refused with an error rather than
//! guessed at.

use photocraft_codecs::{ChannelLayout, Image};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{AlphaChannel, Document, Layer};
use photocraft_geom::{Rect, Size};
use photocraft_raster::Surface;

use crate::{ImportResult, IoError};

/// The longest side Photoshop opens (a Large Document Format's limit): a wider or taller layout
/// is refused before anything is read.
pub const MAX_SIDE: u32 = 300_000;

/// The most channels Photoshop's Raw Options accepts.
pub const MAX_CHANNELS: u32 = 56;

/// How the bytes of a 16- or 32-bit sample are ordered: Raw Options' Mac (most significant byte
/// first) or IBM PC (least significant first). It means nothing at 8 bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ByteOrder {
    /// Big-endian.
    #[default]
    Mac,
    /// Little-endian.
    IbmPc,
}

/// How a Photoshop Raw file's bytes make pixels: the fields of the Raw Options dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawLayout {
    /// Pixels per row.
    pub width: u32,
    /// Rows.
    pub height: u32,
    /// Channels per pixel (Raw Options' Count).
    pub channels: u32,
    /// Bits per sample: 8, 16 or 32.
    pub depth: u32,
    /// Byte order of 16- and 32-bit samples.
    pub byte_order: ByteOrder,
    /// Each pixel's channels next to each other, rather than one whole plane per channel.
    pub interleaved: bool,
    /// Whether the last channel is the image's transparency (Raw Options' Last Channel is Transparency).
    pub transparency: bool,
    /// Bytes skipped at the start of the file before the first pixel.
    pub header: u64,
}

/// The document shape a measured 8-bit [`RawLayout`] produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RawKind {
    Grayscale,
    GrayscaleAlpha,
    Rgb,
    RgbAlpha,
    Cmyk,
    Multichannel,
    RgbWithAlphas,
}

impl RawLayout {
    /// Raw Options' starting values for a file of `len` bytes: one channel at 8 bits (Interleaved
    /// and Last Channel is Transparency off while Count is 1), no header, and a square
    /// [`guess_size`] when the bytes make one (16 bytes: 4 × 4, as measured). Any other size
    /// starts at 0 × 0 for the user to type: what the reference application guesses for it has not
    /// been measured.
    pub fn defaults_for(len: u64) -> Self {
        let (width, height) = guess_size(len).unwrap_or((0, 0));
        RawLayout { width, height, channels: 1, depth: 8, byte_order: ByteOrder::default(), interleaved: false, transparency: false, header: 0 }
    }

    /// The bytes the pixels take after the header, `None` if that overflows `u64`.
    pub fn pixel_bytes(&self) -> Option<u64> {
        u64::from(self.width).checked_mul(u64::from(self.height))?.checked_mul(u64::from(self.channels))?.checked_mul(u64::from(self.depth / 8))
    }

    /// Which measured document shape this layout opens as, or [`IoError::Unsupported`] for an
    /// unmeasured combination.
    fn kind(&self) -> Result<RawKind, IoError> {
        if self.depth != 8 {
            return Err(IoError::Unsupported(format!(
                "only 8-bit Photoshop Raw files can be read so far, not {} channel(s) at {} bits",
                self.channels, self.depth
            )));
        }
        match (self.channels, self.transparency) {
            (1, false) => Ok(RawKind::Grayscale),
            (1, true) => Err(IoError::Unsupported("Last Channel is Transparency needs at least 2 channels".into())),
            (2, false) => Ok(RawKind::Multichannel),
            (2, true) => Ok(RawKind::GrayscaleAlpha),
            (3, false) => Ok(RawKind::Rgb),
            (3, true) => Ok(RawKind::Multichannel),
            (4, false) => Ok(RawKind::Cmyk),
            (4, true) => Ok(RawKind::RgbAlpha),
            (16, false) => Ok(RawKind::RgbWithAlphas),
            (16, true) => Err(IoError::Unsupported("16 channels with Last Channel is Transparency cannot be read so far".into())),
            (c, _) => Err(IoError::Unsupported(format!("only 1, 2, 3, 4 or 16 channels at 8 bits can be read so far, not {c} channel(s)"))),
        }
    }

    /// Whether the reader opens this combination of depth, channel count and transparency at all,
    /// whatever the size: the refusal [`RawLayout::check`] gives for an unmeasured one.
    pub fn supported(&self) -> Result<(), IoError> {
        self.kind().map(|_| ())
    }

    /// Whether this layout can be read from a file of `len` bytes, with the reason when it can't:
    /// a side of 0 or over [`MAX_SIDE`], a channel count of 0 or over [`MAX_CHANNELS`], a depth
    /// other than 8, 16 or 32, a header longer than the file, or pixels that don't take exactly
    /// the bytes after the header. Layouts the reader doesn't open yet are refused as well.
    pub fn check(&self, len: u64) -> Result<(), IoError> {
        let bad = |msg: String| Err(IoError::Read(msg));
        if !(1..=MAX_SIDE).contains(&self.width) || !(1..=MAX_SIDE).contains(&self.height) {
            return bad(format!("width and height must be 1 to {MAX_SIDE} pixels, not {} × {}", self.width, self.height));
        }
        if !(1..=MAX_CHANNELS).contains(&self.channels) {
            return bad(format!("the channel count must be 1 to {MAX_CHANNELS}, not {}", self.channels));
        }
        if !matches!(self.depth, 8 | 16 | 32) {
            return bad(format!("the depth must be 8, 16 or 32 bits, not {}", self.depth));
        }
        if self.header > len {
            return bad(format!("the {}-byte header is longer than the file ({len} bytes)", self.header));
        }
        let available = len - self.header;
        let needed = self.pixel_bytes().filter(|n| *n == available);
        if needed.is_none() {
            let needed = self.pixel_bytes().map_or_else(|| "more than 2^64".to_string(), |n| n.to_string());
            return bad(format!(
                "{} × {} pixels of {} channel(s) at {} bits take {needed} bytes, but the file has {available} after its {}-byte header",
                self.width, self.height, self.channels, self.depth, self.header
            ));
        }
        self.kind()?;
        Ok(())
    }
}

/// The square a file of `len` pixel bytes makes, when it makes one within [`MAX_SIDE`]
/// (16 bytes: 4 × 4). `None` for 0 bytes and for any length that isn't a perfect square.
pub fn guess_size(len: u64) -> Option<(u32, u32)> {
    let side = len.isqrt();
    let side32 = u32::try_from(side).ok().filter(|s| (1..=MAX_SIDE).contains(s))?;
    (side * side == len).then_some((side32, side32))
}

/// Packs the leading `out_ch` channels of `pixels` (`n_px * in_ch` bytes, interleaved or planar)
/// into an interleaved buffer, optionally inverting each byte (`255 - byte`, for CMYK ink).
fn pack_interleaved(pixels: &[u8], n_px: usize, in_ch: usize, out_ch: usize, interleaved: bool, invert: bool) -> Result<Vec<u8>, IoError> {
    let mut owned = crate::flat::try_buffer(n_px, out_ch)?;
    let already_interleaved = in_ch == 1 || interleaved;
    if already_interleaved && in_ch == out_ch && !invert {
        owned.extend_from_slice(pixels);
    } else if already_interleaved && in_ch == out_ch && invert {
        owned.extend(pixels.iter().map(|&b| 255 - b));
    } else if already_interleaved {
        for px in pixels.chunks_exact(in_ch) {
            for &b in &px[..out_ch] {
                owned.push(if invert { 255 - b } else { b });
            }
        }
    } else {
        for i in 0..n_px {
            for c in 0..out_ch {
                let b = pixels[c * n_px + i];
                owned.push(if invert { 255 - b } else { b });
            }
        }
    }
    Ok(owned)
}

/// Builds an 8-bit grayscale surface holding channel `channel` (0-based) of `pixels`, written
/// one tile row at a time so large images allocate only a bounded strip.
fn plane_surface(width: u32, height: u32, pixels: &[u8], channels: usize, channel: usize, interleaved: bool) -> Result<Surface, IoError> {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    let (w, h) = (width as usize, height as usize);
    let n_px = w.checked_mul(h).ok_or_else(|| IoError::Read("image dimensions overflow".into()))?;
    let cw = i32::try_from(width).map_err(|_| IoError::Unsupported("image too large".into()))?;
    let tile = photocraft_geom::TILE_SIZE as usize;
    for y in (0..h).step_by(tile) {
        let bottom = (y + tile).min(h);
        let rows = bottom - y;
        let len = w.checked_mul(rows).ok_or_else(|| IoError::Read("image dimensions overflow".into()))?;
        let mut strip = crate::flat::try_buffer(len, 1)?;
        let start_px = y * w;
        if interleaved {
            for i in start_px..start_px + len {
                strip.push(pixels[i * channels + channel]);
            }
        } else {
            let plane_start = channel * n_px + start_px;
            strip.extend_from_slice(&pixels[plane_start..plane_start + len]);
        }
        let rect = Rect::new(0, y as i32, cw, bottom as i32);
        surface.try_write_interleaved(rect, &strip).map_err(|e| crate::flat::alloc_error(e, width, height))?;
    }
    surface.prune();
    Ok(surface)
}

/// The document a Photoshop Raw file named `name` makes, read as `layout` says (see
/// [`RawLayout::check`] for what is refused). The source is import-only: there is no Photoshop
/// Raw writer, so Save never writes the document back over the file it came from. As for every
/// other open, a scratch-disk failure while the tiles are built is an error, not a document.
pub fn import(name: &str, bytes: &[u8], layout: &RawLayout) -> Result<ImportResult, IoError> {
    import_with_memory(name, bytes, layout, crate::memory::available())
}

/// [`import`], with the memory the machine can still use given (see [`crate::memory::available`]):
/// `None` when it isn't known. The channel planes built beside the file's bytes are checked
/// against it before they exist, as a flat image's tiles are.
fn import_with_memory(name: &str, bytes: &[u8], layout: &RawLayout, available: Option<u64>) -> Result<ImportResult, IoError> {
    let scratch_generation = photocraft_raster::spill::read_error_generation();
    layout.check(bytes.len() as u64)?;
    let kind = layout.kind()?;
    // `check` proved the header fits and the rest is exactly the pixels.
    let pixels = &bytes[layout.header as usize..];
    let n_px = (layout.width as usize).checked_mul(layout.height as usize).ok_or_else(|| IoError::Read("image dimensions overflow".into()))?;
    let in_ch = layout.channels as usize;

    let mut r = match kind {
        RawKind::Grayscale | RawKind::GrayscaleAlpha | RawKind::Rgb | RawKind::RgbAlpha | RawKind::Cmyk | RawKind::RgbWithAlphas => {
            let (ch_layout, out_ch, invert) = match kind {
                RawKind::Grayscale => (ChannelLayout::Gray, 1, false),
                RawKind::GrayscaleAlpha => (ChannelLayout::GrayA, 2, false),
                RawKind::Rgb | RawKind::RgbWithAlphas => (ChannelLayout::Rgb, 3, false),
                RawKind::RgbAlpha => (ChannelLayout::Rgba, 4, false),
                RawKind::Cmyk => (ChannelLayout::Cmyk, 4, true),
                RawKind::Multichannel => return Err(IoError::Unsupported("unexpected multichannel layout".into())),
            };
            if kind == RawKind::RgbWithAlphas {
                // `image_to_document` checks the RGB layer alone, before the alpha planes exist. The planes
                // are built while the packed copy and the layer's tiles are still live, so all three are
                // checked together, against the memory free before any of them is allocated.
                let packed = (n_px as u64).saturating_mul(out_ch as u64);
                let beside = packed.saturating_add(crate::flat::layer_tile_bytes_u8(layout.width, layout.height, ch_layout));
                crate::flat::check_planes_fit(layout.width, layout.height, (in_ch - 3) as u64, beside, available)?;
            }
            let owned = pack_interleaved(pixels, n_px, in_ch, out_ch, layout.interleaved, invert)?;
            let img = Image::from_u8(layout.width, layout.height, ch_layout, owned)?;
            let mut r = crate::flat::image_to_document(name, &img)?;
            if kind == RawKind::RgbWithAlphas {
                for c in 3..in_ch {
                    let surface = plane_surface(layout.width, layout.height, pixels, in_ch, c, layout.interleaved)?;
                    r.document.channels.push(AlphaChannel::new(format!("Alpha {}", c - 2), surface));
                }
            }
            r
        }
        RawKind::Multichannel => {
            crate::flat::check_planes_fit(layout.width, layout.height, in_ch as u64, 0, available)?;
            let mut doc = Document::new(name, Size::new(layout.width, layout.height), ColorMode::Multichannel, SampleType::U8);
            let mut background = Layer::raster("Background", doc.pixel_format());
            background.locks.transparency = true;
            background.locks.position = true;
            doc.layers.push(background);
            for c in 0..in_ch {
                let surface = plane_surface(layout.width, layout.height, pixels, in_ch, c, layout.interleaved)?;
                doc.channels.push(AlphaChannel::new(format!("Alpha {}", c + 1), surface));
            }
            ImportResult { document: doc, warnings: Vec::new(), source_read_only: true, preview_only: false }
        }
    };

    photocraft_raster::spill::check_since(scratch_generation).map_err(IoError::Unsupported)?;
    r.document.scratch_health().map_err(IoError::Unsupported)?;
    r.source_read_only = true;
    Ok(r)
}

#[cfg(test)]
#[path = "photoshop_raw_channels_tests.rs"]
mod channels_tests;
