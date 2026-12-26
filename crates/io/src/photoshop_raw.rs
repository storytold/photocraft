//! Photoshop Raw (`*.RAW`, File › Open As): any file read as nothing but pixel bytes, laid out
//! as the Raw Options dialog describes them. Nothing in the file says how wide it is or how many
//! channels it holds, so the reader never sniffs: the caller passes a [`RawLayout`].
//!
//! Measured so far (#14051): one channel at 8 bits opens as a Grayscale 8-bit document with one
//! Background layer, each byte after the header one pixel's gray value, row by row. Layouts whose
//! result was not measured (several channels, 16 or 32 bits) and sizes that don't match the file
//! are refused with an error rather than guessed at.

use photocraft_codecs::{ChannelLayout, Image};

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
    /// Bytes skipped at the start of the file before the first pixel.
    pub header: u64,
}

impl RawLayout {
    /// Raw Options' starting values for a file of `len` bytes: one interleaved channel at 8 bits,
    /// no header, and a square [`guess_size`] when the bytes make one (16 bytes: 4 × 4, as
    /// measured). Any other size starts at 0 × 0 for the user to type: what the reference
    /// application guesses for it has not been measured.
    pub fn defaults_for(len: u64) -> Self {
        let (width, height) = guess_size(len).unwrap_or((0, 0));
        RawLayout { width, height, channels: 1, depth: 8, byte_order: ByteOrder::default(), interleaved: true, header: 0 }
    }

    /// The bytes the pixels take after the header, `None` if that overflows `u64`.
    pub fn pixel_bytes(&self) -> Option<u64> {
        u64::from(self.width).checked_mul(u64::from(self.height))?.checked_mul(u64::from(self.channels))?.checked_mul(u64::from(self.depth / 8))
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
        if self.channels != 1 || self.depth != 8 {
            let msg = format!("only 1 channel at 8 bits can be read so far, not {} channel(s) at {} bits", self.channels, self.depth);
            return Err(IoError::Unsupported(msg));
        }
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

/// What Raw Options' Guess fills in ([`guess`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawGuess {
    /// Width and Height were blank: the size the bytes make, width first.
    Size(u32, u32),
    /// Width was given and Height blank: the rows the bytes make.
    Height(u32),
    /// Both sides were given and the pixels take fewer bytes than the file has: the bytes left over, as the header.
    Header(u64),
}

/// What Raw Options' Guess (#29364) works out for a file of `len` bytes from the fields as they stand in `layout`, a
/// width or height of 0 standing for a blank field. Measured, all with a header of 0:
/// - both sides blank: the size the pixels make (16 bytes at one channel, 8 bits: 4 × 4; at 16 bits: 4 × 2; 17
///   bytes: none). A square comes first ([`guess_size`]), else the two factors nearest to a square, wider than tall,
///   when the width is at most twice the height. That limit is ours: 4 × 2 was measured, 17 × 1 was not proposed;
/// - Width given, Height blank: the rows the bytes make (16 bytes, width 2, 8 bits: 8; width 8, 16 bits: 1);
/// - both given: the bytes the pixels leave over, as the header (16 bytes, 2 × 4: 8); pixels that take more bytes
///   than the file has change nothing.
///
/// `None` (nothing changes) for those, for a layout that fits the file exactly, and for every case not measured: a
/// header above 0, Height given with Width blank, and a blank side the bytes don't fill in whole rows. A count,
/// depth or side outside what Raw Options takes is `None` as well.
pub fn guess(len: u64, layout: &RawLayout) -> Option<RawGuess> {
    /// The two factors of `pixels` nearest to a square, wider than tall, when the width is at most twice the height and
    /// within [`MAX_SIDE`]. The search stops where the height would fall below half the width, so it takes at most about
    /// 0.3 × √`pixels` steps, and none past [`MAX_SIDE`]².
    fn near_square(pixels: u64) -> Option<(u32, u32)> {
        let limit = u64::from(MAX_SIDE);
        if pixels == 0 || pixels > limit * limit {
            return None;
        }
        let mut height = pixels.isqrt();
        // width = pixels / height is at most 2 × height while 2 × height² >= pixels.
        while height > 0 && height.saturating_mul(height).saturating_mul(2) >= pixels {
            if pixels.is_multiple_of(height) {
                // The nearest pair: any smaller height makes a wider, so also too wide, image.
                let width = u32::try_from(pixels / height).ok().filter(|w| *w <= MAX_SIDE)?;
                return Some((width, u32::try_from(height).ok()?));
            }
            height -= 1;
        }
        None
    }

    let RawLayout { width, height, channels, depth, header, .. } = *layout;
    if header != 0 || width > MAX_SIDE || height > MAX_SIDE || !(1..=MAX_CHANNELS).contains(&channels) || !matches!(depth, 8 | 16 | 32) {
        return None;
    }
    // At most 56 channels of 4 bytes: never 0, never an overflow.
    let pixel = u64::from(channels) * u64::from(depth / 8);
    match (width, height) {
        (0, 0) => {
            if !len.is_multiple_of(pixel) {
                return None;
            }
            let pixels = len / pixel;
            guess_size(pixels).or_else(|| near_square(pixels)).map(|(w, h)| RawGuess::Size(w, h))
        }
        (0, _) => None,
        (width, 0) => {
            let row = u64::from(width) * pixel;
            if !len.is_multiple_of(row) {
                return None;
            }
            u32::try_from(len / row).ok().filter(|rows| (1..=MAX_SIDE).contains(rows)).map(RawGuess::Height)
        }
        _ => {
            let left = len.checked_sub(layout.pixel_bytes()?)?;
            (left > 0).then_some(RawGuess::Header(left))
        }
    }
}

/// The document a Photoshop Raw file named `name` makes, read as `layout` says (see
/// [`RawLayout::check`] for what is refused). The source is import-only: there is no Photoshop
/// Raw writer, so Save never writes the document back over the file it came from. As for every
/// other open, a scratch-disk failure while the tiles are built is an error, not a document.
pub fn import(name: &str, bytes: &[u8], layout: &RawLayout) -> Result<ImportResult, IoError> {
    let scratch_generation = photocraft_raster::spill::read_error_generation();
    layout.check(bytes.len() as u64)?;
    // `check` proved the header fits and the rest is exactly the pixels.
    let pixels = &bytes[layout.header as usize..];
    // The copy is as large as the file: a machine without that much memory gets an error, not an abort.
    let mut owned = crate::flat::try_buffer(pixels.len(), 1)?;
    owned.extend_from_slice(pixels);
    let img = Image::from_u8(layout.width, layout.height, ChannelLayout::Gray, owned)?;
    let mut r = crate::flat::image_to_document(name, &img)?;
    photocraft_raster::spill::check_since(scratch_generation).map_err(IoError::Unsupported)?;
    r.document.scratch_health().map_err(IoError::Unsupported)?;
    r.source_read_only = true;
    Ok(r)
}
