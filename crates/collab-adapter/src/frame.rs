//! Bounded, compressed frames for tile deltas.
//!
//! A stroke is kilobytes, not a document (TASK §5): the tile deltas of one operation travel as a
//! compact binary payload compressed with zstd. This module owns only that payload — the wire
//! envelope, message kinds and transport belong to the shared contract (RFC-0020), and
//! `docs/collab/adapters.md` keeps the frame codec here while the shared layer has no encoder.
//!
//! Two bounds protect the relay and every replica:
//!
//! * **Encoded size.** [`DEFAULT_FRAME_LIMIT`] caps one frame. [`encode_batch`] splits a set at
//!   tile boundaries so a wide stroke arrives as several bounded frames; a single tile whose
//!   compressed patch does not fit is refused ([`FrameError::TileTooLarge`]) instead of being
//!   sent unbounded.
//! * **Decoded size.** [`decode`] refuses a frame that declares more than the caller's decoded
//!   limit before decompressing, sets the decoder's window bound to at least the encoder's window
//!   (a zstd frame declares its window regardless of the payload's size) and reads no more
//!   than the declared length. A frame crafted to expand without bound costs at most the limit.
//!
//! The payload is versioned and validated on the way in: the format byte, the default pixel
//! length, the patch's pixel bytes against its index count, every patch index against the tile,
//! strictly increasing indices and a whole-tile image of exactly one tile. A frame that fails any
//! check is refused before it reaches [`crate::delta::apply`], which would otherwise have to
//! repeat the validation after allocating.
//!
//! ## Layout
//!
//! Frame header (uncompressed, checked first): `PCDF`, version byte, the payload's length as
//! `u32` little-endian, then one zstd frame. Payload: `u32` tile count, then per tile a tag
//! (`0` patch, `1` replace), the address (`u64` layer, `u8` part, `i32` tile x/y), the pixel
//! format (`u8` mode, `u8` sample, `bool` alpha), the default pixel (length byte + bytes), and
//! either the patch (`u32` count, delta-encoded `u32` indices, `u32` pixel length + bytes) or the
//! whole tile (`u32` length + bytes).
//!
//! Compression is `ruzstd`'s pure-Rust encoder at its fastest level: the dependency is already in
//! the tree for `.pcraft` tiles, it builds for wasm32 without a C toolchain, and encoder time is on
//! the latency path of a stroke.

use std::io::Read;

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::LayerId;
use photocraft_geom::{TILE_SIZE, TileCoord};

use crate::delta::{TileDelta, TileImage, TilePatch};
use crate::ids::{Part, TileAddr};

/// The bytes every frame starts with.
pub const FRAME_MAGIC: [u8; 4] = *b"PCDF";

/// The payload layout this module writes and reads.
pub const FRAME_VERSION: u8 = 1;

/// The encoded size one frame may reach by default.
///
/// One incompressible RGBA8 tile is 262 144 bytes, so half a mebibyte leaves room for that tile
/// and the codec's overhead while a wide stroke is still split at tile boundaries.
pub const DEFAULT_FRAME_LIMIT: usize = 512 * 1024;

/// The default bound on a frame's decompressed payload.
///
/// A patch frame is sparse pixels, so eight mebibytes is far beyond any single operation; the
/// bound exists to stop a crafted frame from expanding, not to fit a real one.
pub const DEFAULT_DECODED_LIMIT: usize = 8 * 1024 * 1024;

/// The zstd window the fast encoder declares. A decoder must allow at least this much even when
/// the caller's payload bound is smaller: the window is a property of the frame header, not of the
/// bytes it holds, so a strict payload bound would otherwise refuse a valid small frame.
const ENCODER_WINDOW: u64 = 128 * 1024;

const HEADER: usize = 9;
const TAG_PATCH: u8 = 0;
const TAG_REPLACE: u8 = 1;
const PART_PIXELS: u8 = 0;
const PART_MASK: u8 = 1;

