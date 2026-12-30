//! File › Export › Export As… (and Quick Export as PNG): format, quality, transparency and scale,
//! with a preview and an estimated file size. The estimate encodes a small proxy and scales by
//! pixel count, so the dialog stays instant on 36 MP documents.

use photocraft_engine::color_cmds::ColorExt;
use photocraft_engine::presets::PresetsExt;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Mutex;

use craft::behavior::PixelSize;
use craft::cms::Profile;
use craft::ui::contract::SaveKey;
use craft::ui::dialog::{DialogId, DialogResult};
use craft::ui::patterns::form_dialogs::{
    EXPORT_MAX_SCALE, ExportAsResult, ExportFormat, ExportFormatDefaults, ExportMetadata, ExportOptions, ExportPreview, ExportProfile,
    ExportSize as DialogSize, HostedExportAs, PreviewRequest, PreviewState, Resample, ScaleRow, SizeEstimate,
};
use craft::ui::patterns::presets::{GroupPath, NamedPresetEvent, PresetLibrary};
use craft::ui::runtime::requests::PathKind;
use photocraft_doc::{ColorMode, Document, LayerId, SampleType, Size};
use photocraft_geom::Rect;
use serde_json::{Map, Value, json};
use unicode_normalization::UnicodeNormalization;

use photocraft_engine::export_preset_cmds::{DEFAULT_RESAMPLE, export_resample};

use crate::{ExportSettings, PhotocraftApp};

const FORMATS: [(&str, &str); 7] = [("png", "PNG"), ("jpg", "JPG"), ("webp", "WebP"), ("tif", "TIFF"), ("tga", "TGA"), ("ico", "ICO"), ("jxl", "JPEG XL")];

/// The command id Export As records its automation step under (#7207) and replays from.
pub(crate) const COMMAND: &str = "file.export.exportAs";

/// Where the dialog keeps the settings it was last used with (the SAVED tier): it opens with them
/// and `ExportAsResult::remember` writes them after a successful export.
const REMEMBER: SaveKey = SaveKey::new("photocraft.file.export.exportAs");

/// The dialog's own settings: the form of the recorded step (#7207), of a saved export preset and of
/// the pipeline's input below. [`options_of`] and [`settings_from`] convert it to and from the
/// dialog's [`ExportOptions`].
const SETTINGS: [&str; 14] = [
    "format",
    "quality",
    "lossless",
    "transparency",
    "scale",
    "resample",
    "metadata",
    "tgaBits",
    "sizing",
    "width",
    "height",
    "lockAspect",
    "profile",
    "embedProfile",
];

fn settings_of(f: &Map<String, Value>) -> Map<String, Value> {
    SETTINGS.iter().filter_map(|k| f.get(*k).map(|v| ((*k).to_string(), v.clone()))).collect()
}

/// Whether `v` is a value the dialog's `key` control can hold: what a remembered setting is
/// seeded from and what a recorded Export As step replays with (#7207).
fn valid_setting(key: &str, v: &Value) -> bool {
    let num = |lo: f64, hi: f64| v.as_f64().is_some_and(|x| x.is_finite() && (lo..=hi).contains(&x));
    let one_of = |options: &[&str]| v.as_str().is_some_and(|s| options.contains(&s));
    match key {
        "format" => v.as_str().is_some_and(|s| FORMATS.iter().any(|(k, _)| *k == s)),
        "quality" => num(1.0, 100.0),
        // Scale takes decimals up to 7500 % (#13738).
        "scale" => num(1.0, EXPORT_MAX_SCALE),
        "width" | "height" => num(1.0, MAX_PX),
        "lossless" | "transparency" | "lockAspect" | "embedProfile" => v.is_boolean(),
        "resample" => v.as_str().is_some_and(|s| export_resample(s).is_ok()),
        "metadata" => one_of(&["none", "copyright", "exif", "all"]),
        "tgaBits" => one_of(&["auto", "24", "32"]),
        "sizing" => one_of(&["scale", "pixels"]),
        "profile" => one_of(&["document", "srgb"]),
        _ => false,
    }
}

/// What the dialog's JPG Quality scale holds (#13722): seven integer steps, Low to High, default 6.
pub(crate) const JPG_QUALITY_MIN: u8 = 1;
pub(crate) const JPG_QUALITY_MAX: u8 = 7;
pub(crate) const JPG_QUALITY_DEFAULT: u8 = 6;

/// The encoder quality (1 to 100) of each JPG Quality step, index 0 is step 1 (#13722). Only step 6
/// is measured against the reference application: 93 is the encoder quality whose quantisation
/// tables come closest to its step-6 tables. The other six are the fixed, monotonic values the
/// issue asks for (steps 1-5 and 7 are not measured), spaced so the Export preferences' shipped
/// default 85 is nearest to step 6, which is the default the reference application opens with.
const JPG_STEP_QUALITY: [u8; 7] = [20, 35, 50, 65, 75, 93, 100];

/// The first row of each quantisation table the reference application writes at JPG Quality step 6,
/// measured (#13722): luma, then chroma, lowest frequency first.
const STEP_SIX_FIRST_ROWS: [[u8; 8]; 2] = [[2, 2, 2, 2, 3, 4, 5, 6], [3, 3, 5, 9, 13, 15, 15, 15]];

/// The quantisation tables Quality step 6 writes. The encoder quality scales the Annex-K tables,
/// whose entries climb towards the high frequencies, and none of its 100 qualities comes within one
/// level of the measured first rows (93 is the closest, three levels off). So step 6 names its own
/// tables: the measured first row, and every other entry the row's value at the higher of the
/// entry's two frequencies (`row[max(x, y)]`), which keeps the first row and column as measured and
/// the high frequencies as flat as the measured row ends. Only the first rows are measured; the
/// rest is this rule, not a measurement.
fn step_six_tables() -> photocraft_codecs::JpegQuantisationTables {
    let table = |row: [u8; 8]| std::array::from_fn(|at| row[(at / 8).max(at % 8)]);
    photocraft_codecs::JpegQuantisationTables::new(table(STEP_SIX_FIRST_ROWS[0]), table(STEP_SIX_FIRST_ROWS[1]))
}

/// The JPG Quality step a quality in the dialog's settings carries: a value inside the scale is the
/// step itself, and an old 1..100 quality (a saved preset or a recorded Export As step) is the step
/// whose encoder quality is nearest, a tie going to the lower step. The Export preference is read
/// with [`jpg_step_of_preference`] instead. Nothing here
/// is an error: #13722 asks that an old value still load.
pub(crate) fn jpg_quality_step(quality: u8) -> u8 {
    if quality <= JPG_QUALITY_MAX {
        return quality.max(JPG_QUALITY_MIN);
    }
    let mut nearest = 0usize;
    let mut gap = i32::MAX;
    for (at, step_quality) in JPG_STEP_QUALITY.iter().enumerate() {
        let this = (i32::from(*step_quality) - i32::from(quality)).abs();
        if this < gap {
            gap = this;
            nearest = at;
        }
    }
    // Seven steps: the index plus the scale's start is at most `JPG_QUALITY_MAX`.
    (nearest + usize::from(JPG_QUALITY_MIN)) as u8
}

/// The JPG Quality step the engine's Export preference opens on. Unlike a value the dialog stored,
/// the preference is always a 1..100 quality and never a step, so every value, 1..7 included, is
/// the step whose encoder quality is nearest, a tie going to the lower step: a preference of 5
/// opens on step 1 (encoder 20), not step 5 (encoder 75).
pub(crate) fn jpg_step_of_preference(quality: u8) -> u8 {
    jpg_quality_step(quality.max(JPG_QUALITY_MAX + 1))
}

/// The encoder quality a JPG Quality `step` writes; a step outside the scale takes the nearest end
/// of it.
pub(crate) fn jpg_encoder_quality(step: u8) -> u8 {
    // The clamp is the whole index bound: `at` stays inside the seven steps.
    let at = usize::from(step.clamp(JPG_QUALITY_MIN, JPG_QUALITY_MAX)) - usize::from(JPG_QUALITY_MIN);
    JPG_STEP_QUALITY[at]
}

/// The dialog's [`ExportOptions`] for the settings map `f`. A key that is missing or not a value
/// [`valid_setting`] accepts keeps the dialog's default, so a damaged saved preset opens as the
/// default does.
pub(crate) fn options_of(f: &Map<String, Value>) -> ExportOptions {
    let f: Map<String, Value> = f.iter().filter(|(k, v)| valid_setting(k, v)).map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut o = ExportOptions::default();
    if let Some(format) = f.get("format").and_then(Value::as_str) {
        o.format = format.to_owned();
    }
    if let Some(quality) = f.get("quality").and_then(Value::as_f64) {
        o.quality = quality.round().clamp(1.0, 100.0) as u8;
    }
    if o.format == "jpg" {
        // A saved preset, a remembered session or a recorded Export As step that still carries the
        // old 1..100 quality loads as the nearest scale step (#13722), never as an error.
        o.quality = jpg_quality_step(o.quality);
    }
    if let Some(v) = f.get("lossless").and_then(Value::as_bool) {
        o.lossless = v;
    }
    if let Some(v) = f.get("transparency").and_then(Value::as_bool) {
        o.transparency = v;
    }
    if let Some(v) = f.get("lockAspect").and_then(Value::as_bool) {
        o.lock_aspect = v;
    }
    if let Some(v) = f.get("embedProfile").and_then(Value::as_bool) {
        o.embed_profile = v;
    }
    // Metadata is None or Copyright and Contact Info (#13729); the earlier `exif` and `all`, still in
    // remembered settings, presets and recorded actions, load as Copyright.
    o.metadata = if metadata_choice(&f) == "copyright" { ExportMetadata::Copyright } else { ExportMetadata::None };
    o.profile = match s(&f, "profile").as_str() {
        "srgb" => ExportProfile::Srgb,
        "document" => ExportProfile::Document,
        _ => o.profile,
    };
    o.bits = match s(&f, "tgaBits").as_str() {
        "24" => 24,
        "32" => 32,
        _ => 0,
    };
    if let Some(method) = f.get("resample").and_then(Value::as_str) {
        o.resample = match method {
            "bicubic" => Resample::Bicubic,
            "bicubicSmoother" => Resample::BicubicSmoother,
            "bicubicSharper" => Resample::BicubicSharper,
            "bilinear" => Resample::Bilinear,
            "nearest" => Resample::NearestNeighbor,
            "preserveDetails" => Resample::PreserveDetails,
            _ => Resample::Automatic,
        };
    }
    let pixels = f.get("width").and_then(Value::as_f64).zip(f.get("height").and_then(Value::as_f64));
    if let (true, Some((w, h))) = (s(&f, "sizing") == "pixels", pixels) {
        o.size = DialogSize::pixels(w.round() as u32, h.round() as u32);
    } else if let Some(scale) = f.get("scale").and_then(Value::as_f64) {
        o.size = DialogSize::Scale(scale);
    }
    o
}

/// The settings map (the [`SETTINGS`] keys) for `options` on a `source`-sized document: the form
/// of the recorded step, of a saved preset and of the export pipeline's input. `width` and
/// `height` are the output size in both sizing modes.
pub(crate) fn settings_from(options: &ExportOptions, source: PixelSize) -> Map<String, Value> {
    let size = options.output_size(source);
    let (sizing, scale) = match options.size {
        DialogSize::Pixels { width, .. } => ("pixels", (f64::from(width) / f64::from(source.width.max(1)) * 100.0).clamp(1.0, EXPORT_MAX_SCALE)),
        DialogSize::Scale(scale) => ("scale", scale),
        _ => ("scale", 100.0),
    };
    let resample = match options.resample {
        Resample::Automatic => "bicubicAutomatic",
        Resample::Bicubic => "bicubic",
        Resample::BicubicSmoother => "bicubicSmoother",
        Resample::BicubicSharper => "bicubicSharper",
        Resample::Bilinear => "bilinear",
        Resample::NearestNeighbor => "nearest",
        Resample::PreserveDetails => "preserveDetails",
        // The dialog offers only `RESAMPLE_CHOICES`; a method outside it cannot be chosen.
        _ => DEFAULT_RESAMPLE,
    };
    let metadata = match options.metadata {
        ExportMetadata::Copyright | ExportMetadata::Exif | ExportMetadata::All => "copyright",
        _ => "none",
    };
    let bits = match options.bits {
        24 => "24",
        32 => "32",
        _ => "auto",
    };
    let mut f = Map::new();
    f.insert("format".into(), json!(options.format));
    f.insert("quality".into(), json!(options.quality));
    f.insert("lossless".into(), json!(options.lossless));
    f.insert("transparency".into(), json!(options.transparency));
    f.insert("scale".into(), json!(scale));
    f.insert("resample".into(), json!(resample));
    f.insert("metadata".into(), json!(metadata));
    f.insert("tgaBits".into(), json!(bits));
    f.insert("sizing".into(), json!(sizing));
    f.insert("width".into(), json!(size.width));
    f.insert("height".into(), json!(size.height));
    f.insert("lockAspect".into(), json!(options.lock_aspect));
    f.insert("profile".into(), json!(if options.profile == ExportProfile::Srgb { "srgb" } else { "document" }));
    f.insert("embedProfile".into(), json!(options.embed_profile));
    f
}

