use super::paths::{file_name, read_file, stem, template_name};
use super::{Arc, ColorMode, Document, EngineError, Layer, LayerContent, LayerId, PixelFormat, PlaceSteps, Result, Session, Value, json, str_param};
use crate::color_cmds::ColorExt;
use crate::prefs::{RawDefaults, RawResolutionUnit};

#[cfg(test)]
#[path = "place_locked_frame_tests.rs"]
mod place_locked_frame_tests;

#[cfg(test)]
#[path = "place_into_frame_tests.rs"]
mod place_into_frame_tests;

#[cfg(test)]
#[path = "place_linked_into_frame_tests.rs"]
mod place_linked_into_frame_tests;

/// Replace only the file choice before either authorization gate; malformed params stay invalid.
pub(crate) fn batch_open_params(s: &Session, id: &str, params: &Value) -> Option<Value> {
    let binding = s.batch_open.as_ref()?;
    if !matches!(id, "file.openAs" | "file.openExrParts") || !(params.is_object() || params.is_null()) {
        return None;
    }
    let mut effective = if params.is_null() { super::json!({}) } else { params.clone() };
    effective.as_object_mut()?.insert("path".into(), Value::String(binding.path.clone()));
    Some(effective)
}

/// Keep import warnings and the applied color policy when only profile questions are suppressed.
pub(crate) fn batch_open_notice(s: &mut Session, name: &str, warnings: &[String], color: &Value) {
    if let Some(notices) = &mut s.batch_open_notices {
        notices.push(json!({"file":name,"warnings":warnings,"color":color}));
    }
}

/// Record provenance after a redirected native Open succeeds, including repeated Opens.
pub(crate) fn remember_batch_open(s: &mut Session) {
    let opened = s.active().map(|st| (st.doc.id, st.source_read_only));
    if let (Some(binding), Some((id, read_only))) = (&mut s.batch_open, opened) {
        binding.sources.push(id);
        binding.read_only |= read_only;
    }
}

pub(crate) fn import(name: &str, bytes: &[u8]) -> Result<Document> {
    import_with_options(name, bytes, &photocraft_io::ImportOptions::default())
}

/// [`import`] for a file that becomes a smart object's contents, or pixels placed as one would be: an SVG keeps one
/// pixel to each unit ([`photocraft_io::ImportOptions::svg_unit_pixels`]), the size smart objects render it at, and a
/// PDF page has its size at the import resolution ([`photocraft_io::ImportOptions::pdf_own_flat`] off).
pub(crate) fn import_placed(name: &str, bytes: &[u8]) -> Result<Document> {
    import_placed_with_options(name, bytes, &photocraft_io::ImportOptions::default())
}

/// [`import_placed`] with persisted source settings and the same import admission checks.
pub(crate) fn import_placed_with_options(name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions) -> Result<Document> {
    let opts = photocraft_io::ImportOptions { svg_unit_pixels: true, pdf_own_flat: false, ..opts.clone() };
    import_with_options(name, bytes, &opts)
}

/// [`import`] with the caller's import settings. Footage passes its PSD/layered-TIFF memory limit,
/// so a frame import cannot bypass the admission the rest of the open path applies.
pub(crate) fn import_with_options(name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions) -> Result<Document> {
    import_result_with(name, bytes, opts).map(|r| r.document)
}

/// [`import`] for a file that becomes a document of its own (Revert, Load Files into Stack;
/// Batch's scratch sessions use [`import_at_raw_ppi`]): a developed raw gets Preferences › Raw
/// Defaults › Resolution, as it does through File › Open.
pub(crate) fn import_opened(s: &Session, name: &str, bytes: &[u8]) -> Result<Document> {
    // Only the orientation setting is carried over (#25913): File › Open reads it, so a Revert or a stack
    // opens the file as the first open did. The other import settings keep today's defaults here.
    let opts = photocraft_io::ImportOptions { ignore_rotation: s.prefs().file_handling.ignore_rotation_metadata, ..Default::default() };
    let r = import_result_with(name, bytes, &opts)?;
    let mut doc = r.document;
    raw_resolution(raw_open_resolution(s), &r.warnings, &mut doc);
    Ok(doc)
}

pub(super) fn import_at_raw_ppi(raw_ppi: f64, name: &str, bytes: &[u8]) -> Result<Document> {
    import_source_at_raw_ppi(raw_ppi, name, bytes).map(|(doc, _)| doc)
}

/// [`import_at_raw_ppi`], also telling whether the source must not be replaced by a save
/// (`ImportResult::source_read_only`: Affinity, Krita, XCF, PDN, whatever its extension says).
pub(super) fn import_source_at_raw_ppi(raw_ppi: f64, name: &str, bytes: &[u8]) -> Result<(Document, bool)> {
    let r = import_result(name, bytes)?;
    let mut doc = r.document;
    raw_resolution(raw_ppi, &r.warnings, &mut doc);
    Ok((doc, r.source_read_only))
}

fn import_result(name: &str, bytes: &[u8]) -> Result<photocraft_io::ImportResult> {
    import_result_with(name, bytes, &photocraft_io::ImportOptions::default())
}

/// The one import path every caller shares: allocation checkpoint, native `.pcraft` and format
/// dispatch through `photocraft_io::import_with_options`, typed memory refusals, and the
/// preview-only refusal wherever the import came from.
pub(super) fn import_result_with(name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions) -> Result<photocraft_io::ImportResult> {
    import_result_for_open(name, bytes, opts).map(|(r, _)| r)
}

/// [`import_result_with`], also telling whether a PSD/PSB had damaged data it recovered from, as
/// File › Open's job learns it (`photocraft_io::import_for_open`), so an interactive caller can ask.
pub(super) fn import_result_for_open(name: &str, bytes: &[u8], opts: &photocraft_io::ImportOptions) -> Result<(photocraft_io::ImportResult, bool)> {
    crate::allocation::checkpoint("importing document")?;
    let (r, damaged) = photocraft_io::import_for_open(name, bytes, opts).map_err(|e| crate::error::io_open_error(name, e))?;
    // Auxiliary imports return only a document and cannot surface the preview's fidelity warning.
    // Open has its own warning-preserving path; never silently place or process a thumbnail.
    if r.preview_only {
        return Err(EngineError::Other(format!(
            "{name}: only this Affinity file's embedded preview could be read; open it with File › Open to see the warning, or export PSD or PNG from Affinity before using it here"
        )));
    }
    Ok((r, damaged))
}

