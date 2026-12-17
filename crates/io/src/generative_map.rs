//! A generative layer's prompt and variations in a PSD (#17243): PhotoCraft's own additional
//! layer information block `pcGn`, on the pixel layer that shows the selected variation. A reader
//! that doesn't know the block opens the layer as those pixels.
//!
//! Layout, big-endian: version (u32, 1), the selected variation (u32), the prompt (u32 length,
//! UTF-8), the number of variations (u32), the layer's format as its colour mode (u32, the PSD
//! mode number), bits per sample (u32) and bytes per pixel (u32), then per
//! variation its bounds in document pixels (x0, y0, x1, y1 as i32), its default pixel (u32
//! length, one f32 per channel: what it shows outside its bounds) and its pixels over its bounds
//! (u32 length, zlib-compressed interleaved samples, each sample big-endian). Padded to 4 bytes.

use std::io::{Read, Write};

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::Generative;
use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Interrupt, Surface};

/// The block's key.
pub(crate) const PSD_KEY: [u8; 4] = *b"pcGn";

const VERSION: u32 = 1;

/// Most variations a block may hold: a damaged count can't ask for more, and the writer refuses
/// more, so every block it writes reads back.
const MAX_VARIATIONS: usize = 1024;

/// Widest and tallest a variation may be: what a PSB layer may be. The writer refuses a larger
/// one, so every block it writes reads back, whichever variation is selected.
const MAX_SIDE: u32 = craft_psd::header::MAX_DIMENSION;

/// Most bytes a block may take. Its length, and the length of the layer record's extra data that
/// holds it, are 32-bit in PSD and PSB alike, and a longer one fails the whole save; 16 MiB are
/// left for the record's mask, name and other blocks.
const MAX_BLOCK_BYTES: u64 = u32::MAX as u64 - (16 << 20);

/// Most bytes per pixel a block may name (five channels of 32-bit samples need 20).
const MAX_BYTES_PER_PIXEL: usize = 64;

