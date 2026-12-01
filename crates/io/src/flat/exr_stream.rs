//! A flat OpenEXR save of an RGB 32-bit document, written a band of rows at a time: the composite
//! (or the single layer) is read one band at a time, converted to linear light as
//! [`super::prepare_flat`] converts the whole image, and handed to the scanline writer row by row.
//! No full-size float composite, converted copy or channel plane is held; the encoded file is.
//!
//! The pixels are the ones [`super::export_flat`] writes through the whole-image encoder, with
//! one difference: a composite whose bottom layer isn't an opaque pixel layer keeps its alpha
//! even when every pixel turns out opaque (that is only known once the last row is written).

use craft_exr::decode::{Compression, Error as ExrError, SampleType as ExrSample, Window};
use craft_exr::write::{Channel, Metadata, Part, RowSamples, write_scanlines_with_metadata};
use photocraft_codecs::{self as codecs, ExrCompression, Format, Image, SampleType as CSample};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Document;
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::Interrupt;

use super::{BAND_BYTES, FlatSource, compact_alpha, opaque_bottom, opaque_surface, prepare_flat};
use crate::{ExportOptions, ExportResult, IoError};

const NAMES: [&str; 4] = ["R", "G", "B", "A"];

/// Whether an OpenEXR export of `doc` is written in bands: RGB documents at 32 bits per channel,
/// the documents Save As and Save a Copy offer OpenEXR for.
pub(super) fn streams(doc: &Document) -> bool {
    doc.mode == ColorMode::Rgb && doc.depth == SampleType::F32
}

/// `doc` as a single-part scanline OpenEXR, in bands of `rows` rows (0: sized to the document).
pub(super) fn export(doc: &Document, opts: &ExportOptions, ctl: &Interrupt, rows: i32) -> Result<ExportResult, IoError> {
    let mut warnings = Vec::new();
    let src = FlatSource::new(doc, &mut warnings, false, false)?;
    // The single layer keeps its alpha only when it isn't opaque, as the whole-image export
    // decides. A composite starts without alpha over an opaque bottom layer and is written again
    // with alpha when a translucent pixel shows up.
    let alpha = match src.native {
        Some(s) => !opaque_surface(s, doc.bounds()),
        None => !opaque_bottom(doc),
    };
    if let Some(r) = write(doc, &src, opts, ctl, alpha, rows, &mut warnings)? {
        return Ok(r);
    }
    write(doc, &src, opts, ctl, true, rows, &mut warnings)?.ok_or_else(|| IoError::Unsupported("OpenEXR export lost its alpha channel".into()))
}