// ---------- close / revert / save a copy / open as ----------

/// `file.closeAll`: close every document, freeing each off the calling thread.
pub(super) fn close_all(s: &mut Session) -> Result<Value> {
    let n = s.documents().len();
    while !s.documents().is_empty() {
        s.close_and_release(s.documents().len() - 1);
    }
    Ok(json!({"closed": n}))
}

/// `file.closeOthers`: close every document but the one asked for (the active one by default),
/// freeing each off the calling thread.
pub(super) fn close_others(s: &mut Session, p: &Value) -> Result<Value> {
    let keep = p.get("document").and_then(Value::as_u64).map(|v| v as usize).or(s.active_index()).ok_or(EngineError::NoDocument)?;
    if keep >= s.documents().len() {
        return Err(EngineError::BadParams { cmd: "file.closeOthers".into(), msg: format!("no document {keep}") });
    }
    let n = s.documents().len() - 1;
    for i in (0..s.documents().len()).rev() {
        if i != keep {
            s.close_and_release(i);
        }
    }
    s.set_active(0);
    Ok(json!({"closed": n}))
}

/// File › Revert: reload the saved file as one history step (undoable, like Photoshop's
/// "Revert" history state); the document is clean afterwards.
pub(super) fn revert(s: &mut Session) -> Result<Value> {
    let path = s.active().and_then(|d| d.path.clone()).ok_or(EngineError::Other("the document has never been saved".into()))?;
    let bytes = read_file(&path)?;
    revert_with(s, &bytes)
}

/// [`revert`] from `bytes` the caller read of the active document's file, for a caller that may
/// not read it with the engine's own file access (a document opened through the automation
/// read authority is read through it again).
pub fn revert_with(s: &mut Session, bytes: &[u8]) -> Result<Value> {
    let path = s.active().and_then(|d| d.path.clone()).ok_or(EngineError::Other("the document has never been saved".into()))?;
    let mut fresh = import_opened(s, &file_name(&path), bytes)?;
    // Under the name it was saved with, a channel is the same one, so the History states know it again.
    let mut known = s.active().map(|st| st.saved_channels.clone()).unwrap_or_default();
    for channel in &mut fresh.channels {
        if let Some(i) = known.iter().position(|(name, _)| *name == channel.name) {
            channel.id = known.remove(i).1;
        }
    }
    // The file has the canvas it was saved with.
    fresh.canvas_state = s.active().map(|d| d.before.saved).unwrap_or_default();
    // Always a step of its own, whatever `coalesce` key the caller gave: folded into the edit before it, Undo could not
    // bring back the document as it was when Revert ran.
    s.coalesce_request = None;
    s.edit("Revert", |doc, active| {
        let (id, name) = (doc.id, doc.name.clone());
        // Not saved in the file, and a native file reloads its layers under the same ids (#32202).
        let first_ids = std::mem::take(&mut doc.first_ids);
        *doc = fresh;
        // Keep the identity (colour state, views and caches are keyed by it) and the tab name.
        doc.id = id;
        doc.name = name;
        doc.first_ids = first_ids;
        *active = doc.top_layer();
        Ok(())
    })?;
    // The file's Gradient Fill layers are not those the presets were noted for.
    crate::presets::gradients::note_document_replaced(s);
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    st.saved_revision = st.revision;
    st.saved_channels = crate::doc_state::channels_by_name(&st.doc);
    Ok(json!({"path": path, "layers": st.doc.layers.len()}))
}

/// Open As with bytes of another format than the one chosen (#14048): the reference decodes with the chosen format
/// only and refuses. Checked for flat formats whose signatures tell them apart; the layered formats are already decoded
/// as chosen by the reader, and formats with weak or shared signatures (Targa, HEIF and AVIF…) keep today's behaviour.
fn wrong_format(name: &str, as_ext: &str, bytes: &[u8]) -> Option<String> {
    use photocraft_formats::Format;
    let label = |f: Format| match f {
        Format::Png => Some("PNG"),
        Format::Jpeg => Some("JPEG"),
        Format::Gif => Some("GIF"),
        Format::Bmp => Some("BMP"),
        Format::Tiff => Some("TIFF"),
        Format::WebP => Some("WebP"),
        Format::Qoi => Some("QOI"),
        Format::OpenExr => Some("OpenEXR"),
        _ => None,
    };
    let want = photocraft_formats::from_extension(as_ext)?;
    let wanted = label(want)?;
    // A name without an extension: only the bytes' signature counts. The detector knows QOI by its extension alone, so
    // its `qoif` magic is checked here, as the flat decoder does.
    let got = photocraft_formats::detect("bytes", bytes).or_else(|| bytes.starts_with(b"qoif").then_some(Format::Qoi))?;
    label(got)?;
    (got != want).then(|| format!("Could not open \"{name}\" because it is not a valid {wanted} file."))
}

/// Open a file's bytes, decoding them as the format `as_ext` (Open As) when given.
/// EXR/HDR rarely states its colour space, so io tags it with the linear-sRGB default.
/// With File Handling's ACEScg option on, such an EXR opens as ACEScg instead (AP1,
/// linear) — the working space ACES render pipelines write. Only the io default is
/// replaced; an embedded or EXIF-declared profile is kept untouched.
pub(crate) fn tag_exr_colorspace(s: &Session, name: &str, doc: &mut Document) {
    if !name.to_ascii_lowercase().ends_with(".exr") || !s.prefs.get().file_handling.exr_aces_cg {
        return;
    }
    let linear = craft_cms::Builtin::LinearSrgb.profile().to_bytes();
    if doc.icc_profile.as_ref().map(|v| v.as_slice()) == Some(linear.as_slice()) {
        doc.icc_profile = Some(craft_cms::Builtin::AcesCg.profile().to_bytes());
    }
}

/// Edit › Preferences › Raw Defaults › Resolution: the ppi a raw developed on open gets, as
/// Camera Raw's workflow options set it (the raw itself states none). `warnings` are the
/// import's notes, which say whether the raw was developed or only its preview opened.
pub fn raw_defaults(s: &Session, warnings: &[String], doc: &mut Document) {
    raw_resolution(raw_open_resolution(s), warnings, doc);
}

