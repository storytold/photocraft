//! PDF import: craft-pdf (a Rust PDF reader and renderer built on Hayro) rasterizes the
//! selected pages into artboards. Eligible flat plain PDFs saved by PhotoCraft reopen as a
//! locked `Background` layer using the stored image.
//!
//! Raster pages only: editable text and vector import would need craft-pdf's `interpret`
//! device and is not part of this importer. The renderer's hard output bounds (8192 px per
//! side and 64M px per page) and a document-wide strip budget are respected by lowering the
//! effective DPI, so each page keeps its physical size: pixels / resolution * 72 pt.
//!
//! The renderer is pure Rust and runs on every desktop platform: no shared library is loaded
//! or shipped, and a malformed file is reported as an error rather than taking the process down.
//!
//! Pages are drawn with the interpreter's default annotation settings, so annotations and
//! filled-in form fields are rendered; comments are not hidden.

use crate::{ImportOptions, ImportResult, IoError};
#[cfg(not(target_arch = "wasm32"))]
use craft_pdf::interpret::InterpreterSettings;
#[cfg(not(target_arch = "wasm32"))]
use craft_pdf::raster::{self, RenderCache};
#[cfg(not(target_arch = "wasm32"))]
use photocraft_color::{ColorMode, PixelFormat, SampleType};
#[cfg(not(target_arch = "wasm32"))]
use photocraft_doc::{Artboard, ArtboardBackground, Document, Group, Layer, LayerContent};
#[cfg(not(target_arch = "wasm32"))]
use photocraft_geom::{Rect, Size};
use photocraft_raster::Interrupt;
#[cfg(not(target_arch = "wasm32"))]
use photocraft_raster::Surface;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

/// `%PDF-` magic. `.ai` files that start with it are PDFs and render through this importer.
#[cfg(test)]
pub fn is_pdf(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-")
}

/// PDF import is not available in the web build.
#[cfg(target_arch = "wasm32")]
pub fn import(_name: &str, _bytes: &[u8], _opts: &ImportOptions, _ctl: &Interrupt) -> Result<ImportResult, IoError> {
    Err(IoError::Unsupported("PDF import needs the desktop build".into()))
}

/// How many pages the PDF `bytes` has, without rendering any; `None` when it can't be read.
#[cfg(not(target_arch = "wasm32"))]
pub fn page_count(bytes: &[u8]) -> Option<usize> {
    craft_pdf::open_slice_with_options(bytes, None, &craft_pdf::OpenOptions::default()).ok().map(|pdf| pdf.pages().len())
}

/// The web build reads no PDF.
#[cfg(target_arch = "wasm32")]
pub fn page_count(_bytes: &[u8]) -> Option<usize> {
    None
}

/// Reopens eligible PhotoCraft flat PDFs directly or renders the selected pages as artboards.
#[cfg(not(target_arch = "wasm32"))]
pub fn import(name: &str, bytes: &[u8], opts: &ImportOptions, ctl: &Interrupt) -> Result<ImportResult, IoError> {
    import_pages(name, bytes, opts, ctl, true)
}

/// Same as [`import`] (pages stay transparent where nothing is painted, #15407), for a PDF made from
/// artwork that has no page of its own (a converted EPS).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn import_transparent(name: &str, bytes: &[u8], opts: &ImportOptions, ctl: &Interrupt) -> Result<ImportResult, IoError> {
    import_pages(name, bytes, opts, ctl, true)
}