/// What the open Export As dialog needs besides the dialog itself: which layers it exports, the
/// source size its settings are for, the preview in progress and the texture it shows. The dialog
/// has one id, so the app keeps one of these.
pub(crate) struct ExportOpen {
    /// The dialog's id, which the tests read to drive it.
    #[cfg(test)]
    pub(crate) dialog: DialogId,
    /// The layers Layer › Export As exports; empty for the whole document, several for one file each.
    pub(crate) layers: Vec<LayerId>,
    /// #15291: the area a whole-document export crops to first (the artboards' union); `None`
    /// exports the canvas as it always did, and the layer paths trim to their layer already.
    pub(crate) area: Option<Rect>,
    /// The size of the source the dialog fits its size to: the document, or the first layer.
    source: PixelSize,
    /// The preview's texture; the dialog's state holds only its id, so it lives as long as the dialog.
    #[allow(dead_code)] // held for its drop: the texture is freed with the dialog's record
    texture: Option<egui::TextureHandle>,
    /// The save dialog the dialog asked for is open (until it answers or is cancelled).
    picking: bool,
    /// The newest preview the dialog asked for that is not fully answered yet.
    work: Option<PreviewWork>,
    /// The newest request made, with the working profile and the scratch read-error generation it was made under: a
    /// change of the working profile alters the preview of an untagged document without changing the settings, and a
    /// tile that fails to read and recovers alters the pixels without a new revision (`crate::scratch_reads`).
    last: Option<(u64, ExportOptions, Option<String>, u64)>,
}

/// One preview request being answered: the proxy preview first, then the exact size estimate.
struct PreviewWork {
    revision: u64,
    settings: Map<String, Value>,
    signature: String,
    key: egui::Id,
    doc: Arc<Document>,
    profile: Arc<Profile>,
    /// The answer already given (the proxy preview), which the exact estimate then completes.
    answered: Option<ExportPreview>,
}

/// The export formats the dialog offers: the framework's list and JPEG XL, which has no quality.
fn dialog_formats() -> Vec<ExportFormat> {
    // JPG's Quality is the seven steps, Low to High (#13722); WebP keeps the framework's 1 to 100.
    let mut formats: Vec<ExportFormat> = ExportFormat::standard()
        .into_iter()
        .map(|format| if format.id == "jpg" { format.quality_scale(JPG_QUALITY_MIN..=JPG_QUALITY_MAX) } else { format })
        .collect();
    formats.push(ExportFormat::new("jxl", "JPEG XL").transparency(true));
    formats
}

/// The resample methods the engine's Image Size implements, Preserve Details included (#13737), in the order of the
/// engine's `RESAMPLE`.
const RESAMPLE_CHOICES: [Resample; 7] = [
    Resample::Bicubic,
    Resample::Automatic,
    Resample::BicubicSharper,
    Resample::BicubicSmoother,
    Resample::Bilinear,
    Resample::NearestNeighbor,
    Resample::PreserveDetails,
];

/// The saved export presets as the dialog's library: the engine's list in its order, each preset's
/// settings read with [`options_of`].
fn preset_library(app: &PhotocraftApp) -> PresetLibrary<ExportOptions> {
    let mut library = PresetLibrary::new();
    for preset in &app.session.presets().export_presets {
        if let Ok(Value::Object(settings)) = serde_json::to_value(&preset.settings) {
            // A name the library refuses (a duplicate ignoring case) is one the engine would not have kept.
            let _ = library.add(&GroupPath::root(), &preset.name, options_of(&settings));
        }
    }
    library
}

/// The file name the dialog suggests, without extension: the document's name.
fn stem_of(name: &str) -> String {
    name.rsplit_once('.').map_or(name, |(a, _)| a).to_string()
}

/// The background job that composites layers for Export As before its dialog opens
/// ([`open_selected_layers`]).
pub(crate) const PREPARE_JOB: &str = "file.export.prepareLayer";
/// The background job that composites, encodes and writes Export As's files ([`start_export`]).
pub(crate) const EXPORT_JOB: &str = "file.export.write";
/// Quick Export as PNG of several selected layers: the layers composited on a worker before the
/// file or folder dialog opens, as [`PREPARE_JOB`] does for Export As.
pub(crate) const QUICK_PREPARE_JOB: &str = "file.export.prepareQuickLayers";

/// Layers' export documents ([`layer_menu_cmds::layer_document`]) with the document they were
/// made from, each with its layer.
///
/// [`layer_menu_cmds::layer_document`]: photocraft_engine::layer_menu_cmds::layer_document
type LayerSource = (Arc<Document>, Vec<(LayerId, Arc<Document>)>);

/// The layers last composited for export, all of one document. The dialog's size fields, its
/// preview, its size estimate and the export itself each composited a layer again, on the CPU:
/// about 17 s each for a large storyboard, the first and last on the UI thread.
static LAYER_SOURCE: std::sync::Mutex<Option<LayerSource>> = std::sync::Mutex::new(None);

/// Moves on each time [`forget_layer_source`] lets the kept layers go: a composite started before
/// that (a preview worker still running after the export) isn't kept.
static LAYER_SOURCE_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Layer `id` of `doc` as kept composited for export, if it is.
fn kept_layer(kept: Option<&LayerSource>, doc: &Arc<Document>, id: LayerId) -> Option<Arc<Document>> {
    let (_, layers) = kept.filter(|(d, _)| Arc::ptr_eq(d, doc))?;
    layers.iter().find(|(l, _)| *l == id).map(|(_, out)| out.clone())
}

/// Layer `id` of `doc` composited for export, if [`layer_source`] or a prepare kept it.
fn cached_layer_source(doc: &Arc<Document>, id: LayerId) -> Option<Arc<Document>> {
    let kept = LAYER_SOURCE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    kept_layer(kept.as_ref(), doc, id)
}

/// Layer `id` of `doc` composited for export, kept for the next call with the same document and
/// layer ([`LAYER_SOURCE`]).
fn layer_source(doc: &Arc<Document>, id: LayerId) -> Result<Arc<Document>, String> {
    composite_for(None, doc, id).map_err(|e| e.to_string())
}

/// [`layer_source`] with the engine's error, so an empty layer can be told apart
/// ([`photocraft_engine::layer_menu_cmds::is_empty_layer`]). On a job's worker (`job`), a job
/// cancelled while it composited keeps nothing.
fn composite_for(job: Option<&photocraft_engine::jobs::JobCtx>, doc: &Arc<Document>, id: LayerId) -> Result<Arc<Document>, photocraft_engine::EngineError> {
    // The generation is read under the lock the clean-up takes: a clean-up either comes before
    // the read or moves the generation compared below.
    let (cached, generation) = {
        let kept = LAYER_SOURCE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        (kept_layer(kept.as_ref(), doc, id), LAYER_SOURCE_GENERATION.load(std::sync::atomic::Ordering::Acquire))
    };
    if let Some(out) = cached {
        return Ok(out);
    }
    let out = Arc::new(photocraft_engine::layer_menu_cmds::layer_document(doc, id)?);
    let mut kept = LAYER_SOURCE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let forgotten = LAYER_SOURCE_GENERATION.load(std::sync::atomic::Ordering::Acquire) != generation;
    if !forgotten && !job.is_some_and(photocraft_engine::jobs::JobCtx::cancelled) {
        // Kept beside the other layers of the same document; another document's are let go.
        if !kept.as_ref().is_some_and(|(d, _)| Arc::ptr_eq(d, doc)) {
            *kept = Some((doc.clone(), Vec::new()));
        }
        if let Some((_, layers)) = kept.as_mut() {
            layers.retain(|(l, _)| *l != id);
            layers.push((id, out.clone()));
        }
    }
    Ok(out)
}

/// Keep `layers`, composited for export from `doc`, replacing whatever was kept.
fn keep_layer_sources(doc: Arc<Document>, layers: Vec<(LayerId, Arc<Document>)>) {
    *LAYER_SOURCE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((doc, layers));
}

/// Let go of the kept layers unless they were composited from `active`, the document as it is
/// now: a prepare whose document changed keeps nothing, and the active document's own composites
/// stay.
fn release_layer_source_unless(active: Option<&Arc<Document>>) {
    let mut kept = LAYER_SOURCE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if kept.as_ref().is_some_and(|kept| kept_for_another_document(kept, active)) {
        *kept = None;
    }
}

/// Whether `kept` was composited from a document other than `active` (or none is active).
fn kept_for_another_document(kept: &LayerSource, active: Option<&Arc<Document>>) -> bool {
    !active.is_some_and(|a| Arc::ptr_eq(&kept.0, a))
}

/// Let go of the kept layers (each can be gigabytes) once their export is over, or their dialog
/// closed.
fn forget_layer_source() {
    let mut kept = LAYER_SOURCE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *kept = None;
    LAYER_SOURCE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

/// Whether exports are written on a worker ([`start_export`]): with background jobs and a save
/// service that writes there.
fn exports_in_background(app: &PhotocraftApp) -> bool {
    app.background_jobs && app.services.save_file.is_some()
}

/// Layer › Export As… from the menu, for the selected `layers` ([`open_layers`]). With
/// background jobs the layers are composited on a worker before the dialog opens: on a large
/// storyboard that took about 17 s a layer, and the frozen window was closed by the compositor.
/// Empty layers are left out there (#14806), so the dialog and its export composite nothing again.
pub fn open_selected_layers(app: &mut PhotocraftApp, layers: Vec<LayerId>) -> Result<Value, String> {
    let first = *layers.first().ok_or("no selected layers")?;
    let doc = app.session.active().ok_or("no document")?.doc.clone();
    if !app.background_jobs || layers.iter().all(|id| cached_layer_source(&doc, *id).is_some()) {
        return Ok(json!({"dialog": open_layers(app, &layers)?.value()}));
    }
    let name = doc.layer(first).map(|l| l.name.clone()).unwrap_or_default();
    let template = "Preparing Export As: {name}";
    let label = crate::i18n::fmt(tl!(template), &[("name", &name)]);
    let params = json!({"layers": layers.iter().map(|l| l.0).collect::<Vec<_>>()});
    let source = doc.clone();
    let selected = layers.clone();
    let started = app
        .session
        .start_job(
            PREPARE_JOB,
            params,
            &label,
            false,
            move |ctx| exportable_composites(ctx, &source, &layers),
            // Kept here, on the UI thread, and only for the document as it still is: the
            // dialog then opens from them. A cancelled or failed prepare never gets here.
            move |session, kept| {
                let ready = session.active().is_some_and(|st| Arc::ptr_eq(&st.doc, &doc));
                let ids: Vec<u64> = kept.iter().map(|(id, _)| id.0).collect();
                if ready {
                    keep_layer_sources(doc, kept);
                }
                Ok(json!({"layers": ids, "ready": ready}))
            },
        )
        .map_err(|e| e.to_string())?;
    match started {
        photocraft_engine::jobs::Started::Done(_) => Ok(json!({"dialog": open_layers(app, &selected)?.value()})),
        photocraft_engine::jobs::Started::Job(job) => {
            // The status bar's progress readout names the job.
            app.ui.status.clear();
            app.ui.status_error = false;
            Ok(json!({"job": job.0, "pending": true}))
        }
    }
}

/// The export documents of the `ids` of `doc` that have pixels, in order, made on a prepare job's
/// worker without keeping them: its apply step keeps them for the document as it still is. Empty,
/// adjustment and off-canvas layers are left out (#14806); any other failure, or nothing left, is
/// the prepare's error, as [`open_layers`] reports it.
fn exportable_composites(
    ctx: &photocraft_engine::jobs::JobCtx,
    doc: &Document,
    ids: &[LayerId],
) -> Result<Vec<(LayerId, Arc<Document>)>, photocraft_engine::EngineError> {
    let mut out = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        ctx.check()?;
        ctx.progress(i as f32 / ids.len().max(1) as f32, "");
        match photocraft_engine::layer_menu_cmds::layer_document(doc, *id) {
            Ok(d) => out.push((*id, Arc::new(d))),
            Err(e) if photocraft_engine::layer_menu_cmds::is_empty_layer(&e) => {}
            Err(e) => return Err(e),
        }
    }
    if out.is_empty() {
        return Err(photocraft_engine::EngineError::Other(tl!(NO_VALID_ASSET).into()));
    }
    Ok(out)
}