/// RAW resolution in pixels per inch. Nested Batch inputs inherit the caller's converted value.
pub(crate) fn raw_open_resolution(s: &Session) -> f64 {
    if let Some(binding) = &s.batch_open {
        return binding.raw_ppi;
    }
    let defaults = s.batch_raw_open.as_ref().unwrap_or(&s.prefs().raw_defaults);
    let (lo, hi) = RawDefaults::RESOLUTION.into_inner();
    let resolution = f64::from(defaults.resolution.clamp(lo, hi));
    match defaults.resolution_unit {
        RawResolutionUnit::PixelsPerInch => resolution,
        RawResolutionUnit::PixelsPerCentimeter => resolution * 2.54,
    }
}

fn raw_resolution(ppi: f64, warnings: &[String], doc: &mut Document) {
    if ppi.is_finite() && warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE)) {
        doc.resolution_dpi = ppi as f32;
    }
}

/// Import bytes with an optional format override, retaining source identity and opening diagnostics.
pub fn open_bytes_as(s: &mut Session, name: &str, bytes: &[u8], as_ext: Option<&str>, path: Option<String>) -> Result<Value> {
    open_bytes_as_with_options(s, name, bytes, as_ext, path, false)
}

/// The Import PDF answers in a command's params (`layers`, `page`, `resolution`, `crop`, `mode`,
/// `depth`, `antiAlias`, `name`, `password`, `image`, `suppressWarnings`), or `None` when none
/// are given, preserving the default PDF opening behavior.
pub fn pdf_options(p: &Value, cmd: &str) -> Result<Option<photocraft_io::pdf_import::PdfOpenOptions>> {
    use photocraft_io::pdf_import::{CropTo, PdfOpenOptions};

    let bad = |msg: &str| EngineError::BadParams { cmd: cmd.into(), msg: msg.into() };
    // A key set to `null` counts as absent, as in the other format params (`tgaBits`).
    let get = |k: &str| p.get(k).filter(|v| !v.is_null());
    let keys = ["layers", "page", "resolution", "crop", "mode", "depth", "antiAlias", "name", "password", "image", "suppressWarnings"];
    if !keys.iter().any(|k| get(k).is_some()) {
        return Ok(None);
    }
    let mut o = PdfOpenOptions::default();
    if let Some(v) = get("layers") {
        o.layer_mode = match v.as_str() {
            Some("auto") => photocraft_doc::PdfImportMode::Auto,
            Some("layers") => photocraft_doc::PdfImportMode::Layers,
            Some("render") => photocraft_doc::PdfImportMode::Render,
            _ => return Err(bad("layers: auto|layers|render")),
        };
    }
    let index = |v: &Value| v.as_u64().filter(|n| *n >= 1).and_then(|n| usize::try_from(n).ok());
    if let Some(v) = get("page") {
        o.page = index(v).ok_or_else(|| bad("page: a page number from 1"))?;
    }
    if let Some(v) = get("image") {
        o.image = Some(index(v).ok_or_else(|| bad("image: an image number from 1"))?);
    }
    if let Some(v) = get("resolution") {
        let r = v.as_f64().filter(|r| r.is_finite() && *r > 0.0).ok_or_else(|| bad("resolution: pixels per inch"))?;
        // Clamped while still f64: a huge value would otherwise become an infinite f32, which
        // the importer replaces with the 300 ppi default instead of the maximum.
        o.resolution = r.clamp(f64::from(photocraft_io::pdf_import::MIN_RESOLUTION), f64::from(photocraft_io::pdf_import::MAX_RESOLUTION)) as f32;
    }
    if let Some(v) = get("crop") {
        o.crop = v.as_str().and_then(CropTo::from_id).ok_or_else(|| bad("crop: boundingBox|mediaBox|cropBox|bleedBox|trimBox|artBox"))?;
    }
    if let Some(v) = get("mode") {
        o.mode = match v.as_str().map(str::to_ascii_lowercase).as_deref() {
            Some("rgb") => photocraft_doc::ColorMode::Rgb,
            Some("gray" | "grayscale") => photocraft_doc::ColorMode::Grayscale,
            Some("cmyk") => photocraft_doc::ColorMode::Cmyk,
            Some("lab") => photocraft_doc::ColorMode::Lab,
            _ => return Err(bad("mode: rgb|gray|cmyk|lab")),
        };
    }
    if let Some(v) = get("depth") {
        o.depth = match v.as_u64() {
            Some(8) => photocraft_color::SampleType::U8,
            Some(16) => photocraft_color::SampleType::U16,
            _ => return Err(bad("depth: 8|16")),
        };
    }
    if let Some(v) = get("antiAlias") {
        o.anti_alias = v.as_bool().ok_or_else(|| bad("antiAlias: true|false"))?;
    }
    if let Some(v) = get("suppressWarnings") {
        o.suppress_warnings = v.as_bool().ok_or_else(|| bad("suppressWarnings: true|false"))?;
    }
    let text = |k: &str| -> Result<Option<String>> {
        get(k).map(|v| v.as_str().map(str::to_string).ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("{k}: a string") })).transpose()
    };
    o.name = text("name")?;
    o.password = text("password")?;
    Ok(Some(o))
}

/// [`open_bytes_as`] with the caller's high-memory approval for these bytes.
///
/// A one-shot approved estimate is deliberately not forwarded: these bytes may be a fresh copy
/// whose estimate was never approved, so approval applies only through the boolean flag.
pub fn open_bytes_as_with_options(
    s: &mut Session,
    name: &str,
    bytes: &[u8],
    as_ext: Option<&str>,
    path: Option<String>,
    approve_high_memory: bool,
) -> Result<Value> {
    open_bytes_with_pdf(s, name, bytes, as_ext, path, approve_high_memory, None)
}