#[cfg(not(target_arch = "wasm32"))]
fn import_pages(name: &str, bytes: &[u8], opts: &ImportOptions, ctl: &Interrupt, transparent: bool) -> Result<ImportResult, IoError> {
    /// The most pages one import renders.
    const MAX_PAGES: usize = 16;
    /// Gap between the artboards, in document pixels.
    const GAP: u32 = 80;
    /// The document-wide raster budget across every imported page, in pixels.
    const MAX_UNION_PIXELS: u64 = 200_000_000;
    /// The default pixel-memory budget when the caller sets none: a zero
    /// [`ImportOptions::flat_max_pixel_bytes`] still bounds the import.
    const DEFAULT_MAX_PIXEL_BYTES: u64 = 2 << 30;

    ctl.check().map_err(|_| IoError::Cancelled)?;
    let requested = if opts.pdf_dpi.is_finite() && opts.pdf_dpi > 0.0 { f64::from(opts.pdf_dpi) } else { 300.0 };
    let pdf = craft_pdf::open_slice_with_options(bytes, None, &craft_pdf::OpenOptions::default()).map_err(open_error)?;
    let total = pdf.pages().len();
    if total == 0 {
        return Err(IoError::Unsupported("PDF has no pages".into()));
    }
    let (first, last) = match opts.pdf_pages {
        Some((a, b)) => {
            let a = a.max(1);
            let b = if b == 0 { u32::MAX } else { b.max(a) };
            if u64::from(a) > total as u64 {
                return Err(IoError::Unsupported(format!("PDF page range starts at {a}, but the PDF has {total} pages")));
            }
            ((a as usize).min(total), (b as usize).min(total))
        }
        None => (1, total),
    };
    let page_count = last - first + 1;
    let count = page_count.min(MAX_PAGES);

    // A one-page flat plain PDF saved by PhotoCraft carries its original pixels and colour mode.
    // Recover its resolution from the image geometry and open it as a Background layer (#30991).
    // Not for contents placed into another document (`pdf_own_flat` off): those keep the page's size at `pdf_dpi`.
    if total == 1
        && opts.pdf_own_flat
        && !opts.pdf_editable
        && let Some(result) = try_import_own_flat(name, &pdf, opts, DEFAULT_MAX_PIXEL_BYTES, ctl)?
    {
        return Ok(result);
    }

    // Page sizes in points first: the effective DPI must fit the renderer's bounds without
    // changing any page's physical size.
    let mut sizes = Vec::with_capacity(count);
    for index in 0..count {
        let page = &pdf.pages()[first - 1 + index];
        let (width, height) = page.render_dimensions();
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err(IoError::Unsupported(format!("PDF page {} has no area", first + index)));
        }
        sizes.push((f64::from(width), f64::from(height)));
        ctl.check().map_err(|_| IoError::Cancelled)?;
    }
    let dpi = effective_dpi(requested, &sizes, u64::from(raster::MAX_SIDE), raster::MAX_PIXELS, MAX_UNION_PIXELS);

    let mut doc_width: u64 = 0;
    let mut doc_height: u64 = 0;
    let mut retained: u64 = 0;
    for (index, &(width_pt, height_pt)) in sizes.iter().enumerate() {
        let width = page_pixels(width_pt, dpi);
        let height = page_pixels(height_pt, dpi);
        doc_width = doc_width.saturating_add(u64::from(width)).saturating_add(if index + 1 < count { u64::from(GAP) } else { 0 });
        doc_height = doc_height.max(u64::from(height));
        let tiles_x = (u64::from(width)).div_ceil(256);
        let tiles_y = (u64::from(height)).div_ceil(256);
        retained = retained.saturating_add(tiles_x.saturating_mul(tiles_y).saturating_mul(256 * 256 * 4));
    }
    if doc_width == 0 || doc_height == 0 {
        return Err(IoError::Unsupported("PDF pages have no area".into()));
    }
    if doc_width > u64::from(u32::MAX) || doc_height > u64::from(u32::MAX) {
        return Err(IoError::Unsupported("PDF import is too large at this DPI; lower the import DPI".into()));
    }
    // Retained tiles plus the converting page's raster (4 B/px); the f32 conversion runs in
    // 256-row bands, so it adds only a constant-sized buffer rather than a second full page.
    let max_page = sizes.iter().map(|&(w, h)| u64::from(page_pixels(w, dpi)) * u64::from(page_pixels(h, dpi))).max().unwrap_or(0);
    let estimate = retained.saturating_add(max_page.saturating_mul(4));
    let budget = if opts.flat_max_pixel_bytes > 0 { opts.flat_max_pixel_bytes } else { DEFAULT_MAX_PIXEL_BYTES };
    if estimate > budget {
        return Err(IoError::Unsupported(format!(
            "PDF import needs about {} MB of pixel memory; the limit is {} MB (lower the import DPI)",
            estimate >> 20,
            budget >> 20
        )));
    }

    let mut warnings = Vec::new();
    if first > 1 || last < total || count < page_count {
        let shown_last = first + count - 1;
        let reason = if count < page_count { " (the page limit is 16)" } else { "" };
        warnings.push(format!("PDF has {total} pages; imported pages {first}-{shown_last}{reason}"));
    }
    if dpi + 0.5 < requested {
        warnings.push(format!("PDF was rendered at {:.0} dpi to fit the import limits", dpi.max(1.0)));
    }

    let mut doc = Document::new(name, Size::new(doc_width as u32, doc_height as u32), ColorMode::Rgb, SampleType::U8);
    doc.resolution_dpi = dpi as f32;
    #[cfg(feature = "pdf-editable")]
    let mut editable_text = false;
    let mut x: u32 = 0;
    for (index, &(width_pt, height_pt)) in sizes.iter().enumerate() {
        ctl.check().map_err(|_| IoError::Cancelled)?;
        let page_number = first + index;
        let page = &pdf.pages()[page_number - 1];
        let width = page_pixels(width_pt, dpi);
        let height = page_pixels(height_pt, dpi);
        // The DPI solve keeps these inside the renderer's bounds; re-check rather than panic if
        // rounding on an edge moves one pixel past them.
        if width > raster::MAX_SIDE || height > raster::MAX_SIDE || u64::from(width) * u64::from(height) > raster::MAX_PIXELS {
            return Err(IoError::Unsupported(format!("PDF page {page_number} is too large at {dpi:.0} dpi; lower the import DPI")));
        }
        let rect = Rect::new(x as i32, 0, (x + width) as i32, height as i32);
        #[cfg(feature = "pdf-editable")]
        if opts.pdf_editable {
            match crate::pdf_editable::page(page, rect, ctl) {
                Ok(layers) => {
                    if layers.iter().any(|layer| matches!(&layer.content, LayerContent::Text(_))) {
                        editable_text = true;
                    }
                    let group = Group { children: layers, expanded: true, artboard: Some(page_artboard(rect, transparent)), frame_stroke: None };
                    doc.layers.push(Layer::new(format!("Page {page_number}"), LayerContent::Group(group)));
                    x = x.saturating_add(width).saturating_add(GAP);
                    ctl.progress((index + 1) as f32 / count as f32);
                    continue;
                }
                Err(crate::pdf_editable::EditableError::Cancelled) => return Err(IoError::Cancelled),
                Err(crate::pdf_editable::EditableError::Unsupported(reason)) => {
                    warnings.push(format!("PDF page {page_number}: {reason}; the page was rasterised"));
                }
            }
        }
        #[cfg(not(feature = "pdf-editable"))]
        if opts.pdf_editable {
            warnings.push(format!("PDF page {page_number}: editable PDF import is not built into this binary; the page was rasterised"));
        }
        // A cache per page, deliberately: a shared one would keep decoded images and fonts alive
        // across up to 16 pages outside the pixel budget, and would hide an image-decode warning
        // on a later page after the page that first hit it.
        let cache = RenderCache::new();
        let options = raster::Options {
            scale: [(dpi / 72.0) as f32; 2],
            size: Some([width, height]),
            offset: [0.0, 0.0],
            // Transparent, like the reference application's PDF import: areas the page paints
            // nothing on stay clear (#15407). craft-pdf returns premultiplied RGBA8, which the
            // band conversion below un-premultiplies.
            background: [0, 0, 0, 0],
            color_replacement: None,
            // craft-pdf's own default: up to 2^31 coverage values per page.
            max_coverage: None,
            // The page's own anti-aliased edges, as before the option existed.
            hard_edges: false,
        };
        let rendered = render_page(page, &cache, &options, ctl).map_err(|error| render_error(page_number, dpi, error))?;
        if rendered.diagnostics.image_decode_failed {
            warnings.push(format!("PDF page {page_number}: an image could not be decoded and is missing"));
        }
        // craft-pdf's hayro backend does not emit this flag yet (its README says so); keep the
        // warning ready so a backend that starts reporting font substitution needs no change here.
        if rendered.diagnostics.unsupported_font {
            warnings.push(format!("PDF page {page_number}: a font could not be used and was substituted, so text may look different"));
        }
        if rendered.diagnostics.content_truncated {
            warnings.push(format!("PDF page {page_number}: some content was omitted (a decode or memory limit)"));
        }
        ctl.check().map_err(|_| IoError::Cancelled)?;

        let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
        let bytes = rendered.bytes();
        // Convert and write in row bands: the f32 buffer stays bounded instead of a second
        // 16-bytes-per-pixel copy of the whole page, and cancellation is polled per band.
        const BAND_ROWS: usize = 256;
        let row_bytes = width as usize * 4;
        let band_bytes = row_bytes.saturating_mul(BAND_ROWS);
        let mut data: Vec<f32> = Vec::new();
        if data.try_reserve_exact(band_bytes).is_err() {
            return Err(IoError::Unsupported(format!("PDF page {page_number} needs more memory than is available")));
        }
        for (band, rows) in bytes.chunks(band_bytes).enumerate() {
            ctl.check().map_err(|_| IoError::Cancelled)?;
            data.clear();
            data.extend(rows.as_chunks::<4>().0.iter().flat_map(|px| straight_rgba(px)));
            let top = (band * BAND_ROWS) as i32;
            let band_height = (rows.len() / row_bytes) as u32;
            surface.write_region(Rect::from_xywh(x as i32, top, width, band_height), &data);
        }
        let layer = Layer::new(format!("Page {page_number}"), LayerContent::Raster(surface));
        let group = Group { children: vec![layer], expanded: true, artboard: Some(page_artboard(rect, transparent)), frame_stroke: None };
        doc.layers.push(Layer::new(format!("Page {page_number}"), LayerContent::Group(group)));
        x = x.saturating_add(width).saturating_add(GAP);
        ctl.progress((index + 1) as f32 / count as f32);
    }
    #[cfg(feature = "pdf-editable")]
    if editable_text {
        warnings.push("PDF text uses fonts embedded in the PDF; it may change font when edited or reopened".into());
    }

    Ok(ImportResult { warnings, document: doc, source_read_only: false, preview_only: false })
}

