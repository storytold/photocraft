//! Reopen PhotoCraft's plain flat PDFs with their original pixels, profile and resolution (#30991).
use std::sync::Arc;

use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::object::{Dict, Name, Stream, stream::ImageDecodeParams};
use craft_pdf::syntax::page::Rotation;
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_geom::{Rect, Size};
use photocraft_raster::{Interrupt, Surface};

use crate::{ImportResult, IoError};

pub(super) struct FlatImage<'a> {
    image: Stream<'a>,
    catalog: Dict<'a>,
    width: u32,
    height: u32,
    mode: ColorMode,
    channels: usize,
    icc: Option<Stream<'a>>,
    dpi: f64,
}

pub(super) fn marked(pdf: &Pdf) -> bool {
    pdf.metadata().creator.as_deref() == Some(b"PhotoCraft")
}

/// Check the writer's template without decoding pixels or profiles. The dialog probe and the
/// actual open must agree: a creator tag alone cannot discard annotations or page transforms.
pub(super) fn inspect<'a>(pdf: &'a Pdf, ctl: &Interrupt) -> Option<FlatImage<'a>> {
    if pdf.pages().len() != 1 || !marked(pdf) {
        return None;
    }
    let catalog = pdf.xref().get::<Dict>(pdf.xref().root_id())?;
    if catalog.contains_key(b"PageLabels") || catalog.contains_key(b"OutputIntents") {
        return None;
    }
    let page = pdf.pages().first()?;
    // A saved composite must never hide editable layers or damaged preservation data.
    if !matches!(crate::pdf_layers::preservation_status(page), Err(crate::pdf_layers::LayeredPdfError::Absent)) {
        return None;
    }
    if !matches!(page.rotation(), Rotation::None) || (page.user_unit() - 1.0).abs() > 1e-6 {
        return None;
    }
    let media = page.media_box();
    let crop = page.intersected_crop_box();
    let (media_w, media_h) = (media.width(), media.height());
    if !media_w.is_finite() || !media_h.is_finite() || media_w <= 0.0 || media_h <= 0.0 {
        return None;
    }
    if (crop.x0 - media.x0).abs() > 0.05 || (crop.y0 - media.y0).abs() > 0.05 || (crop.x1 - media.x1).abs() > 0.05 || (crop.y1 - media.y1).abs() > 0.05 {
        return None;
    }
    if !own_flat_annotations_ok(page, pdf.xref()) {
        return None;
    }
    let resources = page.raw().get::<Dict>(b"Resources")?;
    // The renderer applies page defaults such as /DefaultRGB to device colours.
    if resources.contains_key(b"ColorSpace") {
        return None;
    }
    let xobjects = resources.get::<Dict>(b"XObject")?;
    if xobjects.len() != 1 {
        return None;
    }
    let image = xobjects.get::<Stream>(b"Im0")?;
    let dict = image.dict();
    if dict.get::<Name>(b"Subtype").as_deref() != Some(b"Image")
        || dict.get::<u32>(b"BitsPerComponent") != Some(8)
        || dict.get::<bool>(b"ImageMask").unwrap_or(false)
        || dict.contains_key(b"SMask")
        || dict.contains_key(b"Mask")
        || dict.contains_key(b"Decode")
        || dict.contains_key(b"OC")
    {
        return None;
    }
    let width = dict.get::<u32>(b"Width")?;
    let height = dict.get::<u32>(b"Height")?;
    if width == 0 || height == 0 {
        return None;
    }
    let (mode, channels, icc) = own_flat_color_space(dict)?;
    super::codec_check(page, ctl).ok()?;
    let (img_w_pt, img_h_pt) = own_flat_image_transform(page, media)?;
    let dpi_x = f64::from(width) * 72.0 / img_w_pt;
    let dpi_y = f64::from(height) * 72.0 / img_h_pt;
    if !dpi_x.is_finite() || !dpi_y.is_finite() || dpi_x <= 0.0 || dpi_y <= 0.0 {
        return None;
    }
    // The plain PDF writer rounds each image scale to 0.001 pt, so a whole DPI could have produced
    // both scales when it lies in the DPI range allowed by each axis. Prefer the whole DPI nearest
    // the longer axis' estimate within the intersection of those ranges.
    let dpi = if width >= height { dpi_x } else { dpi_y };
    let (mut lo, mut hi) = (0.0_f64, f64::INFINITY);
    for (pixels, points) in [(width, img_w_pt), (height, img_h_pt)] {
        let px_pt = f64::from(pixels) * 72.0;
        lo = lo.max(px_pt / (points + 0.0005));
        if points > 0.0005 {
            hi = hi.min(px_pt / (points - 0.0005));
        }
    }
    let (first, last) = ((lo - 1e-9).ceil().max(1.0), (hi + 1e-9).floor());
    let dpi = if first <= last {
        dpi.round().clamp(first, last)
    } else if (dpi_x - dpi_y).abs() <= dpi_x.max(dpi_y) * 0.01 + 0.5 {
        dpi
    } else {
        return None;
    };
    Some(FlatImage { image, catalog, width, height, mode, channels, icc, dpi })
}