/// [`open_bytes_as_with_options`] with the Import PDF answers a PDF opens with (`None`:
/// Photoshop's defaults).
pub fn open_bytes_with_pdf(
    s: &mut Session,
    name: &str,
    bytes: &[u8],
    as_ext: Option<&str>,
    path: Option<String>,
    approve_high_memory: bool,
    pdf: Option<photocraft_io::pdf_import::PdfOpenOptions>,
) -> Result<Value> {
    crate::allocation::checkpoint("importing document")?;
    if let Some(why) = as_ext.and_then(|ext| wrong_format(&file_name(name), ext, bytes)) {
        return Err(EngineError::Other(why));
    }
    let decode_name = match as_ext {
        Some(ext) => format!("{}.{}", stem(name), ext.trim_start_matches('.')),
        None => name.to_string(),
    };
    let mut opts = crate::jobs::import_options(s.prefs());
    opts.psd_high_memory_approved = approve_high_memory;
    opts.psd_approved_estimate = None;
    opts.pdf = pdf;
    // A Batch scratch session without RAW settings (only the profile warnings are suppressed)
    // renders RAWs as Batch does with both options off: no camera matching, no opening preset.
    let batch_factory_raw = s.batch_open_notices.is_some() && s.batch_raw_open.is_none();
    if batch_factory_raw {
        opts.camera_matching = None;
    }
    let raw = super::raw_open::prepare(s, &decode_name, &file_name(name), as_ext, path.as_deref(), bytes)?;
    let (r, raw_settings) = if let Some((imported, settings)) = raw {
        (imported, Some(settings))
    } else {
        let r = photocraft_io::import_with_options_as(&decode_name, bytes, as_ext, &opts).map_err(|e| match as_ext {
            Some(ext) => crate::error::io_open_as_error(&file_name(name), ext, e),
            None => crate::error::io_open_error(&decode_name, e),
        })?;
        (r, None)
    };
    if (s.batch_open.is_some() || s.batch_open_notices.is_some()) && r.preview_only {
        return Err(EngineError::Other(format!("{name}: only an embedded preview could be read; Batch cannot process it as the source")));
    }
    let mut doc = r.document;
    let mut warnings = r.warnings;
    tag_exr_colorspace(s, &decode_name, &mut doc);
    raw_defaults(s, &warnings, &mut doc);
    if raw_settings.is_none() && !batch_factory_raw {
        super::raw_open::apply_raw_opening_preset(s, &decode_name, bytes, &mut doc, &mut warnings)?;
    }
    let notice_path = if s.batch_open_notices.is_some() { path.clone() } else { None };
    let path = match template_name(s, name) {
        Some(untitled) => {
            doc.name = untitled;
            None
        }
        None => {
            // A PDF page is named by its import (`multi-2.pdf`): the file name would hide it.
            if !photocraft_io::is_pdf_input(&decode_name, bytes) {
                doc.name = file_name(name);
            }
            path
        }
    };
    if raw_settings.is_some() && s.color().open_question(&doc).is_some() {
        return Err(EngineError::Other(format!("{name}: a color profile question requires interactive opening or suppressWarnings")));
    }
    // Color Settings policies (preserve / convert / discard the embedded profile).
    let (i, color) = s.open_document(doc, path.filter(|_| !r.source_read_only));
    if let Some(st) = s.active_mut() {
        st.source_read_only = r.source_read_only;
    }
    if let Some(settings) = raw_settings
        && let Some(notice) = super::raw_open::finish(s, settings)?
    {
        warnings.push(notice.into());
    }
    batch_open_notice(s, notice_path.as_deref().unwrap_or(name), &warnings, &color);
    // Import notes (e.g. how a camera raw was developed, or that only its preview opened).
    Ok(json!({"document": i, "color": color, "warnings": warnings}))
}

/// Extensions Open As reads besides the codec formats, the camera raw formats
/// (`photocraft_io::raw::EXTENSIONS`) and the Affinity ones (`photocraft_io::affinity::EXTENSIONS`):
/// the document and vector formats `photocraft_io::import` handles, and `raw`, the Open As type
/// for any camera raw.
const OPEN_AS_EXTRA: &[&str] =
    &["raw", "pdn", "ora", "xcf", "xcf.gz", "xcfgz", "kra", "krz", "psd", "psb", "psdt", "pcraft", "svg", "svgz", "pdf", "ai", "eps"];

/// Whether `ext` (the `as` value of Open As) names a format PhotoCraft reads.
pub(crate) fn is_open_as_format(ext: &str) -> bool {
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    let ext = ext.as_str();
    OPEN_AS_EXTRA.contains(&ext)
        || photocraft_io::raw::EXTENSIONS.contains(&ext)
        || photocraft_io::affinity::EXTENSIONS.contains(&ext)
        || photocraft_codecs::from_extension(ext).is_some_and(|f| f.caps().read)
}

/// The Raw Options fields `file.openAs` takes with `"as": "raw"` (#14051).
pub const RAW_LAYOUT_KEYS: &[&str] = &["width", "height", "channels", "depth", "byteOrder", "interleaved", "header"];

/// Photoshop Raw's layout from `file.openAs`'s params (#14051): `None` unless `as` is `raw` and
/// at least one of [`RAW_LAYOUT_KEYS`] is given, so a bare `raw` stays the camera raw type it was.
/// `width` and `height` are required; the rest start at Raw Options' values (1 interleaved
/// channel at 8 bits, Mac byte order, no header). Only the value types are checked here: what a
/// file can hold is [`photocraft_io::photoshop_raw::RawLayout::check`]'s to say.
pub fn raw_layout_param(p: &Value) -> Result<Option<photocraft_io::photoshop_raw::RawLayout>> {
    use photocraft_io::photoshop_raw::{ByteOrder, RawLayout};
    let as_raw = p.get("as").or_else(|| p.get("format")).and_then(Value::as_str).is_some_and(|ext| ext.trim_start_matches('.').eq_ignore_ascii_case("raw"));
    if !as_raw || !RAW_LAYOUT_KEYS.iter().any(|key| p.get(*key).is_some_and(|v| !v.is_null())) {
        return Ok(None);
    }
    let bad = |msg: String| EngineError::BadParams { cmd: "file.openAs".into(), msg };
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let whole = |key: &str, default: Option<u64>| -> Result<u64> {
        match given(key) {
            None => default.ok_or_else(|| bad(format!("Photoshop Raw needs \"{key}\""))),
            Some(v) => v.as_u64().ok_or_else(|| bad(format!("expected a whole number for \"{key}\""))),
        }
    };
    let small = |key: &str, default: Option<u64>| -> Result<u32> {
        let v = whole(key, default)?;
        u32::try_from(v).map_err(|_| bad(format!("\"{key}\" is too large: {v}")))
    };
    let byte_order = match given("byteOrder") {
        None => ByteOrder::Mac,
        Some(v) => match v.as_str() {
            Some("mac") => ByteOrder::Mac,
            Some("ibm") => ByteOrder::IbmPc,
            _ => return Err(bad(format!("expected \"mac\" or \"ibm\" for \"byteOrder\", not {v}"))),
        },
    };
    let interleaved = match given("interleaved") {
        None => true,
        Some(v) => v.as_bool().ok_or_else(|| bad("expected boolean for \"interleaved\"".into()))?,
    };
    Ok(Some(RawLayout {
        width: small("width", None)?,
        height: small("height", None)?,
        channels: small("channels", Some(1))?,
        depth: small("depth", Some(8))?,
        byte_order,
        interleaved,
        header: whole("header", Some(0))?,
    }))
}