/// A finished [`PREPARE_JOB`] opens its dialog; a finished [`EXPORT_JOB`] reports its files.
/// Failures and cancellations are reported like any job's. True when `e` was handled here.
pub(crate) fn on_job_event(app: &mut PhotocraftApp, e: &photocraft_engine::jobs::JobEvent) -> bool {
    use photocraft_engine::jobs::JobOutcome;
    match (e.command.as_str(), &e.outcome) {
        (PREPARE_JOB, JobOutcome::Done(v)) => {
            let layers: Vec<LayerId> =
                v.get("layers").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(LayerId).collect()).unwrap_or_default();
            // Opened only for the document the layers were composited from: anything else would
            // composite them again here, on the UI thread.
            if !v.get("ready").and_then(Value::as_bool).unwrap_or(false) {
                release_layer_source_unless(app.session.active().map(|st| &st.doc));
                let message = "Export As: the document changed while the layer was prepared; choose Export As again";
                app.ui.status = tl!(message).to_string();
                app.ui.status_error = false;
            } else if let Err(err) = open_layers(app, &layers) {
                crate::notices::error(app, err);
            } else {
                app.ui.status.clear();
            }
            true
        }
        (QUICK_PREPARE_JOB, JobOutcome::Done(v)) => {
            let layers: Vec<LayerId> =
                v.get("layers").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(LayerId).collect()).unwrap_or_default();
            let source = app.session.active().map(|st| st.doc.clone());
            match source.filter(|_| v.get("ready").and_then(Value::as_bool).unwrap_or(false)) {
                Some(source) => match quick_export_composited(app, &source, &layers) {
                    Ok(_) => app.ui.status.clear(),
                    Err(err) => crate::notices::error(app, err),
                },
                None => {
                    release_layer_source_unless(app.session.active().map(|st| &st.doc));
                    let message = "Quick Export: the document changed while the layers were prepared; choose Quick Export again";
                    app.ui.status = tl!(message).to_string();
                    app.ui.status_error = false;
                }
            }
            true
        }
        (EXPORT_JOB, JobOutcome::Done(v)) => {
            forget_layer_source();
            let files = v.get("files").and_then(Value::as_array).cloned().unwrap_or_default();
            for file in &files {
                let path = file.get("path").and_then(Value::as_str).unwrap_or_default();
                let warnings: Vec<String> = file
                    .get("warnings")
                    .and_then(Value::as_array)
                    .map(|w| w.iter().filter_map(Value::as_str).map(str::to_string).collect())
                    .unwrap_or_default();
                let template = "Exported {path}";
                let what = crate::i18n::fmt(tl!(template), &[("path", &crate::file_open::display_name(path))]);
                crate::notices::io_warnings(app, &what, &warnings);
            }
            app.ui.status = match files.as_slice() {
                [one] => {
                    // The size the way Image Size and Canvas Size write one: the locale's decimal mark and unit names (#19302).
                    let size = craft::ui::runtime::env::Env::of_root(app.ctx()).units().file_size(one.get("bytes").and_then(Value::as_u64).unwrap_or(0));
                    let template = "Exported {path} ({size})";
                    crate::i18n::fmt(tl!(template), &[("path", one.get("path").and_then(Value::as_str).unwrap_or_default()), ("size", &size)])
                }
                many => {
                    let template = "Exported {n} files";
                    crate::i18n::fmt(tl!(template), &[("n", &many.len().to_string())])
                }
            };
            app.ui.status_error = false;
            true
        }
        (EXPORT_JOB, _) => {
            forget_layer_source();
            // A failed or cancelled export doesn't close the window over its notice, as with saves.
            app.jobs.close_after_saves = false;
            false
        }
        (PREPARE_JOB, _) => {
            // A failed or cancelled prepare never opens its dialog: nothing needs the kept layers.
            forget_layer_source();
            false
        }
        _ => false,
    }
}

/// The files an export writes: each export document with its path, as the job's `plan` makes
/// them on its worker (compositing a layer there if it has to).
type ExportPlan = Box<dyn FnOnce(&photocraft_engine::jobs::JobCtx) -> Result<Vec<(Arc<Document>, String)>, String> + Send>;

/// Write the files `plan` names on a worker, as a save does (`Services::save_file`, #2017): with
/// the dialog's settings `f`, or with none (Quick Export of several layers writes each composited
/// layer as it is). Encoding a large export took seconds on the UI thread, long enough for the
/// compositor to close the window. Only while [`exports_in_background`]. `record`, a
/// whole-document export's action step, is recorded once every file is written, never for an
/// export that failed or was cancelled. `first` (the chosen path) names the job.
fn start_export(
    app: &mut PhotocraftApp,
    first: &str,
    plan: ExportPlan,
    f: Option<Map<String, Value>>,
    settings: ExportSettings,
    source_profile: Arc<Profile>,
    record: Option<Value>,
) -> Result<Value, String> {
    let save = app.services.save_file.clone().ok_or("no worker save configured")?;
    let template = "Exporting {name}";
    let label = crate::i18n::fmt(tl!(template), &[("name", &crate::file_open::display_name(first))]);
    let work = move |ctx: &photocraft_engine::jobs::JobCtx| {
        let mut written = Vec::new();
        let files = plan(ctx);
        let n = files.as_ref().map_or(1, Vec::len).max(1) as f32;
        let count = files.as_ref().map_or(0, Vec::len);
        let result = files.and_then(|files| {
            files.iter().enumerate().try_for_each(|(i, (doc, path))| {
                // A cancel between files stops the rest.
                ctx.check().map_err(|e| e.to_string())?;
                ctx.progress(i as f32 / n, "");
                let converted;
                let out: &Document = match &f {
                    Some(f) => {
                        converted = export_document(doc, f, None, &source_profile)?;
                        &converted
                    }
                    None => doc,
                };
                crate::app::ensure_memory_to_save(out, path)?;
                let warnings = save(out, path.as_str(), &settings, &crate::jobs_ui::SaveCtl { job: ctx.clone() })?;
                // The save committed before replacing this file; the next file can be cancelled
                // again. The last one stays committed: the job runs to its end, as a save does.
                if i + 1 < count {
                    ctx.end_commit();
                }
                let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
                written.push(json!({"path": path, "bytes": bytes, "warnings": warnings}));
                Ok::<(), String>(())
            })
        });
        match result {
            Ok(()) => Ok(json!({"files": written})),
            Err(_) if ctx.cancelled() => Err(photocraft_engine::EngineError::Cancelled),
            Err(e) => Err(photocraft_engine::EngineError::Other(e)),
        }
    };
    let apply = move |session: &mut photocraft_engine::CoreSession, v: Value| {
        if let Some(step) = record {
            record_export(session, step);
        }
        Ok(v)
    };
    let started = app.session.start_job(EXPORT_JOB, json!({}), &label, false, work, apply).map_err(|e| e.to_string())?;
    Ok(match started {
        photocraft_engine::jobs::Started::Done(v) => v,
        photocraft_engine::jobs::Started::Job(job) => {
            // Its action step (a whole-document export's) goes to the recording active now.
            app.session.record_job_in_take(job);
            app.ui.status.clear();
            app.ui.status_error = false;
            json!({"job": job.0, "pending": true})
        }
    })
}

/// Record Export As's action `step` (#7207), as the export's command.
fn record_export(session: &mut photocraft_engine::CoreSession, step: Value) {
    photocraft_engine::actions_cmds::note_automation_step(session, COMMAND, &step);
    session.journal.push((COMMAND.into(), step));
}

/// File › Export › Export As…. On a document with artboards the dialog and the export follow the
/// boards' union, not the canvas (#15291).
pub fn open(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let st = app.session.active().ok_or("no document")?;
    let (stem, size) = (stem_of(&st.doc.name), st.doc.size);
    let area = artboard_area(&st.doc);
    let source = area.map(|a| PixelSize::new(a.width(), a.height())).unwrap_or_else(|| PixelSize::new(size.width, size.height));
    open_sized(app, stem, source, Vec::new(), area)
}

/// The area File › Export As exports on a document with artboards (#15291): the union of the
/// top-level boards, clipped to the canvas. `None` when the document has no artboards or the
/// boards already cover the canvas; those keep today's whole-canvas export. The rule exists
/// because the canvas only ever grows to fit every board (`artboard_cmds::fit_canvas`) and
/// `layer.delete` never shrinks it, so the grown canvas can hold empty ground outside every
/// board - the white residue of the report - which must not travel into the file.
fn artboard_area(doc: &Document) -> Option<Rect> {
    let canvas = Rect::from_size(doc.size);
    let mut area = Rect::EMPTY;
    for (_, _, board) in doc.artboards() {
        area = area.union(&board.rect);
    }
    let area = area.intersect(&canvas);
    (!area.is_empty() && area != canvas).then_some(area)
}

/// Settings remembered before JPG's Quality became the 1..7 scale (#13722) still carry a 1..100
/// quality, and the dialog would fit 8..100 onto its top step. Put such a value on its nearest step
/// first, as `options_of` does for presets; a remembered step stays as it is.
fn migrate_remembered_jpg_quality(ctx: &egui::Context) {
    let remembered = craft::ui::runtime::memory::saved_value::<Option<ExportOptions>>(ctx, &REMEMBER);
    if let Some(mut last) = remembered.filter(|last| last.format == "jpg" && last.quality > JPG_QUALITY_MAX) {
        last.quality = jpg_quality_step(last.quality);
        craft::ui::runtime::memory::set_saved_value(ctx, &REMEMBER, Some(last));
    }
}

/// The dialog fitted to a `source`-sized document or layer. Fitting the document first would
/// replace a remembered pixel size the document can't take with the percent, even when the layer
/// can take it. The dialog is titled "Export As" for a document, one layer and several (#14803).
fn open_sized(app: &mut PhotocraftApp, stem: String, source: PixelSize, layers: Vec<LayerId>, area: Option<Rect>) -> Result<DialogId, String> {
    migrate_remembered_jpg_quality(app.ctx());
    let prefs = app.session.prefs().export.clone();
    let mut options = ExportOptions::default();
    // JPG's Quality is the 1..7 scale (#13722); the Export preference still carries the old 1..100
    // quality, so it opens as the nearest step, and with the shipped default 85 that is step 6.
    let jpeg_quality = jpg_step_of_preference(u8::try_from(prefs.jpeg_quality.clamp(1, 100)).unwrap_or(85));
    options.quality = jpeg_quality;
    options.lossless = prefs.webp_lossless;
    let mut defaults = ExportFormatDefaults::default();
    defaults.jpeg_quality = jpeg_quality;
    defaults.webp_quality = u8::try_from(prefs.webp_quality.clamp(1, 100)).unwrap_or(85);
    defaults.webp_lossless = prefs.webp_lossless;
    // One file per exportable layer of a selection: a single one is named after its layer, several go into a folder
    // (the dialog asks for it, #15028, #14808).
    let docs = layer_documents(app, &layers);
    let stem = match docs.as_slice() {
        [one] => layer_file_stem(&one.name),
        _ => stem,
    };
    let dialog = HostedExportAs::new(stem, source, options)
        .files(docs.len().max(1))
        .formats(dialog_formats())
        .defaults(defaults)
        .methods(RESAMPLE_CHOICES.to_vec())
        .presets(preset_library(app))
        .remember(REMEMBER)
        // The browser build's file dialog answers no folder, so Scale All exports one size at a time there.
        .folder_export(!cfg!(target_arch = "wasm32"));
    let id = app.framework.dialogs.open(dialog);
    app.export_open = Some(ExportOpen {
        #[cfg(test)]
        dialog: id,
        layers,
        area,
        source,
        texture: None,
        picking: false,
        work: None,
        last: None,
    });
    Ok(id)
}

/// Layer › Export As…: the same dialog for just the active layer (trimmed to its pixels).
pub fn open_layer(app: &mut PhotocraftApp, layer: LayerId) -> Result<DialogId, String> {
    let st = app.session.active().ok_or("no document")?;
    // Kept for the dialog: its size fields, preview and export use this composite.
    let ldoc = layer_source(&st.doc, layer)?;
    // The size fields follow the layer's trimmed size, so the dialog shows and edits the size
    // the layer exports at. The title names no layer: it is "Export As" for one layer and for
    // several (#14803).
    open_sized(app, stem_of(&ldoc.name), PixelSize::new(ldoc.size.width, ldoc.size.height), vec![layer], None)
}

/// Layer › Export As… with several layers (artboards, say) selected: the same dialog, then one
/// file per layer with its settings (#3629). `layers` are the selected layers in Layers panel
/// order, top row first (#14803); the dialog opens on the first of them that has pixels and its
/// preview shows that row: an empty, adjustment or off-canvas layer no longer stops it (#14806),
/// while any other failure (an unknown id) is the answer.
pub fn open_layers(app: &mut PhotocraftApp, layers: &[LayerId]) -> Result<DialogId, String> {
    match layers {
        [] => return Err("no selected layers".into()),
        [one] => return open_layer(app, *one),
        _ => {}
    }
    let st = app.session.active().ok_or("no document")?;
    let ldoc = exportable_layers(&st.doc, layers)?.swap_remove(0);
    // The batch is named after the document, as Quick Export names a selection's files.
    let stem = export_name(&stem_of(&st.doc.name));
    open_sized(app, stem, PixelSize::new(ldoc.size.width, ldoc.size.height), layers.to_vec(), None)
}

/// What a several-layer export says when no selected layer has pixels, as in the reference
/// application.
const NO_VALID_ASSET: &str = "No valid asset to export. Please resolve any warnings and try again.";

