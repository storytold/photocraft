//! File I/O shared by the MCP server and the CLI: open/save any supported
//! format, with `.pcraft` (ZIP or directory bundle) handled natively.

use std::path::Path;

use photocraft_doc::Document;
use photocraft_format::{PcraftWriter, SaveOptions};
use photocraft_io::{BandRenderer, ExportOptions};

use crate::AutomationError;

/// Result of opening a file.
pub struct Opened {
    pub document: Document,
    pub warnings: Vec<String>,
    pub source_read_only: bool,
}

/// Decode a document that was read through a filesystem capability.
pub fn open_bytes(name: &str, bytes: &[u8]) -> Result<Opened, AutomationError> {
    open_bytes_with_options(name, bytes, &photocraft_io::ImportOptions::default())
}

/// Decode a document that was read through a filesystem capability with custom import options.
pub fn open_bytes_with_options(name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions) -> Result<Opened, AutomationError> {
    let path = Path::new(name);
    if path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(photocraft_format::EXTENSION)) {
        let mut document = photocraft_format::load_from_bytes(bytes)?;
        // Match local opens even when the bundle was renamed after it was saved.
        if let Some(file) = path.file_name().and_then(|file| file.to_str()) {
            document.name = file.to_owned();
        }
        return Ok(Opened { warnings: photocraft_io::open_warnings(&document), document, source_read_only: false });
    }
    let r = photocraft_io::import_with_options(name, bytes, opts)?;
    Ok(Opened { document: r.document, warnings: r.warnings, source_read_only: r.source_read_only })
}

/// Open a document from disk. Directory bundles and `.pcraft` ZIPs load
/// natively; everything else goes through `photocraft-io` (PSD, PNG, …).
pub fn open(path: &Path) -> Result<Opened, AutomationError> {
    open_with_options(path, &photocraft_io::ImportOptions::default())
}

/// Open a document from disk with custom import options.
pub fn open_with_options(path: &Path, opts: &photocraft_io::ImportOptions) -> Result<Opened, AutomationError> {
    open_with_raw_source(path, opts, false).map(|(opened, _)| opened)
}

