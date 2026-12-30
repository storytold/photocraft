use super::{ColorMode, Document, Interrupt, PixelFormat, SampleType, encode_be, q255};

pub(super) fn cmyk_of(fmt: &PixelFormat) -> bool {
    fmt.mode == ColorMode::Cmyk
}

/// The most bytes the merged image's planes and the document's extra channels may take together.
/// PSB's own largest canvas (300 000 px a side) needs several times this at one byte a sample.
const MAX_PLANES_BYTES: u64 = 64 << 30;

/// Refuses a save whose dense merged image and extra-channel planes (one `canvas` per channel)
/// could not be held, before any layer or plane is built: a sparse document with a huge canvas
/// stores little, but its merged image is dense.
pub(super) fn check_planes_fit(doc: &Document, fmt: &PixelFormat, real_merged: bool) -> Result<(), crate::IoError> {
    check_planes_with(doc, fmt, real_merged, crate::memory::available())
}

fn check_planes_with(doc: &Document, fmt: &PixelFormat, real_merged: bool, available: Option<u64>) -> Result<(), crate::IoError> {
    let extra = doc.channels.len().saturating_add(usize::from(doc.quick_mask.is_some()));
    let color = fmt.mode.color_channels();
    let extra = extra.min(photocraft_doc::MAX_CHANNELS.saturating_sub(color));
    let planes = (color + extra + usize::from(real_merged)) as u64;
    let needed = doc.size.area().saturating_mul(fmt.sample.bytes() as u64).saturating_mul(planes);
    // A real render holds the output band plus the tiles being composited.
    // CMYK collects every tile before copying it into its five-float band.
    let working = if real_merged {
        let width = doc.size.width;
        let requested = if cmyk_of(fmt) { 0 } else { merged_band_rows(width, MERGED_BAND_PIXELS) };
        let rows = photocraft_compose::band_rows_for(width, requested) as u64;
        let pixels = u64::from(width).saturating_mul(rows.min(u64::from(doc.size.height)));
        pixels.saturating_mul(if cmyk_of(fmt) { 40 } else { 32 })
    } else {
        0
    };
    check_dense(doc, needed, working, available)
}

fn merged_band_rows(width: u32, pixels: u64) -> i32 {
    i32::try_from((pixels / u64::from(width.max(1))).max(1)).unwrap_or(i32::MAX)
}

/// Palette and ink exports build their own planes before the ordinary merged
/// path. If the palette cannot be used the ordinary path checks its own size too.
pub(super) fn check_layerless_fit(doc: &Document, available: Option<u64>) -> Result<(), crate::IoError> {
    let area = doc.size.area();
    let needed = match doc.mode {
        ColorMode::Bitmap => u64::from(doc.size.width.div_ceil(8)) * u64::from(doc.size.height),
        ColorMode::Indexed => area.saturating_mul(1 + u64::from(doc.quick_mask.is_some())),
        ColorMode::Multichannel => {
            let depth = doc.depth.bytes().min(2) as u64;
            let samples = doc.channels.iter().take(56).map(|ch| ch.surface.channels() as u64).max().unwrap_or(0);
            // The current channel's interleaved float samples live beside the planes.
            let dense = area.saturating_mul(depth * doc.channels.len().clamp(1, 56) as u64);
            let working = area.saturating_mul(4).saturating_mul(samples);
            return check_dense(doc, dense, working, available);
        }
        _ => return Ok(()),
    };
    check_dense(doc, needed, 0, available)
}

fn check_dense(doc: &Document, needed: u64, working: u64, available: Option<u64>) -> Result<(), crate::IoError> {
    if needed > MAX_PLANES_BYTES {
        return Err(crate::IoError::Unsupported(format!(
            "this {} × {} px document's merged image needs about {:.0} GB, more than a save writes",
            doc.size.width,
            doc.size.height,
            needed as f64 / 1e9
        )));
    }
    check_save_memory_with(needed, working, available)
}

/// Reserve up to another buffer for encoding, capped at the usual headroom.
/// A small save should not depend on hundreds of MiB of free memory.
pub(super) fn check_save_memory(needed: u64, available: Option<u64>) -> Result<(), crate::IoError> {
    check_save_memory_with(needed, 0, available)
}