/// File › Open As › Photoshop Raw (#14051): the file at `path` read as the pixels `layout`
/// describes, opened as a document named after the file. History starts with its snapshot and
/// Open, as for any open. There is no Photoshop Raw writer, so the document keeps no path: Save
/// asks where to save instead of writing over the source.
fn open_photoshop_raw(s: &mut Session, path: &str, bytes: &[u8], layout: &photocraft_io::photoshop_raw::RawLayout) -> Result<Value> {
    crate::allocation::checkpoint("importing document")?;
    let name = file_name(path);
    let r = photocraft_io::photoshop_raw::import(&name, bytes, layout).map_err(|e| crate::error::io_open_as_error(&name, "raw", e))?;
    let mut doc = r.document;
    doc.name = name.clone();
    let (i, color) = s.open_document(doc, None);
    if let Some(st) = s.active_mut() {
        st.source_read_only = r.source_read_only;
    }
    batch_open_notice(s, &name, &r.warnings, &color);
    Ok(json!({"document": i, "color": color, "warnings": r.warnings}))
}

/// Open the selected file with its decoder options and record its Batch source identity.
pub(super) fn open_as(s: &mut Session, p: &Value) -> Result<Value> {
    let path = str_param(p, "path", "file.openAs")?.to_string();
    let as_ext = p.get("as").or_else(|| p.get("format")).and_then(Value::as_str);
    let approve_high_memory = match p.get("approveHighMemory") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(EngineError::BadParams { cmd: "file.openAs".into(), msg: "expected boolean for \"approveHighMemory\"".into() });
        }
    };
    if let Some(ext) = as_ext
        && !is_open_as_format(ext)
    {
        return Err(EngineError::BadParams { cmd: "file.openAs".into(), msg: format!("\"as\" names no format PhotoCraft reads: {ext:?}") });
    }
    let raw_layout = raw_layout_param(p)?;
    // `depth` is a Photoshop Raw field too: the PDF answers are read only when the file is not
    // read as raw pixel bytes.
    let pdf = if raw_layout.is_some() { None } else { pdf_options(p, "file.openAs")? };
    let bytes = read_file(&path)?;
    let document_fonts = crate::document_fonts::activate(std::path::Path::new(&path));
    let mut result = match raw_layout {
        Some(layout) => open_photoshop_raw(s, &path, &bytes, &layout)?,
        None => open_bytes_with_pdf(s, &path, &bytes, as_ext, Some(path.clone()), approve_high_memory, pdf)?,
    };
    if let Some(r) = result.as_object_mut() {
        r.insert("documentFonts".into(), json!(document_fonts.families));
        if !document_fonts.warnings.is_empty() {
            match r.get_mut("warnings").and_then(Value::as_array_mut) {
                Some(warnings) => warnings.extend(document_fonts.warnings.iter().map(|w| json!(w))),
                None => {
                    r.insert("warnings".into(), json!(document_fonts.warnings));
                }
            }
        }
    }
    if let Some(st) = s.active_mut()
        && st.source_read_only
    {
        st.import_source_path = Some(path);
    }
    remember_batch_open(s);
    Ok(result)
}

/// Answers a pending high-memory preflight: `approve` false cancels it; true rechecks the hard
/// limit and starts the approved open. The preflight is removed either way, so a refusal or a
/// later failure releases the source it held.
pub(super) fn approve_memory(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::file_cmds::u64_param(p, "id", "file.approveMemory")?;
    let approve = match p.get("approve") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(EngineError::BadParams { cmd: "file.approveMemory".into(), msg: "expected boolean for \"approve\"".into() });
        }
    };
    let background = match p.get("background") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(EngineError::BadParams { cmd: "file.approveMemory".into(), msg: "expected boolean for \"background\"".into() });
        }
    };
    if !approve {
        s.cancel_pending_preflight(id)
            .ok_or_else(|| EngineError::BadParams { cmd: "file.approveMemory".into(), msg: format!("no pending high-memory preflight for id {id}") })?;
        return Ok(json!({"id": id, "approved": false, "cancelled": true}));
    }
    // Taking the preflight releases the source bytes it held: approval, refusal and a later
    // failure all end the wait. The one-shot authorization is bound to this source and estimate;
    // the import re-checks both against the handle it actually decodes.
    let preflight = s
        .take_pending_preflight(id)
        .ok_or_else(|| EngineError::BadParams { cmd: "file.approveMemory".into(), msg: format!("no pending high-memory preflight for id {id}") })?;
    // The resolved policy is the platform's: desktop uses its measured adaptive budget, the web
    // its 1 GiB automatic / 2 GiB hard product cap. Explicit consent is available on both; the
    // hard ceiling is never raised by an approval. While the scratch disk is spilling, tile
    // pixels may use its room too; this fast refusal grants the whole room (the pending prompt
    // does not keep the tile share), and the import re-checks the exact split before decoding.
    let budget = photocraft_io::memory::resolve_budget_with_scratch(photocraft_io::memory::MemorySnapshot::current(), None, u64::MAX);
    if preflight.required > budget.hard_limit {
        let free_memory = budget.refusal_free_memory(preflight.required);
        return Err(EngineError::PsdHardBudget { name: preflight.name, required: preflight.required, limit: budget.hard_limit, free_memory });
    }
    // A file asked for by Open as Smart Object opens as one once approved (#12262).
    let started = if preflight.smart_object {
        super::open_as_smart_object::start_approved(s, preflight, background)?
    } else {
        s.start_open_approved_with_background(
            &preflight.name,
            preflight.source,
            preflight.confirm_damage,
            Some(preflight.required),
            Some(preflight.fingerprint),
            background,
            preflight.pdf,
        )?
    };
    match started {
        crate::jobs::Started::Done(v) => Ok(json!({"id": id, "approved": true, "result": v})),
        crate::jobs::Started::Job(job_id) => Ok(json!({"id": id, "approved": true, "job": job_id.0})),
    }
}

// ---------- place ----------

/// History label of an embedded place that makes a smart object (File › Place Embedded).
pub const PLACE_EMBEDDED: &str = "Place Embedded Smart Object";

/// History label of a place that makes a plain pixel layer (Preferences ▸ General ▸ Always Create
/// Smart Objects When Placing off, or `"smartObject": false`).
pub const PLACE_IMAGE: &str = "Place Image";