/// The export documents of the selected `ids` that have pixels on the canvas, in order. Empty,
/// adjustment and off-canvas layers are skipped (#14806); any other failure is still an error,
/// and so is a selection with nothing left to export.
fn exportable_layers(doc: &Arc<Document>, ids: &[LayerId]) -> Result<Vec<Arc<Document>>, String> {
    let mut docs = Vec::new();
    for id in ids {
        // Kept ([`LAYER_SOURCE`]): from the dialog they were made before it opened.
        match composite_for(None, doc, *id) {
            Ok(d) => docs.push(d),
            Err(e) if photocraft_engine::layer_menu_cmds::is_empty_layer(&e) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    if docs.is_empty() {
        return Err(tl!(NO_VALID_ASSET).into());
    }
    Ok(docs)
}

#[cfg(test)]
mod artboard_export_area_tests;
#[cfg(test)]
mod layer_asset_list_tests;
#[cfg(test)]
mod layer_empty_skip_tests;
#[cfg(test)]
mod layer_folder_export_tests;

/// Layer › Quick Export as PNG.
pub fn quick_export_layer_png(app: &mut PhotocraftApp, layer: LayerId) -> Result<Value, String> {
    let mut f = Map::new();
    f.insert("format".into(), json!("png"));
    f.insert("transparency".into(), json!(true));
    f.insert("scale".into(), json!(100));
    f.insert("__layer".into(), json!(layer.0));
    pick_and_export(app, f)
}

/// Export each selected layer or group to its own PNG, named after the source. The files are
/// written to the folder picked, each under a name no file there has yet; the layers are
/// composited before the folder dialog opens, so changing the selection or the document while it
/// is open changes nothing.
pub fn quick_export_selected_layers_png(app: &mut PhotocraftApp) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document")?;
    let layers = st.selected_layers();
    if layers.len() == 1 {
        return quick_export_layer_png(app, layers[0]);
    }
    if layers.is_empty() {
        return Err("no selected layers".into());
    }
    let (source, layers) = (st.doc.clone(), layers.to_vec());
    // With background jobs the layers are composited on a worker first, as Export As's are: on a
    // large storyboard each took seconds on the UI thread, and the compositor closed the window.
    if exports_in_background(app) && !layers.iter().all(|id| cached_layer_source(&source, *id).is_some()) {
        return prepare_quick_layers(app, source, layers);
    }
    quick_export_composited(app, &source, &layers)
}

/// [`quick_export_selected_layers_png`] once the `layers` of `source` are composited (or cheap to
/// composite here): the file dialog for one with pixels, the folder dialog for several, then the
/// files written on a worker with background jobs.
fn quick_export_composited(app: &mut PhotocraftApp, source: &Arc<Document>, layers: &[LayerId]) -> Result<Value, String> {
    let docs = exportable_layers(source, layers)?;
    if let [only] = docs.as_slice() {
        let suggested = layer_export_suggestion(&only.name, "png");
        return app.pick_export(&suggested, move |app, path| {
            if !path.to_ascii_lowercase().ends_with(".png") {
                return Err("Quick Export as PNG writes .png files".into());
            }
            write_quick(app, docs, vec![path], false)
        });
    }
    let names = layer_file_names(&docs, "png");
    #[cfg(target_arch = "wasm32")]
    return write_quick_pngs(app, &docs, names, false);
    #[cfg(not(target_arch = "wasm32"))]
    app.pick_export_folder(move |app, dir| {
        let dir = std::path::Path::new(&dir);
        // When a file already exists, a numbered alternative must also leave every other
        // selected layer's name available. Resolve each path just before writing it so names
        // the file system treats as aliases also get distinct destinations.
        let reserved: std::collections::HashSet<_> = names.iter().flat_map(|name| export_name_keys(name)).collect();
        let paths: Vec<String> = names
            .iter()
            .map(|name| {
                let stem = name.strip_suffix(".png").unwrap_or(name);
                unused_export_path(dir, stem, "png", |candidate| export_name_keys(candidate).iter().any(|key| reserved.contains(key)))
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        write_quick(app, docs, paths, true)
    })
}

/// Composites the selected `layers` of `source` on a worker ([`QUICK_PREPARE_JOB`]) and keeps them;
/// the job's end opens the file or folder dialog ([`on_job_event`]).
fn prepare_quick_layers(app: &mut PhotocraftApp, source: Arc<Document>, layers: Vec<LayerId>) -> Result<Value, String> {
    let name = source.layer(layers[0]).map(|l| l.name.clone()).unwrap_or_default();
    let template = "Preparing Quick Export: {name}";
    let label = crate::i18n::fmt(tl!(template), &[("name", &name)]);
    let params = json!({"layers": layers.iter().map(|l| l.0).collect::<Vec<_>>()});
    let doc = source.clone();
    let started = app
        .session
        .start_job(
            QUICK_PREPARE_JOB,
            params,
            &label,
            false,
            move |ctx| exportable_composites(ctx, &source, &layers),
            // Kept here, on the UI thread, only for the document as it still is.
            move |session, kept| {
                let ready = session.active().is_some_and(|st| Arc::ptr_eq(&st.doc, &doc));
                let ids: Vec<u64> = kept.iter().map(|(id, _)| id.0).collect();
                if ready {
                    keep_layer_sources(doc, kept);
                }
                Ok(json!({"layers": ids, "ready": ready}))
            },
        )
        .map_err(|e| e.to_string())?;
    match started {
        photocraft_engine::jobs::Started::Done(v) => {
            let ids: Vec<LayerId> =
                v.get("layers").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).map(LayerId).collect()).unwrap_or_default();
            let source = app.session.active().ok_or("no document")?.doc.clone();
            quick_export_composited(app, &source, &ids)
        }
        photocraft_engine::jobs::Started::Job(job) => {
            app.ui.status.clear();
            app.ui.status_error = false;
            Ok(json!({"job": job.0, "pending": true}))
        }
    }
}

/// Writes Quick Export's composited `docs` to `paths`: on a worker with background jobs
/// ([`start_export`], each file as it is), else here ([`write_quick_pngs`]).
fn write_quick(app: &mut PhotocraftApp, docs: Vec<Arc<Document>>, paths: Vec<String>, new_files_only: bool) -> Result<Value, String> {
    if !exports_in_background(app) {
        return write_quick_pngs(app, &docs, paths, new_files_only);
    }
    let first = paths.first().cloned().ok_or("no file to export")?;
    let profile = effective_source_profile(app, &docs[0]);
    // The exports hold their own references: the kept composites aren't needed after them.
    forget_layer_source();
    let files: Vec<(Arc<Document>, String)> = docs.into_iter().zip(paths).collect();
    let plan: ExportPlan = Box::new(move |_| Ok(files));
    start_export(app, &first, plan, None, ExportSettings { layer_alpha: true, xmp_all: false, ..Default::default() }, profile, None)
}

fn write_quick_pngs(app: &mut PhotocraftApp, docs: &[Arc<Document>], paths: impl IntoIterator<Item = String>, new_files_only: bool) -> Result<Value, String> {
    // The exports hold their own references: the kept composites aren't needed after them.
    forget_layer_source();
    let mut exported = Vec::new();
    for (doc, path) in docs.iter().zip(paths) {
        let doc: &Document = doc;
        crate::app::ensure_memory_to_save(doc, &path)?;
        let export = app.services.export.as_ref().ok_or("no exporter configured")?;
        let (bytes, warnings) = export(doc, &path, &ExportSettings { layer_alpha: true, xmp_all: false, ..Default::default() })?;
        // A file may have appeared at a generated path while the encoder was running.
        let write = if new_files_only {
            app.services.write_new.as_mut().ok_or("no exclusive export writer configured")?
        } else {
            app.services.write.as_mut().ok_or("no writer configured")?
        };
        write(&path, &bytes)?;
        crate::notices::io_warnings(app, &format!("Exported {}", crate::file_open::display_name(&path)), &warnings);
        exported.push(json!({"path": path, "bytes": bytes.len(), "warnings": warnings}));
    }
    app.ui.status = format!("Exported {} PNG files", exported.len());
    app.ui.status_error = false;
    Ok(json!({"files": exported}))
}

/// The first 80 characters of `name`, each control character and each character a file name
/// can't hold (`< > : " / \ | ? *`) turned into `_`.
fn file_name_chars(name: &str) -> String {
    name.chars().take(80).map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect()
}

fn export_name(name: &str) -> String {
    let name = file_name_chars(name);
    let name = name.trim().trim_matches('.');
    if name.is_empty() { "layer".into() } else { name.into() }
}

/// A single layer's export name: like [`export_name`], but boundary spaces and dots stay as the
/// name holds them; only a name that is empty or nothing but dots and whitespace falls back to
/// "layer".
fn layer_export_name(name: &str) -> String {
    let name = file_name_chars(name);
    if name.chars().all(|c| c.is_whitespace() || c == '.') { "layer".into() } else { name }
}

fn layer_export_suggestion(name: &str, ext: &str) -> String {
    generated_export_name(&layer_export_name(&stem_of(name)), ext, None)
}

/// Leave room within a 255-byte filename component for the atomic writer's temporary suffix.
const MAX_GENERATED_EXPORT_NAME_BYTES: usize = 200;

fn generated_export_name(stem: &str, ext: &str, number: Option<u64>) -> String {
    let suffix = number.map_or_else(String::new, |number| format!("-{number}"));
    let limit = MAX_GENERATED_EXPORT_NAME_BYTES.saturating_sub(ext.len()).saturating_sub(1 + suffix.len());
    let name_at = |limit| {
        let stem = stem.get(..stem.floor_char_boundary(limit)).unwrap_or_default();
        let stem = if stem.chars().all(|c| c.is_whitespace() || c == '.') { "layer" } else { stem };
        photocraft_engine::file_cmds::portable_device_name(format!("{stem}{suffix}.{ext}"))
    };
    let name = name_at(limit);
    // Truncation can expose a Windows device name. Its escape adds one byte.
    if name.len() > MAX_GENERATED_EXPORT_NAME_BYTES { name_at(limit.saturating_sub(1)) } else { name }
}

/// The files a multi-layer export writes: the chosen path, then numbered siblings named after
/// each layer, in the chosen path's format.
fn batch_paths<D: std::borrow::Borrow<Document>>(path: &str, docs: &[D]) -> Vec<String> {
    let first = std::path::Path::new(path);
    let parent = first.parent().unwrap_or_else(|| std::path::Path::new(""));
    let stem = first.file_stem().and_then(|s| s.to_str()).unwrap_or("layers");
    let ext = first.extension().and_then(|e| e.to_str()).unwrap_or("png");
    docs.iter()
        .enumerate()
        .map(|(i, doc)| {
            if i == 0 {
                return path.to_string();
            }
            let numbered = format!("{stem}-{}-{}", i + 1, export_name(&doc.borrow().name));
            // The first file's overwrite is handled by the Save dialog; never overwrite sibling
            // files silently on desktop. Downloads on the web are named by the browser.
            #[cfg(not(target_arch = "wasm32"))]
            let candidate = unused_export_path(parent, &numbered, ext, |_| false);
            #[cfg(target_arch = "wasm32")]
            let candidate = parent.join(format!("{numbered}.{ext}"));
            candidate.to_string_lossy().into_owned()
        })
        .collect()
}

/// Keep existing entries, including links (even dangling ones), when choosing an output path.
#[cfg(not(target_arch = "wasm32"))]
fn unused_export_path(dir: &std::path::Path, stem: &str, ext: &str, reserved: impl Fn(&str) -> bool) -> std::path::PathBuf {
    let candidate = dir.join(generated_export_name(stem, ext, None));
    if candidate.symlink_metadata().is_err() {
        return candidate;
    }
    let mut suffix = 1u64;
    loop {
        let name = generated_export_name(stem, ext, Some(suffix));
        let candidate = dir.join(&name);
        if !reserved(&name) && candidate.symlink_metadata().is_err() {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

/// The document a dialog exports: the whole image, or one layer (`__layer`); a whole-image
/// export with artboards is the composite cut to the boards' union (`__area`, #15291), so the
/// empty ground the grown canvas keeps outside them never reaches the file.
fn source_document_from(doc: Arc<Document>, f: &Map<String, Value>) -> Result<Arc<Document>, String> {
    match f.get("__layer").and_then(Value::as_u64) {
        // Kept ([`LAYER_SOURCE`]): the dialog's size fields, preview, estimate and export share one composite.
        Some(id) => layer_source(&doc, LayerId(id)),
        None => match area_of(f, doc.size)? {
            Some(area) => Ok(Arc::new(crop_to(&doc, area)?)),
            None => Ok(doc),
        },
    }
}

/// The `__area` a [`source_document_from`] crop gets, decoded from `[x, y, width, height]`.
/// Only [`open`] and its pipeline set it, always from [`artboard_area`] and so inside the
/// canvas; a settings map carrying anything else (a hand-written or replayed one) is an error,
/// never a guess. Indices come from data, so every number is checked before it becomes an edge.
fn area_of(f: &Map<String, Value>, canvas: Size) -> Result<Option<Rect>, String> {
    let Some(v) = f.get("__area") else { return Ok(None) };
    let bad = || "`__area` must be `[x, y, width, height]` in whole pixels".to_string();
    let nums: Vec<i64> = v.as_array().ok_or_else(bad)?.iter().map(Value::as_i64).collect::<Option<Vec<i64>>>().ok_or_else(bad)?;
    let [x, y, w, h] = nums.as_slice() else { return Err(bad()) };
    if *x < 0 || *y < 0 || *w < 1 || *h < 1 || x + w > i64::from(canvas.width) || y + h > i64::from(canvas.height) {
        return Err("`__area` must be at least one pixel and lie inside the canvas".into());
    }
    Ok(Some(Rect::new(*x as i32, *y as i32, (x + w) as i32, (y + h) as i32)))
}

/// The document as the canvas shows it inside `area`, as a one-layer copy of that size: the copy
/// an export writes, never the user's document. The visible layers are composited first, over the
/// whole canvas, and only then cut to `area`, so the file holds exactly what the canvas shows
/// there: a gradient fill keeps the layout it has on the canvas, and an effect whose source lies
/// outside the area (a stroke-only shape's glow too) still reaches into it. The crop of that one
/// pixel layer, on a private session, then brings everything else the document holds (channels,
/// paths, guides) to the area as Image > Crop does.
///
/// A source tile that can't be read from scratch composites as zeros, and the one-layer copy holds
/// only fresh tiles, so the checks after it would pass the damage into the file: the source's
/// health is checked before compositing, and a read failing while it runs refuses the composite.
fn crop_to(doc: &Document, area: Rect) -> Result<Document, String> {
    doc.scratch_health()?;
    let scratch = crate::scratch_reads::generation();
    let fmt = doc.pixel_format();
    let fmt = photocraft_color::PixelFormat::new(fmt.mode, fmt.sample, true);
    let composite = photocraft_compose::composite_to_surface(doc, area, fmt, None);
    if crate::scratch_reads::generation() != scratch {
        doc.scratch_health()?;
        return Err("a tile could not be read from the scratch file while the export was composited; try again".into());
    }
    let mut flat = doc.clone();
    flat.layers = vec![photocraft_doc::Layer::new(doc.name.clone(), photocraft_doc::LayerContent::Raster(composite))].into();
    flat.selection = None;
    let mut session = photocraft_engine::Session::new();
    session.add_document(flat, None);
    session
        .execute("image.crop", json!({"x": area.x0, "y": area.y0, "width": area.width(), "height": area.height(), "deleteCroppedPixels": true}))
        .map_err(|e| e.to_string())?;
    session.active().map(|st| (*st.doc).clone()).ok_or_else(|| "crop failed".into())
}

/// The `__area` field for `area`, as [`area_of`] reads it back.
fn area_json(area: Rect) -> Value {
    json!([area.x0, area.y0, area.width(), area.height()])
}

fn source_document(app: &PhotocraftApp, f: &Map<String, Value>) -> Result<Arc<Document>, String> {
    source_document_from(app.session.active().ok_or("no document")?.doc.clone(), f)
}

fn effective_source_profile(app: &PhotocraftApp, doc: &Document) -> Arc<Profile> {
    doc.icc_profile
        .as_ref()
        .and_then(|bytes| photocraft_engine::color_cmds::profile_from_bytes(bytes).ok())
        .filter(|profile| profile.color_space == photocraft_engine::color_cmds::mode_space(doc.mode))
        .unwrap_or_else(|| app.session.color().working(doc.mode))
}

fn s(f: &Map<String, Value>, k: &str) -> String {
    f.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}
fn n(f: &Map<String, Value>, k: &str, d: f64) -> f64 {
    f.get(k).and_then(Value::as_f64).unwrap_or(d)
}

/// Image Size's method for the exported copy (Export As › Resample). A missing choice is
/// Photoshop's default, Bicubic Automatic; an unknown one is an error, never a silent Bicubic.
/// The preview proxy (`max_side`) resamples bilinearly to stay fast, except for Nearest
/// Neighbor, whose hard pixel edges are the point of choosing it and cost nothing extra.
fn resample_method(f: &Map<String, Value>, max_side: Option<u32>) -> Result<&'static str, String> {
    let chosen = match f.get("resample") {
        None | Some(Value::Null) => DEFAULT_RESAMPLE,
        Some(v) => export_resample(v.as_str().ok_or("resample must be a string")?)?,
    };
    Ok(if max_side.is_some() && chosen != "nearest" { "bilinear" } else { chosen })
}

/// Whether the dialog asks for Nearest Neighbor (the preview then magnifies without smoothing).
fn nearest(f: &Map<String, Value>) -> bool {
    f.get("resample").and_then(Value::as_str) == Some("nearest")
}

/// The document as exported: scaled (engine Image Size, with the dialog's Resample method) and
/// flattened over white when transparency is off or the format has no alpha.
fn export_document(doc: &Document, f: &Map<String, Value>, max_side: Option<u32>, source_profile: &Profile) -> Result<Document, String> {
    let resample = resample_method(f, max_side)?;
    let srgb = s(f, "profile") == "srgb";
    let mut copy = doc.clone();
    if srgb {
        copy.icc_profile = Some(source_profile.to_bytes());
    }
    let mut session = photocraft_engine::Session::new();
    session.add_document(copy, None);
    if srgb && (doc.mode != ColorMode::Rgb || !source_profile.same_bytes(craft::cms::Builtin::Srgb.profile())) {
        session.execute("edit.convertToProfile", json!({"profile": "srgb", "intent": "perceptual"})).map_err(|e| e.to_string())?;
    }
    let (w, h) = export_pixels(f64::from(doc.size.width), f64::from(doc.size.height), f, max_side)?;
    if s_fmt(f) == "ico" && (w > 256.0 || h > 256.0) && max_side.is_none() {
        return Err("ICO export is limited to 256 × 256 pixels; reduce the export scale".into());
    }
    if (w - doc.size.width as f64).abs() >= 1.0 || (h - doc.size.height as f64).abs() >= 1.0 {
        session.execute("image.imageSize", json!({"width": w, "height": h, "resample": resample})).map_err(|e| e.to_string())?;
    }
    let fmt = s_fmt(f);
    if !f.get("transparency").and_then(Value::as_bool).unwrap_or(true) || fmt == "jpg" {
        session.execute("layer.flattenImage", json!({})).map_err(|e| e.to_string())?;
    }
    session.active().map(|d| (*d.doc).clone()).ok_or_else(|| "export failed".into())
}

/// Materialize the source interpretation only on the copy handed to an encoder.
fn export_for_encoding(doc: &Document, f: &Map<String, Value>, max_side: Option<u32>, source_profile: &Profile) -> Result<Document, String> {
    let mut out = export_document(doc, f, max_side, source_profile)?;
    if settings(f).embed_icc && out.icc_profile.is_none() && matches!(out.mode, ColorMode::Rgb | ColorMode::Grayscale) {
        out.icc_profile = Some(source_profile.to_bytes());
    }
    Ok(out)
}

/// The exported pixel size: each side scaled and rounded on its own, never below 1 px. The
/// dialog's size label and `export_document` share it so the label names the file's real size.
fn scaled_size(w: f64, h: f64, scale: f64) -> (f64, f64) {
    ((w * scale).round().max(1.0), (h * scale).round().max(1.0))
}

/// Largest side Export As will ask Image Size for. The same cap `image.imageSize` enforces.
pub(crate) const MAX_PX: f64 = 300_000.0;

fn finite_px(v: f64) -> Result<f64, String> {
    if !v.is_finite() || !(1.0..=MAX_PX).contains(&v) {
        return Err(format!("export size must be within 1..={MAX_PX} pixels"));
    }
    Ok(v.round())
}

/// The pixels `export_document` resizes to. Explicit width and height win; otherwise the percent
/// scale does, and a preview limit shrinks the long side before rounding (the same reduction the
/// scale path used before pixel fields existed).
fn export_pixels(src_w: f64, src_h: f64, f: &Map<String, Value>, max_side: Option<u32>) -> Result<(f64, f64), String> {
    // Exact pixels apply only in pixel mode. Scale mode keeps the percent, so each layer in a
    // multi-layer export is scaled from its own size rather than forced to the preview's pixels.
    let explicit = if s(f, "sizing") == "pixels" { f.get("width").and_then(Value::as_f64).zip(f.get("height").and_then(Value::as_f64)) } else { None };
    let (mut w, mut h) = if let Some((w, h)) = explicit {
        (finite_px(w)?, finite_px(h)?)
    } else {
        let mut scale = n(f, "scale", 100.0) / 100.0;
        if !scale.is_finite() || scale <= 0.0 {
            return Err("export scale must be a positive number".into());
        }
        if let Some(m) = max_side {
            let long = src_w.max(src_h) * scale;
            if long > f64::from(m) {
                scale *= f64::from(m) / long;
            }
        }
        return Ok(scaled_size(src_w, src_h, scale));
    };
    if let Some(m) = max_side {
        let long = w.max(h);
        if long > f64::from(m) && long > 0.0 {
            (w, h) = scaled_size(w, h, f64::from(m) / long);
        }
    }
    Ok((w, h))
}

fn s_fmt(f: &Map<String, Value>) -> String {
    let v = s(f, "format");
    if v.is_empty() { "png".into() } else { v }
}

fn lossless(f: &Map<String, Value>) -> bool {
    f.get("lossless").and_then(Value::as_bool).unwrap_or(false)
}

/// TGA bits per pixel: `"24"` or `"32"`; `"auto"` (the default) is 32 with an alpha channel or
/// transparency, else 24, as Export As wrote before it offered the choice.
fn tga_bits(f: &Map<String, Value>) -> Option<photocraft_io::TgaBits> {
    s(f, "tgaBits").parse().ok().and_then(photocraft_io::TgaBits::from_bits)
}

/// Metadata: `none` or `copyright` (Copyright and Contact Info). The dialog's earlier `exif` and
/// `all`, still in remembered settings, presets and recorded actions, load as Copyright.
fn metadata_choice(f: &Map<String, Value>) -> &'static str {
    if matches!(s(f, "metadata").as_str(), "copyright" | "exif" | "all") { "copyright" } else { "none" }
}

fn settings(f: &Map<String, Value>) -> ExportSettings {
    let fmt = s_fmt(f);
    let quality = n(f, "quality", 85.0).clamp(1.0, 100.0) as u8;
    // JPG's Quality is the 1..7 scale (#13722); WebP keeps its own 1..100 quality.
    let jpg_step = jpg_quality_step(quality);
    let metadata = s(f, "metadata");
    ExportSettings {
        jpeg_quality: (fmt == "jpg").then_some(jpg_encoder_quality(jpg_step)),
        // #7985 measured the reference application's steps 1-4 at 4:2:0 and steps 5-7 at 4:4:4;
        // since #13722 Quality is those steps, so the split follows the step and not the percent.
        jpeg_chroma_subsampling: fmt == "jpg" && jpg_step <= 4,
        // Step 6 is measured: it writes its own tables, which no encoder quality comes close to.
        jpeg_quantisation_tables: (fmt == "jpg" && jpg_step == JPG_QUALITY_DEFAULT).then(step_six_tables),
        webp_lossless: fmt != "webp" || lossless(f),
        webp_quality: (fmt == "webp" && !lossless(f)).then_some(quality),
        xmp_all: false,
        xmp_contact: metadata_choice(f) == "copyright",
        tga_bits: if fmt == "tga" { tga_bits(f) } else { None },
        embed_icc: f.get("embedProfile").and_then(Value::as_bool).unwrap_or(true),
        // Metadata: None drops EXIF and resolution as well as XMP. A missing key keeps them,
        // which is what Export As wrote before the choice existed.
        embed_metadata: metadata != "none",
        // Export As's JPGs are progressive (SOF2) in the reference application, measured at its
        // default quality; the scan layout is one setting for the whole dialog.
        jpeg_format: photocraft_codecs::JpegFormat::Progressive,
        // A layer's PNG keeps its alpha channel (#14816): the dialog exports one layer when it
        // carries `__layer` (its first layer) or `__layers` (several, one file each). File >
        // Export As has neither and keeps today's RGB for an opaque composite. Transparency off
        // flattens the layer and asks for no alpha, and only PNG was measured, so other formats
        // keep today's layout (#14968 review).
        layer_alpha: (f.contains_key("__layer") || f.contains_key("__layers"))
            && f.get("transparency").and_then(Value::as_bool).unwrap_or(true)
            && fmt == "png",
        ..Default::default()
    }
}

/// `settings` with the layer branches' kept alpha checked against the source document: the kept
/// alpha is measured only for an RGB document at 8 bits (#14816), and under the dialog's default
/// "Convert to sRGB" `export_document` converts a grayscale or CMYK source into an RGB 8-bit copy
/// before the encoder runs - so the decision happens here, on the source, not on that copy
/// (#14968 review).
fn source_scoped_settings(doc: &Document, f: &Map<String, Value>) -> ExportSettings {
    let mut s = settings(f);
    s.layer_alpha &= doc.mode == ColorMode::Rgb && doc.depth == SampleType::U8;
    s
}

/// Longest side of a general Export As preview proxy.
const PREVIEW_PROXY_SIDE: u32 = 512;

/// The preview and size estimate share a single reduced document. Resizing every layer twice is
/// especially expensive for layered PSDs, even when the canvas itself is small.
fn preview_proxy(doc: &Document, f: &Map<String, Value>, source_profile: &Profile) -> Result<Document, String> {
    export_for_encoding(doc, f, Some(if s_fmt(f) == "ico" { 256 } else { PREVIEW_PROXY_SIDE }), source_profile)
}

fn scaled_estimate(bytes: usize, doc: &Document, proxy: &Document, f: &Map<String, Value>) -> u64 {
    let full = match (f.get("width").and_then(Value::as_f64), f.get("height").and_then(Value::as_f64)) {
        (Some(w), Some(h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => w * h,
        _ => {
            let scale = n(f, "scale", 100.0) / 100.0;
            doc.size.width as f64 * scale * doc.size.height as f64 * scale
        }
    };
    let small = (proxy.size.width as f64 * proxy.size.height as f64).max(1.0);
    (bytes as f64 * full / small) as u64
}

struct PreviewPixels {
    estimate: Option<u64>,
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

/// The preview picture of `proxy`. Nearest Neighbor shows the proxy's own pixels: area-averaging
/// them down would grey the hard edges the method keeps (#23168).
fn preview_pixels(proxy: &Document, f: &Map<String, Value>, estimate: Option<u64>) -> PreviewPixels {
    let side = if nearest(f) { proxy.size.width.max(proxy.size.height) } else { 360 };
    let img = photocraft_compose::thumbnail(proxy, side);
    PreviewPixels { estimate, width: img.width as usize, height: img.height as usize, rgba: img.pixels }
}

/// Reuses the size estimate's encoded proxy so lossy WebP displays the pixels the selected quality actually writes.
fn preview_from_proxy(
    doc: &Document,
    proxy: &Document,
    fields: &Map<String, Value>,
    encode: impl FnOnce(&Document, &str, &ExportSettings) -> Result<Vec<u8>, String>,
) -> Result<PreviewPixels, String> {
    let options = source_scoped_settings(doc, fields);
    let encoded = encode(proxy, &format!("estimate.{}", s_fmt(fields)), &options);
    let estimate = encoded.as_ref().ok().map(|bytes| scaled_estimate(bytes.len(), doc, proxy, fields));
    if options.webp_quality.is_none() {
        return Ok(preview_pixels(proxy, fields, estimate));
    }
    let max_pixels = u64::from(PREVIEW_PROXY_SIDE).pow(2);
    let limits = photocraft_codecs::Limits { max_width: PREVIEW_PROXY_SIDE, max_height: PREVIEW_PROXY_SIDE, max_pixels, max_alloc: max_pixels * 8 };
    let image =
        photocraft_codecs::decode_with(&encoded?, &photocraft_codecs::DecodeOptions { limits, ..Default::default() }).map_err(|error| error.to_string())?;
    if image.width() != proxy.size.width || image.height() != proxy.size.height {
        return Err("export preview size does not match the proxy".into());
    }
    let rgba = image.convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8);
    Ok(PreviewPixels { estimate, width: rgba.width() as usize, height: rgba.height() as usize, rgba: rgba.into_data() })
}

fn preview_sync(app: &PhotocraftApp, doc: &Document, f: &Map<String, Value>, source_profile: &Profile) -> Result<PreviewPixels, String> {
    let proxy = preview_proxy(doc, f, source_profile)?;
    preview_from_proxy(doc, &proxy, f, |proxy, path, settings| {
        let export = app.services.export.as_ref().ok_or("no exporter installed")?;
        export(proxy, path, settings).map(|(bytes, _)| bytes)
    })
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
struct PendingPreview {
    key: egui::Id,
    signature: String,
    result: Arc<Mutex<Option<Result<PreviewPixels, String>>>>,
}

#[cfg(not(target_arch = "wasm32"))]
fn background_preview_needed(doc: &Document) -> bool {
    doc.walk().len() > 32 || doc.size.area() > 16_000_000
}

/// Native app: keep the UI responsive while a many-layer document is reduced and encoded.
/// A single pending job per document also avoids starting a worker for every slider tick.
#[cfg(not(target_arch = "wasm32"))]
fn poll_or_start_preview(
    ctx: &egui::Context,
    key: egui::Id,
    signature: &str,
    doc: Arc<Document>,
    fields: &Map<String, Value>,
    source_profile: Arc<Profile>,
) -> Option<Result<PreviewPixels, String>> {
    let pending_key = egui::Id::unique(("export-preview-pending", doc.id.0));
    let pending: Option<PendingPreview> = ctx.data(|d| d.get_temp(pending_key));
    if let Some(pending) = pending {
        let result = pending.result.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()?;
        ctx.data_mut(|d| d.remove::<PendingPreview>(pending_key));
        if pending.key == key && pending.signature == signature {
            return Some(result);
        }
    }

    let result = Arc::new(Mutex::new(None));
    let shared = result.clone();
    let repaint = ctx.clone();
    let fields = fields.clone();
    let started = std::thread::Builder::new().name("export-preview".into()).spawn(move || {
        let prepared = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let source = source_document_from(doc.clone(), &fields).unwrap_or(doc);
            let proxy = preview_proxy(&source, &fields, &source_profile)?;
            preview_from_proxy(&source, &proxy, &fields, encode_preview_native)
        }))
        .unwrap_or_else(|_| Err("preview worker panicked".into()));
        *shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(prepared);
        repaint.request_repaint();
    });
    match started {
        Ok(_) => {
            ctx.data_mut(|d| d.insert_temp(pending_key, PendingPreview { key, signature: signature.to_string(), result }));
            None
        }
        Err(error) => Some(Err(format!("could not start preview worker: {error}"))),
    }
}

/// The native exporter uses this same IO encoder. Keep the entire estimate off the UI thread.
#[cfg(not(target_arch = "wasm32"))]
fn encode_preview_native(proxy: &Document, path: &str, settings: &ExportSettings) -> Result<Vec<u8>, String> {
    photocraft_io::export(proxy, path, &settings.io_options()).map(|encoded| encoded.bytes).map_err(|error| error.to_string())
}

/// Exports up to this many pixels get an exact size: the full image encoded as Export will
/// write it, as Photoshop's Export As reports (#6595). Larger ones keep the proxy estimate, which
/// reads low for detailed images (a downscaled proxy compresses better).
#[cfg(not(target_arch = "wasm32"))]
const EXACT_ESTIMATE_PX: f64 = 40_000_000.0;

/// The exported file's size in bytes, from encoding the full export, or `None` when it is too
/// large to encode for an estimate or can't be encoded.
#[cfg(not(target_arch = "wasm32"))]
fn exact_estimate(doc: &Document, f: &Map<String, Value>, source_profile: &Profile) -> Option<u64> {
    // The size `export_document` will make: exact pixels only in pixel mode, else the scale.
    let (w, h) = export_pixels(f64::from(doc.size.width), f64::from(doc.size.height), f, None).ok()?;
    let px = w * h;
    if !px.is_finite() || px > EXACT_ESTIMATE_PX {
        return None;
    }
    let full = export_for_encoding(doc, f, None, source_profile).ok()?;
    let bytes = photocraft_io::export(&full, &format!("estimate.{}", s_fmt(f)), &source_scoped_settings(doc, f).io_options()).ok()?.bytes;
    u64::try_from(bytes.len()).ok()
}

/// The exact size for `signature`, worked out off the UI thread: `None` until it is ready (the
/// proxy estimate shows meanwhile), then `Some(None)` when there is no exact size.
#[cfg(not(target_arch = "wasm32"))]
fn poll_or_start_exact_estimate(
    ctx: &egui::Context,
    key: egui::Id,
    signature: &str,
    doc: Arc<Document>,
    fields: &Map<String, Value>,
    source_profile: Arc<Profile>,
) -> Option<Option<u64>> {
    type Done = Arc<Mutex<Option<Option<u64>>>>;
    let done_key = key.with("exact-estimate");
    if let Some((sig, size)) = ctx.data(|d| d.get_temp::<(String, Option<u64>)>(done_key))
        && sig == signature
    {
        return Some(size);
    }
    let pending_key = key.with("exact-estimate-pending");
    if let Some((sig, result)) = ctx.data(|d| d.get_temp::<(String, Done)>(pending_key)) {
        if sig == signature {
            let size = result.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()?;
            ctx.data_mut(|d| {
                d.remove::<(String, Done)>(pending_key);
                d.insert_temp(done_key, (sig, size));
            });
            return Some(size);
        }
        // Settings changed meanwhile: that worker's answer is for other settings.
        if result.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_none() {
            return None;
        }
    }
    let result: Done = Arc::new(Mutex::new(None));
    let shared = result.clone();
    let repaint = ctx.clone();
    let fields = fields.clone();
    let started = std::thread::Builder::new().name("export-estimate".into()).spawn(move || {
        let size = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let source = source_document_from(doc.clone(), &fields).unwrap_or(doc);
            exact_estimate(&source, &fields, &source_profile)
        }))
        .unwrap_or(None);
        *shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(size);
        repaint.request_repaint();
    });
    if started.is_ok() {
        ctx.data_mut(|d| d.insert_temp(pending_key, (signature.to_string(), result)));
        None
    } else {
        Some(None)
    }
}