/// Reads a one-page flat plain PDF written by PhotoCraft back from its stored `/Im0` image XObject
/// at its original pixel dimensions and colour mode, as a locked `Background` layer (#30991).
/// Resolution is recovered from the image geometry, accounting for the writer's rounding.
/// Returns `Ok(None)` to fall back to page rendering for other PDFs, including those with output
/// intents, artboard labels, spot plates, vector/text content, page colour-space resources,
/// annotations requiring rendering, unexpected/damaged streams, or images over the pixel-memory
/// budget.
#[cfg(not(target_arch = "wasm32"))]
fn try_import_own_flat(
    name: &str,
    pdf: &craft_pdf::syntax::Pdf,
    opts: &ImportOptions,
    default_budget: u64,
    ctl: &Interrupt,
) -> Result<Option<ImportResult>, IoError> {
    use craft_pdf::syntax::object::{Dict, Name, Stream, stream::ImageDecodeParams};
    use craft_pdf::syntax::page::Rotation;

    if pdf.metadata().creator.as_deref() != Some(b"PhotoCraft") {
        return Ok(None);
    }
    let Some(catalog) = pdf.xref().get::<Dict>(pdf.xref().root_id()) else {
        return Ok(None);
    };
    if catalog.contains_key(b"PageLabels") || catalog.contains_key(b"OutputIntents") {
        return Ok(None);
    }
    let Some(page) = pdf.pages().first() else {
        return Ok(None);
    };
    if !matches!(page.rotation(), Rotation::None) || (page.user_unit() - 1.0).abs() > 1e-6 {
        return Ok(None);
    }
    let media = page.media_box();
    let crop = page.intersected_crop_box();
    let (media_w, media_h) = (media.width(), media.height());
    if !media_w.is_finite() || !media_h.is_finite() || media_w <= 0.0 || media_h <= 0.0 {
        return Ok(None);
    }
    if (crop.x0 - media.x0).abs() > 0.05 || (crop.y0 - media.y0).abs() > 0.05 || (crop.x1 - media.x1).abs() > 0.05 || (crop.y1 - media.y1).abs() > 0.05 {
        return Ok(None);
    }
    if !own_flat_annotations_ok(page, pdf.xref()) {
        return Ok(None);
    }
    let Some(resources) = page.raw().get::<Dict>(b"Resources") else {
        return Ok(None);
    };
    // The renderer applies page defaults such as /DefaultRGB to device colours.
    if resources.contains_key(b"ColorSpace") {
        return Ok(None);
    }
    let Some(xobjects) = resources.get::<Dict>(b"XObject") else {
        return Ok(None);
    };
    if xobjects.len() != 1 || !xobjects.contains_key(b"Im0") {
        return Ok(None);
    }
    let Some((img_w_pt, img_h_pt)) = own_flat_image_transform(page, media) else {
        return Ok(None);
    };
    let Some(image) = page.resources().get_x_object(&Name::new_unescaped(b"Im0")) else {
        return Ok(None);
    };
    let dict = image.dict();
    if dict.get::<Name>(b"Subtype").as_deref() != Some(b"Image")
        || dict.get::<u32>(b"BitsPerComponent") != Some(8)
        || dict.get::<bool>(b"ImageMask").unwrap_or(false)
        || dict.contains_key(b"SMask")
        || dict.contains_key(b"Mask")
        || dict.contains_key(b"Decode")
        || dict.contains_key(b"OC")
    {
        return Ok(None);
    }
    let (Some(width), Some(height)) = (dict.get::<u32>(b"Width"), dict.get::<u32>(b"Height")) else {
        return Ok(None);
    };
    if width == 0 || height == 0 {
        return Ok(None);
    }
    let Some((mode, channels, icc)) = own_flat_color_space(dict) else {
        return Ok(None);
    };
    let dpi_x = f64::from(width) * 72.0 / img_w_pt;
    let dpi_y = f64::from(height) * 72.0 / img_h_pt;
    if !dpi_x.is_finite() || !dpi_y.is_finite() || dpi_x <= 0.0 || dpi_y <= 0.0 {
        return Ok(None);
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
        return Ok(None);
    };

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
    let budget = if opts.flat_max_pixel_bytes > 0 { opts.flat_max_pixel_bytes } else { default_budget };
    if estimate > budget {
        return Ok(None);
    }

    ctl.check().map_err(|_| IoError::Cancelled)?;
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
    doc.icc_profile = icc.map(Arc::new);
    if let Some(meta) = catalog.get::<Stream>(b"Metadata")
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
    Ok(Some(ImportResult { warnings: Vec::new(), document: doc, source_read_only: false, preview_only: false }))
}

