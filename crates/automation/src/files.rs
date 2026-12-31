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

/// Flattened document as PNG, scaled to fit `max_side` (0 = full size). The PNG carries no colour profile, so what
/// reads it takes it as sRGB: a document in another profile (its embedded one, else the built-in working space of its
/// mode) is converted to sRGB, as the canvas converts it for an sRGB display. View settings (the monitor profile,
/// Proof Colors, 32-bit preview options) are not applied. A preview that could not be converted keeps the document's
/// values. This function does not report that: [`render_png_with_warnings`] returns the warning, and
/// [`render_png_with_renderer`] queues it on its renderer.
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
    use photocraft_engine::color_cmds::{composite_profile, document_profile};
    render_png_in(doc, || document_profile(doc), &composite_profile(doc), max_side, renderer)
}

/// [`render_png_with_warnings`] in the profiles the session shows the document in, which for an untagged document
/// follow Color Settings ([`crate::Headless::render_png`]): `composite` describes its composite, and `profile` returns
/// the profile the document itself is taken in. `profile` is called for a gray document only.
pub(crate) fn render_png_in(
    doc: &Document,
    profile: impl FnOnce() -> std::sync::Arc<craft_cms::Profile>,
    composite: &craft_cms::Profile,
    max_side: u32,
    mut renderer: Option<&mut dyn BandRenderer>,
) -> Result<(Vec<u8>, Vec<String>), AutomationError> {
    let side = if max_side == 0 { doc.size.width.max(doc.size.height) } else { max_side };
    let full_size = photocraft_compose::thumbnail_size(doc, side.max(1)) == (doc.size.width, doc.size.height);
    let mut warnings = Vec::new();
    let unconverted = |e: craft_cms::CmsError| format!("preview keeps the document's colour values: they could not be converted to sRGB ({e})");
    let gray = photocraft_engine::color_cmds::mode_space(doc.mode) == craft_cms::ColorSpace::Gray;
    // The engine takes a gray profile it cannot view as RGB as sGray (`composite_profile`), on the canvas too, so
    // such a document is not converted either.
    if gray && profile().gray_as_rgb().is_none() {
        warnings.push("preview keeps the document's colour values: its gray profile cannot be converted and is taken as sGray".into());
    }
    let to_srgb = srgb_transform(composite, gray).unwrap_or_else(|e| {
        warnings.push(unconverted(e));
        None
    });

    // `export_preview_png_with_renderer` writes the renderer's bands as they are, in the document's values, so it
    // serves only a composite that needs no conversion.
    if to_srgb.is_none()
        && full_size
        && let Some(r) = renderer.as_mut()
    {
        // 8-bit RGBA whatever the document's depth, like the CPU preview path: a 16-bit
        // document's preview must not be twice as large as the one it previews.
        let res = photocraft_io::export_preview_png_with_renderer(doc, Some(&mut **r));
        match res {
            Ok(res) => {
                warnings.extend(res.warnings);
                return Ok((res.bytes, warnings));
            }
            Err(photocraft_io::IoError::Cancelled) => return Err(AutomationError::Other("rendering was cancelled".into())),
            Err(e) => return Err(e.into()),
        }
    }

    if renderer.is_some() {
        warnings.push(if full_size {
            "previews converted to sRGB use CPU compositor; GPU rendering applies to full-size previews that need no conversion".into()
        } else {
            "scaled previews and thumbnails use CPU compositor; GPU rendering applies to full-size previews".into()
        });
    }

    let img = {
        let mut buf = photocraft_compose::thumbnail_buffer(doc, side.max(1));
        if let Some(transform) = to_srgb {
            // A 32-bit document can hold samples that are not finite, and one of them would make the pixel's other
            // channels NaN in the transform's matrix. NaN stays black, as it is without the conversion, and the rest
            // is capped at the largest half float, as the canvas caps it, so a sample past white stays white.
            for px in &mut buf.px {
                for sample in &mut px[..3] {
                    let v = *sample;
                    *sample = if v.is_nan() { 0.0 } else { v.clamp(-65504.0, 65504.0) };
                }
            }
            if let Err(e) = transform.apply(buf.px.as_flattened_mut(), 4) {
                warnings.push(unconverted(e));
            }
        }
        buf.to_rgba8()
    };
    let image = photocraft_codecs::Image::from_u8(img.width, img.height, photocraft_codecs::ChannelLayout::Rgba, img.pixels)
        .map_err(|e| AutomationError::Other(e.to_string()))?;
    let png = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).map_err(|e| AutomationError::Other(e.to_string()))?;
    Ok((png, warnings))
}

/// The transform from a composite described by `composite` to sRGB, with the canvas's intent and black point
/// compensation; `None` when it holds sRGB colours already and stays as it is. A `gray` document is judged on its
/// neutral axis, as the canvas judges it: it does when its curve is the sRGB one (sGray), whatever its view as RGB
/// makes of other colours.
fn srgb_transform(composite: &craft_cms::Profile, gray: bool) -> Result<Option<std::sync::Arc<craft_cms::Transform>>, craft_cms::CmsError> {
    use photocraft_engine::display_color::{DISPLAY_BPC, DISPLAY_INTENT};
    let srgb = craft_cms::Builtin::Srgb.profile();
    let sgray = if gray { craft_cms::Builtin::SGray.profile().gray_as_rgb() } else { None };
    if composite.same_colors(sgray.as_ref().unwrap_or(srgb)) {
        return Ok(None);
    }
    let options = craft_cms::TransformOptions { intent: DISPLAY_INTENT, bpc: DISPLAY_BPC, ..Default::default() };
    craft_cms::cached(composite, srgb, options).map(Some)
}