/// The dialog's driver, a `dialogs::TAKERS` row: answers the preview and save requests the dialog
/// filed, stores its preset edits, and exports when it finishes with a path. Each request is taken
/// once, so a second pass in a frame answers none of them again.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(mut open) = app.export_open.take() else { return };
    if drive(app, ctx, &mut open) {
        app.export_open = Some(open);
    }
}

/// Runs one step of [`take`] on `open`; `false` once the dialog is closed.
fn drive(app: &mut PhotocraftApp, ctx: &egui::Context, open: &mut ExportOpen) -> bool {
    match app.framework.dialogs.take::<HostedExportAs>() {
        Some(DialogResult::Ok(result)) => {
            if let Err(error) = finish(app, ctx, open, result) {
                app.ui.status = error;
                app.ui.status_error = true;
            }
            return false;
        }
        Some(_) => {
            // Cancelled: nothing needs the layers kept composited for it.
            forget_layer_source();
            return false;
        }
        None => {}
    }
    let Some(dialog) = app.framework.dialogs.get_mut::<HostedExportAs>() else { return false };
    let wanted = dialog.wanted_preview();
    let events = dialog.take_preset_events();
    let pick = dialog.pick_path();
    // A created preset's value is in the library under its name.
    let saved: Vec<(String, ExportOptions)> = events
        .iter()
        .filter_map(|event| match event {
            NamedPresetEvent::Create { name, .. } => {
                dialog.saved_presets().items().into_iter().find(|item| &item.name == name).map(|item| (name.clone(), item.value.clone()))
            }
            _ => None,
        })
        .collect();
    for event in events {
        store_preset(app, open.source, event, &saved);
    }
    if let Some(request) = pick {
        let key = request.key.clone();
        let suggested = request.file_name.clone().unwrap_or_default();
        let answer = move |app: &mut PhotocraftApp, path: String| -> Result<Value, String> {
            if let Some(open) = app.export_open.as_mut() {
                open.picking = false;
            }
            if let Some(dialog) = app.framework.dialogs.get_mut::<HostedExportAs>() {
                dialog.answer_path(key, PathBuf::from(path));
            }
            Ok(json!({}))
        };
        // The dialog's request says whether the answer is a folder (several Scale All sizes, several layers' files on
        // the desktop) or a file named after the document or its one layer.
        // PLAN: `pick_export` remembers the chosen folder when the answer is taken, before the export it leads to has run, so a failed export still moves where the next one starts.
        let asked = if matches!(request.kind, PathKind::Folder) { app.ask_folder(answer) } else { app.pick_export(&suggested, answer) };
        match asked {
            Ok(_) => open.picking = true,
            Err(error) => {
                if let Some(dialog) = app.framework.dialogs.get_mut::<HostedExportAs>() {
                    dialog.cancel_requests();
                }
                if error != crate::file_dialog::CANCELLED {
                    app.ui.status = error;
                    app.ui.status_error = true;
                }
            }
        }
    } else if open.picking && !app.file_dialog_open() {
        // The save dialog ended without an answer: the dialog's Export works again.
        open.picking = false;
        if let Some(dialog) = app.framework.dialogs.get_mut::<HostedExportAs>() {
            dialog.cancel_requests();
        }
    }
    // The settings did not change but the working profile or the scratch read-error generation did: ask again for the
    // same revision.
    let wanted = wanted.or_else(|| {
        let (revision, options, hash, scratch) = open.last.as_ref()?;
        (working_profile_hash(app) != *hash || crate::scratch_reads::generation() != *scratch).then(|| PreviewRequest::new(*revision, options.clone()))
    });
    if let Some(request) = wanted {
        open.last = Some((request.revision, request.options.clone(), working_profile_hash(app), crate::scratch_reads::generation()));
        open.work = start_preview(app, open, request);
    }
    answer_preview(app, ctx, open);
    true
}