/// One pass of [`export`]; `None` when a translucent pixel showed up without `alpha`.
fn write(
    doc: &Document,
    src: &FlatSource<'_>,
    opts: &ExportOptions,
    ctl: &Interrupt,
    alpha: bool,
    rows: i32,
    warnings: &mut Vec<String>,
) -> Result<Option<ExportResult>, IoError> {
    let (w, h) = (doc.size.width, doc.size.height);
    let layout = src.layout(alpha);
    let channels = layout.channels();
    let descriptors: Vec<Channel<'_>> = NAMES[..channels].iter().map(|&name| Channel { name, sample: ExrSample::F32 }).collect();
    let window = Window { x: 0, y: 0, width: w, height: h };
    let part = Part { name: None, data_window: window, channels: &descriptors, compression: compression(opts.encode.exr_compression) };
    let metadata = Metadata { chromaticities: opts.encode.exr_chromaticities, text_attributes: &[] };
    // Whole tiles of rows, so the compositor's bands and every OpenEXR block (at most 32 rows)
    // line up with ours.
    let tile = TILE_SIZE as usize;
    let band_rows = if rows > 0 { rows as usize } else { (BAND_BYTES / (w as usize * 16).max(1) / tile).max(1) * tile };
    let mut band = Band { y0: 0, y1: 0, samples: Vec::new() };
    let mut fidelity: Vec<String> = Vec::new();
    let (mut restart, mut failure) = (false, None);
    let mut out = std::io::Cursor::new(Vec::new());
    let written = write_scanlines_with_metadata(&mut out, window, &[part], &metadata, |_, row, channel, samples| {
        let fill = || -> Result<usize, IoError> {
            if !(band.y0..band.y1).contains(&row) {
                ctl.check().map_err(|_| IoError::Cancelled)?;
                let y0 = row - row % band_rows;
                let Some(next) = render(doc, src, alpha, y0, (y0 + band_rows).min(h as usize), &mut fidelity, opts)? else {
                    restart = true;
                    return Err(IoError::Cancelled);
                };
                band = next;
                ctl.progress(0.99 * band.y1 as f32 / h.max(1) as f32);
            }
            let RowSamples::F32(samples) = samples else { return Err(IoError::Unsupported("OpenEXR asked for a non-float channel".into())) };
            let start = (row - band.y0) * w as usize * channels;
            let values =
                band.samples.get(start..start + w as usize * channels).ok_or_else(|| IoError::Unsupported("OpenEXR row outside the rendered band".into()))?;
            for (dst, px) in samples.iter_mut().zip(values.chunks_exact(channels)) {
                *dst = px.get(channel).copied().unwrap_or_default();
            }
            Ok(samples.len())
        };
        fill().map_err(|e| {
            failure = Some(e);
            ExrError::Encode("PhotoCraft could not produce an OpenEXR row".into())
        })
    });
    if restart {
        // A translucent pixel without alpha: start again with it.
        return Ok(None);
    }
    if let Some(e) = failure {
        return Err(e);
    }
    written.map_err(|e| IoError::Unsupported(e.to_string()))?;
    warnings.extend(fidelity);
    Ok(Some(ExportResult { bytes: out.into_inner(), warnings: std::mem::take(warnings) }))
}

/// Rows `y0..y1` of the file, interleaved linear-light samples.
struct Band {
    y0: usize,
    y1: usize,
    samples: Vec<f32>,
}

/// Rows `y0..y1` read from the single layer or the composite and converted for OpenEXR. `None`
/// when a composite pixel isn't opaque but `alpha` is off.
fn render(
    doc: &Document,
    src: &FlatSource<'_>,
    alpha: bool,
    y0: usize,
    y1: usize,
    fidelity: &mut Vec<String>,
    opts: &ExportOptions,
) -> Result<Option<Band>, IoError> {
    let w = doc.size.width;
    let rect = Rect::new(0, y0 as i32, w as i32, y1 as i32);
    let layout = src.layout(alpha);
    let mut data = Vec::new();
    if let Some(s) = src.native {
        // The layer's own RGBA float samples; the alpha is dropped when the layer is opaque.
        data = s.to_interleaved(rect);
        if !alpha {
            compact_alpha(&mut data, 12, 4);
        }
    } else {
        let mut translucent = false;
        let channels = layout.channels();
        photocraft_compose::render_bands(doc, rect, rect.height() as i32, |band| -> Result<(), IoError> {
            let px = band.into_px();
            translucent |= px.iter().any(|p| p[3] < 1.0 || p[3].is_nan());
            let parts = crate::pixels::par_map(crate::pixels::bands(px.len()), |range| {
                let mut out = Vec::with_capacity(range.len() * channels * 4);
                for p in px.get(range).unwrap_or_default() {
                    for v in &p[..channels] {
                        // As the whole-image composite stores it.
                        out.extend_from_slice(&(if v.is_nan() { 0.0 } else { *v }).to_ne_bytes());
                    }
                }
                out
            });
            data.reserve(parts.iter().map(Vec::len).sum());
            for part in parts {
                data.extend_from_slice(&part);
            }
            Ok(())
        })?;
        if translucent && !alpha {
            return Ok(None);
        }
    }
    let mut band_warnings = Vec::new();
    let img = Image::from_raw(w, (y1 - y0) as u32, layout, CSample::F32, data)?.with_icc(src.icc.clone());
    let img = prepare_flat(img, Format::OpenExr, &mut band_warnings)?;
    for f in codecs::fidelity_warnings_with(&img, Format::OpenExr, &opts.encode) {
        if f.is_fatal() {
            return Err(IoError::Unsupported(f.to_string()));
        }
        let f = f.to_string();
        if !fidelity.contains(&f) {
            fidelity.push(f);
        }
    }
    let samples = img.to_f32_samples().ok_or_else(|| IoError::Unsupported("OpenEXR rows are not float samples".into()))?;
    Ok(Some(Band { y0, y1, samples }))
}