/// Why a `pcGn` block gave no generative data.
pub(crate) enum ReadError {
    /// A later version of the block, which this PhotoCraft can't read: it stays in the layer's
    /// blocks as it is, so saving the file keeps it.
    Newer(u32),
    /// The block is damaged, or was saved for a layer in another colour mode or bit depth.
    Malformed(String),
    /// A variation's pixels could not be stored: out of memory, or the scratch disk failed.
    Memory(AllocationError),
    /// The open was cancelled between variations; the caller discards the document.
    Cancelled,
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Newer(version) => write!(f, "version {version} is newer than this PhotoCraft reads"),
            ReadError::Malformed(why) => f.write_str(why),
            ReadError::Memory(e) => write!(f, "{e}"),
            ReadError::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl From<String> for ReadError {
    fn from(why: String) -> Self {
        ReadError::Malformed(why)
    }
}

/// Why [`write`] gave no block.
pub(crate) enum WriteError {
    /// The reader could not take the layer back, or a variation could not be encoded: the save
    /// says its variations were not kept.
    Refused(String),
    /// The save was cancelled between variations; the caller discards the file.
    Cancelled,
}

impl From<String> for WriteError {
    fn from(why: String) -> Self {
        WriteError::Refused(why)
    }
}

/// The `pcGn` block of a generative layer whose pixels are saved in `format` (the file's layer
/// format); variations in another format are converted to it. A generative layer the reader
/// could not take back (too many variations, one past the PSD size limit, a default pixel that
/// is not a finite colour) is an error, so the save can say its variations were not kept, as is a
/// block that doesn't fit in memory or past [`MAX_BLOCK_BYTES`]. `ctl` is checked between
/// variations.
pub(crate) fn write(g: &Generative, format: PixelFormat, ctl: &Interrupt) -> Result<Vec<u8>, WriteError> {
    write_within(g, format, ctl, MAX_BLOCK_BYTES)
}

/// [`write`], for a block of at most `max_bytes` once padded.
fn write_within(g: &Generative, format: PixelFormat, ctl: &Interrupt, max_bytes: u64) -> Result<Vec<u8>, WriteError> {
    let count = g.variations.len();
    if count == 0 || count > MAX_VARIATIONS {
        return Err(format!("it has {count} variations, and a PSD keeps 1 to {MAX_VARIATIONS}").into());
    }
    if g.selected >= count {
        return Err(format!("it shows variation {} of {count}", g.selected + 1).into());
    }
    // Room for the whole block, reserved before any variation is interleaved: each variation's
    // pixels are compressed straight into it, so the block is neither copied nor regrown while a
    // variation's samples are held, and a block that doesn't fit is refused instead of aborting.
    let room = usize::try_from(block_bytes(g, format)).map_err(|_| "it is too large for a PSD block".to_string())?;
    let mut out = Vec::new();
    out.try_reserve_exact(room).map_err(|_| format!("its block of {room} bytes doesn't fit in memory"))?;
    put_u32(&mut out, VERSION);
    put_u32(&mut out, u32_of(g.selected)?);
    put_bytes(&mut out, g.prompt.as_bytes())?;
    put_u32(&mut out, u32_of(count)?);
    put_u32(&mut out, mode_code(format.mode));
    put_u32(&mut out, sample_bits(format.sample));
    put_u32(&mut out, u32_of(format.bytes_per_pixel())?);
    for v in &g.variations {
        if ctl.cancelled() {
            return Err(WriteError::Cancelled);
        }
        let converted;
        let v = if v.format() == format {
            v
        } else {
            converted = v.try_convert(format).map_err(|e| e.to_string())?;
            &converted
        };
        let r = v.content_bounds();
        if r.width() > MAX_SIDE || r.height() > MAX_SIDE {
            return Err(format!("a variation spans {}×{} px, past the PSD limit of {MAX_SIDE} px", r.width(), r.height()).into());
        }
        // The reader takes only a finite default back ([`default_pixel`]).
        let default = v.default_pixel();
        if !default.iter().all(|c| c.is_finite()) {
            return Err("a variation's default pixel is not a finite colour".to_string().into());
        }
        for n in [r.x0, r.y0, r.x1, r.y1] {
            out.extend_from_slice(&n.to_be_bytes());
        }
        let default: Vec<u8> = default.iter().flat_map(|c| c.to_be_bytes()).collect();
        put_bytes(&mut out, &default)?;
        let mut samples = if r.is_empty() { Vec::new() } else { v.try_to_interleaved(r).map_err(|e| e.to_string())? };
        swap_samples(&mut samples, format);
        // Already reserved, unless converting moved the variation's bounds.
        let packed = usize::try_from(packed_bytes(samples.len() as u64)).map_err(|_| "a variation is too large for a PSD block".to_string())?;
        out.try_reserve(packed.saturating_add(8)).map_err(|_| format!("a variation's {packed} packed bytes don't fit in memory"))?;
        let at = out.len();
        put_u32(&mut out, 0);
        let mut z = flate2::write::ZlibEncoder::new(&mut out, flate2::Compression::default());
        z.write_all(&samples).map_err(|e| e.to_string())?;
        z.finish().map_err(|e| e.to_string())?;
        drop(samples);
        let len = u32_of(out.len() - at - 4)?.to_be_bytes();
        if let Some(slot) = out.get_mut(at..at + 4) {
            slot.copy_from_slice(&len);
        }
        // Checked as it grows, so no more variations are compressed into a block that is refused.
        if out.len().next_multiple_of(4) as u64 > max_bytes {
            return Err(format!("its variations take more than the {max_bytes} bytes a PSD layer block may").into());
        }
    }
    // Photoshop pads layer-level blocks to a multiple of 4 inside the length.
    out.resize(out.len().next_multiple_of(4), 0);
    Ok(out)
}

/// The most bytes [`write`] gives `g`'s block when its pixels are saved in `format`: what it
/// reserves, and what the save's memory estimate charges ([`crate::export_estimate`]).
/// Saturates; never panics.
pub(crate) fn block_bytes(g: &Generative, format: PixelFormat) -> u64 {
    let bpp = format.bytes_per_pixel() as u64;
    let fixed = 7 * 4 + g.prompt.len() as u64;
    // Bounds, the default pixel and its length, the pixels' length.
    let per_variation = 16 + 4 + 4 * format.channels() as u64 + 4;
    g.variations
        .iter()
        .map(|v| {
            let r = v.content_bounds();
            per_variation.saturating_add(packed_bytes(u64::from(r.width()).saturating_mul(u64::from(r.height())).saturating_mul(bpp)))
        })
        .fold(fixed, u64::saturating_add)
        .saturating_add(3)
}

/// The most bytes zlib gives `raw` bytes: past what compresses, deflate stores them in blocks
/// of at most 64 KiB with a 5-byte header each, plus its own header and checksum.
fn packed_bytes(raw: u64) -> u64 {
    raw.saturating_add(raw / 1024).saturating_add(64)
}

/// The PSD mode number of a colour mode, which names a block's format.
fn mode_code(mode: ColorMode) -> u32 {
    match mode {
        ColorMode::Bitmap => 0,
        ColorMode::Grayscale => 1,
        ColorMode::Indexed => 2,
        ColorMode::Rgb => 3,
        ColorMode::Cmyk => 4,
        ColorMode::Multichannel => 7,
        ColorMode::Duotone => 8,
        ColorMode::Lab => 9,
    }
}

fn sample_bits(sample: SampleType) -> u32 {
    match sample {
        SampleType::U8 => 8,
        SampleType::U16 => 16,
        SampleType::F32 => 32,
    }
}

/// A block read up to its compressed pixels, which are not inflated: what the import budget
/// charges ([`crate::psd_budget`]) and what [`read`] decodes.
pub(crate) struct Layout<'a> {
    selected: usize,
    prompt: String,
    /// The colour mode and bits per sample of every variation ([`mode_code`], [`sample_bits`]).
    mode: u32,
    bits: u32,
    /// Bytes per pixel of every variation.
    pub(crate) bytes_per_pixel: usize,
    pub(crate) variations: Vec<Packed<'a>>,
}