/// The documents a Layer › Export As of several `layers` writes, one per layer with pixels (#14806); empty for one
/// layer or the whole document.
fn layer_documents(app: &PhotocraftApp, layers: &[LayerId]) -> Vec<Arc<Document>> {
    if layers.len() < 2 {
        return Vec::new();
    }
    app.session.active().and_then(|st| exportable_layers(&st.doc, layers).ok()).unwrap_or_default()
}

/// The working profile an untagged active document is previewed under; `None` for a tagged one,
/// whose own profile decides. Tagged documents skip the profile lookup on every frame.
fn working_profile_hash(app: &PhotocraftApp) -> Option<String> {
    let doc = &app.session.active()?.doc;
    doc.icc_profile.is_none().then(|| app.session.color().working(doc.mode).content_hash().to_string())
}

/// One preset edit of the dialog, stored through the engine's commands. `created` holds the values
/// of the presets the dialog made this pass.
/// The settings a saved preset stores for `options`: [`settings_from`] in values every build's
/// preset list accepts. Copyright and Contact Info is stored as `all`, which loads back as it
/// (#13729), and the scale is held to the preset list's 1..=1000 % (#13738).
fn preset_settings(options: &ExportOptions, source: PixelSize) -> Map<String, Value> {
    let mut f = settings_from(options, source);
    if metadata_choice(&f) == "copyright" {
        f.insert("metadata".into(), json!("all"));
    }
    let scale = n(&f, "scale", 100.0);
    f.insert("scale".into(), json!(if scale.is_finite() { scale.clamp(1.0, 1000.0) } else { 100.0 }));
    f
}

fn store_preset(app: &mut PhotocraftApp, source: PixelSize, event: NamedPresetEvent<String>, created: &[(String, ExportOptions)]) {
    let (id, params) = match event {
        NamedPresetEvent::Create { name, .. } => {
            let Some((_, options)) = created.iter().find(|(made, _)| *made == name) else { return };
            ("file.export.presets.save", json!({"name": name, "settings": preset_settings(options, source)}))
        }
        NamedPresetEvent::Delete(name) => ("file.export.presets.delete", json!({"name": name})),
        NamedPresetEvent::Rename { key, text, .. } => ("file.export.presets.rename", json!({"name": key, "newName": text})),
        _ => return,
    };
    if let Err(error) = app.run(id, params) {
        app.ui.status = error;
        app.ui.status_error = true;
    }
}