/// Open through the usual streaming path and optionally retain the admitted RAW bytes for development.
pub(crate) fn open_with_raw_source(
    path: &Path,
    opts: &photocraft_io::ImportOptions,
    keep_raw_source: bool,
) -> Result<(Opened, Option<Vec<u8>>), AutomationError> {
    if path.is_dir() {
        let document = photocraft_format::load_path(path)?;
        return Ok((Opened { warnings: photocraft_io::open_warnings(&document), document, source_read_only: false }, None));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // A PSD/PSB is parsed from the open file (channel data read as it is decoded), so a CLI
    // convert or info of a 2 GB file does not hold the file in memory next to the document.
    #[cfg(any(unix, windows))]
    {
        let ctl = &photocraft_raster::Interrupt::NONE;
        let (r, source) = if keep_raw_source {
            photocraft_io::import_file_with_raw_source(&name, path, opts, ctl)
        } else {
            photocraft_io::import_file(&name, path, opts, ctl).map(|r| (r, None))
        }
        .map_err(|e| match e {
            photocraft_io::IoError::Read(msg) => AutomationError::Io(msg),
            e => e.into(),
        })?;
        Ok((Opened { document: r.document, warnings: r.warnings, source_read_only: r.source_read_only }, source))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let bytes = photocraft_format::read_file(path).map_err(|e| AutomationError::Io(format!("{}: {e}", path.display())))?;
        let opened = open_bytes_with_options(&name, &bytes, opts)?;
        let source = (keep_raw_source && opened.warnings.iter().any(|warning| warning.contains(photocraft_io::raw::DEVELOPED_NOTE))).then_some(bytes);
        Ok((opened, source))
    }
}

/// Previews for a `.pcraft` bundle.
pub fn previews(doc: &Document) -> SaveOptions {
    SaveOptions {
        thumbnail: Some(photocraft_compose::thumbnail(doc, 256)),
        composite: Some(photocraft_compose::thumbnail(doc, 1024)),
        preview_icc: Some(std::sync::Arc::new(photocraft_io::pcraft_full_composite_icc(doc))),
        ..Default::default()
    }
}

/// [`previews`], plus the full-size composite when `opts` asks for it and it can be rendered
/// ([`ExportOptions::pcraft_full_composite`]). Fails when a scratch tile of `doc` could not be
/// read while they were rendered: the previews may then hold placeholder pixels, and the
/// bundle's own scratch checks only cover reads made after it starts.
fn native_options(doc: &Document, opts: &ExportOptions) -> Result<SaveOptions, AutomationError> {
    if opts.strip_exif {
        return Err(photocraft_io::IoError::Unsupported("EXIF removal requires a flat raster output format".into()).into());
    }
    doc.scratch_health().map_err(AutomationError::Io)?;
    let generation = photocraft_raster::spill::read_error_generation();
    let mut out = previews(doc);
    if opts.pcraft_full_composite {
        out.full_composite = photocraft_io::pcraft_full_composite(doc);
        out.full_composite_icc = out.full_composite.as_ref().map(|_| photocraft_io::pcraft_full_composite_icc(doc));
    }
    photocraft_raster::spill::check_since(generation).map_err(AutomationError::Io)?;
    doc.scratch_health().map_err(AutomationError::Io)?;
    Ok(out)
}

/// Encode the name the saved native bundle will report on reopening. Save As updates
/// the session identity only *after* a successful write; without a separate snapshot
/// the manifest serializes the previous name instead.
fn named_for_output(doc: &Document, path: &str) -> Document {
    let mut named = doc.clone();
    if let Some(name) = path.rsplit(['/', '\\']).next().filter(|name| !name.is_empty()) {
        named.name = name.to_owned();
    }
    named
}

/// Save or export `doc` to `path`, choosing the format from the extension
/// (or `format_override`, an extension such as `"png"`). `writer` makes
/// repeated `.pcraft` saves incremental. Returns warnings about lost data.
pub fn save(
    doc: &Document,
    path: &Path,
    format_override: Option<&str>,
    opts: &ExportOptions,
    writer: Option<&mut PcraftWriter>,
) -> Result<Vec<String>, AutomationError> {
    save_with_renderer(doc, path, format_override, opts, writer, None)
}

/// [`save`] with an optional custom [`BandRenderer`].
pub fn save_with_renderer(
    doc: &Document,
    path: &Path,
    format_override: Option<&str>,
    opts: &ExportOptions,
    writer: Option<&mut PcraftWriter>,
    mut renderer: Option<&mut dyn BandRenderer>,
) -> Result<Vec<String>, AutomationError> {
    let mut kept = Vec::new();
    let res = save_with_renderer_keeping(doc, path, format_override, opts, writer, renderer.as_mut().map(|r| &mut **r as &mut dyn BandRenderer), &mut kept);
    if res.is_err()
        && let Some(r) = renderer
    {
        // Callers without their own store still see the reason through the renderer.
        for warning in kept {
            r.push_diagnostic(warning);
        }
    }
    res
}

/// [`save_with_renderer`] that hands the export warnings of an encode whose write then failed
/// to the caller in `kept`, independent of what the renderer does with
/// [`BandRenderer::push_diagnostic`] (the default is a no-op).
pub fn save_with_renderer_keeping(
    doc: &Document,
    path: &Path,
    format_override: Option<&str>,
    opts: &ExportOptions,
    writer: Option<&mut PcraftWriter>,
    renderer: Option<&mut dyn BandRenderer>,
    kept: &mut Vec<String>,
) -> Result<Vec<String>, AutomationError> {
    let ext = format_override
        .map(|f| f.trim_start_matches('.').to_ascii_lowercase())
        .or_else(|| path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()))
        .ok_or_else(|| AutomationError::BadRequest(format!("cannot tell the format of `{}`; pass a format", path.display())))?;
    if ext == photocraft_format::EXTENSION {
        let mut named = doc.clone();
        // Native filenames may contain a literal backslash on Unix.
        if let Some(name) = path.file_name() {
            named.name = name.to_string_lossy().into_owned();
        }
        let mut local = PcraftWriter::new();
        let w = writer.unwrap_or(&mut local);
        w.save_path(&named, path, &native_options(&named, opts)?)?;
        let mut warnings = Vec::new();
        if let Some(r) = renderer {
            warnings.push("native .pcraft format uses CPU compositor for previews".into());
            warnings.extend(r.drain_diagnostics());
        }
        return Ok(warnings);
    }
    let Some(renderer) = renderer else {
        let r = photocraft_io::export_with_renderer(doc, &ext, opts, &photocraft_raster::Interrupt::NONE, None)?;
        // Crash-safe: a failed write never destroys the previous file.
        photocraft_format::atomic_write(path, &r.bytes).map_err(|e| AutomationError::Io(e.to_string()))?;
        return Ok(r.warnings);
    };
    let r = photocraft_io::export_with_renderer(doc, &ext, opts, &photocraft_raster::Interrupt::NONE, Some(&mut *renderer))?;
    if let Err(e) = photocraft_format::atomic_write(path, &r.bytes) {
        // Encoding drained the renderer's diagnostics into `r.warnings`; hand them to the
        // caller so it can still report the adapter or fallback reason alongside the write error.
        kept.extend(kept_after_failed_write(r.warnings));
        return Err(AutomationError::Io(e.to_string()));
    }
    Ok(r.warnings)
}