/// One variation of a [`Layout`].
pub(crate) struct Packed<'a> {
    /// Where its pixels are, in document pixels; at most [`MAX_SIDE`] wide and tall.
    pub(crate) bounds: Rect,
    default: &'a [u8],
    pixels: &'a [u8],
}

impl Packed<'_> {
    /// The bytes its pixels take once inflated, at `bytes_per_pixel`. The bounds and the bytes
    /// per pixel a [`Layout`] admits keep this far below `u64::MAX`.
    pub(crate) fn inflated_bytes(&self, bytes_per_pixel: usize) -> u64 {
        u64::from(self.bounds.width()) * u64::from(self.bounds.height()) * bytes_per_pixel as u64
    }
}

/// Reads a block's header and the place of each variation, without inflating any pixels.
pub(crate) fn layout(data: &[u8]) -> Result<Layout<'_>, ReadError> {
    let mut r = Reader { data, at: 0 };
    let version = r.u32()?;
    if version != VERSION {
        return Err(ReadError::Newer(version));
    }
    let selected = r.u32()? as usize;
    let prompt = String::from_utf8(r.bytes()?.to_vec()).map_err(|_| "the prompt is not UTF-8".to_string())?;
    let count = r.u32()? as usize;
    if count == 0 || count > MAX_VARIATIONS || selected >= count {
        return Err(ReadError::Malformed(format!("variation {selected} of {count}")));
    }
    let (mode, bits) = (r.u32()?, r.u32()?);
    let bytes_per_pixel = r.u32()? as usize;
    if bytes_per_pixel == 0 || bytes_per_pixel > MAX_BYTES_PER_PIXEL {
        return Err(ReadError::Malformed(format!("{bytes_per_pixel} bytes per pixel")));
    }
    let mut variations = Vec::with_capacity(count);
    for _ in 0..count {
        let bounds = Rect::new(r.i32()?, r.i32()?, r.i32()?, r.i32()?);
        if bounds.width() > MAX_SIDE || bounds.height() > MAX_SIDE {
            return Err(ReadError::Malformed(format!("a variation spans {}×{} px, past the PSD limit", bounds.width(), bounds.height())));
        }
        let default = r.bytes()?;
        let pixels = r.bytes()?;
        variations.push(Packed { bounds, default, pixels });
    }
    Ok(Layout { selected, prompt, mode, bits, bytes_per_pixel, variations })
}

