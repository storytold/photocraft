//! A PDF opened without Import PDF answers (`photocraft-cli convert`, a plain `import`, the
//! importer when no options are given): craft-pdf (a Rust PDF reader and renderer built on
//! Hayro) rasterizes the selected pages into artboards unless a saved flat PDF reopens directly.
//!
//! Photoshop-preserved pages keep their editable layers; other selected pages are rendered.
//! The renderer's hard output bounds (8192 px per side and 64M px per page) and a document-wide
//! strip budget are respected by lowering the effective DPI. Preserved pixels are never
//! resampled: mixed imports render at their pixel scale or report an unsupported combination.
//!
//! The renderer is pure Rust and runs on every desktop platform: no shared library is loaded
//! or shipped, and a malformed file is reported as an error rather than taking the process down.
//!
//! Pages are drawn with the interpreter's default annotation settings, so annotations and
//! filled-in form fields are rendered; comments are not hidden.

use crate::{ImportOptions, ImportResult, IoError};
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

/// Preserved layers use the portable PSD decoder; raster artboards need the desktop build.
#[cfg(target_arch = "wasm32")]
pub fn import(name: &str, bytes: &[u8], opts: &ImportOptions, ctl: &Interrupt) -> Result<ImportResult, IoError> {
    ctl.check().map_err(|_| IoError::Cancelled)?;
    let pdf = super::load(bytes, None)?;
    let (page_number, last) = selected_pages(pdf.pages().len(), opts)?;
    if page_number != last {
        return Err(IoError::Unsupported("Importing several PDF artboards needs the desktop build; select one page to recover its editable layers".into()));
    }
    let page = super::page_of(&pdf, page_number)?;
    match crate::pdf_layers::import_page(&super::page_name(name, None, page_number, pdf.pages().len()), page, opts, ctl) {
        Ok(result) => Ok(result),
        Err(crate::pdf_layers::LayeredPdfError::Absent) => Err(IoError::Unsupported("PDF import needs the desktop build".into())),
        Err(error) => Err(error.into_io()),
    }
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
    // Placement without page options must report the same password request as a page open.
    let pdf = super::load(bytes, None)?;
    let total = pdf.pages().len();
    let (first, last) = selected_pages(total, opts)?;
    let page_count = last - first + 1;
    let count = page_count.min(MAX_PAGES);
    let budget = if opts.flat_max_pixel_bytes > 0 { opts.flat_max_pixel_bytes } else { DEFAULT_MAX_PIXEL_BYTES };
    let mut warnings = Vec::new();
    if first > 1 || last < total || count < page_count {
        let shown_last = first + count - 1;
        let reason = if count < page_count { " (the page limit is 16)" } else { "" };
        warnings.push(format!("PDF has {total} pages; imported pages {first}-{shown_last}{reason}"));
    }
    // Keep the ordinary one-page preservation path intact (native size, depth and resources).
    if count == 1 {
        match crate::pdf_layers::import_page(&super::page_name(name, None, first, total), &pdf.pages()[first - 1], opts, ctl) {
            Ok(mut result) => {
                result.warnings.extend(warnings);
                return Ok(result);
            }
            Err(crate::pdf_layers::LayeredPdfError::Absent) => {}
            Err(error) => return Err(error.into_io()),
        }
    }
    if opts.pdf_own_flat
        && !opts.pdf_editable
        && opts.pdf_pages.is_none()
        && let Some(flat) = super::own_flat::inspect(&pdf, ctl)
        && let Some(result) = super::own_flat::decode(super::file_name_of(name), flat, budget, ctl)?
    {
        return Ok(result);
    }
    // Probe every selected page, never only the first. Corrupt later preservation is terminal,
    // and pages outside the selected range or page cap are deliberately not decoded.
    let mut preserved = Vec::with_capacity(count);
    let mut layered_budget = crate::psd_budget::PsdMemoryEstimate::default();
    for index in 0..count {
        let page_number = first + index;
        let recovered = if count > 1 {
            match crate::pdf_layers::import_artboard_page(name, &pdf.pages()[page_number - 1], opts, ctl, &mut layered_budget) {
                Ok(result) => Some(result),
                Err(crate::pdf_layers::LayeredPdfError::Absent) => None,
                Err(error) => return Err(error.into_io()),
            }
        } else {
            None
        };
        preserved.push(recovered);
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
    let has_rendered = preserved.iter().any(Option::is_none);
    let template = preserved.iter().flatten().next().map(|result| &result.document);
    let dpi = if let Some(template) = template {
        let index = preserved.iter().position(Option::is_some).unwrap_or(0);
        let dpi = f64::from(template.size.width) / sizes[index].0 * 72.0;
        for (index, result) in preserved.iter().enumerate() {
            if let Some(result) = result {
                validate_preserved_geometry(&pdf.pages()[first - 1 + index], &result.document, sizes[index], dpi, first + index)?;
                if result.document.mode != template.mode
                    || result.document.depth != template.depth
                    || result.document.icc_profile != template.icc_profile
                    || result.document.resolution_dpi != template.resolution_dpi
                    || result.document.global_light != template.global_light
                    || result.document.text_styles != template.text_styles
                {
                    return Err(preservation_merge_error(first + index, "the pages have different colour, resolution, light or text-style settings"));
                }
            }
        }
        if has_rendered
            && (template.mode != ColorMode::Rgb
                || template.icc_profile.as_deref().is_some_and(|profile| profile.as_slice() != craft_cms::Builtin::Srgb.profile().to_bytes().as_slice()))
        {
            return Err(preservation_merge_error(first + index, "rendered pages cannot be combined with this preserved colour space"));
        }
        dpi
    } else {
        effective_dpi(requested, &sizes, u64::from(raster::MAX_SIDE), raster::MAX_PIXELS, MAX_UNION_PIXELS)
    };
    let depth = template.map_or(SampleType::U8, |document| document.depth);

    let mut doc_width: u64 = 0;
    let mut doc_height: u64 = 0;
    let mut union_pixels: u64 = 0;
    let mut retained: u64 = 0;
    for (index, &(width_pt, height_pt)) in sizes.iter().enumerate() {
        let width = page_pixels(width_pt, dpi);
        let height = page_pixels(height_pt, dpi);
        doc_width = doc_width.saturating_add(u64::from(width)).saturating_add(if index + 1 < count { u64::from(GAP) } else { 0 });
        doc_height = doc_height.max(u64::from(height));
        union_pixels = union_pixels.saturating_add(u64::from(width).saturating_mul(u64::from(height)));
        if union_pixels > MAX_UNION_PIXELS {
            return Err(preservation_merge_error(first + index, "the selected artboards exceed the document pixel limit at their preserved pixel scale"));
        }
        if preserved[index].is_none() {
            if width > raster::MAX_SIDE || height > raster::MAX_SIDE || u64::from(width) * u64::from(height) > raster::MAX_PIXELS {
                return Err(preservation_merge_error(first + index, "rendering this page at the preserved pages' pixel scale exceeds the render limits"));
            }
            // A strip position can split each local tile across two destination columns.
            let rect = Rect::from_xywh(255, 0, width, height);
            retained = retained.saturating_add(photocraft_raster::tile_storage_bytes(rect, &PixelFormat::new(ColorMode::Rgb, depth, true)));
        }
    }
    if doc_width == 0 || doc_height == 0 {
        return Err(IoError::Unsupported("PDF pages have no area".into()));
    }
    if doc_width > i32::MAX as u64 || doc_height > i32::MAX as u64 {
        return Err(IoError::Unsupported("PDF import is too large at this DPI; lower the import DPI".into()));
    }
    // Retained tiles plus the converting page's raster (4 B/px); the f32 conversion runs in
    // 256-row bands, so it adds only a constant-sized buffer rather than a second full page.
    let render_workspace = sizes
        .iter()
        .zip(&preserved)
        .filter(|(_, recovered)| recovered.is_none())
        .map(|(&(w, h), _)| {
            let width = u64::from(page_pixels(w, dpi));
            let height = u64::from(page_pixels(h, dpi));
            width.saturating_mul(height).saturating_mul(4).saturating_add(width.saturating_mul(height.min(256)).saturating_mul(16))
        })
        .max()
        .unwrap_or(0);
    let previous_total = layered_budget.total_bytes;
    layered_budget.retained_bytes = layered_budget.retained_bytes.saturating_add(retained);
    layered_budget.tile_bytes = layered_budget.tile_bytes.saturating_add(retained);
    layered_budget.workspace_bytes = layered_budget.workspace_bytes.max(render_workspace);
    layered_budget.total_bytes = layered_budget.retained_bytes.saturating_add(layered_budget.workspace_bytes);
    let estimate = layered_budget.total_bytes;
    if has_rendered && estimate > budget {
        return Err(IoError::Unsupported(format!(
            "PDF import needs about {} MB of pixel memory; the limit is {} MB (lower the import DPI)",
            estimate >> 20,
            budget >> 20
        )));
    }

    let _admission = if template.is_some() { Some(crate::pdf_layers::admit_artboard_budget(&layered_budget, previous_total, opts, ctl)?) } else { None };
    if has_rendered && (dpi - requested).abs() > 0.5 {
        let reason = if template.is_some() { "keep the preserved layers' pixel scale" } else { "fit the import limits" };
        warnings.push(format!("PDF was rendered at {:.0} dpi to {reason}", dpi.max(1.0)));
    }

    let mode = template.map_or(ColorMode::Rgb, |document| document.mode);
    let mut doc = Document::new(super::page_name(name, None, 1, 1), Size::new(doc_width as u32, doc_height as u32), mode, depth);
    doc.resolution_dpi = template.map_or(dpi as f32, |document| document.resolution_dpi);
    if let Some(template) = template {
        doc.icc_profile = template.icc_profile.clone();
        doc.global_light = template.global_light;
        doc.text_styles = template.text_styles.clone();
    }
    #[cfg(feature = "pdf-editable")]
    let mut editable_text = false;
    let mut x: u32 = 0;
    for (index, &(width_pt, height_pt)) in sizes.iter().enumerate() {
        ctl.check().map_err(|_| IoError::Cancelled)?;
        let page_number = first + index;
        let page = &pdf.pages()[page_number - 1];
        let width = page_pixels(width_pt, dpi);
        let height = page_pixels(height_pt, dpi);
        let rect = Rect::new(x as i32, 0, (x + width) as i32, height as i32);
        if let Some(mut recovered) = preserved[index].take() {
            merge_preserved_page(&mut doc, &mut recovered.document, rect, page_number, &mut warnings, ctl)?;
            warnings.extend(recovered.warnings.into_iter().map(|warning| format!("PDF page {page_number}: {warning}")));
            x = x.saturating_add(width).saturating_add(GAP);
            ctl.progress((index + 1) as f32 / count as f32);
            continue;
        }
        // Both editable extraction and raster fallback can decode images from this page.
        super::preflight(page, ctl)?;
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
        super::render_warnings(&mut warnings, page_number, rendered.diagnostics);
        ctl.check().map_err(|_| IoError::Cancelled)?;

        let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true));
        let bytes = rendered.bytes();
        // Convert and write in row bands: the f32 buffer stays bounded instead of a second
        // 16-bytes-per-pixel copy of the whole page, and cancellation is polled per band.
        const BAND_ROWS: usize = 256;
        let row_bytes = width as usize * 4;
        let band_bytes = row_bytes.saturating_mul(BAND_ROWS);
        let mut data: Vec<f32> = Vec::new();
        if data.try_reserve_exact(band_bytes.min(bytes.len())).is_err() {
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

    Ok(ImportResult { warnings, document: doc, source_read_only: true, preview_only: false })
}

/// Validates the one-based artboard range before either preservation or appearance decoding.
fn selected_pages(total: usize, opts: &ImportOptions) -> Result<(usize, usize), IoError> {
    if total == 0 {
        return Err(IoError::Unsupported("PDF has no pages".into()));
    }
    let Some((first, last)) = opts.pdf_pages else {
        return Ok((1, total));
    };
    let first = first.max(1) as usize;
    if first > total {
        return Err(IoError::Unsupported(format!("PDF page range starts at {first}, but the PDF has {total} pages")));
    }
    let last = if last == 0 { total } else { (last as usize).max(first).min(total) };
    Ok((first, last))
}

/// A combination that cannot retain the pages' native editable appearance must fail, not flatten.
#[cfg(not(target_arch = "wasm32"))]
fn preservation_merge_error(page: usize, reason: &str) -> IoError {
    IoError::Pdf(format!("PDF page {page}: {reason}; select this page alone to recover its editable layers, or choose PDF render mode"))
}

/// Preserved canvases must share one pixel scale; crop/rotation would require a lossless canvas
/// transform, not the renderer's scale-down or an assumed mapping from arbitrary PDF content.
#[cfg(not(target_arch = "wasm32"))]
fn validate_preserved_geometry(
    page: &craft_pdf::syntax::page::Page<'_>,
    document: &Document,
    points: (f64, f64),
    dpi: f64,
    page_number: usize,
) -> Result<(), IoError> {
    let info = super::page_info(page);
    if info.rotation != 0 || info.media != info.crop {
        return Err(preservation_merge_error(page_number, "cropped or rotated preserved pages cannot be combined as editable artboards"));
    }
    if !dpi.is_finite() || dpi <= 0.0 || page_pixels(points.0, dpi) != document.size.width || page_pixels(points.1, dpi) != document.size.height {
        return Err(preservation_merge_error(page_number, "the preserved canvas does not match the other pages' pixel scale"));
    }
    Ok(())
}

/// Linked paths imported from PSD are source UUIDs, not files on disk. Keep their complete
/// records (including descriptors and versioned tails), deduplicating across every linked key.
#[cfg(not(target_arch = "wasm32"))]
fn merge_preserved_linked_data(document: &mut Document, page: &Document, page_number: usize) -> Result<(), IoError> {
    use std::collections::HashMap;
    use std::sync::Arc;

    if !page.metadata.psd_global_blocks.iter().any(|(_, key, _)| craft_psd::smart::is_linked_layer_key(key)) {
        return Ok(());
    }
    let paths: std::collections::HashSet<_> = page
        .walk()
        .into_iter()
        .filter_map(|(_, _, layer)| match &layer.content {
            LayerContent::Smart(smart) => match &smart.source {
                photocraft_doc::SmartSource::Linked { path } => Some(path.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    if paths.is_empty() {
        return Ok(());
    }
    let mut selected = Vec::new();
    for (signature, key, data) in &page.metadata.psd_global_blocks {
        if !craft_psd::smart::is_linked_layer_key(key) {
            continue;
        }
        let records = crate::linked::select_items(data, &|uuid, _| paths.contains(uuid))
            .map_err(|error| preservation_merge_error(page_number, &format!("the smart-object contents cannot be combined: {error}")))?;
        let records = records.map(Arc::new).unwrap_or_else(|| data.clone());
        if !records.is_empty() {
            selected.push((*signature, *key, records));
        }
    }
    let mut known: HashMap<_, _> = document
        .metadata
        .psd_global_blocks
        .iter()
        .filter(|(_, key, _)| craft_psd::smart::is_linked_layer_key(key))
        .flat_map(|(_, _, data)| craft_psd::smart::iter_linked_records(data))
        .filter_map(|record| record.uuid.zip(record.item()))
        .collect();
    let mut additions = Vec::new();
    for (signature, key, data) in &selected {
        let mut records = Vec::new();
        let mut size = 0;
        for record in craft_psd::smart::iter_linked_records(data) {
            let Some((uuid, item)) = record.uuid.zip(record.item()) else { continue };
            if let Some(existing) = known.get(uuid) {
                if *existing != item {
                    let uuid = String::from_utf8_lossy(uuid);
                    return Err(preservation_merge_error(page_number, &format!("the pages contain conflicting smart-object source UUID {uuid}")));
                }
            } else {
                known.insert(uuid, item);
                records.push(record.raw);
                size += record.raw.len();
            }
        }
        if size == data.len() {
            additions.push((*signature, *key, data.clone()));
        } else if size != 0 {
            let mut unique = Vec::new();
            unique.try_reserve_exact(size).map_err(|_| preservation_merge_error(page_number, "not enough memory to combine smart-object contents"))?;
            for record in records {
                unique.extend_from_slice(record);
            }
            additions.push((*signature, *key, Arc::new(unique)));
        }
    }
    document.metadata.psd_global_blocks.extend(additions);
    Ok(())
}

/// Moves a page's layers into an isolated artboard and carries the resources those layers use.
/// Document-wide editing state has no single meaning across independent pages and is reported.
#[cfg(not(target_arch = "wasm32"))]
fn merge_preserved_page(
    document: &mut Document,
    page: &mut Document,
    rect: Rect,
    page_number: usize,
    warnings: &mut Vec<String>,
    ctl: &Interrupt,
) -> Result<(), IoError> {
    if page.channels.iter().any(|channel| channel.spot.is_some()) {
        return Err(preservation_merge_error(page_number, "spot channels cannot be combined across editable artboards"));
    }
    for pattern in page.patterns.drain(..) {
        if let Some(existing) = document.patterns.iter().find(|existing| existing.id == pattern.id || existing.name == pattern.name) {
            if existing != &pattern {
                return Err(preservation_merge_error(page_number, "the pages contain conflicting pattern resources"));
            }
        } else {
            document.patterns.push(pattern);
        }
    }
    merge_preserved_linked_data(document, page, page_number)?;
    for block in page.metadata.psd_global_blocks.drain(..) {
        // Patterns and text indices are regenerated on export. Linked data was merged above:
        // its payloads cannot be regenerated from the imported smart objects' UUID paths.
        if matches!(&block.1, b"Patt" | b"Pat2" | b"Pat3" | b"Txt2") || craft_psd::smart::is_linked_layer_key(&block.1) {
            continue;
        }
        if let Some(existing) = document.metadata.psd_global_blocks.iter().find(|existing| existing.1 == block.1) {
            if existing != &block {
                return Err(preservation_merge_error(page_number, "the pages contain conflicting Photoshop global resources"));
            }
        } else {
            document.metadata.psd_global_blocks.push(block);
        }
    }
    if page.metadata != photocraft_doc::Metadata::default()
        || !page.channels.is_empty()
        || !page.paths.is_empty()
        || page.work_path.is_some()
        || page.clipping_path.is_some()
        || page.selection.is_some()
        || page.quick_mask.is_some()
        || !page.notes.is_empty()
        || page.measurement != photocraft_doc::Measurement::default()
        || page.slices != photocraft_doc::Slices::default()
        || page.guides != photocraft_doc::Guides::default()
        || !page.layer_comps.is_empty()
        || page.timeline.is_some()
        || page.variables != photocraft_doc::Variables::default()
    {
        warnings.push(format!("PDF page {page_number}: document-level metadata, channels, paths and saved editing state are not combined across artboards"));
    }
    let placement = PreservedPlacement { dx: rect.x0, page: page_number, dpi: page.resolution_dpi, source: page.bounds(), destination: document.bounds() };
    let mut links = std::collections::HashMap::new();
    for layer in &mut page.layers {
        move_preserved_layer(layer, &placement, 0, &mut links, ctl)?;
    }
    let children = std::mem::take(&mut *page.layers);
    let group = Group { children, expanded: true, artboard: Some(page_artboard(rect, true)), frame_stroke: None };
    document.layers.push(Layer::new(format!("Page {page_number}"), LayerContent::Group(group)));
    Ok(())
}

/// Translates encoded surfaces without converting samples; validates even off-canvas pixels.
#[cfg(not(target_arch = "wasm32"))]
fn move_preserved_surface(surface: &mut Surface, dx: i32, page: usize) -> Result<(), IoError> {
    if dx == 0 {
        return Ok(());
    }
    let bounds = surface.tile_bounds();
    if !bounds.is_empty() && (bounds.x0.checked_add(dx).is_none() || bounds.x1.checked_add(dx).is_none()) {
        return Err(preservation_merge_error(page, "moving preserved pixels exceeds the coordinate range"));
    }
    *surface = surface.translated(dx, 0, bounds);
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
struct PreservedPlacement {
    dx: i32,
    page: usize,
    dpi: f32,
    source: Rect,
    destination: Rect,
}

/// Shape and frame paints use their outline as the linked frame, or the document otherwise.
#[cfg(not(target_arch = "wasm32"))]
fn move_preserved_paint(fill: &mut photocraft_doc::Fill, dx: i32, page: usize) -> Result<(), IoError> {
    match fill {
        photocraft_doc::Fill::Gradient { align: false, .. } => {
            return Err(preservation_merge_error(page, "canvas-aligned shape gradients cannot be combined as editable artboards"));
        }
        photocraft_doc::Fill::Pattern { link: false, phase, .. } => phase.0 += dx as f32,
        _ => {}
    }
    Ok(())
}

/// Translate canvas-relative pattern origins. A canvas-aligned gradient would change
/// scale on the wider document, so it cannot be preserved with a translation.
#[cfg(not(target_arch = "wasm32"))]
fn move_preserved_effects(layer: &mut Layer, dx: i32, page: usize) -> Result<(), IoError> {
    use photocraft_doc::{Effect, FxPaint};

    if let Some(reference) = &mut layer.effects.reference {
        reference.0 += f64::from(dx);
    }
    for effect in &mut layer.effects.items {
        let gradient = match effect {
            Effect::GradientOverlay { gradient, .. } => Some(gradient),
            Effect::OuterGlow(glow) | Effect::InnerGlow(glow) => match &mut glow.paint {
                FxPaint::Gradient(gradient) => Some(gradient),
                _ => None,
            },
            Effect::Stroke(stroke) => {
                if !stroke.fill.link {
                    stroke.fill.phase.0 += dx as f32;
                }
                match &mut stroke.paint {
                    // A plain group's stroke spans the page canvas. Even at x=0 the new
                    // artboard ancestry would make it span the group's shape instead.
                    FxPaint::Gradient(_) if matches!(layer.content, LayerContent::Group(_)) => {
                        return Err(preservation_merge_error(page, "group gradient strokes would change their frame inside an artboard"));
                    }
                    FxPaint::Gradient(gradient) => Some(gradient),
                    _ => None,
                }
            }
            Effect::PatternOverlay { link: false, phase, .. } => {
                phase.0 += dx as f32;
                None
            }
            Effect::BevelEmboss(bevel) => {
                if let Some(texture) = &mut bevel.texture
                    && !texture.link
                {
                    texture.phase.0 += dx as f32;
                }
                None
            }
            _ => None,
        };
        if gradient.is_some_and(|gradient| !gradient.align) {
            return Err(preservation_merge_error(page, "canvas-aligned gradient effects cannot be combined as editable artboards"));
        }
    }
    Ok(())
}

/// Every coordinate-bearing part of an editable layer follows its cached pixels. Features with
/// unmodelled document-coordinate payloads are rejected instead of keeping a misleading cache.
#[cfg(not(target_arch = "wasm32"))]
fn move_preserved_layer(
    layer: &mut Layer,
    placement: &PreservedPlacement,
    depth: usize,
    links: &mut std::collections::HashMap<u64, u64>,
    ctl: &Interrupt,
) -> Result<(), IoError> {
    use photocraft_doc::{Fill, LayerId, LiveShape};
    use photocraft_geom::Affine;

    let PreservedPlacement { dx, page, dpi, source, destination } = *placement;
    ctl.check().map_err(|_| IoError::Cancelled)?;
    let fill_frame = matches!(layer.content, LayerContent::Fill(_)).then(|| photocraft_compose::fill_frame(layer, source));
    move_preserved_effects(layer, dx, page)?;
    if layer.video.is_some() || layer.generative.is_some() {
        return Err(preservation_merge_error(page, "video or generative layers cannot be combined as editable artboards"));
    }
    layer.psd_id = None;
    if let Some(link) = &mut layer.link_group {
        *link = *links.entry(*link).or_insert_with(|| LayerId::fresh().0);
    }
    if let Some(bounds) = &mut layer.psd_rect {
        *bounds = Rect::new(
            bounds.x0.checked_add(dx).ok_or_else(|| preservation_merge_error(page, "moving a preserved layer exceeds the coordinate range"))?,
            bounds.y0,
            bounds.x1.checked_add(dx).ok_or_else(|| preservation_merge_error(page, "moving a preserved layer exceeds the coordinate range"))?,
            bounds.y1,
        );
    }
    let shift = Affine::translate(f64::from(dx), 0.0);
    if let Some(mask) = &mut layer.mask {
        move_preserved_surface(&mut mask.surface, dx, page)?;
    }
    if let Some(mask) = &mut layer.vector_mask {
        mask.path = mask.path.transform(&shift);
    }
    if let Some(frame) = &mut layer.frame {
        frame.transform = shift.mul(&frame.transform);
        if !frame.valid() {
            return Err(preservation_merge_error(page, "moving the preserved frame exceeds its geometry limits"));
        }
    }
    if let Some(cache) = &mut layer.fill_cache {
        move_preserved_surface(&mut cache.surface, dx, page)?;
    }
    match &mut layer.content {
        LayerContent::Raster(surface) => move_preserved_surface(surface, dx, page)?,
        LayerContent::Group(group) => {
            if let Some(stroke) = &mut group.frame_stroke {
                move_preserved_paint(&mut stroke.paint, dx, page)?;
            }
            if group.artboard.is_some() || depth + 1 >= photocraft_doc::MAX_GROUP_DEPTH {
                return Err(preservation_merge_error(page, "nested artboards or maximum-depth groups cannot be wrapped in another artboard"));
            }
            for child in &mut group.children {
                move_preserved_layer(child, placement, depth + 1, links, ctl)?;
            }
        }
        LayerContent::Text(text) => {
            text.transform = shift.mul(&text.transform);
            if dx != 0 && text.psd_raw.is_some() {
                text.psd_raw = Some(std::sync::Arc::new(
                    photocraft_text::psd::rebuild_tysh(text, dpi)
                        .ok_or_else(|| preservation_merge_error(page, "the preserved text placement could not be updated"))?,
                ));
            }
            if let Some(cache) = &mut text.cache {
                move_preserved_surface(cache, dx, page)?;
            }
        }
        LayerContent::Shape(shape) => {
            shape.path = shape.path.transform(&shift);
            if let Some(live) = &mut shape.live {
                match live {
                    LiveShape::Rect { rect, .. } | LiveShape::Ellipse { rect } | LiveShape::Polygon { rect, .. } | LiveShape::Triangle { rect, .. } => {
                        rect[0] += f64::from(dx);
                    }
                    LiveShape::Line { from, to, .. } | LiveShape::ArrowLine { from, to, .. } => {
                        from[0] += f64::from(dx);
                        to[0] += f64::from(dx);
                    }
                }
            }
            for fill in shape.fill.iter_mut().chain(shape.stroke.iter_mut().map(|stroke| &mut stroke.paint)) {
                move_preserved_paint(fill, dx, page)?;
            }
            if let Some(cache) = &mut shape.cache {
                move_preserved_surface(cache, dx, page)?;
            }
        }
        LayerContent::Smart(smart) => {
            if !smart.smart_filters.is_empty() {
                return Err(preservation_merge_error(page, "smart filters with document-coordinate data cannot be combined as editable artboards"));
            }
            smart.transform = shift.mul(&smart.transform);
            if let Some(matrix) = &mut smart.perspective {
                for column in 0..3 {
                    matrix[column] += f64::from(dx) * matrix[6 + column];
                }
            }
            if let Some(mask) = &mut smart.filter_mask {
                move_preserved_surface(&mut mask.surface, dx, page)?;
            }
            if let Some(cache) = &mut smart.cache {
                move_preserved_surface(cache, dx, page)?;
            }
        }
        LayerContent::Adjustment(_) | LayerContent::Fill(_) => {}
        LayerContent::Filter(_) => return Err(preservation_merge_error(page, "filter layers cannot be combined as editable artboards")),
    }
    if let Some(original) = fill_frame {
        let moved = photocraft_compose::fill_frame(layer, destination);
        if let LayerContent::Fill(fill) = &mut layer.content {
            match fill {
                Fill::Gradient { align, .. } if !*align || moved != original.translate(dx, 0) => {
                    return Err(preservation_merge_error(page, "canvas-sized gradient fills cannot be combined as editable artboards"));
                }
                Fill::Pattern { link, phase, .. } => {
                    phase.0 += if *link { original.x0 as f32 + dx as f32 - moved.x0 as f32 } else { dx as f32 };
                    phase.1 += if *link { original.y0 as f32 - moved.y0 as f32 } else { 0.0 };
                    if let Some(cache) = &mut layer.fill_cache {
                        cache.fill = fill.clone();
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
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

/// Renders one page, forwarding `ctl`'s cancellation to craft-pdf while it interprets content
/// (see [`super::watched`]), so a dense vector page (CAD, maps) can be stopped part-way through.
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
    super::watched(ctl, |settings| raster::render(page, cache, settings, options))
}

/// A page's artboard: white like a PDF page, or transparent for artwork with no page (an EPS).
#[cfg(not(target_arch = "wasm32"))]
fn page_artboard(rect: Rect, transparent: bool) -> Artboard {
    let mut artboard = Artboard::new(rect);
    if transparent {
        artboard.background = ArtboardBackground::Transparent;
    }
    artboard
}

/// One page's raster width or height in pixels at `dpi`, at least one.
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
    use std::sync::atomic::{AtomicUsize, Ordering};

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