/// The export warnings of an encode whose write then failed that are still worth reporting: the renderer's
/// diagnostics, not [`photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED`], which says the file was saved (#16838).
pub(crate) fn kept_after_failed_write(warnings: Vec<String>) -> impl Iterator<Item = String> {
    warnings.into_iter().filter(|w| w != photocraft_io::CONTENT_CREDENTIALS_NOT_ATTACHED)
}

/// Encode a document for a capability-scoped write. Unlike [`save`], this
/// never obtains ambient filesystem authority and emits `.pcraft` as a ZIP.
pub fn save_bytes(doc: &Document, name: &str, format_override: Option<&str>, opts: &ExportOptions) -> Result<(Vec<u8>, Vec<String>), AutomationError> {
    save_bytes_with_renderer(doc, name, format_override, opts, None)
}

/// [`save_bytes`] with an optional custom [`BandRenderer`].
pub fn save_bytes_with_renderer(
    doc: &Document,
    name: &str,
    format_override: Option<&str>,
    opts: &ExportOptions,
    renderer: Option<&mut dyn BandRenderer>,
) -> Result<(Vec<u8>, Vec<String>), AutomationError> {
    let ext = format_override
        .map(|format| format.trim_start_matches('.').to_ascii_lowercase())
        .or_else(|| Path::new(name).extension().map(|extension| extension.to_string_lossy().to_ascii_lowercase()))
        .ok_or_else(|| AutomationError::BadRequest(format!("cannot tell the format of `{name}`; pass a format")))?;
    if ext == photocraft_format::EXTENSION {
        let named = named_for_output(doc, name);
        // Encode before draining: if the options check or the encode fails, the queued
        // diagnostics stay with the renderer for the caller to report alongside the error.
        let bytes = photocraft_format::save_to_bytes(&named, &native_options(&named, opts)?)?;
        let mut warnings = Vec::new();
        if let Some(r) = renderer {
            warnings.push("native .pcraft format uses CPU compositor for previews".into());
            warnings.extend(r.drain_diagnostics());
        }
        return Ok((bytes, warnings));
    }
    // No ambient authority: a linked path inside the document must not be read and embedded.
    let opts = ExportOptions { read_linked_files: false, ..opts.clone() };
    let result = photocraft_io::export_with_renderer(doc, &ext, &opts, &photocraft_raster::Interrupt::NONE, renderer)?;
    Ok((result.bytes, result.warnings))
}

/// A document-pixel crop rectangle for headless previews (`render_preview` / `doc.render`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewRegion {
    /// Left edge in document pixels.
    pub x: i32,
    /// Top edge in document pixels.
    pub y: i32,
    /// Width in document pixels (must be greater than zero).
    pub w: u32,
    /// Height in document pixels (must be greater than zero).
    pub h: u32,
}

/// Options for headless preview rendering (`render_preview` / `doc.render`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PreviewOptions {
    /// Longest output side in pixels (default 1024; 0 = full size within the budget).
    /// Cannot be combined with `scale`.
    pub max_side: Option<u32>,
    /// Optional document-pixel crop rectangle. Clamped to the document bounds; fails if it
    /// does not intersect the document.
    pub region: Option<PreviewRegion>,
    /// Explicit output scale relative to document pixels (e.g. `1.0` for 1:1).
    /// Cannot be combined with `max_side`.
    pub scale: Option<f64>,
}

/// Output of a headless preview render.
#[derive(Debug, Clone)]
pub struct RenderedPreview {
    /// Encoded PNG bytes.
    pub png: Vec<u8>,
    /// Rendered output width in pixels.
    pub width: u32,
    /// Rendered output height in pixels.
    pub height: u32,
    /// Source document rectangle rendered (clamped to the document bounds).
    pub source: photocraft_doc::Rect,
}

/// Flattened document as PNG, scaled to fit `max_side` (0 = full size).
pub fn render_png(doc: &Document, max_side: u32) -> Result<Vec<u8>, AutomationError> {
    render_png_with_renderer(doc, max_side, None)
}

