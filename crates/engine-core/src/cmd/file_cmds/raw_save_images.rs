//! RAW Develop's Save Images (`file.rawSaveImages`): raws developed with their own settings and written as files with
//! names from the Save Options, while RAW Develop stays open.
//!
//! Each raw is developed as RAW Develop's Open develops it (the raw-stage settings in the develop, the rest as one
//! Camera Raw step), then fitted to the chosen size, converted to the chosen colour space, sharpened for the chosen
//! output medium (when Output Sharpening is on), converted to the chosen depth, given the chosen resolution and written
//! with PhotoCraft's writer for the format. A file is never written over: every save whose name is
//! taken, whether the raw's own or one set in the Save Options, takes the next free `_1`, `_2`… name. The command runs
//! as a background job where the session has workers; Stop Saving (a cancel) ends it after the file being written, and
//! the reply still lists what was written.

use std::sync::Arc;

use craft::imaging::save_images::{NameInput, SaveDepth, SaveDestination, SaveFormat, SaveImagesOptions, SaveMetadata, SharpenAmount, SharpenFor};
use photocraft_algo::camera_raw::CameraRaw;
use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};
use photocraft_io::raw::{Demosaic, RawTuning};

use super::{EngineError, Result, Session, Value, json};
use crate::jobs::JobCtx;
use crate::prefs::{Preferences, RawSharpen, RawSharpenAmount};

/// The command id.
pub const RAW_SAVE_IMAGES: &str = "file.rawSaveImages";

/// One raw Save Images writes.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RawSaveInput {
    /// The raw's file name, as the names and the errors show it.
    pub name: String,
    /// Where it is on disk: Save in Same Location writes beside it, and it is read from there without `bytes`.
    pub path: Option<String>,
    /// Its bytes, when the app holds them already.
    pub bytes: Option<Arc<Vec<u8>>>,
    /// Its RAW Develop settings.
    pub settings: CameraRaw,
    /// Whether a path-only command input should read settings from the source DNG.
    use_stored_settings: bool,
    /// Its demosaic.
    pub demosaic: Demosaic,
    /// The rendering used to open the raw in RAW Develop.
    pub camera_matching: bool,
    /// Its resolved crop, which the develop applies as Open does.
    pub crop: Option<photocraft_io::camera_raw_xmp::Crop>,
}

impl RawSaveInput {
    /// The raw named `name` at `path`, developed with `settings` and `demosaic`.
    pub fn new(name: impl Into<String>, path: Option<String>, settings: CameraRaw, demosaic: Demosaic) -> Self {
        RawSaveInput { name: name.into(), path, bytes: None, settings, use_stored_settings: false, demosaic, camera_matching: false, crop: None }
    }

    /// The raw's bytes, so it is not read again.
    #[must_use]
    pub fn bytes(mut self, bytes: Arc<Vec<u8>>) -> Self {
        self.bytes = Some(bytes);
        self
    }

    /// The crop resolved in RAW Develop.
    #[must_use]
    pub fn crop(mut self, crop: Option<photocraft_io::camera_raw_xmp::Crop>) -> Self {
        self.crop = crop;
        self
    }
}

/// Whether this build writes `format`.
fn writes(format: SaveFormat) -> bool {
    if cfg!(target_arch = "wasm32") {
        return false;
    }
    // The layered formats are written by `photocraft_io` itself, beside the codec registry.
    format == SaveFormat::Psd
        || photocraft_formats::from_extension(format.extension()).is_some_and(|known| known.capabilities().write == photocraft_formats::Availability::Available)
}

/// The formats Save Images writes in this build, in the Format list's order. None on the web, which has no folders.
pub fn raw_save_formats() -> Vec<SaveFormat> {
    SaveFormat::ALL.into_iter().filter(|format| writes(*format)).collect()
}

/// Why `options` can't be saved with here, or `None`.
pub fn raw_save_problem(options: &SaveImagesOptions) -> Option<String> {
    if let Some(problem) = options.problem() {
        return Some(problem);
    }
    if !writes(options.format) {
        return Some(format!("PhotoCraft can't write {} files yet", options.format.id()));
    }
    // The window shows these disabled; a request that sets them is told so instead of being answered as done.
    if options.metadata != SaveMetadata::All || options.remove_location {
        return Some("choosing which metadata to keep is not in PhotoCraft yet: leave metadata at all and removeLocation off".into());
    }
    None
}

