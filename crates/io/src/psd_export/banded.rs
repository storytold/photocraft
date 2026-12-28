//! Layers too large to gather at once, saved band by band (#5333).
//!
//! A layer record is one dense rectangle, gathered interleaved and split into channel planes,
//! so a layer's save held about twice its dense size; past [`BANDED_FROM`] that was refused and the
//! layer saved without its pixels. Now such a layer is gathered, split and encoded a band of
//! rows at a time. RLE rows pack independently (the row-count table is kept and written ahead of
//! the packed rows) and raw rows join, so those channels are the bytes the whole-layer encoder
//! writes. ZIP with prediction (32-bit) predicts per row and feeds one zlib stream: the same
//! pixels, but not always the same bytes, as zlib packs input it is given in parts differently.
//! With a stage each band's parts go to the scratch disk as they are made (see [`Parts`]).
//!
//! A banded layer is minutes of work on a large save, so it checks the save's interrupt before
//! each band and each channel's part of it: once cancelled it stops there (and doesn't retry
//! raw), leaving an incomplete model that the caller discards before the save's commit point.

use std::io::Write as _;

use craft_psd::compression::{PlaneLayout, encode_planes, predict};
use craft_psd::{ChannelData, Compression, PsdError, Rect as PsdRect};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::stage::{CHANNEL_ALLOCATION, FILL_LIMIT, Parts};
use super::{Ex, to_psd_rect};
use crate::pixels::{deinterleave, psd_depth};

/// Dense bytes of one layer (as gathered) from which it is saved band by band. Below it a layer
/// is gathered whole, which is faster: the peak is about twice this.
pub(super) const BANDED_FROM: u64 = if cfg!(target_pointer_width = "64") { 1 << 30 } else { 256 << 20 };
/// Dense bytes above which a layer's stored record rect is no longer reused (the content bounds
/// are written instead), so a crafted rect can't make a save gather a huge empty area.
pub(super) const MAX_LAYER_GATHER_BYTES: u64 = BANDED_FROM * 2;
/// Interleaved bytes gathered per band. A band's planes and encoded parts are alive with it, so a
/// banded layer's save holds about three times this.
const BAND_BYTES: usize = 64 << 20;

