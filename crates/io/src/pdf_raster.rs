//! Rasterising each page of a PDF straight to RGB8 pixels, one page at a time, for output
//! pipelines that encode a page before the next one renders (File › Automate › PDF
//! Presentation). Unlike `pdf_import` no document is built: the pages are not capped to a
//! strip of 16, and peak memory stays at one page rather than the union of all of them.
//!
//! Pages composite onto white, as the importer's do and as every PDF viewer shows them, so
//! the emitted pixels are opaque and carry no alpha. The renderer's own output bounds (8192 px
//! per side, 64M px per page) still apply per page and are met by lowering the effective DPI,
//! which keeps every page's physical size: pixels ÷ dpi × 72 pt.

use crate::IoError;
use photocraft_raster::Interrupt;

#[cfg(not(target_arch = "wasm32"))]
use craft_pdf::raster::{self, RenderCache};

/// What [`rasterize_pages`] reports back.
#[derive(Clone, Debug)]
pub struct PdfRasterReport {
    /// The dpi every page rendered at: the requested one, lowered only to fit the renderer's
    /// per-page bounds. A page's print size is pixels ÷ dpi inches either way.
    pub dpi: f64,
    /// Pages emitted through the callback.
    pub pages: usize,
    /// Pages in the document; more than `pages` when the caller's page budget truncated the run.
    pub total_pages: usize,
    /// Per-page render warnings in page order (a missing image, a substituted font).
    pub warnings: Vec<String>,
}

/// Renders the pages of the PDF in `bytes` at `dpi` (at most `max_pages` of them), calling
/// `emit(width, height, dpi, rgb)` per page in order, where `rgb` is `width × height × 3`
/// interleaved 8-bit RGB and `dpi` the resolution every page renders at (fixed before the first
/// page). An `emit` error ends the run unchanged. Pages past `max_pages` are not rendered;
/// the report says how many the document holds.
#[cfg(not(target_arch = "wasm32"))]
pub fn rasterize_pages(
    bytes: &[u8],
    dpi: f32,
    max_pages: usize,
    ctl: &Interrupt,
    emit: &mut dyn FnMut(u32, u32, f64, Vec<u8>) -> Result<(), IoError>,
) -> Result<PdfRasterReport, IoError> {
    use crate::pdf_import::{effective_dpi, open_error, page_pixels, render_error, render_page};

    ctl.check().map_err(|_| IoError::Cancelled)?;
    let requested = if dpi.is_finite() && dpi > 0.0 { f64::from(dpi) } else { 300.0 };
    let pdf = craft_pdf::open_slice_with_options(bytes, None, &craft_pdf::OpenOptions::default()).map_err(open_error)?;
    let total = pdf.pages().len();
    if total == 0 {
        return Err(IoError::Unsupported("PDF has no pages".into()));
    }
    let count = total.min(max_pages);

    // Page sizes in points first: the effective DPI must fit the renderer's bounds without
    // changing any page's physical size. Unlike the importer there is no strip union to budget:
    // one page's pixels are dropped before the next renders.
    let mut sizes = Vec::with_capacity(count);
    for page in pdf.pages().iter().take(count) {
        let (width, height) = page.render_dimensions();
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err(IoError::Unsupported("a PDF page has no area".into()));
        }
        sizes.push((f64::from(width), f64::from(height)));
        ctl.check().map_err(|_| IoError::Cancelled)?;
    }
    let dpi = effective_dpi(requested, &sizes, u64::from(raster::MAX_SIDE), raster::MAX_PIXELS, u64::MAX);

    let mut warnings = Vec::new();
    let mut emitted = 0usize;
    for (index, &(width_pt, height_pt)) in sizes.iter().enumerate() {
        ctl.check().map_err(|_| IoError::Cancelled)?;
        let page_number = index + 1;
        let page = &pdf.pages()[index];
        let width = page_pixels(width_pt, dpi);
        let height = page_pixels(height_pt, dpi);
        if width > raster::MAX_SIDE || height > raster::MAX_SIDE || u64::from(width) * u64::from(height) > raster::MAX_PIXELS {
            return Err(IoError::Unsupported(format!("PDF page {page_number} is too large at {dpi:.0} dpi; lower the import DPI")));
        }
        // A cache per page, as in the importer: a shared one would keep decoded images and fonts
        // alive across pages outside any budget.
        let cache = RenderCache::new();
        let options = raster::Options {
            scale: [(dpi / 72.0) as f32; 2],
            size: Some([width, height]),
            offset: [0.0, 0.0],
            background: [255, 255, 255, 255],
            color_replacement: None,
            max_coverage: None,
            // Keep the page's own anti-aliased edges, as the importer does.
            hard_edges: false,
        };
        let rendered = render_page(page, &cache, &options, ctl).map_err(|error| render_error(page_number, dpi, error))?;
        if rendered.diagnostics.image_decode_failed {
            warnings.push(format!("PDF page {page_number}: an image could not be decoded and is missing"));
        }
        if rendered.diagnostics.unsupported_font {
            warnings.push(format!("PDF page {page_number}: a font could not be used and was substituted, so text may look different"));
        }
        if rendered.diagnostics.content_truncated {
            warnings.push(format!("PDF page {page_number}: some content was omitted (a decode or memory limit)"));
        }
        ctl.check().map_err(|_| IoError::Cancelled)?;

        // Opaque premultiplied RGBA over white is straight RGBA with alpha 1: drop every fourth
        // byte. Cancellation is polled per row band.
        let bytes = rendered.bytes();
        let band_pixels = width as usize * 256;
        let mut rgb: Vec<u8> = Vec::new();
        if rgb.try_reserve_exact(width as usize * height as usize * 3).is_err() {
            return Err(IoError::Unsupported(format!("PDF page {page_number} needs more memory than is available")));
        }
        for band in bytes.chunks(band_pixels.max(1) * 4) {
            for px in band.as_chunks::<4>().0 {
                rgb.extend_from_slice(&px[..3]);
            }
            ctl.check().map_err(|_| IoError::Cancelled)?;
        }
        emit(width, height, dpi, rgb)?;
        emitted += 1;
        ctl.progress((index + 1) as f32 / count as f32);
    }

    Ok(PdfRasterReport { dpi, pages: emitted, total_pages: total, warnings })
}

/// PDF rasterisation is not available in the web build.
#[cfg(target_arch = "wasm32")]
pub fn rasterize_pages(
    _bytes: &[u8],
    _dpi: f32,
    _max_pages: usize,
    _ctl: &Interrupt,
    _emit: &mut dyn FnMut(u32, u32, f64, Vec<u8>) -> Result<(), IoError>,
) -> Result<PdfRasterReport, IoError> {
    Err(IoError::Unsupported("PDF rasterisation needs the desktop build".into()))
}