/// The capture date of a developed raw, as ISO 8601 for the name parts; empty when the file has none.
fn capture_date(doc: &photocraft_doc::Document) -> String {
    let Some(exif) = doc.metadata.exif.as_deref() else { return String::new() };
    let Some(taken) = photocraft_algo::exif::read(exif).date_taken else { return String::new() };
    // EXIF writes `YYYY:MM:DD HH:MM:SS`.
    let (date, time) = taken.split_once(' ').unwrap_or((taken.as_str(), ""));
    let date = date.replacen(':', "-", 2);
    if time.is_empty() { date } else { format!("{date}T{time}") }
}

/// The file name in `path`, split by the host's path rules (a `\\` is part of a Unix file name).
fn file_name_of(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The folder `path` is in (`/` for a file at the root), and that folder's own name.
fn folder_of(path: &str) -> (String, String) {
    let folder = std::path::Path::new(path).parent().map(|parent| parent.to_string_lossy().into_owned()).unwrap_or_default();
    let own = file_name_of(&folder);
    (folder, own)
}

/// The settings left for the Camera Raw step once the raw-stage ones are in the develop.
fn after_develop(settings: &CameraRaw, white_balance: bool) -> CameraRaw {
    let mut rest = settings.clone();
    rest.exposure = 0.0;
    rest.shadows = 0.0;
    rest.highlights = 0.0;
    rest.clarity = 0.0;
    rest.texture = 0.0;
    rest.dehaze = 0.0;
    if white_balance {
        rest.temperature = 0.0;
        rest.tint = 0.0;
    }
    rest
}

/// The params of the Camera Raw step for `settings`: the ones that differ from the defaults.
fn camera_raw_params(settings: &CameraRaw) -> Result<serde_json::Map<String, Value>> {
    let full = serde_json::to_value(settings).map_err(|error| EngineError::Other(error.to_string()))?;
    let empty = serde_json::to_value(CameraRaw::default()).map_err(|error| EngineError::Other(error.to_string()))?;
    let mut params = serde_json::Map::new();
    if let (Some(full), Some(empty)) = (full.as_object(), empty.as_object()) {
        for (key, value) in full {
            if key != "pixelScale" && empty.get(key) != Some(value) {
                params.insert(key.clone(), value.clone());
            }
        }
    }
    Ok(params)
}

/// The colour profile id of the Color Space choice.
fn profile_id(space: craft::imaging::save_images::SaveSpace) -> &'static str {
    use craft::imaging::save_images::SaveSpace;
    match space {
        SaveSpace::AdobeRgb => "adobe-rgb-compat",
        SaveSpace::ProPhoto => "prophoto-compat",
        SaveSpace::DisplayP3 => "display-p3",
        _ => "srgb",
    }
}

/// The rendering intent id of the Color Space choice.
fn intent_id(intent: craft::imaging::save_images::SaveIntent) -> &'static str {
    use craft::imaging::save_images::SaveIntent;
    match intent {
        SaveIntent::Relative => "relative",
        SaveIntent::Saturation => "saturation",
        SaveIntent::Absolute => "absolute",
        _ => "perceptual",
    }
}

/// Applies Save Images' Output Sharpening after any resize, in addition to the photo's own Detail sharpening (#28746).
fn apply_output_sharpening(scratch: &mut Session, options: &SaveImagesOptions) -> Result<()> {
    if !options.sharpen {
        return Ok(());
    }
    let sharpen_for = match options.sharpen_for {
        SharpenFor::MattePaper => RawSharpen::Matte,
        SharpenFor::GlossyPaper => RawSharpen::Glossy,
        _ => RawSharpen::Screen,
    };
    let sharpen_amount = match options.amount {
        SharpenAmount::Low => RawSharpenAmount::Low,
        SharpenAmount::High => RawSharpenAmount::High,
        _ => RawSharpenAmount::Standard,
    };
    sharpen_for.apply_output_sharpening(sharpen_amount, options.resolution as f32, scratch)?;
    Ok(())
}

