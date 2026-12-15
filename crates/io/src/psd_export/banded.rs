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
use craft_psd::{ChannelData, Compression, PsdError};
use photocraft_raster::Surface;

use super::Ex;
use super::stage::Parts;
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

impl Ex<'_> {
    /// The channels of `s` over `r` (non-empty), alpha first, encoded band by band.
    pub(super) fn banded_channels(&self, s: &Surface, r: photocraft_geom::Rect) -> Vec<ChannelData> {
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
        match self.banded_pass(s, r, self.compression(), &planes) {
            Ok(channels) => channels,
            // Cancelled: the caller sees the interrupt and discards the whole model, so don't
            // encode the layer again.
            Err(_) if self.ctl.cancelled() => self.empty_channels(),
            Err(_) => self.banded_pass(s, r, Compression::Raw, &planes).unwrap_or_else(|_| self.empty_channels()),
        }
    }

    /// A layer mask's plane over `r` (non-empty) as the `-2` channel, encoded band by band: a mask
    /// too large to gather whole (autocraft-bot on #10262). `s` is in the mask format.
    pub(super) fn banded_mask(&self, s: &Surface, r: photocraft_geom::Rect) -> Result<ChannelData, String> {
        let planes = Planes { n: 1, invert: vec![false], channels: vec![(-2, 0)], sample: s.format().sample, lab16: false };
        let pass = |compression| self.banded_pass(s, r, compression, &planes).map(|mut c| c.remove(0));
        match pass(self.compression()) {
            Ok(channel) => Ok(channel),
            Err(e) if self.ctl.cancelled() => Err(e.to_string()),
            Err(_) => pass(Compression::Raw).map_err(|e| e.to_string()),
        }
    }

    fn banded_pass(&self, s: &Surface, r: photocraft_geom::Rect, compression: Compression, spec: &Planes) -> craft_psd::Result<Vec<ChannelData>> {
        let (w, h) = (r.width() as usize, r.height() as usize);
        let bpp = s.format().bytes_per_pixel();
        let band_rows = (band_bytes() / (w * bpp).max(1)).max(1);
        let depth = psd_depth(spec.sample);
        let count = if self.version.is_psb() { 4 } else { 2 };
        let head = if compression == Compression::Rle { h.checked_mul(count).ok_or(PsdError::LimitExceeded("row count overflow"))? } else { 0 };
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
            let rows = band_rows.min(h - y);
            let top = r.y0 + y as i32;
            let pieces = crate::pixels::par_map(crate::pixels::bands(rows), |b| {
                s.to_interleaved(photocraft_geom::Rect::new(r.x0, top + b.start as i32, r.x1, top + b.end as i32))
            });
            let mut bytes = Vec::with_capacity(w * rows * bpp);
            for piece in pieces {
                bytes.extend_from_slice(&piece);
            }
            if spec.lab16 {
                crate::pixels::lab16_chroma(&mut bytes, spec.n, false);
            }
            let mut planes: Vec<Option<Vec<u8>>> = deinterleave(&bytes, spec.n, spec.sample, &spec.invert).into_iter().map(Some).collect();
            drop(bytes);
            let layout = PlaneLayout { planes: 1, width: w, height: rows, depth, version: self.version };
            // Each channel takes its component's plane, and is encoded on its own thread.
            let work: Vec<(&mut Channel, Vec<u8>)> =
                channels.iter_mut().zip(&spec.channels).map(|(c, &(_, k))| (c, planes.get_mut(k).and_then(Option::take).unwrap_or_default())).collect();
            let done = crate::pixels::par_map(work, |(c, mut plane)| -> craft_psd::Result<()> {
                check()?;
                match compression {
                    Compression::Rle => {
                        let mut packed = encode_planes(Compression::Rle, &plane, &layout)?;
                        let rest = packed.split_off(rows * count);
                        c.table.extend_from_slice(&packed);
                        c.parts.push(rest);
                    }
                    Compression::ZipPrediction => {
                        predict(&mut plane, &layout)?;
                        let zip = c.zip.as_mut().ok_or_else(|| PsdError::Invalid("banded ZIP channel without its stream".into()))?;
                        zip.write_all(&plane).map_err(|e| PsdError::Invalid(format!("zlib: {e}")))?;
                        let out = std::mem::take(zip.get_mut());
                        c.parts.push(out);
                    }
                    _ => c.parts.push(plane),
                }
                Ok(())
            });
            done.into_iter().collect::<craft_psd::Result<()>>()?;
            #[cfg(test)]
            BANDS_DONE.set(BANDS_DONE.get() + 1);
        }
        channels
            .into_iter()
            .map(|mut c| {
                if let Some(zip) = c.zip.take() {
                    c.parts.push(zip.finish().map_err(|e| PsdError::Invalid(format!("zlib: {e}")))?);
                }
                c.parts.finish(c.id, compression, &c.table)
            })
            .collect()
    }
}