/// History label of a linked place (File › Place Linked), always a smart object.
pub const PLACE_LINKED: &str = "Place Linked Smart Object";

/// The history name of a place, after what it made: a `linked` smart object, an embedded `smart`
/// object, or else a pixel layer.
pub fn place_label(linked: bool, smart: bool) -> &'static str {
    if linked {
        PLACE_LINKED
    } else if smart {
        PLACE_EMBEDDED
    } else {
        PLACE_IMAGE
    }
}

/// Place a file's bytes as a smart object layer, centred, and (with Preferences ▸ General ▸
/// Resize Image During Place, on by default) scaled down to fit when larger than the canvas.
/// `linked` makes it a linked smart object that refers to that path instead of embedding the bytes.
/// With Preferences ▸ General ▸ Always Create Smart Objects When Placing off, an embedded place
/// lands as a plain pixel layer instead (an explicit `"smartObject": false` asks for one).
///
/// The decoding and resampling are a background job when the command was started with
/// [`Session::start`] (see [`crate::jobs`]); inline otherwise. The layer is inserted by the apply
/// step on the calling thread, as one undo step.
pub fn place_bytes(s: &mut Session, name: &str, bytes: Vec<u8>, linked: Option<String>, p: &Value) -> Result<Value> {
    let input = PlaceInput::new(s, name, bytes, linked, p)?;
    place_input(s, input)
}

/// Run a place: in the background when the command was started with [`Session::start`].
fn place_input(s: &mut Session, input: PlaceInput) -> Result<Value> {
    let label = input.job_label();
    crate::jobs::run_stepped(s, &label, true, PlaceSteps::new(input, s.cooperative_jobs()), apply_place)
}

/// The file a place reads.
pub(super) enum PlaceFile {
    /// Its contents, already read (a dropped or picked file with no path, a script's bytes).
    Bytes(Arc<Vec<u8>>),
    /// Its path, read by [`PlaceSteps`]: on the job's worker when the place runs in the
    /// background, so a large file doesn't hold up the window while it is read.
    Path(String),
}

/// Everything a place reads from the session, taken up front so [`PlaceSteps`] can run on a
/// worker that never sees the [`Session`].
pub(crate) struct PlaceInput {
    pub(super) name: String,
    pub(super) file: PlaceFile,
    pub(super) linked: Option<String>,
    pub(super) params: Value,
    pub(super) canvas: (f64, f64),
    /// File › Place Embedded's centre on the selection (`"centerOnSelection"`, #14102): the
    /// placed image is centred there and the selection removed in the place's own step.
    pub(super) on_selection: Option<(f64, f64)>,
    /// The document's resolution (ppi): a placed file keeps its physical size in it.
    pub(super) ppi: f64,
    pub(super) fmt: PixelFormat,
    pub(super) profile: Arc<craft_cms::Profile>,
    pub(super) opts: photocraft_io::ImportOptions,
    /// Preferences ▸ General ▸ Resize Image During Place, unless the params say otherwise.
    pub(super) fit: bool,
    /// Preferences ▸ General ▸ Always Create Smart Objects When Placing, unless the params say
    /// otherwise. A linked place is always a smart object.
    pub(super) smart: bool,
    /// The document as the job sees it, for rendering a vector source at its placement scale. A
    /// path isn't read yet, so whether it is a vector source is decided once it is.
    pub(super) doc: Option<Arc<Document>>,
    /// The frame the image goes into: the active layer's, `"frame"` in the params, or none
    /// (`"frame": false`). Its image renders through a smart object.
    pub(super) frame: Option<(LayerId, photocraft_doc::Frame)>,
    /// The artboard chosen when the place was requested, and its centre, where the image goes
    /// unless the params give another.
    pub(super) artboard: Option<(LayerId, (f64, f64))>,
    /// Persistent choices for a PDF source, excluding the password used for this import.
    pub(super) pdf_import: Option<photocraft_doc::PdfImportOptions>,
}

impl PlaceInput {
    /// The input of a place of `bytes` already read (named `name`; `linked`: Place Linked to that path).
    pub(crate) fn new(s: &Session, name: &str, bytes: Vec<u8>, linked: Option<String>, p: &Value) -> Result<Self> {
        Self::with_file(s, name, PlaceFile::Bytes(Arc::new(bytes)), linked, p)
    }