/// [`render_png`] with an optional custom [`BandRenderer`]. Preview fallback warnings are
/// queued on the renderer; use [`render_png_with_warnings`] to receive them directly.
pub fn render_png_with_renderer(doc: &Document, max_side: u32, mut renderer: Option<&mut dyn BandRenderer>) -> Result<Vec<u8>, AutomationError> {
    let (png, warnings) = render_png_with_warnings(doc, max_side, renderer.as_mut().map(|r| &mut **r as &mut dyn BandRenderer))?;
    if let Some(r) = renderer {
        for w in warnings {
            r.push_diagnostic(w);
        }
    }
    Ok(png)
}

/// [`render_png_with_renderer`] that returns the preview fallback warnings with the bytes.
pub fn render_png_with_warnings(doc: &Document, max_side: u32, renderer: Option<&mut dyn BandRenderer>) -> Result<(Vec<u8>, Vec<String>), AutomationError> {
    let opts = PreviewOptions { max_side: Some(max_side), region: None, scale: None };
    let (rendered, warnings) = render_preview_with_warnings(doc, opts, false, renderer)?;
    Ok((rendered.png, warnings))
}

/// Render the document or a cropped region at an optional scale or `max_side`, returning the
/// encoded PNG, resolved geometry, and any compositor fallback warnings.
pub fn render_preview_with_warnings(
    doc: &Document,
    opts: PreviewOptions,
    enforce_budgets: bool,
    mut renderer: Option<&mut dyn BandRenderer>,
) -> Result<(RenderedPreview, Vec<String>), AutomationError> {
    if opts.max_side.is_some() && opts.scale.is_some() {
        return Err(AutomationError::BadRequest("cannot specify both `scale` and `max_side`".into()));
    }
    if doc.size.width == 0 || doc.size.height == 0 {
        return Err(AutomationError::BadRequest("automation preview requires nonzero document dimensions".into()));
    }

    let source = match opts.region {
        Some(region) => clamp_region_to_doc(doc, region)?,
        None => doc.bounds(),
    };
    let src_w = source.width();
    let src_h = source.height();

    let (target_w, target_h, thumbnail_side) = match opts.scale {
        Some(scale) => {
            if !scale.is_finite() || scale <= 0.0 {
                return Err(AutomationError::BadRequest("scale must be a finite positive number".into()));
            }
            let tw_f = (f64::from(src_w) * scale).round();
            let th_f = (f64::from(src_h) * scale).round();
            if !tw_f.is_finite() || !th_f.is_finite() || tw_f > f64::from(u32::MAX) || th_f > f64::from(u32::MAX) {
                return Err(if enforce_budgets {
                    AutomationError::BudgetExceeded(format!("automation preview side exceeds {} pixels", crate::budgets::MAX_PREVIEW_SIDE))
                } else {
                    AutomationError::BadRequest("scaled preview dimensions overflow".into())
                });
            }
            let tw = (tw_f as u32).max(1);
            let th = (th_f as u32).max(1);
            if enforce_budgets {
                crate::budgets::check_preview_target(src_w, src_h, tw, th)?;
            }
            (tw, th, None)
        }
        None => {
            let max_side = opts.max_side.unwrap_or(1024);
            if enforce_budgets {
                crate::budgets::check_preview(src_w, src_h, max_side)?;
            }
            let side = if max_side == 0 { src_w.max(src_h) } else { max_side };
            let (tw, th) = if opts.region.is_none() {
                photocraft_compose::thumbnail_size(doc, side.max(1))
            } else {
                let longest = src_w.max(src_h).max(1);
                let ratio = (f64::from(side.max(1)) / f64::from(longest)).min(1.0);
                (((f64::from(src_w) * ratio).round() as u32).max(1), ((f64::from(src_h) * ratio).round() as u32).max(1))
            };
            (tw, th, Some(side.max(1)))
        }
    };

    let mut warnings = Vec::new();

    if opts.region.is_none()
        && let Some(r) = renderer.as_mut()
        && (target_w, target_h) == (doc.size.width, doc.size.height)
    {
        // 8-bit RGBA whatever the document's depth, like the CPU preview path: a 16-bit
        // document's preview must not be twice as large as the one it previews.
        let res = photocraft_io::export_preview_png_with_renderer(doc, Some(&mut **r));
        match res {
            Ok(res) => {
                return Ok((RenderedPreview { png: res.bytes, width: target_w, height: target_h, source }, res.warnings));
            }
            Err(photocraft_io::IoError::Cancelled) => return Err(AutomationError::Other("rendering was cancelled".into())),
            Err(e) => return Err(e.into()),
        }
    }

    if renderer.is_some() {
        if opts.region.is_some() {
            warnings.push("region previews use CPU compositor; GPU rendering applies to full-document full-size previews".into());
        } else {
            warnings.push("scaled previews and thumbnails use CPU compositor; GPU rendering applies to full-size previews".into());
        }
    }

    let img = if opts.region.is_none()
        && let Some(side) = thumbnail_side
    {
        photocraft_compose::thumbnail(doc, side)
    } else if target_w == src_w && target_h == src_h {
        photocraft_compose::render(doc, source).to_rgba8()
    } else if target_w <= src_w && target_h <= src_h {
        photocraft_compose::render_reduced_rect(doc, source, target_w, target_h).to_rgba8()
    } else {
        let full = photocraft_compose::render(doc, source).to_rgba8();
        resize_nearest_rgba8(&full, target_w, target_h)?
    };

    let width = img.width;
    let height = img.height;
    let image = photocraft_codecs::Image::from_u8(width, height, photocraft_codecs::ChannelLayout::Rgba, img.pixels)
        .map_err(|e| AutomationError::Other(e.to_string()))?;
    let png = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).map_err(|e| AutomationError::Other(e.to_string()))?;
    Ok((RenderedPreview { png, width, height, source }, warnings))
}