/// The work for a new preview request: the document and profile it is made from, captured now.
fn start_preview(app: &PhotocraftApp, open: &ExportOpen, request: PreviewRequest<ExportOptions>) -> Option<PreviewWork> {
    let st = app.session.active()?;
    let doc = st.doc.clone();
    let mut settings = settings_from(&request.options, open.source);
    // The preview of several layers shows the first.
    if let Some(layer) = open.layers.first() {
        settings.insert("__layer".into(), json!(layer.0));
    }
    // A whole-document preview of an artboard document shows the boards' area (#15291).
    if let Some(area) = open.area {
        settings.insert("__area".into(), area_json(area));
    }
    let profile = effective_source_profile(app, &doc);
    let signature = format!("{}:{}", Value::Object(settings.clone()), profile.content_hash());
    let layer = open.layers.first().map(|layer| layer.0);
    let key = egui::Id::unique(("export-preview", doc.id.0, st.revision, layer, crate::scratch_reads::generation()));
    Some(PreviewWork { revision: request.revision, settings, signature, key, doc, profile, answered: None })
}

/// Gives the dialog the preview of the work in progress when it is ready, then the exact size
/// estimate when that is. The work ends when the last of them is given.
fn answer_preview(app: &mut PhotocraftApp, ctx: &egui::Context, open: &mut ExportOpen) {
    let Some(mut work) = open.work.take() else { return };
    let mut give = None;
    if work.answered.is_none() {
        #[cfg(not(target_arch = "wasm32"))]
        let result = if background_preview_needed(&work.doc) {
            poll_or_start_preview(ctx, work.key, &work.signature, work.doc.clone(), &work.settings, work.profile.clone())
        } else {
            Some(sync_preview(app, &work))
        };
        #[cfg(target_arch = "wasm32")]
        let result = Some(sync_preview(app, &work));
        if let Some(result) = result {
            let preview = preview_of(ctx, open, &work, result);
            work.answered = Some(preview.clone());
            give = Some(preview);
        }
    }
    let mut done = false;
    if let Some(answered) = &work.answered {
        #[cfg(not(target_arch = "wasm32"))]
        match poll_or_start_exact_estimate(ctx, work.key, &work.signature, work.doc.clone(), &work.settings, work.profile.clone()) {
            Some(Some(bytes)) => {
                give = Some(answered.clone().estimate(SizeEstimate::Exact(bytes)));
                done = true;
            }
            Some(None) => done = true,
            None => {}
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = answered;
            done = true;
        }
    }
    if let (Some(preview), Some(dialog)) = (give, app.framework.dialogs.get_mut::<HostedExportAs>()) {
        dialog.set_preview(preview);
    }
    if !done {
        open.work = Some(work);
    }
}

/// The preview of `work` made on this thread, for a document small enough not to stall the frame.
fn sync_preview(app: &PhotocraftApp, work: &PreviewWork) -> Result<PreviewPixels, String> {
    let source = source_document_from(work.doc.clone(), &work.settings).unwrap_or_else(|_| work.doc.clone());
    preview_sync(app, &source, &work.settings, &work.profile)
}

/// The dialog's answer for `work`: the picture as a texture the dialog's state names (kept in
/// `open`), with the proxy's size estimate, or the failure. A small export is magnified to fill the
/// preview, and with Nearest Neighbor that keeps hard pixel edges too.
fn preview_of(ctx: &egui::Context, open: &mut ExportOpen, work: &PreviewWork, result: Result<PreviewPixels, String>) -> ExportPreview {
    match result {
        Ok(pixels) => {
            let filter = if nearest(&work.settings) { egui::TextureOptions::NEAREST } else { egui::TextureOptions::LINEAR };
            let image = egui::ColorImage::from_rgba_unmultiplied([pixels.width, pixels.height], &pixels.rgba);
            let texture = ctx.load_texture("export-preview", image, filter);
            let state = PreviewState::Ready(egui::load::SizedTexture::from_handle(&texture));
            open.texture = Some(texture);
            let preview = ExportPreview::new(work.revision, state);
            match pixels.estimate {
                Some(bytes) => preview.estimate(SizeEstimate::Proxy(bytes)),
                None => preview,
            }
        }
        Err(error) => {
            log::warn!("Export As preview failed: {error}");
            ExportPreview::new(work.revision, PreviewState::Failed(error.into()))
        }
    }
}

/// What the dialog's Export does once its path is known: writes the document at each Scale All
/// size, or one file per layer, then remembers the settings for the next open. A failed export
/// leaves them as they were.
fn finish(app: &mut PhotocraftApp, ctx: &egui::Context, open: &ExportOpen, result: ExportAsResult) -> Result<Value, String> {
    let path = result.path.to_string_lossy().into_owned();
    let mut f = settings_from(&result.options, open.source);
    let rows = result.options.scale_rows();
    let exported = if open.layers.len() > 1 {
        export_layers(app, &f, &open.layers, &path)?
    } else {
        if let Some(layer) = open.layers.first() {
            f.insert("__layer".into(), json!(layer.0));
        }
        if let Some(area) = open.area {
            f.insert("__area".into(), area_json(area));
        }
        // With more than one output the path is the folder the files go into.
        if result.outputs.len() > 1 { export_sizes(app, &f, &rows, &path)? } else { export_to(app, &scaled_fields(&f, rows[0].size.factor()), &path)? }
    };
    result.remember(ctx);
    Ok(exported)
}

/// Exports the dialog's source (the document, or the layer `__layer`) to `path` with the settings
/// `f`. A whole-document export is kept by an action being recorded, with its destination and
/// settings (#7207); a layer's isn't, since its layer is this document's.
fn export_to(app: &mut PhotocraftApp, f: &Map<String, Value>, path: &str) -> Result<Value, String> {
    let step = (!f.contains_key("__layer")).then(|| {
        let mut step = settings_of(f);
        step.insert("path".into(), json!(path));
        Value::Object(step)
    });
    if exports_in_background(app) {
        // Composited (a layer not kept yet), converted, encoded and written on the export's worker.
        let doc = app.session.active().ok_or("no document")?.doc.clone();
        let source_profile = effective_source_profile(app, &doc);
        let settings = source_scoped_settings(&doc, f);
        let (fields, target) = (f.clone(), path.to_string());
        let plan: ExportPlan = Box::new(move |_: &photocraft_engine::jobs::JobCtx| Ok(vec![(source_document_from(doc, &fields)?, target)]));
        return start_export(app, path, plan, Some(f.clone()), settings, source_profile, step);
    }
    let doc = source_document(app, f);
    // The export holds its own reference: the kept composite isn't needed after it.
    forget_layer_source();
    let doc = doc?;
    let source_profile = effective_source_profile(app, &doc);
    let r = write_export(app, &doc, f, path, &source_profile)?;
    if let Some(step) = step {
        record_export(&mut app.session, step);
    }
    Ok(r)
}

/// Asks where to save, then [`export_to`]s: Quick Export as PNG's way of exporting without the dialog.
/// A layer's name may hold characters a file name can't (#14810): `a/b:c*?` suggests `a_b_c__`.
fn pick_and_export(app: &mut PhotocraftApp, f: Map<String, Value>) -> Result<Value, String> {
    let doc = source_document(app, &f)?;
    let ext = s_fmt(&f);
    let suggested = if f.contains_key("__layer") { layer_export_suggestion(&doc.name, &ext) } else { format!("{}.{ext}", stem_of(&doc.name)) };
    app.pick_export(&suggested, move |app, path| export_to(app, &f, &path))
}

/// The dialog settings `f` with the export size multiplied by `factor` (a Scale All row).
fn scaled_fields(f: &Map<String, Value>, factor: f64) -> Map<String, Value> {
    let mut out = f.clone();
    if (factor - 1.0).abs() > f64::EPSILON {
        out.insert("scale".into(), json!(n(f, "scale", 100.0) * factor));
        for key in ["width", "height"] {
            if let Some(v) = f.get(key).and_then(Value::as_f64) {
                out.insert(key.into(), json!((v * factor).round().max(1.0)));
            }
        }
    }
    out
}

/// A row's suffix as part of a file name: characters a file name can't hold become `_`.
fn file_suffix(suffix: &str) -> String {
    suffix.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect()
}

/// The file names a batch writes, `<name><suffix>.<ext>` per row, or an error naming the first one two
/// rows share (suffixes that sanitize alike, or differ only in case, count: a file system may fold them, by
/// upper-casing as Windows does, so `σ` and `ς` are one). Nothing is written then.
fn batch_file_names(stem: &str, ext: &str, rows: &[ScaleRow]) -> Result<Vec<String>, String> {
    let names: Vec<String> = rows.iter().map(|row| format!("{stem}{}.{ext}", file_suffix(&row.suffix))).collect();
    for (i, name) in names.iter().enumerate() {
        if names[..i].iter().any(|other| other.to_uppercase() == name.to_uppercase() || other.to_lowercase() == name.to_lowercase()) {
            let template = "Two sizes would write the same file, {name}; give each size its own suffix";
            return Err(crate::i18n::fmt(tl!(template), &[("name", name)]));
        }
    }
    Ok(names)
}

/// Scale All with several rows (#15028): `<name><suffix>.<ext>` in the folder `dir` for each row, at the
/// row's multiple of the export size. Only a folder was chosen, so nothing already there is replaced:
/// any entry at a target path (a file, or a link the writer would follow) stops the whole batch before
/// the first write.
fn export_sizes(app: &mut PhotocraftApp, f: &Map<String, Value>, rows: &[ScaleRow], dir: &str) -> Result<Value, String> {
    let doc = source_document(app, f);
    // The export holds its own reference: the kept composite isn't needed after it.
    forget_layer_source();
    let doc = doc?;
    let source_profile = effective_source_profile(app, &doc);
    let stem = stem_of(&doc.name);
    let stem = export_name(&if f.contains_key("__layer") { layer_export_name(&stem) } else { stem });
    let names = batch_file_names(&stem, &s_fmt(f), rows)?;
    #[cfg(not(target_arch = "wasm32"))]
    for name in &names {
        let path = std::path::Path::new(dir).join(name);
        if let Ok(meta) = path.symlink_metadata() {
            let message = if meta.file_type().is_symlink() {
                let template = "{path} is a link; nothing was written. Choose another folder or change the suffix";
                tl!(template)
            } else {
                let template = "{path} already exists; nothing was written. Choose another folder or change the suffix";
                tl!(template)
            };
            return Err(crate::i18n::fmt(message, &[("path", &path.display().to_string())]));
        }
    }
    let mut exported = Vec::new();
    for (row, name) in rows.iter().zip(&names) {
        let path = std::path::Path::new(dir).join(name).to_string_lossy().into_owned();
        // A file can appear after the batch check, including while we encode it.
        exported.push(write_export_file(app, &doc, &scaled_fields(f, row.size.factor()), &path, &source_profile, !cfg!(target_arch = "wasm32"))?);
    }
    let template = "Exported {n} files";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("n", &exported.len().to_string())]);
    app.ui.status_error = false;
    Ok(json!({"exported": exported}))
}

/// Exports `doc` to `path` with the dialog settings `f` (Export As, and its replayed action step).
fn write_export(app: &mut PhotocraftApp, doc: &Document, f: &Map<String, Value>, path: &str, source_profile: &Profile) -> Result<Value, String> {
    write_export_file(app, doc, f, path, source_profile, false)
}

fn write_export_file(
    app: &mut PhotocraftApp,
    doc: &Document,
    f: &Map<String, Value>,
    path: &str,
    source_profile: &Profile,
    new_file_only: bool,
) -> Result<Value, String> {
    let out = export_for_encoding(doc, f, None, source_profile)?;
    crate::app::ensure_memory_to_save(&out, path)?;
    let export = app.services.export.as_ref().ok_or("no exporter configured")?;
    let (bytes, warnings) = export(&out, path, &source_scoped_settings(doc, f))?;
    let write = if new_file_only {
        app.services.write_new.as_mut().ok_or("no exclusive export writer configured")?
    } else {
        app.services.write.as_mut().ok_or("no writer configured")?
    };
    write(path, &bytes)?;
    // The size the way Image Size and Canvas Size write one: the locale's decimal mark and unit names (#19302).
    let size = craft::ui::runtime::env::Env::of_root(app.ctx()).units().file_size(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
    let template = "Exported {path} ({size})";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("path", path), ("size", &size)]);
    app.ui.status_error = false;
    let template = "Exported {path}";
    let what = crate::i18n::fmt(tl!(template), &[("path", &crate::file_open::display_name(path))]);
    crate::notices::io_warnings(app, &what, &warnings);
    Ok(json!({"path": path, "bytes": bytes.len(), "warnings": warnings}))
}

/// Replays a recorded Export As step (#7207): the active document exported to the recorded `path`
/// with the recorded settings, without the dialog. The remembered dialog settings are untouched.
pub(crate) fn replay(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let path = params.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()).ok_or("Export As needs a `path`")?;
    let f = params.as_object().map(settings_of).unwrap_or_default();
    if let Some(format) = f.get("format").filter(|v| !valid_setting("format", v)) {
        return Err(format!("Export As can't write the format {format}"));
    }
    // A setting out of the dialog's range or of the wrong type is an error, not quietly its
    // default: the step would otherwise write something other than what was recorded.
    if let Some((key, v)) = f.iter().find(|(k, v)| !valid_setting(k, v)) {
        return Err(format!("Export As: `{key}` can't be {v}"));
    }
    let doc = app.session.active().ok_or("no document")?.doc.clone();
    // The area the dialog exported when it recorded the step (#15291): a document with
    // artboards exports their union, recomputed from the document as it stands now. The
    // recorded step holds the dialog's settings, never the crop itself.
    let doc = match artboard_area(&doc) {
        Some(area) => Arc::new(crop_to(&doc, area)?),
        None => doc,
    };
    let source_profile = effective_source_profile(app, &doc);
    write_export(app, &doc, &f, path, &source_profile)
}