    /// The input of a place of `file`, with the destination (canvas or frame), preferences and
    /// import settings taken from the session up front.
    fn with_file(s: &Session, name: &str, file: PlaceFile, linked: Option<String>, p: &Value) -> Result<Self> {
        let d = s.active().ok_or(EngineError::NoDocument)?;
        if let Some(reason) = place_refusal(&d.doc) {
            return Err(EngineError::Other(reason.into()));
        }
        let prefs = s.prefs();
        let mut params = p.clone();
        let artboard = p.get("artboard").filter(|value| !value.is_null());
        let frame_id = match p.get("frame") {
            Some(Value::Bool(false)) => None,
            Some(v) if !v.is_null() => Some(LayerId(v.as_u64().ok_or_else(|| EngineError::Other("frame must be a frame id or false".into()))?)),
            _ if artboard.is_some() => None,
            _ => d.active_layer.and_then(|id| {
                // Import Image uses implicit Place Embedded. With Lock All on the selected
                // empty frame, place beside it so the place transform can open: at an explicit
                // `center` when the caller gives one, else at the canvas centre. A filled frame's
                // Replace Image isn't measured, so it keeps the locked frame's refusal (#20033).
                // Keep the frame's lock check when a containing group would lock that sibling.
                let locked_empty_frame = linked.is_none()
                    && d.doc.layer(id).is_some_and(|layer| layer.frame.is_some() && layer.locks.all && layer.children().is_none_or(|c| c.is_empty()));
                let locked_parent = d.doc.path_of(id).is_some_and(|mut path| {
                    path.pop();
                    let locks = d.doc.locks_at(&path);
                    locks.all || locks.position
                });
                if locked_empty_frame && !locked_parent {
                    if let Some(fields) = params.as_object_mut() {
                        fields.remove("centerOnSelection");
                    }
                    None
                } else {
                    crate::frame_cmds::frame_of(&d.doc, id)
                }
            }),
        };
        let frame = frame_id
            .map(|id| {
                d.doc
                    .layer(id)
                    .and_then(|l| l.frame.as_deref().cloned())
                    .map(|f| (id, f))
                    .ok_or_else(|| EngineError::Other("the destination frame is unavailable".into()))
            })
            .transpose()?;
        let artboard = artboard
            .filter(|_| frame.is_none())
            .map(|value| {
                let id = LayerId(value.as_u64().ok_or_else(|| EngineError::Other("artboard must be an artboard id".into()))?);
                let board = d.doc.layers.iter().find(|layer| layer.id == id).and_then(|layer| layer.artboard());
                let r = board.ok_or_else(|| EngineError::Other("the destination artboard is unavailable".into()))?.rect;
                Ok::<_, EngineError>((id, ((f64::from(r.x0) + f64::from(r.x1)) / 2.0, (f64::from(r.y0) + f64::from(r.y1)) / 2.0)))
            })
            .transpose()?;
        let canvas = frame.as_ref().map_or((d.doc.size.width as f64, d.doc.size.height as f64), |(_, f)| {
            let [a, b, c, d, _, _] = f.transform.m;
            (a.hypot(b), c.hypot(d))
        });
        // A frame placement is centred in the frame, rather than on the canvas selection.
        let on_selection =
            if frame.is_none() && params.get("centerOnSelection").and_then(Value::as_bool) == Some(true) { selection_centre(&d.doc) } else { None };
        let approve = match p.get("approveHighMemory") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                return Err(EngineError::BadParams { cmd: "file.placeEmbedded".into(), msg: "expected boolean for \"approveHighMemory\"".into() });
            }
        };
        // The Import PDF answers (`page`, `resolution`, `crop`…) are read once the file's bytes are
        // and it is known to be a PDF: see [`PlaceInput::apply_page`].
        let mut opts = crate::jobs::import_options(prefs);
        opts.psd_high_memory_approved = approve;
        opts.psd_approved_estimate = None;
        // A placed file stays upright with Ignore Rotation Metadata on (#25913): its smart object re-decodes the
        // embedded or linked source upright, so placing it as stored would fit upright pixels into the stored shape.
        opts.ignore_rotation = false;
        // A placed SVG has one pixel to each unit, the size its smart object renders it at.
        opts.svg_unit_pixels = true;
        // A placed PDF has its page's size at the import resolution, also one PhotoCraft saved at a lower resolution.
        opts.pdf_own_flat = false;
        Ok(Self {
            name: name.to_string(),
            canvas,
            on_selection,
            ppi: f64::from(d.doc.resolution_dpi),
            fmt: d.doc.pixel_format(),
            profile: crate::smart_cmds::raster_profile(&d.doc),
            opts,
            // The implicit `fit` is Preferences ▸ General ▸ Resize Image During Place (on by default).
            fit: p.get("fit").and_then(Value::as_bool).unwrap_or(prefs.general.resize_image_during_place),
            // Preferences ▸ General ▸ Always Create Smart Objects When Placing (on by default): off,
            // an embedded place lands as a plain pixel layer.
            smart: linked.is_some() || p.get("smartObject").and_then(Value::as_bool).unwrap_or(prefs.general.always_create_smart_objects_when_placing),
            doc: match &file {
                PlaceFile::Bytes(bytes) => (frame.is_some() || photocraft_io::is_svg_input(name, bytes)).then(|| Arc::clone(&d.doc)),
                PlaceFile::Path(_) => Some(Arc::clone(&d.doc)),
            },
            frame,
            artboard,
            params,
            file,
            linked,
            pdf_import: None,
        })
    }

    /// The job's name in the progress UI.
    pub(crate) fn job_label(&self) -> String {
        format!("Placing {}", file_name(&self.name))
    }

    /// The command this place stands for.
    pub(crate) fn command(&self) -> &'static str {
        if self.linked.is_some() { "file.placeLinked" } else { "file.placeEmbedded" }
    }

    /// Applies the Import PDF answers (`page`, `resolution`, `crop`, `mode`, `depth`, `image`…;
    /// #14109) once the file's `bytes` are read (a path is read on the job's worker, not before
    /// the job starts): a file the PDF importer reads ([`photocraft_io::imports_as_pdf`]) places
    /// the page or image they pick, over Preferences ▸ File Handling's page range. Other files
    /// ignore them, whatever their values.
    /// Linked and embedded smart objects keep the persistent selection for later rendering.
    pub(super) fn apply_page(&mut self, bytes: &[u8]) -> Result<()> {
        if !photocraft_io::imports_as_pdf(&self.name, bytes) {
            return Ok(());
        }
        let cmd = if self.linked.is_some() { "file.placeLinked" } else { "file.placeEmbedded" };
        let Some(mut pdf) = pdf_options(&self.params, cmd)? else {
            return Ok(());
        };
        if self.linked.is_some() && pdf.password.is_some() {
            return Err(EngineError::Other(
                "a password-protected PDF cannot stay linked; place it embedded so PhotoCraft can store the selected document without saving its password"
                    .into(),
            ));
        }
        // `page` alone places that page as Preferences ▸ File Handling reads PDFs (its page box
        // and resolution), as a multi-page PDF dropped on the canvas is placed page by page
        // (#13136). Any other answer goes through Import PDF.
        let only_page = ["layers", "resolution", "crop", "mode", "depth", "antiAlias", "name", "password", "image", "suppressWarnings"]
            .iter()
            .all(|k| self.params.get(*k).is_none_or(Value::is_null));
        if only_page {
            pdf.resolution = self.opts.pdf_dpi;
            pdf.crop = photocraft_io::pdf_import::CropTo::CropBox;
        }
        self.pdf_import = pdf.password.is_none().then(|| pdf.projection());
        self.opts.pdf = Some(pdf);
        Ok(())
    }
}

/// Why nothing can be placed into `doc`, if it can't: Indexed Color (#19764) and Bitmap (#30967)
/// documents refuse File › Place Embedded, Place Linked and a file dropped on the canvas.
pub fn place_refusal(doc: &Document) -> Option<&'static str> {
    match doc.mode {
        ColorMode::Indexed => Some("Placing is not available for Indexed Color documents."),
        ColorMode::Bitmap => Some("Placing is not available for Bitmap documents."),
        _ => None,
    }
}