/// The developed raw `input`, converted, fitted and ready to encode, in a session of its own.
fn develop(prefs: &Preferences, input: &RawSaveInput, bytes: &[u8], options: &SaveImagesOptions, ctx: &JobCtx) -> Result<(Session, Option<String>)> {
    let stored = if input.use_stored_settings && !prefs.raw_defaults.ignore_xmp_sidecars { photocraft_io::raw::dng_stored_settings(bytes) } else { None };
    let (s, crop, notice) = match &stored {
        Some((settings, report)) => (settings, report.crop, super::raw_open::unsupported_settings_notice(&input.name, &report.ignored)),
        None => (&input.settings, input.crop, None),
    };
    let tuning = RawTuning {
        temperature: s.temperature,
        tint: s.tint,
        exposure: s.exposure,
        demosaic: input.demosaic,
        shadows: s.shadows,
        highlights: s.highlights,
        clarity: s.clarity,
        texture: s.texture,
        dehaze: s.dehaze,
        crop,
        camera_matching: input.camera_matching,
    };
    let (developed, white_balance) =
        photocraft_io::raw::import_raw_tuned(&input.name, bytes, &tuning).map_err(|error| EngineError::Other(error.to_string()))?;
    ctx.check()?;
    let mut scratch = Session::new();
    scratch.add_document(developed.document, None);
    let rest = after_develop(s, white_balance);
    let params = camera_raw_params(&rest)?;
    if !params.is_empty() {
        scratch.execute("filter.cameraRaw", Value::Object(params))?;
    }
    ctx.check()?;
    finish(&mut scratch, options)?;
    if options.format == SaveFormat::Jpeg
        && options.metadata == SaveMetadata::All
        && let Some(state) = scratch.active_mut()
    {
        let doc = state.doc();
        let xmp = photocraft_io::camera_raw_xmp::merge_applied(doc.metadata.xmp.as_deref(), s, crop);
        // Keep the original packet for encoding if the merged packet would be dropped.
        if photocraft_codecs::web::jpeg_xmp_fits(&xmp, Some(doc.resolution_dpi)) {
            Arc::make_mut(state.doc_mut()).metadata.xmp = Some(Arc::from(xmp));
        }
    }
    Ok((scratch, notice))
}

/// The developed photo in `scratch` fitted to the chosen size, converted to the chosen colour space, sharpened for the
/// chosen output medium, and converted to the chosen depth. The size comes first, so neither the colour space nor 8
/// bits per channel changes how pixels blend, and Output Sharpening runs on the resized picture.
fn finish(scratch: &mut Session, options: &SaveImagesOptions) -> Result<()> {
    let size = scratch.active().map(|state| state.doc.size).ok_or(EngineError::NoDocument)?;
    let (width, height) = options.fitted(size.width, size.height);
    if (width, height) != (size.width, size.height) {
        resize(scratch, width, height)?;
    }
    scratch.execute("edit.convertToProfile", json!({"profile": profile_id(options.space), "intent": intent_id(options.intent)}))?;
    apply_output_sharpening(scratch, options)?;
    scratch.execute(if options.bits() == SaveDepth::Bits8 { "image.mode.bits8" } else { "image.mode.bits16" }, json!({}))?;
    if let Some(state) = scratch.active_mut() {
        Arc::make_mut(state.doc_mut()).resolution_dpi = options.resolution as f32;
    }
    Ok(())
}

/// The tone curve a photo is resized in, measured in the reference application (#28745). Blending the values as they
/// are stored would darken fine detail, by an amount that depends on the document's profile.
const RESIZE_GAMMA: f32 = 1.84;

/// Resizes the photo in `scratch` by bicubic interpolation in the [`RESIZE_GAMMA`] curve, at 16 bits per channel.
fn resize(scratch: &mut Session, width: u32, height: u32) -> Result<()> {
    scratch.execute("image.mode.bits16", json!({}))?;
    let gamma = scratch.active().map(|state| crate::lens_cmds::encoding_gamma(&state.doc)).ok_or(EngineError::NoDocument)?;
    // 0 stands for the sRGB curve, which is not a plain power.
    map_photo(scratch, |v| if gamma > 0.0 { v.powf(gamma / RESIZE_GAMMA) } else { srgb_to_linear(v).powf(1.0 / RESIZE_GAMMA) });
    scratch.execute("image.imageSize", json!({"width": width, "height": height, "resample": "bicubic"}))?;
    map_photo(scratch, |v| if gamma > 0.0 { v.powf(RESIZE_GAMMA / gamma) } else { linear_to_srgb(v.powf(RESIZE_GAMMA)) });
    Ok(())
}