/// Why a tile frame was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// The encoded frame is larger than the limit. Nothing was sent.
    TooLarge { encoded: usize, limit: usize },
    /// One tile does not fit a frame on its own; a wider patch cannot be split by this version.
    TileTooLarge { addr: TileAddr, encoded: usize, limit: usize },
    /// The frame declares a payload larger than the caller allows.
    DecodedTooLarge { declared: u64, limit: usize },
    /// The frame ends before its header or one of its fields.
    Truncated,
    /// The frame does not start with [`FRAME_MAGIC`].
    Magic,
    /// The frame was written by a version this build does not read.
    Version(u8),
    /// The payload is structurally wrong; the string names the field.
    Malformed(&'static str),
    /// The zstd frame could not be decoded.
    Compression(String),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::TooLarge { encoded, limit } => write!(f, "tile frame is {encoded} bytes, over the {limit}-byte limit"),
            FrameError::TileTooLarge { addr, encoded, limit } => {
                write!(f, "tile {}x{} of layer {} is {encoded} bytes on its own, over the {limit}-byte limit", addr.coord.tx, addr.coord.ty, addr.layer.0)
            }
            FrameError::DecodedTooLarge { declared, limit } => write!(f, "tile frame declares {declared} bytes, over the {limit}-byte decoded limit"),
            FrameError::Truncated => write!(f, "tile frame ends early"),
            FrameError::Magic => write!(f, "not a tile frame"),
            FrameError::Version(version) => write!(f, "tile frame version {version} is not supported"),
            FrameError::Malformed(field) => write!(f, "tile frame is malformed: {field}"),
            FrameError::Compression(error) => write!(f, "tile frame does not decompress: {error}"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Encode `tiles` as one frame, refusing it when the encoded size exceeds `limit`.
///
/// The payload is built before compression, so a refusal never depends on encoder behaviour: a
/// set whose compressed form is over the limit is [`FrameError::TooLarge`] whatever the bytes are.
pub fn encode(tiles: &[TileDelta], limit: usize) -> Result<Vec<u8>, FrameError> {
    let frame = compress(tiles)?;
    if frame.len() > limit {
        return Err(FrameError::TooLarge { encoded: frame.len(), limit });
    }
    Ok(frame)
}

/// Encode `tiles` as one frame with [`DEFAULT_FRAME_LIMIT`].
pub fn encode_default(tiles: &[TileDelta]) -> Result<Vec<u8>, FrameError> {
    encode(tiles, DEFAULT_FRAME_LIMIT)
}

/// Encode `tiles` as frames that each fit `limit`, splitting at tile boundaries.
///
/// An empty set has no frames. A tile that does not fit a frame of its own is
/// [`FrameError::TileTooLarge`] and no frame is returned: a partial set would apply a stroke
/// twice when the caller retries the tiles that did fit.
pub fn encode_batch(tiles: &[TileDelta], limit: usize) -> Result<Vec<Vec<u8>>, FrameError> {
    let mut frames = Vec::new();
    if !tiles.is_empty() {
        pack(tiles, limit, &mut frames)?;
    }
    Ok(frames)
}

fn pack(tiles: &[TileDelta], limit: usize, out: &mut Vec<Vec<u8>>) -> Result<(), FrameError> {
    let frame = compress(tiles)?;
    if frame.len() <= limit {
        out.push(frame);
        return Ok(());
    }
    // A group of tiles is over the limit: halve it. A single tile that still does not fit cannot
    // be split by this version, and sending it would be the unbounded frame the limit prevents.
    if let [tile] = tiles {
        return Err(FrameError::TileTooLarge { addr: tile.addr(), encoded: frame.len(), limit });
    }
    let middle = tiles.len() / 2;
    pack(&tiles[..middle], limit, out)?;
    pack(&tiles[middle..], limit, out)
}

/// Decode one frame, refusing a payload larger than `decoded_limit` bytes.
pub fn decode(frame: &[u8], decoded_limit: usize) -> Result<Vec<TileDelta>, FrameError> {
    if frame.len() < HEADER {
        return Err(FrameError::Truncated);
    }
    if !frame.starts_with(&FRAME_MAGIC) {
        return Err(FrameError::Magic);
    }
    if frame[4] != FRAME_VERSION {
        return Err(FrameError::Version(frame[4]));
    }
    let declared = u32::from_le_bytes([frame[5], frame[6], frame[7], frame[8]]);
    if declared as usize > decoded_limit {
        return Err(FrameError::DecodedTooLarge { declared: u64::from(declared), limit: decoded_limit });
    }
    let payload = decompress(&frame[HEADER..], declared as usize, decoded_limit)?;
    read_payload(&payload)
}

/// Decode one frame with [`DEFAULT_DECODED_LIMIT`].
pub fn decode_default(frame: &[u8]) -> Result<Vec<TileDelta>, FrameError> {
    decode(frame, DEFAULT_DECODED_LIMIT)
}

/// Decode every frame of a batch and concatenate the tiles, in order.
pub fn decode_batch(frames: &[Vec<u8>], decoded_limit: usize) -> Result<Vec<TileDelta>, FrameError> {
    let mut tiles = Vec::new();
    for frame in frames {
        tiles.extend(decode(frame, decoded_limit)?);
    }
    Ok(tiles)
}

fn compress(tiles: &[TileDelta]) -> Result<Vec<u8>, FrameError> {
    let payload = write_payload(tiles)?;
    let declared = u32::try_from(payload.len()).map_err(|_| FrameError::Malformed("payload length"))?;
    let compressed = ruzstd::encoding::compress_to_vec(payload.as_slice(), ruzstd::encoding::CompressionLevel::Fastest);
    let mut frame = Vec::with_capacity(HEADER + compressed.len());
    frame.extend_from_slice(&FRAME_MAGIC);
    frame.push(FRAME_VERSION);
    frame.extend_from_slice(&declared.to_le_bytes());
    frame.extend_from_slice(&compressed);
    Ok(frame)
}

fn decompress(bytes: &[u8], declared: usize, decoded_limit: usize) -> Result<Vec<u8>, FrameError> {
    let mut decoder = ruzstd::decoding::FrameDecoder::new();
    decoder.set_max_window_size((decoded_limit as u64).max(ENCODER_WINDOW));
    let stream = ruzstd::decoding::StreamingDecoder::new_with_decoder(bytes, decoder).map_err(|error| FrameError::Compression(error.to_string()))?;
    // Read at most one byte past the declared length: a stream that keeps producing bytes after
    // its declared end is refused, and it cannot make this allocation grow past `declared + 1`.
    let mut payload = Vec::with_capacity(declared.saturating_add(1));
    stream.take(declared as u64 + 1).read_to_end(&mut payload).map_err(|error| FrameError::Compression(error.to_string()))?;
    if payload.len() != declared {
        return Err(FrameError::Malformed("declared payload length"));
    }
    Ok(payload)
}

fn write_payload(tiles: &[TileDelta]) -> Result<Vec<u8>, FrameError> {
    let count = u32::try_from(tiles.len()).map_err(|_| FrameError::Malformed("tile count"))?;
    let mut out = Vec::new();
    put_u32(&mut out, count);
    for tile in tiles {
        write_tile(&mut out, tile)?;
    }
    Ok(out)
}

fn write_tile(out: &mut Vec<u8>, tile: &TileDelta) -> Result<(), FrameError> {
    let addr = tile.addr();
    match tile {
        TileDelta::Patch { patch, .. } => {
            out.push(TAG_PATCH);
            write_addr(out, addr);
            write_format(out, patch.format);
            write_default(out, &patch.default)?;
            let count = u32::try_from(patch.indices.len()).map_err(|_| FrameError::Malformed("patch count"))?;
            put_u32(out, count);
            let mut previous = 0u32;
            for (position, &index) in patch.indices.iter().enumerate() {
                let delta = if position == 0 {
                    index
                } else {
                    // A patch from `diff` is strictly increasing; a delta of zero would decode as
                    // malformed, so refuse it here instead of writing a frame that cannot be read.
                    index.checked_sub(previous).filter(|&delta| delta != 0).ok_or(FrameError::Malformed("patch indices are not strictly increasing"))?
                };
                put_varint(out, delta);
                previous = index;
            }
            let pixels = u32::try_from(patch.pixels.len()).map_err(|_| FrameError::Malformed("patch pixels"))?;
            put_u32(out, pixels);
            put_bytes(out, &patch.pixels);
        }
        TileDelta::Replace { image, .. } => {
            out.push(TAG_REPLACE);
            write_addr(out, addr);
            write_format(out, image.format);
            write_default(out, &image.default)?;
            let bytes = u32::try_from(image.bytes.len()).map_err(|_| FrameError::Malformed("tile image"))?;
            put_u32(out, bytes);
            put_bytes(out, &image.bytes);
        }
    }
    Ok(())
}

fn read_payload(payload: &[u8]) -> Result<Vec<TileDelta>, FrameError> {
    let mut reader = Reader::new(payload);
    let count = reader.u32()?;
    // Every tile costs at least its tag, address, format, default length and one length field;
    // refusing an impossible count here keeps `with_capacity` tied to the bytes actually present.
    const MINIMUM_TILE: usize = 1 + 8 + 1 + 4 + 4 + 3 + 1 + 4 + 4;
    let needed = (count as usize).checked_mul(MINIMUM_TILE).ok_or(FrameError::Malformed("tile count"))?;
    if needed > reader.remaining() {
        return Err(FrameError::Malformed("tile count"));
    }
    let mut tiles = Vec::with_capacity(count as usize);
    for _ in 0..count {
        tiles.push(read_tile(&mut reader)?);
    }
    if reader.remaining() != 0 {
        return Err(FrameError::Malformed("trailing bytes"));
    }
    Ok(tiles)
}

fn read_tile(reader: &mut Reader<'_>) -> Result<TileDelta, FrameError> {
    let tag = reader.u8()?;
    let addr = read_addr(reader)?;
    let format = read_format(reader)?;
    let default = read_default(reader)?;
    if default.len() != format.bytes_per_pixel() {
        return Err(FrameError::Malformed("default pixel length"));
    }
    match tag {
        TAG_PATCH => read_patch(reader, addr, format, default),
        TAG_REPLACE => read_replace(reader, addr, format, default),
        _ => Err(FrameError::Malformed("tile tag")),
    }
}

fn read_patch(reader: &mut Reader<'_>, addr: TileAddr, format: PixelFormat, default: Vec<u8>) -> Result<TileDelta, FrameError> {
    let count = reader.u32()? as usize;
    let bpp = format.bytes_per_pixel();
    let pixels_in_tile = (TILE_SIZE as usize) * (TILE_SIZE as usize);
    if count > pixels_in_tile {
        return Err(FrameError::Malformed("patch index count"));
    }
    let mut indices = Vec::with_capacity(count);
    let mut previous = 0u32;
    for position in 0..count {
        let delta = reader.varint()?;
        let index = if position == 0 {
            delta
        } else {
            if delta == 0 {
                return Err(FrameError::Malformed("patch indices are not strictly increasing"));
            }
            previous.checked_add(delta).ok_or(FrameError::Malformed("patch index overflow"))?
        };
        if index as usize >= pixels_in_tile {
            return Err(FrameError::Malformed("patch index outside the tile"));
        }
        indices.push(index);
        previous = index;
    }
    let pixel_bytes = reader.u32()? as usize;
    let expected = count.checked_mul(bpp).ok_or(FrameError::Malformed("patch pixel length"))?;
    if pixel_bytes != expected {
        return Err(FrameError::Malformed("patch pixel length"));
    }
    let pixels = reader.bytes(pixel_bytes)?.to_vec();
    Ok(TileDelta::Patch { addr, patch: TilePatch { format, default, indices, pixels } })
}

fn read_replace(reader: &mut Reader<'_>, addr: TileAddr, format: PixelFormat, default: Vec<u8>) -> Result<TileDelta, FrameError> {
    let length = reader.u32()? as usize;
    let expected = (TILE_SIZE as usize) * (TILE_SIZE as usize) * format.bytes_per_pixel();
    if length != expected {
        return Err(FrameError::Malformed("tile image length"));
    }
    let bytes = reader.bytes(length)?.to_vec();
    Ok(TileDelta::Replace { addr, image: TileImage { format, default, bytes } })
}

fn write_addr(out: &mut Vec<u8>, addr: TileAddr) {
    put_u64(out, addr.layer.0);
    out.push(match addr.part {
        Part::Pixels => PART_PIXELS,
        Part::Mask => PART_MASK,
    });
    put_i32(out, addr.coord.tx);
    put_i32(out, addr.coord.ty);
}

fn read_addr(reader: &mut Reader<'_>) -> Result<TileAddr, FrameError> {
    let layer = LayerId(reader.u64()?);
    let part = match reader.u8()? {
        PART_PIXELS => Part::Pixels,
        PART_MASK => Part::Mask,
        _ => return Err(FrameError::Malformed("layer part")),
    };
    let coord = TileCoord::new(reader.i32()?, reader.i32()?);
    Ok(TileAddr { layer, part, coord })
}

fn write_format(out: &mut Vec<u8>, format: PixelFormat) {
    out.push(mode_code(format.mode));
    out.push(sample_code(format.sample));
    out.push(u8::from(format.alpha));
}

fn read_format(reader: &mut Reader<'_>) -> Result<PixelFormat, FrameError> {
    let mode = match reader.u8()? {
        0 => ColorMode::Bitmap,
        1 => ColorMode::Grayscale,
        2 => ColorMode::Indexed,
        3 => ColorMode::Rgb,
        4 => ColorMode::Cmyk,
        5 => ColorMode::Lab,
        6 => ColorMode::Multichannel,
        7 => ColorMode::Duotone,
        _ => return Err(FrameError::Malformed("color mode")),
    };
    let sample = match reader.u8()? {
        0 => SampleType::U8,
        1 => SampleType::U16,
        2 => SampleType::F32,
        _ => return Err(FrameError::Malformed("sample type")),
    };
    let alpha = match reader.u8()? {
        0 => false,
        1 => true,
        _ => return Err(FrameError::Malformed("alpha flag")),
    };
    Ok(PixelFormat { mode, sample, alpha })
}

fn mode_code(mode: ColorMode) -> u8 {
    match mode {
        ColorMode::Bitmap => 0,
        ColorMode::Grayscale => 1,
        ColorMode::Indexed => 2,
        ColorMode::Rgb => 3,
        ColorMode::Cmyk => 4,
        ColorMode::Lab => 5,
        ColorMode::Multichannel => 6,
        ColorMode::Duotone => 7,
    }
}

fn sample_code(sample: SampleType) -> u8 {
    match sample {
        SampleType::U8 => 0,
        SampleType::U16 => 1,
        SampleType::F32 => 2,
    }
}

fn write_default(out: &mut Vec<u8>, default: &[u8]) -> Result<(), FrameError> {
    let length = u8::try_from(default.len()).map_err(|_| FrameError::Malformed("default pixel length"))?;
    out.push(length);
    put_bytes(out, default);
    Ok(())
}

fn read_default(reader: &mut Reader<'_>) -> Result<Vec<u8>, FrameError> {
    let length = reader.u8()? as usize;
    Ok(reader.bytes(length)?.to_vec())
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_i32(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_varint(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(bytes);
}

/// A bounded reader over a decompressed payload. Every accessor refuses an overrun instead of
/// indexing past the slice.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.at)
    }

    fn u8(&mut self) -> Result<u8, FrameError> {
        self.bytes(1)?.first().copied().ok_or(FrameError::Truncated)
    }

    fn u32(&mut self) -> Result<u32, FrameError> {
        let bytes = self.bytes(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn i32(&mut self) -> Result<i32, FrameError> {
        let bytes = self.bytes(4)?;
        Ok(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, FrameError> {
        let bytes = self.bytes(8)?;
        let mut value = [0u8; 8];
        value.copy_from_slice(bytes);
        Ok(u64::from_le_bytes(value))
    }

    /// A little-endian base-128 integer, at most five bytes and no wider than `u32`.
    fn varint(&mut self) -> Result<u32, FrameError> {
        let mut value = 0u32;
        for shift in 0..5 {
            let byte = self.u8()?;
            let bits = u32::from(byte & 0x7f);
            if shift == 4 && bits > 0x0f {
                return Err(FrameError::Malformed("varint overflow"));
            }
            value |= bits << (shift * 7);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(FrameError::Malformed("varint length"))
    }

    fn bytes(&mut self, length: usize) -> Result<&'a [u8], FrameError> {
        let end = self.at.checked_add(length).ok_or(FrameError::Truncated)?;
        if end > self.data.len() {
            return Err(FrameError::Truncated);
        }
        let slice = &self.data[self.at..end];
        self.at = end;
        Ok(slice)
    }
}