fn compression(c: ExrCompression) -> Compression {
    match c {
        ExrCompression::None => Compression::None,
        ExrCompression::Rle => Compression::Rle,
        ExrCompression::Zip1 => Compression::Zip1,
        ExrCompression::Zip16 => Compression::Zip16,
        ExrCompression::Piz => Compression::Piz,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::PixelFormat;
    use photocraft_doc::Layer;
    use photocraft_geom::Size;

    fn layer(fills: &[(Rect, [f32; 4])]) -> Layer {
        let mut layer = Layer::raster("Layer", PixelFormat::RGBA32F);
        for (rect, px) in fills {
            layer.surface_mut().unwrap().fill_rect(*rect, px);
        }
        layer
    }

    /// The image the whole-image OpenEXR export encodes for `doc`.
    fn whole_image(doc: &Document) -> Image {
        let mut warnings = Vec::new();
        let img = super::super::document_to_image_for_with_renderer(doc, &mut warnings, false, false, &Interrupt::NONE, None).unwrap();
        prepare_flat(img, Format::OpenExr, &mut warnings).unwrap()
    }

    #[test]
    fn banded_exr_holds_the_whole_image_pixels_and_reopens_as_one_flat_layer() {
        let (top, bottom) = (Rect::from_xywh(0, 0, 3, 300), Rect::from_xywh(0, 300, 3, 290));
        // Signed and HDR values, part coverage and an untouched transparent strip.
        let translucent = layer(&[(top, [-0.5, -0.025, 1.5, 0.4]), (bottom, [0.8, 0.4, 0.2, 1.0])]);
        let opaque = layer(&[(Rect::from_xywh(0, 0, 3, 600), [0.2, 0.3, 0.45, 1.0])]);
        let detail = layer(&[(Rect::from_xywh(1, 100, 2, 400), [2.0, 0.5, -0.1, 0.25])]);
        // The single layer, a composite over an opaque bottom layer, and a translucent composite.
        for layers in [vec![translucent.clone()], vec![opaque, detail.clone()], vec![translucent, detail]] {
            let mut doc = Document::new("Flat", Size::new(3, 600), ColorMode::Rgb, SampleType::F32);
            let count = layers.len();
            doc.layers = layers.into();
            let streamed = export(&doc, &ExportOptions::default(), &Interrupt::NONE, 256).unwrap();
            let decoded = codecs::decode(&streamed.bytes).unwrap();
            let whole = whole_image(&doc);
            assert_eq!(decoded.layout(), whole.layout(), "{count} layer(s)");
            assert_eq!(decoded.to_f32_samples(), whole.to_f32_samples(), "{count} layer(s)");

            // The bytes reader, and File > Open's block-by-block reader of a path.
            let mut reopened = vec![crate::import("flat.exr", &streamed.bytes).unwrap().document];
            #[cfg(any(unix, windows))]
            reopened.push(crate::exr_native::import(std::io::Cursor::new(&streamed.bytes), &Interrupt::NONE).unwrap().expect("streamed open").document);
            let samples = decoded.to_f32_samples().unwrap();
            let channels = decoded.layout().channels();
            for doc in reopened {
                assert_eq!(doc.layers.len(), 1, "{count} layer(s)");
                let surface = doc.layers[0].surface().unwrap();
                for (x, y) in [(0, 0), (2, 150), (1, 299), (2, 300), (0, 450), (2, 595)] {
                    let i = (y * 3 + x) * channels;
                    let file = samples.get(i..i + channels).unwrap();
                    let px = surface.rgba(x as i32, y as i32);
                    assert_eq!(&px[..channels], file, "{count} layer(s) at ({x}, {y})");
                }
            }
        }
    }
}