/// Applies `curve` to every colour sample of the photo in `scratch`; transparency stays as it is.
fn map_photo(scratch: &mut Session, curve: impl Fn(f32) -> f32) {
    let Some(state) = scratch.active_mut() else { return };
    for layer in &mut Arc::make_mut(state.doc_mut()).layers {
        if let Some(surface) = layer.surface_mut() {
            surface.map_color(|v| curve(v.max(0.0)));
        }
    }
}

/// The file's bytes in the chosen format, and a note when Limit File Size could not be met (the smallest JPEG is
/// written then).
fn encode(prefs: &Preferences, scratch: &Session, options: &SaveImagesOptions, ctx: &JobCtx) -> Result<(Vec<u8>, Option<String>)> {
    let doc = &scratch.active().ok_or(EngineError::NoDocument)?.doc;
    let ext = options.format.extension();
    let at = |quality: u8| -> Result<Vec<u8>> {
        let params = if options.format == SaveFormat::Jpeg { json!({"quality": quality}) } else { json!({}) };
        let mut save = super::SaveOpts::from_params(scratch, &params, RAW_SAVE_IMAGES)?;
        // The scratch session has default preferences; a PSD follows the user's Disable Compression of PSD and PSB
        // Files (#25917).
        save.psd_disable_compression = prefs.file_handling.disable_psd_compression;
        super::encode(doc, ext, save).map(|(bytes, _)| bytes)
    };
    if options.format != SaveFormat::Jpeg || !options.limit_size {
        return at(options.quality).map(|bytes| (bytes, None));
    }
    encode_jpeg_to_limit(options.quality, options.limit_kb, ctx, at)
}

fn encode_jpeg_to_limit(quality: u8, limit_kb: u32, ctx: &JobCtx, mut at: impl FnMut(u8) -> Result<Vec<u8>>) -> Result<(Vec<u8>, Option<String>)> {
    let limit = u64::from(limit_kb).saturating_mul(1024);
    let mut smallest = Vec::new();
    for quality in (0..=quality).rev() {
        ctx.check()?;
        let bytes = at(quality)?;
        ctx.check()?;
        if bytes.len() as u64 <= limit {
            return Ok((bytes, None));
        }
        smallest = bytes;
    }
    Ok((smallest, Some(format!("larger than {limit_kb} K even at quality 0"))))
}

/// The message of a refused name that says more than "taken": `write_noreplace` wraps its error to name a staging file it
/// could not remove, while a plain system error carries no message of its own.
#[cfg(not(target_arch = "wasm32"))]
fn leftover_stage(error: &std::io::Error) -> Option<String> {
    error.get_ref().map(|_| error.to_string())
}

/// `note` followed by the staging files left by the names tried before it.
#[cfg(not(target_arch = "wasm32"))]
fn with_leftovers(note: String, leftovers: &[String]) -> String {
    leftovers.iter().fold(note, |note, leftover| format!("{note}; {leftover}"))
}

/// Writes `bytes` to `path`, never over a file that is there: a taken name is retried as `name_1`, `name_2`…, the
/// number put before `extension`, the extension of `path`. A name that is visibly taken is skipped without staging the
/// bytes, so a folder full of earlier saves costs a lookup per number, not a write; the no-replace write still claims
/// the name atomically, and a name another program takes meanwhile moves on to the next number. A cancel on `ctx` ends
/// the search before the next try. Returns the path written; its `Some` says the file is in place but its completion
/// could not be confirmed (the folder could not be flushed), or names a staging file a refused name left behind. Those
/// staging files are also added to `leftovers`, so a caller can name them after a cancel too.
#[cfg(not(target_arch = "wasm32"))]
fn publish(path: &str, bytes: &[u8], extension: &str, leftovers: &mut Vec<String>, ctx: &JobCtx) -> Result<(String, Option<String>)> {
    publish_with(path, extension, leftovers, ctx, |out| photocraft_format::write_noreplace(out, bytes))
}