fn check_save_memory_with(needed: u64, working: u64, available: Option<u64>) -> Result<(), crate::IoError> {
    // Rendering and encoding occur in sequence, while the dense planes stay live.
    let reserve = working.max(needed.min(crate::memory::RESERVE));
    if let Some(free) = available
        && needed.saturating_add(reserve) > free
    {
        return Err(crate::IoError::Unsupported(format!("not enough memory to save this image: {needed} bytes needed plus working space, {free} bytes free")));
    }
    Ok(())
}

/// The merged image's planes (colour channels, then alpha), big-endian, matted against white
/// when `matte`; with whether any pixel needs the alpha channel and whether any is below 1.
/// `ctl` gets the fraction of rows done after each band; once it is cancelled the rest of the
/// image is left blank (the caller discards it).
pub(super) fn merged_planes(doc: &Document, fmt: &PixelFormat, cmyk: bool, matte: bool, ctl: &Interrupt) -> (Vec<u8>, bool, bool) {
    if cmyk && let Some(planes) = merged_ink_planes(doc, fmt.sample, matte, ctl) {
        return planes;
    }
    merged_planes_in_bands(doc, fmt, cmyk, matte, MERGED_BAND_PIXELS, ctl)
}

/// Pixels per band of the merged composite: an eighth of [`photocraft_compose::BAND_PIXELS`]. The
/// planes it fills hold the whole image already, so a band's float pixels and their converted
/// parts are the save's peak on top of them (#6607); smaller bands cut that and render the same
/// pixels (bands are whole tiles).
const MERGED_BAND_PIXELS: u64 = photocraft_compose::BAND_PIXELS / 8;