/// Returns `true` when `page` has no annotations that require page rendering: either `/Annots` is
/// absent/empty, or every entry is a plain note annotation (`/Subtype /Text` or `/Subtype /Popup`)
/// without an `/AP` appearance dictionary, matching what PhotoCraft writes for document notes.
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
fn own_flat_color_space(dict: &craft_pdf::syntax::object::Dict<'_>) -> Option<(ColorMode, usize, Option<Vec<u8>>)> {
    use craft_pdf::syntax::object::{Name, Object, Stream};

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
            let icc = stream.decoded().ok()?.into_owned();
            Some((mode, channels, Some(icc)))
        }
        _ => None,
    }
}

/// One premultiplied RGBA8 pixel from craft-pdf as straight-alpha floats in 0..=1. A fully clear
/// pixel has no colour to recover and becomes clear black.
fn straight_rgba(px: &[u8]) -> [f32; 4] {
    let a = f32::from(px[3]) / 255.0;
    if a == 0.0 {
        return [0.0; 4];
    }
    let c = |v: u8| (f32::from(v) / 255.0 / a).min(1.0);
    [c(px[0]), c(px[1]), c(px[2]), a]
}

/// Renders one page, forwarding `ctl`'s cancellation to craft-pdf while it interprets content.
///
/// craft-pdf checks `InterpreterSettings::cancelled` between content operators, so a dense
/// vector page (CAD, maps) can be stopped part-way through. `Interrupt` is a borrowed callback
/// while the setting needs an owned flag, so a scoped watcher thread copies one into the other
/// every few milliseconds until the render returns.
#[cfg(not(target_arch = "wasm32"))]
fn render_page<'a>(
    page: &'a craft_pdf::syntax::page::Page<'a>,
    cache: &RenderCache<'a>,
    options: &raster::Options,
    ctl: &Interrupt,
) -> Result<raster::Raster, raster::Error> {
    if ctl.cancelled() {
        return Err(raster::Error::Cancelled);
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));
    let settings = InterpreterSettings { cancelled: Some(Arc::clone(&cancelled)), ..InterpreterSettings::default() };
    std::thread::scope(|scope| {
        let flag = Arc::clone(&cancelled);
        let done = Arc::clone(&finished);
        let ctl = *ctl;
        scope.spawn(move || {
            while !done.load(Ordering::Relaxed) {
                if ctl.cancelled() {
                    flag.store(true, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let rendered = raster::render(page, cache, &settings, options);
        finished.store(true, Ordering::Relaxed);
        rendered
    })
}

/// One page's raster width or height in pixels at `dpi`, at least one.
/// A page's artboard: white like a PDF page, or transparent for artwork with no page (an EPS).
#[cfg(not(target_arch = "wasm32"))]
fn page_artboard(rect: Rect, transparent: bool) -> Artboard {
    let mut artboard = Artboard::new(rect);
    if transparent {
        artboard.background = ArtboardBackground::Transparent;
    }
    artboard
}

#[cfg(not(target_arch = "wasm32"))]
fn page_pixels(points: f64, dpi: f64) -> u32 {
    (points * dpi / 72.0).round().max(1.0) as u32
}

/// The highest DPI not above `requested` that keeps every page inside the renderer's side and
/// pixel bounds and the whole strip inside `max_union_pixels`. Rendering at that DPI keeps each
/// page's physical size unchanged; unreachable bounds report 1 DPI and the render call then fails
/// with a clear message.
#[cfg(not(target_arch = "wasm32"))]
fn effective_dpi(requested: f64, sizes: &[(f64, f64)], max_side: u64, max_page_pixels: u64, max_union_pixels: u64) -> f64 {
    let mut dpi = requested.clamp(1.0, 2400.0);
    loop {
        let mut union = 0u64;
        let mut fits = true;
        for &(width_pt, height_pt) in sizes {
            let width = u64::from(page_pixels(width_pt, dpi));
            let height = u64::from(page_pixels(height_pt, dpi));
            if width > max_side || height > max_side || width.saturating_mul(height) > max_page_pixels {
                fits = false;
                break;
            }
            union = union.saturating_add(width.saturating_mul(height));
        }
        if fits && union <= max_union_pixels {
            return dpi;
        }
        if dpi <= 1.0 {
            return 1.0;
        }
        // The strip's gaps contribute a constant width, so a geometric step converges without
        // needing a closed form per page.
        dpi = (dpi * 0.9).max(1.0);
    }
}

/// Maps a craft-pdf open failure to the importer's error.
#[cfg(not(target_arch = "wasm32"))]
fn open_error(error: craft_pdf::OpenError) -> IoError {
    use craft_pdf::OpenError;
    match error {
        OpenError::InputLimit { limit } => IoError::Unsupported(format!("PDF is larger than the {limit}-byte input limit")),
        OpenError::Allocation => IoError::Unsupported("PDF needs more memory than is available".into()),
        OpenError::BackendPanic => IoError::Unsupported("PDF reader failed on this file; it may be damaged".into()),
        OpenError::Load(error) => IoError::Unsupported(format!("PDF: {error:?}")),
    }
}

/// Maps a craft-pdf render failure to the importer's error.
#[cfg(not(target_arch = "wasm32"))]
fn render_error(page: usize, dpi: f64, error: raster::Error) -> IoError {
    use raster::Error;
    match error {
        Error::Cancelled => IoError::Cancelled,
        Error::OutputLimit => IoError::Unsupported(format!("PDF page {page} is too large at {dpi:.0} dpi; lower the import DPI")),
        Error::InvalidPage => IoError::Unsupported(format!("PDF page {page} has an empty or invalid page box")),
        Error::Allocation => IoError::Unsupported(format!("PDF page {page} needs more memory than is available")),
        Error::BackendPanic => IoError::Unsupported(format!("PDF renderer failed on page {page}; it may be damaged")),
        Error::InvalidOptions | Error::BufferLength => IoError::Unsupported(format!("PDF page {page} could not be rendered")),
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::fmt::Write as _;
    use std::sync::atomic::AtomicUsize;

    use lopdf::{Document as PdfDocument, Object, Stream, dictionary};

    use super::*;

    /// #15407: craft-pdf's premultiplied pixels become straight alpha, so a half-covered edge
    /// keeps its colour instead of darkening, and clear stays clear.
    #[test]
    fn premultiplied_pixels_become_straight_alpha() {
        assert_eq!(straight_rgba(&[0, 0, 0, 0]), [0.0; 4]);
        assert_eq!(straight_rgba(&[255, 0, 0, 255]), [1.0, 0.0, 0.0, 1.0]);
        let [r, g, b, a] = straight_rgba(&[0, 0, 128, 128]);
        assert_eq!((r, g), (0.0, 0.0));
        assert!((b - 1.0).abs() < 1e-6, "half-covered blue stays full blue, got {b}");
        assert!((a - 128.0 / 255.0).abs() < 1e-6);
        assert!(straight_rgba(&[200, 0, 0, 100])[0] <= 1.0, "colour above alpha is clamped");
    }

    /// A one-page PDF whose content stream is `operators` short strokes: rendering costs time
    /// per operator, not per pixel.
    fn dense_operator_pdf(operators: usize) -> Result<Vec<u8>, lopdf::Error> {
        let mut pdf = PdfDocument::with_version("1.5");
        let pages_id = pdf.new_object_id();
        // Both coordinates repeat at the end of the grid. Reuse its exact PDF commands
        // so the cancellation case still renders the same number and order of strokes.
        const COLUMNS: usize = 200;
        const ROWS: usize = 100;
        const STROKES_PER_GRID: usize = COLUMNS * ROWS;
        let distinct_strokes = operators.min(STROKES_PER_GRID);
        let mut grid = String::with_capacity(distinct_strokes * 24);
        for i in 0..distinct_strokes {
            let x = (i % COLUMNS) as f32 * 0.5;
            let y = (i / COLUMNS) as f32 * 0.5;
            writeln!(grid, "{x:.1} {y:.1} m {:.1} {y:.1} l S", x + 0.4).map_err(std::io::Error::other)?;
        }
        let mut content = String::with_capacity(operators.saturating_mul(24));
        content.push_str("0 0 1 RG 0.5 w\n");
        for _ in 0..operators / STROKES_PER_GRID {
            content.push_str(&grid);
        }
        for stroke in grid.split_inclusive('\n').take(operators % STROKES_PER_GRID) {
            content.push_str(stroke);
        }
        let content_id = pdf.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        let page_id = pdf.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => Object::Array(vec![Object::Real(0.0), Object::Real(0.0), Object::Real(200.0), Object::Real(100.0)]),
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        pdf.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => Object::Array(vec![Object::Reference(page_id)]),
                "Count" => 1,
            }),
        );
        let catalog = pdf.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        pdf.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        pdf.save_to(&mut bytes)?;
        Ok(bytes)
    }

    /// Hundreds of thousands of path operators take far longer than the watcher's polling
    /// interval, so the interrupt lands mid-render and the page reports Cancelled. A million
    /// strokes leaves a wide margin even on a fast, optimised test build.
    #[test]
    fn a_dense_page_stops_when_the_interrupt_fires_mid_render() {
        let pdf = dense_operator_pdf(1_000_000).expect("writing the dense PDF");
        let document = craft_pdf::open_slice_with_options(&pdf, None, &craft_pdf::OpenOptions::default()).expect("the dense PDF opens");
        let cache = RenderCache::new();
        let options = raster::Options {
            scale: [1.0, 1.0],
            size: Some([200, 100]),
            offset: [0.0, 0.0],
            background: [255, 255, 255, 255],
            color_replacement: None,
            max_coverage: None,
            hard_edges: false,
        };
        let polls = AtomicUsize::new(0);
        // `render_page` checks once before spawning; the watcher then polls every 5 ms. Ten
        // polls put the cancellation about 45 ms into a render that takes much longer.
        let cancel = || polls.fetch_add(1, Ordering::SeqCst) >= 9;
        let ctl = Interrupt::cancel_only(&cancel);
        let error = match render_page(&document.pages()[0], &cache, &options, &ctl) {
            Err(error) => error,
            Ok(_) => panic!("the dense page rendered to completion before the interrupt fired"),
        };
        assert!(matches!(render_error(1, 72.0, error), IoError::Cancelled), "the render error maps to Cancelled");
        assert!(polls.load(Ordering::SeqCst) >= 10, "the watcher must keep polling the interrupt");
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "pdf_own_file_tests.rs"]
mod own_file_tests;