/// [`publish`] with the no-replace write as `write`.
#[cfg(not(target_arch = "wasm32"))]
fn publish_with(
    path: &str,
    extension: &str,
    leftovers: &mut Vec<String>,
    ctx: &JobCtx,
    mut write: impl FnMut(&std::path::Path) -> std::result::Result<(), photocraft_format::PublishNewError>,
) -> Result<(String, Option<String>)> {
    /// The last number tried for a taken name.
    const LAST_TAKEN_NUMBER: u32 = 100_000;
    let target = std::path::Path::new(path);
    if let Some(dir) = target.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|error| EngineError::Other(format!("{}: {error}", dir.display())))?;
    }
    let mut out = path.to_owned();
    let mut number = 0;
    loop {
        ctx.check()?;
        // Directories and dangling symlinks count as taken too.
        let taken = match std::fs::symlink_metadata(&out) {
            Ok(_) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(EngineError::Other(with_leftovers(format!("{out}: {error}"), leftovers))),
        };
        if !taken {
            match write(std::path::Path::new(&out)) {
                Ok(()) => return Ok((out, (!leftovers.is_empty()).then(|| leftovers.join("; ")))),
                Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => leftovers.extend(leftover_stage(&error.error)),
                Err(error) if error.published => return Ok((out, Some(with_leftovers(error.to_string(), leftovers)))),
                Err(error) => return Err(EngineError::Other(with_leftovers(format!("{out}: {error}"), leftovers))),
            }
        }
        if number >= LAST_TAKEN_NUMBER {
            return Err(EngineError::Other(with_leftovers(format!("{out} already exists; Save Images never replaces a file"), leftovers)));
        }
        number += 1;
        let suffix = format!(".{extension}");
        out = format!("{}_{number}{suffix}", path.strip_suffix(&suffix).unwrap_or(path));
    }
}

#[cfg(target_arch = "wasm32")]
fn publish(path: &str, _bytes: &[u8], _extension: &str, _leftovers: &mut Vec<String>, _ctx: &JobCtx) -> Result<(String, Option<String>)> {
    Err(EngineError::Other(format!("cannot write {path}: no file system on the web")))
}

/// Saves raw `input`, the `index`th of the save: its path and a note when it has one. Staging files left behind are
/// added to `leftovers`.
fn save_one(
    prefs: &Preferences,
    input: &RawSaveInput,
    index: usize,
    options: &SaveImagesOptions,
    leftovers: &mut Vec<String>,
    ctx: &JobCtx,
) -> Result<(String, Option<String>)> {
    let (source_folder, folder_name) = input.path.as_deref().map(folder_of).unwrap_or_default();
    let folder = match options.destination {
        SaveDestination::NewLocation => options.folder.clone(),
        _ if input.path.is_some() => source_folder,
        _ => return Err(EngineError::Other(format!("{} is not a file on disk, so it has no folder to save in: choose Save in New Location", input.name))),
    };
    let bytes = match (&input.bytes, &input.path) {
        (Some(bytes), _) => bytes.clone(),
        (None, Some(path)) => Arc::new(super::read_file(path)?),
        (None, None) => return Err(EngineError::Other(format!("{}: nothing to read", input.name))),
    };
    ctx.check()?;
    // Each file's scratch pixels are checked on their own: an unreadable read fails this file, not the save.
    let generation = photocraft_raster::spill::read_error_generation();
    let (scratch, settings_notice) = develop(prefs, input, &bytes, options, ctx)?;
    let mut naming = NameInput::new(input.name.clone());
    naming.folder = folder_name;
    naming.date = scratch.active().map(|state| capture_date(&state.doc)).unwrap_or_default();
    let name = options.name_at(&naming, index);
    // The host's join: a folder whose name ends in a backslash on Unix stays that folder.
    let out = if folder.is_empty() { name } else { std::path::Path::new(&folder).join(&name).to_string_lossy().into_owned() };
    let (bytes, note) = encode(prefs, &scratch, options, ctx)?;
    photocraft_raster::spill::check_since(generation).map_err(EngineError::Other)?;
    // Past this point the file is written whole, or not at all.
    ctx.check()?;
    let (out, unconfirmed) = publish(&out, &bytes, &options.extension_text(), leftovers, ctx)?;
    let mut notes = [settings_notice, note, unconfirmed].into_iter().flatten();
    let warning = notes.next().map(|mut first| {
        for note in notes {
            first.push_str("; ");
            first.push_str(&note);
        }
        first
    });
    Ok((out, warning))
}