/// Several layers, each exported with the dialog's settings `f`. `ids` are the rows in Layers
/// panel order, top row first (#14803). Empty, adjustment
/// and off-canvas layers are skipped (#14806). With several files on the desktop `path` is the folder the dialog
/// asked for, and each layer is written there as `<layer name>.<ext>`, replacing a file of that
/// name (#14808). One file is written at `path`; the web downloads each file, the first under
/// `path` and the others under numbered names derived from that filename and their layer names.
fn export_layers(app: &mut PhotocraftApp, f: &Map<String, Value>, ids: &[LayerId], path: &str) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document")?;
    let source_profile = effective_source_profile(app, &st.doc);
    if ids.is_empty() {
        return Err("no selected layers".into());
    }
    let source = st.doc.clone();
    let settings = source_scoped_settings(&source, f);
    // `layer_file_names` numbers a shared layer name from the upper layer down over bottom-to-top
    // input (#14808), so the documents are built in that order for the names.
    let mut rows_bottom_up: Vec<LayerId> = ids.to_vec();
    rows_bottom_up.reverse();
    if exports_in_background(app) {
        // Each layer is composited (unless kept), converted and written on the export's worker.
        let (ext, target) = (s_fmt(f), path.to_string());
        let plan: ExportPlan = Box::new(move |ctx: &photocraft_engine::jobs::JobCtx| {
            let mut docs = Vec::new();
            for id in &rows_bottom_up {
                ctx.check().map_err(|e| e.to_string())?;
                match composite_for(Some(ctx), &source, *id) {
                    Ok(d) => docs.push(d),
                    Err(e) if photocraft_engine::layer_menu_cmds::is_empty_layer(&e) => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            if docs.is_empty() {
                return Err(tl!(NO_VALID_ASSET).into());
            }
            let folder = docs.len() > 1;
            let paths: Vec<String> = if folder {
                // A folder's rows are written in Layers panel order, top row first (#14803).
                let names = layer_file_names(&docs, &ext);
                docs.reverse();
                names.into_iter().rev().map(|name| std::path::Path::new(&target).join(name).to_string_lossy().into_owned()).collect()
            } else {
                batch_paths(&target, &docs)
            };
            if folder {
                for path in &paths {
                    replace_link(std::path::Path::new(path))?;
                }
            }
            Ok(docs.into_iter().zip(paths).collect())
        });
        return start_export(app, path, plan, Some(f.clone()), settings, source_profile, None);
    }
    let docs = exportable_layers(&source, &rows_bottom_up);
    // The exports hold their own references: the kept composites aren't needed after them.
    forget_layer_source();
    let mut docs = docs?;
    let folder = docs.len() > 1 && !cfg!(target_arch = "wasm32");
    let paths: Vec<String> = if folder {
        // A folder holds one file per layer by name, so its rows are written in the order they are
        // listed: Layers panel order, top row first (#14803).
        let names = layer_file_names(&docs, &s_fmt(f));
        docs.reverse();
        names.into_iter().rev().map(|name| std::path::Path::new(path).join(name).to_string_lossy().into_owned()).collect()
    } else {
        // The web gives `path` to the first layer it downloads and numbers the rest after it; that
        // stays the bottom-most layer, as before this item.
        batch_paths(path, &docs)
    };
    let mut exported = Vec::new();
    for (doc, path) in docs.iter().zip(paths) {
        // Only a folder was chosen, so a link where a file goes is removed rather than written through.
        if folder {
            replace_link(std::path::Path::new(&path))?;
        }
        exported.push(write_layer_file(app, doc, f, &settings, &source_profile, &path)?);
    }
    let template = "Exported {n} files";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("n", &exported.len().to_string())]);
    app.ui.status_error = false;
    Ok(json!({"files": exported}))
}

/// One layer's file of a Layer › Export As: rendered with the dialog's settings and written.
fn write_layer_file(
    app: &mut PhotocraftApp,
    doc: &Document,
    f: &Map<String, Value>,
    settings: &ExportSettings,
    source_profile: &Profile,
    path: &str,
) -> Result<Value, String> {
    let out = export_for_encoding(doc, f, None, source_profile)?;
    crate::app::ensure_memory_to_save(&out, path)?;
    let export = app.services.export.as_ref().ok_or("no exporter configured")?;
    let (bytes, warnings) = export(&out, path, settings)?;
    let write = app.services.write.as_mut().ok_or("no writer configured")?;
    write(path, &bytes)?;
    let template = "Exported {path}";
    let what = crate::i18n::fmt(tl!(template), &[("path", &crate::file_open::display_name(path))]);
    crate::notices::io_warnings(app, &what, &warnings);
    Ok(json!({"path": path, "bytes": bytes.len(), "warnings": warnings}))
}

/// A layer's file name, as measured in the reference application: each character a file name
/// can't hold becomes `_` (`a/b:c*?` → `a_b_c__`), spaces are kept.
fn layer_file_stem(name: &str) -> String {
    let stem: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    if stem.chars().all(|c| c.is_whitespace() || c == '.') { "layer".into() } else { photocraft_engine::file_cmds::portable_device_name(stem) }
}

/// Compare names on case- and normalization-insensitive destinations without changing the output spelling.
fn export_name_keys(name: &str) -> [String; 2] {
    let normalized: String = name.nfc().collect();
    [normalized.to_uppercase().nfc().collect(), normalized.to_lowercase().nfc().collect()]
}

/// The names several layers' files get, for `docs` in document order (bottom to top). Equal
/// names are numbered in Layers panel order: the upper layer keeps the name, the next ones down
/// get `-1`, `-2`, … (skipping a name another layer already has). Names are compared upper-cased and lower-cased
/// (so a final sigma `ς` and `σ`, and `K` and the Kelvin sign, are one name),
/// as a case-insensitive destination (a default Windows or macOS volume) treats `Logo` and `logo`
/// as one file, which a second write would silently replace.
fn layer_file_names<D: std::borrow::Borrow<Document>>(docs: &[D], ext: &str) -> Vec<String> {
    // A name is taken when its upper-cased or its lower-cased form is: upper-casing joins `σ` and `ς`
    // (Windows folds that way), lower-casing joins `K` and the Kelvin sign `K` (which APFS treats as
    // one name). Neither folding alone catches both.
    let taken = |used: &std::collections::HashSet<String>, name: &str| export_name_keys(name).iter().any(|key| used.contains(key));
    let mut used = std::collections::HashSet::new();
    let mut names = vec![String::new(); docs.len()];
    for (i, doc) in docs.iter().enumerate().rev() {
        let stem = layer_file_stem(&doc.borrow().name);
        let mut name = generated_export_name(&stem, ext, None);
        let mut n = 1u64;
        while taken(&used, &name) {
            name = generated_export_name(&stem, ext, Some(n));
            n = n.saturating_add(1);
        }
        used.extend(export_name_keys(&name));
        names[i] = name;
    }
    names
}

/// Existing files are replaced without a prompt, but a link where a file goes is removed first,
/// so the write lands there and is never redirected (the writer follows links).
fn replace_link(path: &std::path::Path) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    if path.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
        std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = path;
    Ok(())
}

/// Whether Quick Export needs a save dialog: the assets folder location writes directly, saved or
/// not (#13794), unless it has no target or the export would replace the document's own file
/// (#6599). The web downloads directly.
pub(crate) fn quick_export_asks_for_path(session: &photocraft_engine::Session) -> bool {
    !cfg!(target_arch = "wasm32")
        && (photocraft_engine::web_cmds::quick_export_target(session).is_none() || photocraft_engine::web_cmds::quick_export_target_is_own_file(session))
}

/// File › Export › Quick Export as PNG: the format, quality, metadata, colour space and location
/// from File › Export › Export Preferences (engine `file.export.quickExport`). On the web (no
/// file system) it falls back to a PNG download through the export service.
pub fn quick_export_png(app: &mut PhotocraftApp) -> Result<Value, String> {
    if !cfg!(target_arch = "wasm32") {
        // The assets folder location writes without asking, saved or not (#13794), except when
        // that would replace the document's own file: then the save dialog asks, so replacing it
        // is the user's choice (#6599).
        if !quick_export_asks_for_path(&app.session) {
            return quick_export(app, json!({}));
        }
        let format = app.session.prefs().export.quick_export_format;
        let fmt = serde_json::to_value(format).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| "png".into());
        let st = app.session.active().ok_or("no document")?;
        let stem = st.doc.name.rsplit_once('.').map_or(st.doc.name.as_str(), |(a, _)| a);
        let (suggested, doc) = (format!("{stem}.{fmt}"), st.doc.id);
        return app.pick_export(&suggested, move |app, path| {
            app.refocus(doc)?;
            quick_export(app, json!({"path": path}))
        });
    }
    let mut f = Map::new();
    f.insert("format".into(), json!("png"));
    f.insert("transparency".into(), json!(true));
    f.insert("scale".into(), json!(100));
    pick_and_export(app, f)
}

/// Runs Quick Export with `p` (an explicit `path`, or none for the document's folder).
fn quick_export(app: &mut PhotocraftApp, p: Value) -> Result<Value, String> {
    let r = app.run("file.export.quickExport", p)?;
    let template = "Exported {path}";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("path", r["path"].as_str().unwrap_or_default())]);
    Ok(r)
}

/// Can Share work on this system? Windows only for now. Other systems: add them here
/// (and in the `#[cfg(windows)]` call below).
pub fn share_supported() -> bool {
    cfg!(windows)
}

/// File › Share: Quick Export's JPEG at quality 90 into a temp folder, then the Windows share window.
pub fn share(app: &mut PhotocraftApp) -> Result<Value, String> {
    // Checked first, so no file is written and no "Exported" shows where no window opens.
    if !share_supported() {
        return Err("Share is only available on Windows for now".into());
    }
    let name = app.session.active().ok_or("no document")?.doc.name.to_string();
    let stem = name.rsplit_once('.').map_or(name.as_str(), |(a, _)| a);
    let stem: String = stem.chars().map(|c| if ['\\', '/', ':', '*', '?', '"', '<', '>', '|'].contains(&c) || c.is_control() { '_' } else { c }).collect();
    let stem = if stem.trim().is_empty() { "photocraft".to_string() } else { stem };
    // One folder per running app, so two windows never write the same file.
    let dir = std::env::temp_dir().join("photocraft-share").join(std::process::id().to_string());
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{stem}.jpg")).to_string_lossy().into_owned();
    let r = app.run("file.export.share", json!({"path": path}))?;
    #[cfg(windows)]
    robius_share::ShareSheet::new().add_file(std::path::Path::new(&path)).share().map_err(|e| e.to_string())?;
    let template = "Exported {path}";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("path", r["path"].as_str().unwrap_or_default())]);
    Ok(r)
}

#[cfg(test)]
/// Composite layer `layer` of `doc` for export and keep it, as the dialog does ([`layer_source`]).
pub(crate) fn keep_layer_composite(doc: &Arc<Document>, layer: LayerId) {
    layer_source(doc, layer).expect("the layer composites");
}

#[cfg(test)]
/// Whether layer `layer` of `doc` is still kept composited for export ([`LAYER_SOURCE`]).
pub(crate) fn layer_composite_kept(doc: &Arc<Document>, layer: LayerId) -> bool {
    cached_layer_source(doc, layer).is_some()
}

#[cfg(test)]
/// The open Export As dialog, if one is.
pub(crate) fn open_dialog(app: &PhotocraftApp) -> Option<DialogId> {
    app.export_open.as_ref().map(|open| open.dialog)
}

#[cfg(test)]
mod metadata_choice_tests;
#[cfg(test)]
mod preserve_details_tests;
#[cfg(test)]
mod scale_range_tests;
#[cfg(test)]
mod srgb_default_tests;
#[cfg(test)]
mod status_size_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod working_profile_tests;

#[cfg(test)]
mod jpg_progressive_tests;
#[cfg(test)]
mod jpg_quality_tests;
#[cfg(test)]
mod jpg_quality_ui_tests;
#[cfg(test)]
mod layer_name_sanitise_tests;

#[cfg(test)]
mod layer_png_rgba_tests;

#[cfg(all(test, unix))]
mod batch_name_tests {
    use super::*;
    use photocraft_doc::{ColorMode, SampleType, Size};

    #[test]
    fn a_planted_symlink_makes_a_batch_name_taken() {
        let dir = std::env::temp_dir().join(format!("pc-batch-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Dangling: `exists()` follows it and reports the name free; the writer would follow it too.
        let planted = dir.join("x-2-a.png");
        let _ = std::fs::remove_file(&planted);
        std::os::unix::fs::symlink(dir.join("victim"), &planted).unwrap();
        let doc = Document::new("a", Size::new(2, 2), ColorMode::Rgb, SampleType::U8);
        let paths = batch_paths(dir.join("x.png").to_str().unwrap(), &[doc.clone(), doc]);
        assert_ne!(paths[1], planted.to_str().unwrap());
        std::fs::remove_file(&planted).unwrap();
    }
}

#[cfg(test)]
mod scale_all_tests;