fn clamp_region_to_doc(doc: &Document, region: PreviewRegion) -> Result<photocraft_doc::Rect, AutomationError> {
    if region.w == 0 || region.h == 0 {
        return Err(AutomationError::BadRequest("region width and height must be greater than zero".into()));
    }
    let doc_w = i64::from(doc.size.width);
    let doc_h = i64::from(doc.size.height);
    let rx0 = i64::from(region.x);
    let ry0 = i64::from(region.y);
    let rx1 = rx0 + i64::from(region.w);
    let ry1 = ry0 + i64::from(region.h);
    let ix0 = rx0.max(0);
    let iy0 = ry0.max(0);
    let ix1 = rx1.min(doc_w);
    let iy1 = ry1.min(doc_h);
    if ix0 >= ix1 || iy0 >= iy1 {
        return Err(AutomationError::BadRequest("region does not intersect the document".into()));
    }
    let x0 = i32::try_from(ix0).map_err(|_| AutomationError::BadRequest("region coordinates out of range".into()))?;
    let y0 = i32::try_from(iy0).map_err(|_| AutomationError::BadRequest("region coordinates out of range".into()))?;
    let x1 = i32::try_from(ix1).map_err(|_| AutomationError::BadRequest("region coordinates out of range".into()))?;
    let y1 = i32::try_from(iy1).map_err(|_| AutomationError::BadRequest("region coordinates out of range".into()))?;
    Ok(photocraft_doc::Rect::new(x0, y0, x1, y1))
}

fn resize_nearest_rgba8(src: &photocraft_raster::Rgba8Image, target_w: u32, target_h: u32) -> Result<photocraft_raster::Rgba8Image, AutomationError> {
    let sw = usize::try_from(src.width).map_err(|_| AutomationError::Other("source width overflow".into()))?;
    let sh = usize::try_from(src.height).map_err(|_| AutomationError::Other("source height overflow".into()))?;
    let tw = usize::try_from(target_w).map_err(|_| AutomationError::Other("target width overflow".into()))?;
    let th = usize::try_from(target_h).map_err(|_| AutomationError::Other("target height overflow".into()))?;
    if sw == 0 || sh == 0 || tw == 0 || th == 0 {
        return Err(AutomationError::BadRequest("automation preview requires nonzero dimensions".into()));
    }
    let byte_len =
        tw.checked_mul(th).and_then(|n| n.checked_mul(4)).ok_or_else(|| AutomationError::BudgetExceeded("automation preview dimensions overflow".into()))?;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(byte_len).map_err(|e| AutomationError::Other(format!("preview allocation failed: {e}")))?;
    for y in 0..th {
        let sy = ((y as u64) * (sh as u64) / (th as u64)) as usize;
        let sy = sy.min(sh - 1);
        for x in 0..tw {
            let sx = ((x as u64) * (sw as u64) / (tw as u64)) as usize;
            let sx = sx.min(sw - 1);
            let off = (sy * sw + sx) * 4;
            if let Some(px) = src.pixels.get(off..off + 4) {
                pixels.extend_from_slice(px);
            } else {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    Ok(photocraft_raster::Rgba8Image { width: target_w, height: target_h, pixels })
}