/// If the stored image exceeds the pixel budget or cannot be decoded, render the page instead.
pub(super) fn decode(name: &str, flat: FlatImage<'_>, budget: u64, ctl: &Interrupt) -> Result<Option<ImportResult>, IoError> {
    let FlatImage { image, catalog, width, height, mode, channels, icc, dpi } = flat;
    const BAND_ROWS: usize = 256;
    let out_channels = channels + 1;
    let band_rows = BAND_ROWS.min(height as usize);
    let Some(expected_bytes_u64) = u64::from(width).checked_mul(u64::from(height)).and_then(|p| p.checked_mul(channels as u64)) else {
        return Ok(None);
    };
    let Ok(expected_bytes) = usize::try_from(expected_bytes_u64) else {
        return Ok(None);
    };
    let tiles_x = u64::from(width).div_ceil(256);
    let tiles_y = u64::from(height).div_ceil(256);
    let surface_bytes = tiles_x.saturating_mul(tiles_y).saturating_mul(256 * 256).saturating_mul(out_channels as u64);
    let band_buf_bytes =
        u64::from(width).saturating_mul(out_channels as u64).saturating_mul(band_rows as u64).saturating_mul(std::mem::size_of::<f32>() as u64);
    let estimate = surface_bytes.saturating_add(expected_bytes_u64).saturating_add(band_buf_bytes);
    if estimate > budget {
        return Ok(None);
    }

    ctl.check().map_err(|_| IoError::Cancelled)?;
    // The template excludes masks, but codec headers can still exceed the declared dimensions.
    super::part_of(&image, "the saved PDF image")?.fits()?;
    let icc = match icc {
        Some(profile) => match profile.decoded() {
            Ok(bytes) => Some(Arc::new(bytes.into_owned())),
            Err(_) => return Ok(None),
        },
        None => None,
    };
    let decoded = match image.decoded_image(&ImageDecodeParams {
        is_indexed: false,
        bpc: Some(8),
        num_components: Some(channels as u8),
        target_dimension: None,
        width,
        height,
    }) {
        Ok(decoded) if decoded.data.len() == expected_bytes => decoded.data,
        _ => return Ok(None),
    };

    let Some(in_row_bytes) = (width as usize).checked_mul(channels) else {
        return Ok(None);
    };
    let Some(in_band_bytes) = in_row_bytes.checked_mul(band_rows) else {
        return Ok(None);
    };
    let Some(out_band_len) = (width as usize).checked_mul(out_channels).and_then(|n| n.checked_mul(band_rows)) else {
        return Ok(None);
    };
    let mut data: Vec<f32> = Vec::new();
    if data.try_reserve_exact(out_band_len).is_err() {
        return Err(IoError::Unsupported("PDF page needs more memory than is available".into()));
    }
    let mut surface = Surface::new(PixelFormat::new(mode, SampleType::U8, true));
    for (band, rows) in decoded.chunks(in_band_bytes).enumerate() {
        ctl.check().map_err(|_| IoError::Cancelled)?;
        data.clear();
        for px in rows.chunks_exact(channels) {
            for &sample in px {
                data.push(f32::from(sample) / 255.0);
            }
            data.push(1.0);
        }
        let top = (band * band_rows) as i32;
        let band_height = (rows.len() / in_row_bytes) as u32;
        surface.write_region(Rect::from_xywh(0, top, width, band_height), &data);
    }

    let mut doc = Document::new(name, Size::new(width, height), mode, SampleType::U8);
    doc.resolution_dpi = dpi as f32;
    doc.icc_profile = icc;
    if let Some(meta) = catalog.get::<Stream>(b"Metadata")
        && super::not_image_coded(&meta, "PDF metadata").is_ok()
        && super::content_bounded(&meta, "PDF metadata").is_ok()
        && let Ok(raw) = meta.decoded()
        && let Ok(text) = std::str::from_utf8(&raw)
    {
        doc.metadata.xmp = Some(Arc::from(text));
    }
    let mut bg = Layer::new("Background", LayerContent::Raster(surface));
    bg.locks.transparency = true;
    bg.locks.position = true;
    doc.layers.push(bg);
    ctl.progress(1.0);
    Ok(Some(ImportResult { warnings: Vec::new(), document: doc, source_read_only: true, preview_only: false }))
}