/// Whether a block's variations can be read into a layer in `format`: saved in its colour mode,
/// bit depth and bytes per pixel. [`read`] refuses the others before inflating anything, so the
/// import budget doesn't charge them.
pub(crate) fn fits_format(layout: &Layout<'_>, format: PixelFormat) -> bool {
    layout.mode == mode_code(format.mode) && layout.bits == sample_bits(format.sample) && layout.bytes_per_pixel == format.bytes_per_pixel()
}

/// A generative layer's data from its `pcGn` block, the variations in `format` (the layer's
/// pixels). The import budget has charged every variation's pixels ([`crate::psd_budget`]), so
/// the bounds and the bytes per pixel are all that limit them here. `ctl` is checked between
/// variations.
pub(crate) fn read(data: &[u8], format: PixelFormat, ctl: &Interrupt) -> Result<Generative, ReadError> {
    let layout = layout(data)?;
    if !fits_format(&layout, format) {
        return Err(ReadError::Malformed("its variations were saved in another colour mode or bit depth".into()));
    }
    let mut variations = Vec::with_capacity(layout.variations.len());
    for v in &layout.variations {
        if ctl.cancelled() {
            return Err(ReadError::Cancelled);
        }
        let mut s = Surface::with_default(format, &default_pixel(v.default, format.channels())?);
        if !v.bounds.is_empty() {
            let len = usize::try_from(v.inflated_bytes(layout.bytes_per_pixel))
                .map_err(|_| ReadError::Malformed(format!("a variation of {} × {} px is too large", v.bounds.width(), v.bounds.height())))?;
            // One byte more than the pixels need tells a stream that is too long; it is reserved
            // too, so reading it never grows the buffer outside the fallible reservation.
            let room = len.saturating_add(1);
            let mut samples = Vec::new();
            samples.try_reserve_exact(room).map_err(|_| ReadError::Memory(AllocationError::NotEnoughMemory { bytes: room }))?;
            flate2::read::ZlibDecoder::new(v.pixels)
                .take(len as u64 + 1)
                .read_to_end(&mut samples)
                .map_err(|e| ReadError::Malformed(format!("a variation's pixels could not be inflated ({e})")))?;
            if samples.len() != len {
                return Err(ReadError::Malformed("a variation's pixels don't fill its bounds".into()));
            }
            swap_samples(&mut samples, format);
            s.try_write_interleaved(v.bounds, &samples).map_err(stored)?;
            s.prune();
        }
        variations.push(s);
    }
    Ok(Generative { prompt: layout.prompt, variations, selected: layout.selected })
}

/// A failed write of decoded pixels into a surface: memory, not a damaged block, when the
/// tiles could not be allocated or the scratch disk failed.
fn stored(e: AllocationError) -> ReadError {
    match e {
        AllocationError::NotEnoughMemory { .. } | AllocationError::ScratchRead(_) => ReadError::Memory(e),
        other => ReadError::Malformed(other.to_string()),
    }
}

/// A variation's default pixel: one finite f32 per channel of the layer.
fn default_pixel(bytes: &[u8], channels: usize) -> Result<Vec<f32>, ReadError> {
    let bad = || ReadError::Malformed("a variation's default pixel doesn't fit the layer".into());
    if bytes.len() != channels * 4 {
        return Err(bad());
    }
    let pixel: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|c| f32::from_be_bytes(*c)).collect();
    if pixel.iter().all(|c| c.is_finite()) { Ok(pixel) } else { Err(bad()) }
}

/// Interleaved samples between the surface's (native) byte order and the block's (big-endian).
fn swap_samples(samples: &mut [u8], format: PixelFormat) {
    let size = format.sample.bytes();
    if cfg!(target_endian = "little") && size > 1 {
        samples.chunks_exact_mut(size).for_each(<[u8]>::reverse);
    }
}