/// The centre of a hard-edged rectangular selection within the canvas, for File › Place Embedded
/// (#14102) and single-file drops (#30958). Other or unreadable selections have no placement centre.
pub fn selection_centre(doc: &Document) -> Option<(f64, f64)> {
    let sel = doc.selection.as_ref()?;
    let centre = |b: photocraft_geom::Rect| (f64::from(b.x0 + b.x1) / 2.0, f64::from(b.y0 + b.y1) / 2.0);
    // A recorded solid rectangle needs no pixel read: a drop asks on the UI thread, and a huge one would stall it.
    if let Some(b) = sel.readable_solid_selection() {
        return (b.intersect(&doc.bounds()) == b).then(|| centre(b));
    }
    let b = sel.content_bounds();
    if b.is_empty() || b.intersect(&doc.bounds()) != b || sel.default_pixel().first().is_some_and(|v| *v > 0.0) {
        return None;
    }
    // Row by row, so a large selection is never read at once.
    let n = sel.channels().max(1);
    let hard = (b.y0..b.y1).all(|y| sel.read_region(photocraft_geom::Rect::new(b.x0, y, b.x1, y + 1)).chunks_exact(n).all(|px| px[0] >= 1.0));
    (hard && sel.scratch_health().is_ok()).then(|| centre(b))
}

/// A place decoded, flattened and fitted, ready to be inserted by [`apply_place`].
pub(crate) struct Prepared {
    pub(super) warnings: Vec<String>,
    pub(super) content: LayerContent,
    pub(super) layer_name: String,
    /// The history step's name.
    pub(super) label: &'static str,
    /// The step keeps that name also when the file replaces a frame's content (`"placeStep"`, #31355).
    pub(super) place_step: bool,
    pub(super) scale: f64,
    pub(super) bounds: [f64; 4],
    pub(super) smart: bool,
    /// The frame the layer fills, if any (it becomes the frame's content instead of a new layer).
    pub(super) frame: Option<LayerId>,
    pub(super) artboard: Option<LayerId>,
    /// The place was centred on the selection, which it removes in the same step.
    pub(super) deselect: bool,
    /// The file an embedded place read, as an absolute path: Edit Contents resolves the
    /// contents' relative links against it (#12239).
    pub(super) origin: Option<String>,
}

/// Insert the prepared layer as one undo step and report the place. Runs on the session's thread.
pub(crate) fn apply_place(s: &mut Session, p: Prepared) -> Result<Value> {
    let Prepared { warnings, content, layer_name, label, place_step, scale, bounds, smart, frame, artboard, deselect, origin } = p;
    if let (Some(origin), LayerContent::Smart(object), Some(parent)) = (origin, &content, s.active().map(|d| d.doc.id))
        && let photocraft_doc::SmartSource::Embedded { bytes, .. } = &object.source
    {
        s.note_smart_origin(parent, object.contents_id, origin, bytes);
    }
    let embedded_frame =
        frame.filter(|_| matches!(&content, LayerContent::Smart(object) if matches!(&object.source, photocraft_doc::SmartSource::Embedded { .. })));
    let label = if let Some(frame_id) = embedded_frame {
        let filled = s.active().and_then(|st| st.doc.layer(frame_id)).and_then(Layer::children).is_some_and(|children| !children.is_empty());
        if filled && !place_step { "Replace Frame Content" } else { PLACE_EMBEDDED }
    } else {
        label
    };
    // The frame is named after the file and the new content is active for a linked placement too (#31357).
    let frame_name = frame.filter(|_| matches!(&content, LayerContent::Smart(_))).map(|_| format!("{layer_name} Frame"));
    let layer = Layer::new(layer_name, content);
    let id = layer.id;
    s.edit(label, move |doc, active| {
        if let Some(frame_id) = frame {
            crate::frame_cmds::put_content(doc, frame_id, layer)?;
            if let Some(name) = frame_name {
                doc.layer_mut(frame_id).ok_or(EngineError::NoLayer(frame_id))?.name = name;
                *active = Some(id);
            } else {
                *active = Some(frame_id);
            }
        } else {
            let (anchor, slot) = match artboard {
                // Above the active layer when it is on that board, else on top of the board.
                Some(board) => (active.filter(|id| doc.artboard_of(*id) == Some(board)).or(Some(board)), crate::layer_place::Place::OnArtboard),
                None => (*active, place_slot(doc, *active)),
            };
            crate::layer_place::insert_new(doc, anchor, layer, slot);
            *active = Some(id);
        }
        if deselect {
            doc.selection = None;
        }
        // A linked file's stamp as placed, so a save keeps it (#18180).
        crate::link_watch::record_read(doc, id);
        Ok(())
    })?;
    Ok(json!({
        "layer": id.0,
        "frame": frame.map(|f| f.0),
        "scale": scale * 100.0,
        "bounds": bounds,
        "boundsLTRB": bounds,
        "smartObject": smart,
        "warnings": warnings,
    }))
}

/// Where a placed layer goes: as a new layer that is edited right away
/// ([`Place::AutoEditable`](crate::layer_place::Place::AutoEditable)), except that with an open
/// group active it goes directly above the group, not inside it, as in the reference application
/// (#14108). A closed group and documents with artboards (not measured) keep that rule.
fn place_slot(doc: &Document, active: Option<LayerId>) -> crate::layer_place::Place {
    let open_group = active
        .and_then(|id| doc.layer(id))
        .is_some_and(|l| l.frame.is_none() && matches!(&l.content, LayerContent::Group(g) if g.expanded && g.artboard.is_none()));
    if open_group && !doc.layers.iter().any(|l| l.artboard().is_some()) { crate::layer_place::Place::Above } else { crate::layer_place::Place::AutoEditable }
}

pub(super) fn place(s: &mut Session, p: &Value, linked: bool) -> Result<Value> {
    let cmd = if linked { "file.placeLinked" } else { "file.placeEmbedded" };
    if p.get("approveHighMemory").is_some_and(|v| !v.is_null() && !v.is_boolean()) {
        return Err(EngineError::BadParams { cmd: cmd.into(), msg: "expected boolean for approveHighMemory".into() });
    }
    let path = str_param(p, "path", cmd)?.to_string();
    // The link is stored absolute: a relative one would later be taken from the document's
    // folder (`doc_path`), not the working directory the path was given in.
    let link = linked.then(|| {
        if std::path::Path::new(&path).is_relative() {
            std::path::absolute(&path).map_or_else(|_| path.clone(), |a| a.to_string_lossy().into_owned())
        } else {
            path.clone()
        }
    });
    // The file is read by the place itself, on the job's worker when it runs in the background.
    let input = PlaceInput::with_file(s, &path, PlaceFile::Path(path.clone()), link, p)?;
    place_input(s, input)
}