/// Returns `true` when `page` has no annotations that require page rendering: either `/Annots` is
/// absent/empty, or every entry is a plain note annotation (`/Subtype /Text` or `/Subtype /Popup`)
/// without an `/AP` appearance dictionary, matching what PhotoCraft writes for document notes.
fn own_flat_annotations_ok(page: &craft_pdf::syntax::page::Page<'_>, xref: &craft_pdf::syntax::xref::XRef) -> bool {
    use craft_pdf::syntax::object::{Array, Dict, MaybeRef, Name, Object};

    if !page.raw().contains_key(b"Annots") {
        return true;
    }
    let Some(annots) = page.raw().get::<Array>(b"Annots") else {
        return false;
    };
    for item in annots.raw_iter() {
        let annot = match item {
            MaybeRef::Ref(r) => match xref.get::<Dict>(r.into()) {
                Some(d) => d,
                None => return false,
            },
            MaybeRef::NotRef(Object::Dict(d)) => d,
            MaybeRef::NotRef(_) => return false,
        };
        if annot.contains_key(b"AP") {
            return false;
        }
        let Some(subtype) = annot.get::<Name>(b"Subtype") else {
            return false;
        };
        if !matches!(subtype.as_ref(), b"Text" | b"Popup") {
            return false;
        }
    }
    true
}

/// Verifies that `page`'s content stream draws only the PhotoCraft flat-page template (optional
/// white paper fill, `/Im0` covering the page, and an optional empty marks graphics-state block)
/// and returns `/Im0`'s drawn width and height in points.
fn own_flat_image_transform(page: &craft_pdf::syntax::page::Page<'_>, media: craft_pdf::syntax::object::Rect) -> Option<(f64, f64)> {
    use craft_pdf::syntax::content::ops::TypedInstruction;

    enum FlatOp {
        Save,
        Restore,
        WhiteFill,
        Rect,
        Fill,
        Transform([f64; 6]),
        DrawIm0,
        StrokeGray,
        LineWidth,
    }

    let mut ops = Vec::with_capacity(14);
    let mut iter = page.typed_operations();
    while let Some(inst) = iter.next() {
        if ops.len() >= 16 {
            return None;
        }
        let op = match inst {
            TypedInstruction::SaveState(_) => FlatOp::Save,
            TypedInstruction::RestoreState(_) => FlatOp::Restore,
            TypedInstruction::NonStrokeColorDeviceGray(g) if (g.0.as_f64() - 1.0).abs() < 1e-6 => FlatOp::WhiteFill,
            TypedInstruction::RectPath(_) => FlatOp::Rect,
            TypedInstruction::FillPathNonZero(_) => FlatOp::Fill,
            TypedInstruction::Transform(t) => FlatOp::Transform([t.0.as_f64(), t.1.as_f64(), t.2.as_f64(), t.3.as_f64(), t.4.as_f64(), t.5.as_f64()]),
            TypedInstruction::XObject(x) if x.0.as_ref() == b"Im0" => FlatOp::DrawIm0,
            TypedInstruction::StrokeColorDeviceGray(_) => FlatOp::StrokeGray,
            TypedInstruction::LineWidth(_) => FlatOp::LineWidth,
            _ => return None,
        };
        ops.push(op);
    }

    let rest = match ops.as_slice() {
        [FlatOp::Save, FlatOp::WhiteFill, FlatOp::Rect, FlatOp::Fill, FlatOp::Restore, tail @ ..] => tail,
        all => all,
    };
    let ([a, b, c, d, e, f], tail) = match rest {
        [FlatOp::Save, FlatOp::Transform(m), FlatOp::DrawIm0, FlatOp::Restore, tail @ ..] => (*m, tail),
        _ => return None,
    };
    match tail {
        [] | [FlatOp::Save, FlatOp::StrokeGray, FlatOp::LineWidth, FlatOp::Restore] => {}
        _ => return None,
    }
    if !a.is_finite()
        || !d.is_finite()
        || a <= 0.0
        || d <= 0.0
        || b != 0.0
        || c != 0.0
        || (e - media.x0).abs() > 0.05
        || (f - media.y0).abs() > 0.05
        || (a - media.width()).abs() > 0.05
        || (d - media.height()).abs() > 0.05
    {
        return None;
    }
    Some((a, d))
}

/// Reads the colour mode, channel count and optional embedded ICC profile from `/Im0`'s
/// `/ColorSpace` entry.
fn own_flat_color_space<'a>(dict: &Dict<'a>) -> Option<(ColorMode, usize, Option<Stream<'a>>)> {
    use craft_pdf::syntax::object::Object;

    match dict.get::<Object>(b"ColorSpace")? {
        Object::Name(name) => match name.as_ref() {
            b"DeviceGray" => Some((ColorMode::Grayscale, 1, None)),
            b"DeviceRGB" => Some((ColorMode::Rgb, 3, None)),
            b"DeviceCMYK" => Some((ColorMode::Cmyk, 4, None)),
            _ => None,
        },
        Object::Array(array) => {
            let mut entries = array.flex_iter();
            let tag = entries.next::<Name>()?;
            if tag.as_ref() != b"ICCBased" {
                return None;
            }
            let stream = entries.next::<Stream>()?;
            if entries.next::<Object>().is_some() {
                return None;
            }
            let (mode, channels) = match stream.dict().get::<u32>(b"N")? {
                1 => (ColorMode::Grayscale, 1),
                3 => (ColorMode::Rgb, 3),
                4 => (ColorMode::Cmyk, 4),
                _ => return None,
            };
            Some((mode, channels, Some(stream)))
        }
        _ => None,
    }
}