fn u32_of(n: usize) -> Result<u32, String> {
    u32::try_from(n).map_err(|_| format!("{n} is too large for a generative layer block"))
}

fn put_u32(out: &mut Vec<u8>, n: u32) {
    out.extend_from_slice(&n.to_be_bytes());
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), String> {
    put_u32(out, u32_of(bytes.len())?);
    out.extend_from_slice(bytes);
    Ok(())
}

fn cut_short() -> String {
    "the block is cut short".into()
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).ok_or_else(cut_short)?;
        let out = self.data.get(self.at..end).ok_or_else(cut_short)?;
        self.at = end;
        Ok(out)
    }

    fn four(&mut self) -> Result<[u8; 4], String> {
        self.take(4)?.try_into().map_err(|_| cut_short())
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(self.four()?))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_be_bytes(self.four()?))
    }

    fn bytes(&mut self) -> Result<&'a [u8], String> {
        let n = self.u32()? as usize;
        self.take(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A block holding one variation with `bounds` and no pixels, in 8-bit RGBA.
    fn block_with(bounds: [i32; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        put_u32(&mut out, VERSION);
        put_u32(&mut out, 0);
        put_bytes(&mut out, b"").unwrap();
        put_u32(&mut out, 1);
        put_u32(&mut out, mode_code(ColorMode::Rgb));
        put_u32(&mut out, 8);
        put_u32(&mut out, 4);
        for n in bounds {
            out.extend_from_slice(&n.to_be_bytes());
        }
        let default: Vec<u8> = [0f32; 4].iter().flat_map(|c| c.to_be_bytes()).collect();
        put_bytes(&mut out, &default).unwrap();
        put_bytes(&mut out, b"").unwrap();
        out
    }

    /// A variation's size is checked before it is multiplied out: 2^31 × 2^31 pixels of four
    /// bytes is 2^64, which overflows `u64`. The block is damaged, not a panic.
    #[test]
    fn a_variation_past_the_size_limit_is_a_damaged_block() {
        let huge = block_with([-(1 << 30), -(1 << 30), 1 << 30, 1 << 30]);
        assert!(matches!(layout(&huge), Err(ReadError::Malformed(_))));
        assert!(matches!(read(&huge, PixelFormat::RGBA8, &Interrupt::NONE), Err(ReadError::Malformed(_))));
        // The same block with a variation that fits gets past the header.
        assert!(layout(&block_with([0, 0, 4, 4])).is_ok());
    }

    /// A later version is told apart from a damaged block, so import can keep it as it is.
    #[test]
    fn a_later_version_is_not_a_damaged_block() {
        let mut later = block_with([0, 0, 4, 4]);
        later[..4].copy_from_slice(&(VERSION + 1).to_be_bytes());
        assert!(matches!(layout(&later), Err(ReadError::Newer(v)) if v == VERSION + 1));
    }

    /// A cancelled open or save stops between variations: it is told apart from a damaged block
    /// and from a layer the reader can't take back, and the variations after it are not decoded
    /// or encoded.
    #[test]
    fn cancelling_stops_between_variations() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let format = PixelFormat::RGBA8;
        let variation = |r: Rect| {
            let mut v = Surface::new(format);
            v.fill_rect(r, &[1.0, 0.0, 0.0, 1.0]);
            v
        };
        let g = Generative::new("a cloud", vec![variation(Rect::new(0, 0, 8, 8)), variation(Rect::new(2, 2, 12, 12)), variation(Rect::new(4, 0, 9, 6))]);
        let block = write(&g, format, &Interrupt::NONE).unwrap_or_else(|_| panic!("the block is written"));
        assert!(read(&block, format, &Interrupt::NONE).is_ok());
        // Cancelled once the first variation is under way: the checks before the others see it.
        let checks = AtomicUsize::new(0);
        let after_first = || checks.fetch_add(1, Ordering::Relaxed) >= 1;
        let ctl = Interrupt::cancel_only(&after_first);
        assert!(matches!(read(&block, format, &ctl), Err(ReadError::Cancelled)));
        assert_eq!(checks.load(Ordering::Relaxed), 2, "no variation after the cancel is read");
        checks.store(0, Ordering::Relaxed);
        assert!(matches!(write(&g, format, &ctl), Err(WriteError::Cancelled)));
        assert_eq!(checks.load(Ordering::Relaxed), 2, "no variation after the cancel is written");
    }

    /// A default pixel the reader would refuse (not a finite colour) is refused when saving, so
    /// the save says the variations were not kept instead of writing a block that drops them
    /// all on opening.
    #[test]
    fn a_default_the_reader_refuses_is_not_written() {
        let format = PixelFormat::RGBA32F;
        let fine = Surface::with_default(format, &[0.2, 0.4, 0.6, 1.0]);
        let block = write(&Generative::new("sky", vec![fine.clone()]), format, &Interrupt::NONE).unwrap_or_else(|_| panic!("a finite default is written"));
        assert!(read(&block, format, &Interrupt::NONE).is_ok());
        let nan = Surface::with_default(format, &[f32::NAN, 0.4, 0.6, 1.0]);
        assert!(matches!(write(&Generative::new("sky", vec![fine, nan]), format, &Interrupt::NONE), Err(WriteError::Refused(_))));
    }

    /// A block too long for its 32-bit length is refused here, so the save warns and keeps the
    /// pixels showing instead of failing as a whole. The limit is lowered to the block's size.
    #[test]
    fn a_block_past_the_length_limit_is_not_written() {
        let format = PixelFormat::RGBA8;
        let mut v = Surface::new(format);
        v.fill_rect(Rect::new(0, 0, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
        let g = Generative::new("red", vec![v.clone(), v]);
        let block = write(&g, format, &Interrupt::NONE).unwrap_or_else(|_| panic!("the block is written"));
        let len = block.len() as u64;
        assert!(write_within(&g, format, &Interrupt::NONE, len).is_ok());
        assert!(matches!(write_within(&g, format, &Interrupt::NONE, len - 1), Err(WriteError::Refused(_))));
    }

    /// A block names its colour mode and bit depth, not only its bytes per pixel: RGB variations
    /// found on a Lab layer of the same size per pixel are not read as Lab colours.
    #[test]
    fn a_block_in_another_colour_mode_is_not_read() {
        let rgb = PixelFormat::RGBA8;
        let lab = PixelFormat { mode: ColorMode::Lab, ..rgb };
        assert_eq!(rgb.bytes_per_pixel(), lab.bytes_per_pixel());
        let mut v = Surface::new(rgb);
        v.fill_rect(Rect::new(0, 0, 4, 4), &[1.0, 0.0, 0.0, 1.0]);
        let block = write(&Generative::new("red", vec![v]), rgb, &Interrupt::NONE).unwrap_or_else(|_| panic!("the block is written"));
        assert!(read(&block, rgb, &Interrupt::NONE).is_ok());
        assert!(matches!(read(&block, lab, &Interrupt::NONE), Err(ReadError::Malformed(_))));
        let layout = layout(&block).unwrap_or_else(|_| panic!("the header reads"));
        assert!(!fits_format(&layout, lab), "the import budget skips it too");
    }

    /// Pixels that don't compress still fit in what the writer reserves and the save's estimate
    /// charges, so the block is never regrown while a variation's samples are held.
    #[test]
    fn a_block_of_noise_fits_its_reservation() {
        let format = PixelFormat::RGBA8;
        let mut seed = 0x9e37_79b9_u32;
        let noise: Vec<u8> = (0..300 * 200 * 4)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed.to_le_bytes()[0]
            })
            .collect();
        let mut v = Surface::new(format);
        v.write_interleaved(Rect::new(-20, 10, 280, 210), &noise);
        let g = Generative::new("static", vec![v.clone(), v]);
        let block = write(&g, format, &Interrupt::NONE).unwrap_or_else(|_| panic!("the block is written"));
        assert!(block.len() as u64 > 2 * 300 * 200 * 3, "the noise did not compress much");
        assert!(block.len() as u64 <= block_bytes(&g, format), "{} > {}", block.len(), block_bytes(&g, format));
    }
}