#[cfg(test)]
thread_local! {
    /// `(BANDED_FROM, BAND_BYTES)` for this thread's exports, so tests band small layers.
    pub(crate) static BANDS_FOR_TESTS: std::cell::Cell<Option<(u64, usize)>> = const { std::cell::Cell::new(None) };
    /// Bands this thread has gathered and encoded.
    pub(crate) static BANDS_DONE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static FILL_BUDGET: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    pub(super) static FAIL_COMPRESSED_BAND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static EXHAUST_AT_ZIP_FINISH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Bands bound the render workspace, but encoded fills outlive it until the model is written.
/// Sample once on the first large regenerated fill. Encoded channels aren't spillable tiles,
/// so use automatic room without scratch credit and charge only what actually stays in memory.
pub(super) fn fill_budget() -> u64 {
    #[cfg(test)]
    if let Some(limit) = FILL_BUDGET.get() {
        return limit;
    }
    let room = crate::memory::resolve_budget(crate::memory::MemorySnapshot::current(), None);
    room.soft_limit.min(MAX_LAYER_GATHER_BYTES)
}

fn retain(left: &mut u64, bytes: u64) -> craft_psd::Result<()> {
    *left = left.checked_sub(bytes).ok_or(PsdError::LimitExceeded(FILL_LIMIT))?;
    Ok(())
}

pub(super) fn banded_from() -> u64 {
    #[cfg(test)]
    if let Some((from, _)) = BANDS_FOR_TESTS.get() {
        return from;
    }
    BANDED_FROM
}

fn band_bytes() -> usize {
    #[cfg(test)]
    if let Some((_, bytes)) = BANDS_FOR_TESTS.get() {
        return bytes;
    }
    BAND_BYTES
}

/// Allow room for RGBA floats, the converted components (up to five floats) and
/// the raster samples. Limit both axes: even a single row of a wide CMYK surface
/// touches a full row of tiles.
fn fill_edge() -> usize {
    (band_bytes() / 64).isqrt().max(1)
}

pub(super) fn fits_fill(r: Rect) -> bool {
    let edge = fill_edge() as u32;
    r.width() <= edge && r.height() <= edge
}

/// Bounded pieces of a render, including when a single row spans many tiles.
fn fill_pieces(r: Rect) -> impl DoubleEndedIterator<Item = Rect> {
    let edge = fill_edge();
    (0..r.height()).step_by(edge).flat_map(move |y| {
        (0..r.width()).step_by(edge).map(move |x| {
            Rect::from_xywh(r.x0 + x as i32, r.y0 + y as i32, (r.width() - x).min(edge as u32), (r.height() - y).min(edge as u32))
        })
    })
}

/// One channel's encoding state across bands.
struct Channel {
    id: i16,
    table: Vec<u8>,
    zip: Option<flate2::write::ZlibEncoder<Vec<u8>>>,
    parts: Parts,
}

/// What a banded pass writes: which interleaved components become which PSD channels.
struct Planes {
    /// Components per gathered pixel.
    n: usize,
    /// Per component: stored inverted (CMYK ink).
    invert: Vec<bool>,
    /// The channels in write order: PSD channel id and the component it takes.
    channels: Vec<(i16, usize)>,
    sample: photocraft_color::SampleType,
    /// 16-bit Lab: the chroma components are recentred as the whole-layer path does.
    lab16: bool,
}

/// Gather a stored layer or mask in parallel, still in document coordinates.
fn gather(s: &Surface, r: Rect) -> Vec<u8> {
    let pieces = crate::pixels::par_map(crate::pixels::bands(r.height() as usize), |b| {
        s.to_interleaved(Rect::new(r.x0, r.y0 + b.start as i32, r.x1, r.y0 + b.end as i32))
    });
    let mut bytes = Vec::with_capacity(r.width() as usize * r.height() as usize * s.format().bytes_per_pixel());
    for piece in pieces {
        bytes.extend_from_slice(&piece);
    }
    bytes
}

impl Ex<'_> {
    /// A generated fill has no surface to query for its encoded bounds. Measure the same
    /// quantised samples as a small layer, then regenerate them on demand, including on retry.
    pub(super) fn banded_fill(
        &self,
        layer: &photocraft_doc::Layer,
        render: impl Fn(Rect) -> Surface,
        left: &mut u64,
    ) -> Result<(PsdRect, Vec<ChannelData>, Vec<String>), crate::IoError> {
        let mut warnings = Vec::new();
        let mut content = Rect::EMPTY;
        let mut pieces = fill_pieces(self.canvas);
        // A fill often spans the entire canvas. Try opposite corners before scanning the interior.
        while let Some(first) = pieces.next() {
            for piece in [Some(first), pieces.next_back()].into_iter().flatten() {
                if self.ctl.cancelled() {
                    return Ok((PsdRect::default(), self.empty_channels(), warnings));
                }
                content = content.union(&render(piece).content_bounds());
            }
            if content == self.canvas {
                break;
            }
        }
        let Some(r) = self.layer_rect(content, layer.psd_rect, &layer.name, &mut warnings) else {
            return Ok((PsdRect::default(), self.empty_channels(), warnings));
        };
        let bpp = self.fmt.bytes_per_pixel();
        let channels = self.layer_bands(r, left, |band| {
            let stride = band.width() as usize * bpp;
            // A retained PSD rectangle can extend outside the canvas. Keep those margins
            // clear instead of extending the fill into them.
            let mut bytes = vec![0; stride * band.height() as usize];
            for piece in fill_pieces(band.intersect(&self.canvas)) {
                if self.ctl.cancelled() {
                    return Err(PsdError::Invalid("cancelled".into()));
                }
                let pixels = render(piece).to_interleaved(piece);
                let offset = (piece.y0 - band.y0) as usize * stride + (piece.x0 - band.x0) as usize * bpp;
                let len = piece.width() as usize * bpp;
                for (src, dst) in pixels.chunks_exact(len).zip(bytes[offset..].chunks_mut(stride)) {
                    dst[..len].copy_from_slice(src);
                }
            }
            Ok(bytes)
        })?;
        Ok((to_psd_rect(r), channels, warnings))
    }

    /// The channels of `s` over `r` (non-empty), alpha first, encoded band by band.
    pub(super) fn banded_channels(&self, s: &Surface, r: Rect) -> Result<Vec<ChannelData>, crate::IoError> {
        let mut unlimited = u64::MAX;
        self.layer_bands(r, &mut unlimited, |band| Ok(gather(s, band)))
    }

    /// The source supplies interleaved document samples. A raw retry starts again at the first row.
    fn layer_bands(
        &self,
        r: Rect,
        left: &mut u64,
        gather: impl Fn(Rect) -> craft_psd::Result<Vec<u8>>,
    ) -> Result<Vec<ChannelData>, crate::IoError> {
        let mut invert = vec![self.cmyk; self.cc];
        invert.push(false);
        let planes = Planes {
            n: self.cc + 1,
            invert,
            // Alpha (component cc) is channel -1, then the colour channels.
            channels: std::iter::once((-1, self.cc)).chain((0..self.cc).map(|k| (k as i16, k))).collect(),
            sample: self.fmt.sample,
            lab16: self.fmt.mode == photocraft_color::ColorMode::Lab && self.fmt.sample == photocraft_color::SampleType::U16,
        };
        // RLE fails only on a row too long for its count (not within PSD/PSB limits); then the
        // layer is written raw, as a channel encoded whole falls back to.
        let mut remaining = *left;
        let result = match self.banded_pass(&gather, r, self.compression(), &planes, &mut remaining) {
            // A retry discards the first pass's parts. Never retry a budget refusal or a cancellation.
            Err(e @ PsdError::LimitExceeded(FILL_LIMIT | CHANNEL_ALLOCATION)) => Err(e),
            Err(_) if self.ctl.cancelled() => return Ok(self.empty_channels()),
            Err(_) => {
                remaining = *left;
                self.banded_pass(&gather, r, Compression::Raw, &planes, &mut remaining)
            }
            ok => ok,
        };
        let channels = match result {
            Err(e @ PsdError::LimitExceeded(FILL_LIMIT | CHANNEL_ALLOCATION)) => return Err(crate::IoError::Unsupported(e.to_string())),
            _ if self.ctl.cancelled() => return Ok(self.empty_channels()),
            other => other.map_err(|e| crate::IoError::Unsupported(e.to_string()))?,
        };
        *left = remaining;
        Ok(channels)
    }

    /// A layer mask's plane over `r` (non-empty) as the `-2` channel, encoded band by band: a mask
    /// too large to gather whole (autocraft-bot on #10262). `s` is in the mask format.
    pub(super) fn banded_mask(&self, s: &Surface, r: Rect) -> craft_psd::Result<ChannelData> {
        let planes = Planes { n: 1, invert: vec![false], channels: vec![(-2, 0)], sample: s.format().sample, lab16: false };
        let pass = |compression| {
            let mut unlimited = u64::MAX;
            self.banded_pass(&|band| Ok(gather(s, band)), r, compression, &planes, &mut unlimited).map(|mut c| c.remove(0))
        };
        match pass(self.compression()) {
            Ok(channel) => Ok(channel),
            Err(e @ PsdError::LimitExceeded(CHANNEL_ALLOCATION)) => Err(e),
            Err(e) if self.ctl.cancelled() => Err(e),
            Err(_) => pass(Compression::Raw),
        }
    }

    fn banded_pass(
        &self,
        gather: &impl Fn(Rect) -> craft_psd::Result<Vec<u8>>,
        r: Rect,
        compression: Compression,
        spec: &Planes,
        left: &mut u64,
    ) -> craft_psd::Result<Vec<ChannelData>> {
        let (w, h) = (r.width() as usize, r.height() as usize);
        let bpp = spec.n * spec.sample.bytes();
        let band_rows = (band_bytes() / (w * bpp).max(1)).max(1);
        let depth = psd_depth(spec.sample);
        let count = if self.version.is_psb() { 4 } else { 2 };
        let head = if compression == Compression::Rle { h.checked_mul(count).ok_or(PsdError::LimitExceeded("row count overflow"))? } else { 0 };
        retain(left, head as u64 * spec.channels.len() as u64)?;
        let mut channels: Vec<Channel> = spec
            .channels
            .iter()
            .map(|&(id, _)| Channel {
                id,
                table: Vec::with_capacity(head),
                zip: (compression == Compression::ZipPrediction).then(|| flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default())),
                parts: Parts::new(self.stage.clone(), head),
            })
            .collect();
        let ctl = self.ctl;
        let check = || if ctl.cancelled() { Err(PsdError::Invalid("cancelled".into())) } else { Ok(()) };
        for y in (0..h).step_by(band_rows) {
            check()?;
            #[cfg(test)]
            if y > 0 && compression != Compression::Raw && FAIL_COMPRESSED_BAND.get() {
                return Err(PsdError::Invalid("simulated encoding failure".into()));
            }
            let rows = band_rows.min(h - y);
            let top = r.y0 + y as i32;
            let mut bytes = gather(Rect::new(r.x0, top, r.x1, top + rows as i32))?;
            if spec.lab16 {
                crate::pixels::lab16_chroma(&mut bytes, spec.n, false);
            }
            let mut planes: Vec<Option<Vec<u8>>> = deinterleave(&bytes, spec.n, spec.sample, &spec.invert).into_iter().map(Some).collect();
            drop(bytes);
            let layout = PlaneLayout { planes: 1, width: w, height: rows, depth, version: self.version };
            // Each channel takes its component's plane, and is encoded on its own thread.
            let work: Vec<(&mut Channel, Vec<u8>)> =
                channels.iter_mut().zip(&spec.channels).map(|(c, &(_, k))| (c, planes.get_mut(k).and_then(Option::take).unwrap_or_default())).collect();
            let room = *left;
            let done = crate::pixels::par_map(work, |(c, mut plane)| -> craft_psd::Result<u64> {
                check()?;
                match compression {
                    Compression::Rle => {
                        let mut packed = encode_planes(Compression::Rle, &plane, &layout)?;
                        let rest = packed.split_off(rows * count);
                        c.table.extend_from_slice(&packed);
                        c.parts.push(rest, room)
                    }
                    Compression::ZipPrediction => {
                        predict(&mut plane, &layout)?;
                        let zip = c.zip.as_mut().ok_or_else(|| PsdError::Invalid("banded ZIP channel without its stream".into()))?;
                        zip.write_all(&plane).map_err(|e| PsdError::Invalid(format!("zlib: {e}")))?;
                        let out = std::mem::take(zip.get_mut());
                        c.parts.push(out, room)
                    }
                    _ => c.parts.push(plane, room),
                }
            });
            // Another channel can have a codec error in this band. A failed reservation
            // must still win, otherwise the raw retry would hide the refusal.
            let mut codec_error = None;
            for kept in done {
                match kept {
                    Ok(n) => retain(left, n)?,
                    Err(e @ PsdError::LimitExceeded(FILL_LIMIT | CHANNEL_ALLOCATION)) => return Err(e),
                    Err(e) => codec_error = Some(e),
                }
            }
            if let Some(e) = codec_error {
                return Err(e);
            }
            #[cfg(test)]
            BANDS_DONE.set(BANDS_DONE.get() + 1);
        }
        channels
            .into_iter()
            .map(|mut c| {
                if let Some(zip) = c.zip.take() {
                    let tail = zip.finish().map_err(|e| PsdError::Invalid(format!("zlib: {e}")))?;
                    #[cfg(test)]
                    if EXHAUST_AT_ZIP_FINISH.get() {
                        *left = 0;
                    }
                    let kept = c.parts.push(tail, *left)?;
                    retain(left, kept)?;
                }
                c.parts.finish(c.id, compression, &c.table)
            })
            .collect()
    }
}