/// [`merged_planes`] (its composite path) rendered in bands of about `band_pixels`.
fn merged_planes_in_bands(doc: &Document, fmt: &PixelFormat, cmyk: bool, matte: bool, band_pixels: u64, ctl: &Interrupt) -> (Vec<u8>, bool, bool) {
    let sample = fmt.sample;
    let cc = fmt.mode.color_channels();
    let bps = sample.bytes();
    let n = doc.size.area() as usize;
    let plane = n * bps;
    let mut planes = vec![0u8; plane * (cc + 1)];
    let (mut has_alpha, mut translucent) = (false, false);
    let white = photocraft_raster::from_rgba(fmt, [1.0, 1.0, 1.0, 1.0]);
    let canvas = doc.bounds();
    let w = canvas.width() as usize;
    let space = photocraft_compose::cmyk_space(doc);
    let lab16 = fmt.mode == ColorMode::Lab && sample == SampleType::U16;
    let rows = canvas.height().max(1) as f32;
    let band_rows = merged_band_rows(canvas.width(), band_pixels);
    let _ = photocraft_compose::render_bands(doc, canvas, band_rows, |band| -> Result<(), ()> {
        if ctl.cancelled() {
            return Err(());
        }
        let start = (band.rect.y0 - canvas.y0) as usize * w;
        let ranges = crate::pixels::bands(band.px.len());
        let mut slots: Vec<Vec<&mut [u8]>> = ranges.iter().map(|_| Vec::with_capacity(cc + 1)).collect();
        for chunk in planes.chunks_mut(plane.max(1)).take(cc + 1) {
            let Some(mut rest) = chunk.get_mut(start * bps..(start + band.px.len()) * bps) else { continue };
            for (slot, range) in slots.iter_mut().zip(&ranges) {
                let Some((part, tail)) = rest.split_at_mut_checked(range.len() * bps) else { break };
                slot.push(part);
                rest = tail;
            }
        }
        // Converted and encoded on all cores. The composite came through the document's CMYK
        // profile: convert back through it too.
        let flags = crate::pixels::par_map(ranges.into_iter().zip(slots).collect(), |(range, mut out)| {
            let px = band.px.get(range).unwrap_or(&[]);
            let k = Encode { fmt, cc, matte, cmyk, lab16, white: &white };
            photocraft_color::convert::with_cmyk_space(space.as_ref(), || match sample {
                SampleType::U8 => k.run(
                    px,
                    &mut out,
                    |a| q255(a) < 255,
                    |x, d, i| {
                        if let Some(b) = d.get_mut(i) {
                            *b = (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                        }
                    },
                ),
                SampleType::U16 => k.run(
                    px,
                    &mut out,
                    |a| (a.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16 != u16::MAX,
                    |x, d, i| {
                        if let Some(b) = d.get_mut(i * 2..i * 2 + 2) {
                            b.copy_from_slice(&((x.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16).to_be_bytes());
                        }
                    },
                ),
                SampleType::F32 => k.run(
                    px,
                    &mut out,
                    |a| a != 1.0,
                    |x, d, i| {
                        if let Some(b) = d.get_mut(i * 4..i * 4 + 4) {
                            b.copy_from_slice(&x.to_be_bytes());
                        }
                    },
                ),
            })
        });
        for (a, t) in flags {
            has_alpha |= a;
            translucent |= t;
        }
        ctl.progress((band.rect.y1 - canvas.y0) as f32 / rows);
        Ok(())
    });
    (planes, has_alpha, translucent)
}

struct Encode<'a> {
    fmt: &'a PixelFormat,
    cc: usize,
    matte: bool,
    cmyk: bool,
    lab16: bool,
    white: &'a [f32],
}

impl Encode<'_> {
    fn run(&self, px: &[[f32; 4]], out: &mut [&mut [u8]], stored_translucent: impl Fn(f32) -> bool, put: impl Fn(f32, &mut [u8], usize)) -> (bool, bool) {
        let Self { fmt, cc, matte, cmyk, lab16, white } = *self;
        let (mut has_alpha, mut translucent) = (false, false);
        let mut v = [0.0f32; 5];
        for (i, p) in px.iter().enumerate() {
            // Retain alpha whenever it differs from opaque at the stored precision.
            has_alpha |= stored_translucent(p[3]);
            translucent |= p[3] < 1.0;
            photocraft_raster::from_rgba_into(fmt, *p, &mut v);
            for (c, dst) in out.iter_mut().enumerate() {
                // Matte against white like Photoshop (see `pixels::matte`).
                let m = if c < cc && matte { crate::pixels::matte(v[c], v[cc], white.get(c).copied().unwrap_or(1.0)) } else { v[c] };
                let x = if cmyk && c < cc { 1.0 - m } else { m };
                // 16-bit Lab a*/b* use Photoshop's 0..65280 scale (`pixels::lab16_chroma`).
                let x = if lab16 && (c == 1 || c == 2) { x * (crate::pixels::LAB16_CHROMA_MAX / 65535.0) } else { x };
                put(x, dst, i);
            }
        }
        (has_alpha, translucent)
    }
}

/// [`merged_planes`] of a CMYK document whose layers are mixed on their ink values
/// (`photocraft_compose::cmyk`), so opaque pixels keep their exact inks; `None` for documents
/// that composite in RGB. Reports progress and stops on cancel like [`merged_planes`].
fn merged_ink_planes(doc: &Document, sample: SampleType, matte: bool, ctl: &Interrupt) -> Option<(Vec<u8>, bool, bool)> {
    let bps = sample.bytes();
    let n = doc.size.area() as usize;
    let plane = n * bps;
    let mut planes = vec![0u8; plane * 5];
    let (mut has_alpha, mut translucent) = (false, false);
    let canvas = doc.bounds();
    let w = canvas.width() as usize;
    let rows = canvas.height().max(1) as f32;
    // A cancelled export leaves the rest blank (the caller discards it), so the result stands either way.
    let _ = photocraft_compose::cmyk::render_cmyk_bands(doc, canvas, 0, |band| -> Result<(), ()> {
        if ctl.cancelled() {
            return Err(());
        }
        // Retain alpha whenever it differs from opaque at the stored precision.
        has_alpha |= band.px.iter().any(|p| match sample {
            SampleType::U8 => q255(p[4]) < 255,
            SampleType::U16 => (p[4].clamp(0.0, 1.0) * 65535.0 + 0.5) as u16 != u16::MAX,
            SampleType::F32 => p[4] != 1.0,
        });
        translucent |= band.px.iter().any(|p| p[4] < 1.0);
        let start = (band.rect.y0 - canvas.y0) as usize * w;
        let parts = crate::pixels::par_map(crate::pixels::bands(band.px.len()), |range| {
            let mut out: Vec<Vec<u8>> = (0..5).map(|_| Vec::with_capacity(range.len() * bps)).collect();
            for p in band.px.get(range.clone()).unwrap_or(&[]) {
                for (c, o) in out.iter_mut().enumerate() {
                    // Inks matted against white paper (no ink) like Photoshop (see
                    // `pixels::matte`), and stored inverted as PSD's CMYK is.
                    let v = if c < 4 { 1.0 - if matte { crate::pixels::matte(p[c], p[4], 0.0) } else { p[c] } } else { p[4] };
                    encode_be(v, sample, o);
                }
            }
            (range.start, out)
        });
        for (at, part) in parts {
            for (c, src) in part.iter().enumerate() {
                let o = c * plane + (start + at) * bps;
                if let Some(dst) = planes.get_mut(o..o + src.len()) {
                    dst.copy_from_slice(src);
                }
            }
        }
        ctl.progress((band.rect.y1 - canvas.y0) as f32 / rows);
        Ok(())
    })?;
    Some((planes, has_alpha, translucent))
}

/// The merged image of a file saved without Maximize Compatibility: Photoshop's white placeholder
/// in the document's colour channels, with no alpha. Encoded like [`merged_planes`], so CMYK white
/// is no ink and Lab white is L 100 with neutral a*/b*.
pub(super) fn placeholder_planes(doc: &Document, fmt: &PixelFormat) -> Vec<u8> {
    let cc = fmt.mode.color_channels();
    let cmyk = cmyk_of(fmt);
    let lab16 = fmt.mode == ColorMode::Lab && fmt.sample == SampleType::U16;
    let space = photocraft_compose::cmyk_space(doc);
    let white = photocraft_color::convert::with_cmyk_space(space.as_ref(), || photocraft_raster::from_rgba(fmt, [1.0, 1.0, 1.0, 1.0]));
    let n = doc.size.area() as usize;
    let mut planes = Vec::with_capacity(n * fmt.sample.bytes() * cc);
    for c in 0..cc {
        let v = white.get(c).copied().unwrap_or(1.0);
        let x = if cmyk { 1.0 - v } else { v };
        let x = if lab16 && (c == 1 || c == 2) { x * (crate::pixels::LAB16_CHROMA_MAX / 65535.0) } else { x };
        let mut sample = Vec::with_capacity(4);
        encode_be(x, fmt.sample, &mut sample);
        planes.extend(sample.iter().copied().cycle().take(n * sample.len()));
    }
    planes
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::{Layer, LayerContent};

    #[test]
    fn merged_alpha_is_separate_from_the_document_channels() {
        let mut doc = Document::new("Channels", photocraft_geom::Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
        let fmt = doc.pixel_format();
        for _ in fmt.mode.color_channels()..photocraft_doc::MAX_CHANNELS {
            doc.channels.push(photocraft_doc::AlphaChannel::new("Alpha", Surface::new(PixelFormat::GRAY8)));
        }
        let free = 2 * doc.size.area() * photocraft_doc::MAX_CHANNELS as u64;
        assert!(check_planes_with(&doc, &fmt, false, Some(free)).is_ok());
        assert!(check_planes_with(&doc, &fmt, true, Some(free)).is_err());
    }

    #[test]
    fn a_canvas_too_large_for_dense_planes_is_refused_before_any_is_allocated() {
        let doc = Document::new("big", photocraft_geom::Size::new(300_000, 300_000), ColorMode::Rgb, SampleType::U8);
        let e = check_planes_fit(&doc, &doc.pixel_format(), true).unwrap_err().to_string();
        assert!(e.contains("more than a save writes"), "{e}");
        let small = Document::new("small", photocraft_geom::Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
        assert!(check_planes_with(&small, &small.pixel_format(), true, Some(1 << 20)).is_ok());
        assert!(check_planes_with(&small, &small.pixel_format(), true, Some(1024)).is_err());
        let mut masked = Document::new("quick mask", photocraft_geom::Size::new(120_000, 120_000), ColorMode::Rgb, SampleType::U8);
        assert!(check_planes_with(&masked, &masked.pixel_format(), true, None).is_ok());
        masked.quick_mask = Some(photocraft_doc::AlphaChannel::new("Quick Mask", Surface::new(PixelFormat::GRAY8)));
        assert!(check_planes_with(&masked, &masked.pixel_format(), true, None).is_err());
        let rgb = Document::new("band", photocraft_geom::Size::new(1024, 1024), ColorMode::Rgb, SampleType::U8);
        assert!(check_planes_with(&rgb, &rgb.pixel_format(), true, Some(8 << 20)).is_err());
        assert!(check_planes_with(&rgb, &rgb.pixel_format(), false, Some(8 << 20)).is_ok());
        let placeholder = Document::new("placeholder", photocraft_geom::Size::new(150_000, 130_000), ColorMode::Rgb, SampleType::U8);
        assert!(check_planes_with(&placeholder, &placeholder.pixel_format(), false, None).is_ok());
        assert!(check_planes_with(&placeholder, &placeholder.pixel_format(), true, None).is_err());
        let mut ink = Document::new("ink", photocraft_geom::Size::new(120_000, 120_000), ColorMode::Multichannel, SampleType::U8);
        ink.channels.push(photocraft_doc::AlphaChannel::new("ink", Surface::new(PixelFormat::GRAY8)));
        assert!(check_layerless_fit(&ink, Some(256u64 << 30)).is_ok());
        assert!(check_layerless_fit(&ink, Some(32u64 << 30)).is_err());
        let mut huge = doc;
        huge.mode = ColorMode::Indexed;
        assert!(check_layerless_fit(&huge, None).is_err());
        huge.mode = ColorMode::Multichannel;
        assert!(check_layerless_fit(&huge, None).is_err());
        huge.mode = ColorMode::Bitmap;
        assert!(check_layerless_fit(&huge, None).is_ok());
    }
    use photocraft_raster::Surface;

    fn previous_merged_planes(doc: &Document, fmt: &PixelFormat, cmyk: bool, matte: bool) -> (Vec<u8>, bool, bool) {
        if cmyk && let Some(planes) = merged_ink_planes(doc, fmt.sample, matte, &Interrupt::NONE) {
            return planes;
        }
        let sample = fmt.sample;
        let cc = fmt.mode.color_channels();
        let bps = sample.bytes();
        let plane = doc.size.area() as usize * bps;
        let mut planes = vec![0u8; plane * (cc + 1)];
        let (mut has_alpha, mut translucent) = (false, false);
        let white = photocraft_raster::from_rgba(fmt, [1.0, 1.0, 1.0, 1.0]);
        let canvas = doc.bounds();
        let w = canvas.width() as usize;
        let space = photocraft_compose::cmyk_space(doc);
        let lab16 = fmt.mode == ColorMode::Lab && sample == SampleType::U16;
        let _ = photocraft_compose::render_bands(doc, canvas, 0, |band| -> Result<(), ()> {
            has_alpha |= band.px.iter().any(|p| match sample {
                SampleType::U8 => q255(p[3]) < 255,
                SampleType::U16 => (p[3].clamp(0.0, 1.0) * 65535.0 + 0.5) as u16 != u16::MAX,
                SampleType::F32 => p[3] != 1.0,
            });
            translucent |= band.px.iter().any(|p| p[3] < 1.0);
            let start = (band.rect.y0 - canvas.y0) as usize * w;
            photocraft_color::convert::with_cmyk_space(space.as_ref(), || {
                let mut v = [0.0f32; 5];
                for (i, p) in band.px.iter().enumerate() {
                    photocraft_raster::from_rgba_into(fmt, *p, &mut v);
                    for c in 0..=cc {
                        let m = if c < cc && matte { crate::pixels::matte(v[c], v[cc], white[c]) } else { v[c] };
                        let x = if cmyk && c < cc { 1.0 - m } else { m };
                        let x = if lab16 && (c == 1 || c == 2) { x * (crate::pixels::LAB16_CHROMA_MAX / 65535.0) } else { x };
                        let mut b = Vec::new();
                        encode_be(x, sample, &mut b);
                        let o = c * plane + (start + i) * bps;
                        planes[o..o + bps].copy_from_slice(&b);
                    }
                }
            });
            Ok(())
        });
        (planes, has_alpha, translucent)
    }

    #[test]
    fn merged_planes_match_the_per_band_reference() {
        let size = photocraft_geom::Size::new(37, 23);
        for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Lab, ColorMode::Cmyk] {
            for sample in SampleType::ALL {
                for alpha_floor in [0.0f32, 0.999_9, 1.0] {
                    let mut doc = Document::new("merged", size, mode, sample);
                    let fmt = doc.pixel_format();
                    let mut s = Surface::new(fmt);
                    for y in 0..23 {
                        for x in 0..37 {
                            let a = (alpha_floor + (1.0 - alpha_floor) * ((x * 7 + y * 3) % 11) as f32 / 10.0).min(1.0);
                            let rgba = [x as f32 / 36.0, y as f32 / 22.0, ((x + y) % 5) as f32 / 4.0, a];
                            let mut v = [0.0f32; 5];
                            let n = photocraft_raster::from_rgba_into(&fmt, rgba, &mut v);
                            s.write_pixel(x, y, &v[..n]);
                        }
                    }
                    doc.layers.push(Layer::new("pixels", LayerContent::Raster(s)));
                    for matte in [false, true] {
                        let got = merged_planes(&doc, &fmt, cmyk_of(&fmt), matte, &Interrupt::NONE);
                        let want = previous_merged_planes(&doc, &fmt, cmyk_of(&fmt), matte);
                        assert_eq!(got, want, "{mode:?} {sample:?} alpha >= {alpha_floor} matte {matte}");
                    }
                }
            }
        }
    }

    /// #6607: the merged composite is rendered in smaller bands than the default to keep a save's
    /// peak down; the planes are the same however tall the bands are, effects that reach across a
    /// band's edge (shadows) and translucent pixels included.
    #[test]
    fn the_merged_image_is_the_same_in_any_band_height() {
        use photocraft_doc::{Effect, Shadow};
        let mut doc = Document::new("bands", photocraft_geom::Size::new(300, 1100), ColorMode::Rgb, SampleType::U8);
        let fmt = photocraft_color::PixelFormat::RGBA8;
        for (i, y) in [240, 500, 760].into_iter().enumerate() {
            let mut l = Layer::raster(format!("blob {i}"), fmt);
            let (x, f) = (60 * i as i32, i as f32);
            l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(30 + x, y, 150 + x, y + 40), &[0.8, 0.2 * f, 0.1, 0.6 + 0.2 * f]);
            let shadow = |distance: f32, size: f32| match Effect::default_drop_shadow() {
                Effect::DropShadow(s) => Effect::DropShadow(Shadow { distance, size, angle: 90.0, use_global_light: false, ..s }),
                other => other,
            };
            l.effects.items = vec![shadow(24.0, 18.0), shadow(9.0, 40.0)];
            doc.layers.push(l);
        }
        let dfmt = doc.pixel_format();
        let tall = merged_planes_in_bands(&doc, &dfmt, false, true, photocraft_compose::BAND_PIXELS, &Interrupt::NONE);
        assert!(photocraft_compose::band_rows_for(300, (photocraft_compose::BAND_PIXELS / 300) as i32) >= 1100, "one band");
        for band_pixels in [1, 300 * 256, 300 * 512, MERGED_BAND_PIXELS] {
            let banded = merged_planes_in_bands(&doc, &dfmt, false, true, band_pixels, &Interrupt::NONE);
            assert!(banded == tall, "{band_pixels} px bands changed the merged image");
        }
        assert!(tall.1 && tall.2, "the test image has translucent pixels");
    }
}