/// Saves `inputs` with `options`, one file after the other, reporting progress on `ctx`: `{files, errors: [{file,
/// error}], warnings: [{file, warning}], nextBegin, stopped}`. A file that fails is reported and the others are still
/// written; a cancel stops before the next file.
pub fn save_raw_images(prefs: &Preferences, inputs: &[RawSaveInput], options: &SaveImagesOptions, ctx: &JobCtx) -> Value {
    let count = inputs.len();
    ctx.checks_items();
    let (mut files, mut errors, mut warnings) = (Vec::new(), Vec::new(), Vec::new());
    let mut stopped = false;
    for (index, input) in inputs.iter().enumerate() {
        if ctx.cancelled() {
            stopped = true;
            break;
        }
        ctx.progress(index as f32 / count.max(1) as f32, &format!("Saving {} of {count}", index + 1));
        let mut leftovers = Vec::new();
        match save_one(prefs, input, index, options, &mut leftovers, ctx) {
            Ok((path, note)) => {
                if let Some(warning) = note {
                    warnings.push(json!({"file": path, "warning": warning}));
                }
                files.push(json!(path));
            }
            Err(EngineError::Cancelled) => {
                // The other results carry these in their own text.
                if !leftovers.is_empty() {
                    warnings.push(json!({"file": input.name, "warning": leftovers.join("; ")}));
                }
                stopped = true;
                break;
            }
            Err(error) => errors.push(json!({"file": input.name, "error": error.to_string()})),
        }
        ctx.progress((index + 1) as f32 / count.max(1) as f32, "");
    }
    json!({"files": files, "errors": errors, "warnings": warnings, "nextBegin": options.after_save(count).begin, "stopped": stopped})
}

/// The demosaic a request names.
fn demosaic_param(value: Option<&Value>) -> Result<Demosaic> {
    match value.map(|value| value.as_str()) {
        None => Ok(Demosaic::Ahd),
        Some(Some("ahd")) => Ok(Demosaic::Ahd),
        Some(Some("mhc")) => Ok(Demosaic::Mhc),
        Some(Some("bilinear")) => Ok(Demosaic::Bilinear),
        Some(_) => Err(bad("demosaic must be ahd, mhc or bilinear")),
    }
}

fn bad(message: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: RAW_SAVE_IMAGES.into(), msg: message.into() }
}

/// `file.rawSaveImages`: `{"files": [{"path", "settings"?, "demosaic"?}…], "options": {…}}`.
/// An omitted or null `settings` uses the admitted DNG's stored settings and crop unless XMP is ignored.
pub(super) fn raw_save_images(s: &mut Session, p: &Value) -> Result<Value> {
    let options: SaveImagesOptions = match p.get("options") {
        None | Some(Value::Null) => SaveImagesOptions::default(),
        Some(value) => serde_json::from_value(value.clone()).map_err(|error| bad(format!("options: {error}")))?,
    };
    if let Some(problem) = raw_save_problem(&options) {
        return Err(bad(problem));
    }
    let files = p.get("files").and_then(Value::as_array).filter(|files| !files.is_empty()).ok_or_else(|| bad("files lists the raws to save"))?;
    let mut inputs = Vec::with_capacity(files.len());
    for file in files {
        let path = file.get("path").and_then(Value::as_str).filter(|path| !path.is_empty()).ok_or_else(|| bad("each file needs a path"))?;
        let explicit = file.get("settings").filter(|value| !value.is_null());
        let settings: CameraRaw = match explicit {
            None => CameraRaw::default(),
            Some(value) => serde_json::from_value(value.clone()).map_err(|error| bad(format!("{path}: settings: {error}")))?,
        };
        settings.validate_changes(&CameraRaw::default()).map_err(|error| bad(format!("{path}: settings: {error}")))?;
        let mut input = RawSaveInput::new(file_name_of(path), Some(path.to_owned()), settings, demosaic_param(file.get("demosaic"))?);
        input.use_stored_settings = explicit.is_none();
        inputs.push(input);
    }
    let prefs = s.prefs().clone();
    crate::jobs::run(s, "Save Images", false, move |ctx| Ok(save_raw_images(&prefs, &inputs, &options, ctx)), |_, report| Ok(report))
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "raw_save_images_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "raw_save_images_resize_tests.rs"]
mod resize_tests;

#[cfg(test)]
#[path = "raw_save_images_sharpen_tests.rs"]
mod sharpen_tests;

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "raw_save_images_taken_name_tests.rs"]
mod taken_name_tests;

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "raw_save_images_settings_xmp_tests.rs"]
mod settings_xmp_tests;
