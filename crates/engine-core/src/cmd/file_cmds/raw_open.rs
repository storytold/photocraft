//! Noninteractive RAW opening for Batch, using the same developer and workflow as Camera Raw.

use photocraft_algo::camera_raw::CameraRaw;
use photocraft_io::{ImportResult, raw::RawTuning};

use super::{Document, EngineError, Result, Session, Value, json};
use crate::prefs::{RawColorSpace, RawDefaults, RawIntent};

/// The prior settings of a sidecar, and its crop (in the raw's stored orientation).
type Prior = (CameraRaw, Option<photocraft_io::camera_raw_xmp::Crop>);

/// Read only a bounded regular XMP file. No ambient sidecar reads are granted to gated sessions.
#[cfg(not(target_arch = "wasm32"))]
fn prior_settings(path: Option<&str>) -> Result<Option<Prior>> {
    let Some(path) = path else { return Ok(None) };
    let Some((sidecar, settings, report)) = load_adjacent_sidecar(path)? else { return Ok(None) };
    if !report.ignored.is_empty() {
        return Err(EngineError::Other(format!("{sidecar}: unsupported prior RAW settings: {}", report.ignored.join(", "))));
    }
    Ok(Some((settings, report.crop)))
}

#[cfg(target_arch = "wasm32")]
fn prior_settings(path: Option<&str>) -> Result<Option<Prior>> {
    if path.is_some() { Err(EngineError::Other("cannot read RAW sidecars on the web".into())) } else { Ok(None) }
}

/// Read stored Camera Raw settings embedded inside a DNG's own XMP metadata, if any.
fn dng_prior_settings(shown: &str, bytes: &[u8]) -> Result<Option<Prior>> {
    let Some((settings, report)) = photocraft_io::raw::dng_stored_settings(bytes) else {
        return Ok(None);
    };
    if !report.ignored.is_empty() {
        return Err(EngineError::Other(format!("{shown}: unsupported prior RAW settings: {}", report.ignored.join(", "))));
    }
    Ok(Some((settings, report.crop)))
}

/// Sample the existing content at the Camera Raw histogram spacing, without a full proxy image.
fn auto_sample(surface: &photocraft_raster::Surface) -> Vec<[f32; 4]> {
    let area = surface.content_bounds();
    let (w, h) = (area.x1.saturating_sub(area.x0).max(0) as usize, area.y1.saturating_sub(area.y0).max(0) as usize);
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let k = w.max(h).div_ceil(512).max(1);
    let mut out = Vec::with_capacity(w.div_ceil(k) * h.div_ceil(k));
    let mut row = vec![[0.0; 4]; w];
    for y in (0..h).step_by(k) {
        let yy = area.y0.saturating_add(y as i32);
        surface.read_rgba_into(photocraft_geom::Rect::new(area.x0, yy, area.x1, yy.saturating_add(1)), &mut row);
        out.extend(row.iter().step_by(k).copied());
    }
    out
}

/// Develop representable prior settings at the sensor stage, retaining only the remaining RGB work.
pub(super) fn prepare(
    s: &Session,
    name: &str,
    shown: &str,
    as_ext: Option<&str>,
    path: Option<&str>,
    bytes: &[u8],
) -> Result<Option<(ImportResult, CameraRaw)>> {
    prepare_with_settings(s, name, shown, as_ext, path, bytes, None)
}

/// Explicit run-local settings override per-file sidecars and DNG stored settings, without
/// changing Batch's default path.
///
/// Precedence (not measured in the reference application; keeps today's sidecar behaviour):
/// 1. Explicit run-local settings win when provided.
/// 2. With `ignore_xmp_sidecars` on, both adjacent `.xmp` sidecars and settings stored inside a
///    DNG are ignored, so RAW Defaults apply instead.
/// 3. Otherwise, an adjacent `.xmp` sidecar wins when present; if no `.xmp` file exists,
///    Camera Raw settings stored inside the DNG's own XMP metadata are used.
pub(super) fn prepare_with_settings(
    s: &Session,
    name: &str,
    shown: &str,
    as_ext: Option<&str>,
    path: Option<&str>,
    bytes: &[u8],
    explicit: Option<(&CameraRaw, Option<photocraft_io::camera_raw_xmp::Crop>)>,
) -> Result<Option<(ImportResult, CameraRaw)>> {
    // An error names the file as chosen and, for Open As, the format asked for, like the other Open As path.
    let fail = |error: photocraft_io::IoError| match as_ext {
        Some(ext) => crate::error::io_open_as_error(shown, ext, error),
        None => crate::error::io_open_error(shown, error),
    };
    let Some(defaults) = &s.batch_raw_open else { return Ok(None) };
    if !photocraft_io::raw::is_raw(bytes) {
        return Ok(None);
    }
    if explicit.is_none() && (s.authorize.is_some() || crate::jobs::authorization_installed()) {
        return Err(EngineError::Other("RAW sidecar opening requires a trusted session; no implicit read capability is available".into()));
    }
    let prior = if let Some((settings, crop)) = explicit {
        Some((settings.clone(), crop))
    } else if defaults.ignore_xmp_sidecars {
        None
    } else {
        match prior_settings(path)? {
            Some(sidecar) => Some(sidecar),
            None => dng_prior_settings(shown, bytes)?,
        }
    };
    let crop = prior.as_ref().and_then(|(_, crop)| *crop);
    let prior = prior.map(|(settings, _)| settings);
    let mut opts = crate::jobs::import_options(s.prefs());
    opts.camera_matching = defaults.camera_matching();
    let mut imported = photocraft_io::import_with_options(name, bytes, &opts).map_err(fail)?;
    if imported.preview_only || !imported.warnings.iter().any(|warning| warning.contains(photocraft_io::raw::DEVELOPED_NOTE)) {
        return Err(match as_ext {
            Some(ext) => crate::error::open_as_failure(shown, ext, "complete RAW development is required"),
            None => EngineError::Other(format!("{shown}: complete RAW development is required")),
        });
    }
    let exif = imported.document.metadata.exif.as_deref().map(Vec::as_slice);
    let warning = prior.is_none().then(|| defaults.opening_preset_warning(exif)).flatten();
    let (mut settings, auto) = prior.map_or_else(|| defaults.opening_adjustments(exif), |settings| (settings, false));
    if auto {
        let surface = imported.document.layers.iter().find_map(|layer| layer.surface()).ok_or(EngineError::NoDocument)?;
        photocraft_algo::camera_raw::auto_tone(&auto_sample(surface), &mut settings);
    }
    super::open::raw_defaults(s, &imported.warnings, &mut imported.document);
    let tuning = sensor_tuning(&settings, defaults.demosaic.method(), crop, &imported.warnings);
    develop_settings(name, bytes, &mut imported.document, &mut imported.warnings, &mut settings, &tuning).map_err(fail)?;
    if let Some(warning) = warning {
        imported.warnings.push(warning.into());
    }
    defaults.apply_output_sharpening(&mut settings);
    Ok(Some((imported, settings)))
}

fn sensor_tuning(
    settings: &CameraRaw,
    demosaic: photocraft_io::raw::Demosaic,
    crop: Option<photocraft_io::camera_raw_xmp::Crop>,
    warnings: &[String],
) -> RawTuning {
    RawTuning {
        temperature: settings.temperature,
        tint: settings.tint,
        exposure: settings.exposure,
        demosaic,
        shadows: settings.shadows,
        highlights: settings.highlights,
        clarity: settings.clarity,
        texture: settings.texture,
        dehaze: settings.dehaze,
        // The sidecar's crop, as the interactive open applies it: before the Camera Raw step.
        crop,
        camera_matching: photocraft_io::raw::developed_camera_matching(warnings),
    }
}

fn develop_settings(
    name: &str,
    bytes: &[u8],
    document: &mut Document,
    warnings: &mut Vec<String>,
    settings: &mut CameraRaw,
    tuning: &RawTuning,
) -> std::result::Result<(), photocraft_io::IoError> {
    let demosaic = photocraft_io::raw::developed_demosaic(warnings).unwrap_or(tuning.demosaic);
    if *tuning != (RawTuning { demosaic, camera_matching: tuning.camera_matching, ..Default::default() }) {
        let (mut developed, wb) = photocraft_io::raw::import_raw_tuned(name, bytes, tuning)?;
        developed.document.resolution_dpi = document.resolution_dpi;
        if warnings.iter().any(|warning| warning == photocraft_io::raw::CAMERA_MATCH_UNAVAILABLE) {
            developed.warnings.push(photocraft_io::raw::CAMERA_MATCH_UNAVAILABLE.into());
        }
        *document = developed.document;
        *warnings = developed.warnings;
        settings.exposure = 0.0;
        settings.shadows = 0.0;
        settings.highlights = 0.0;
        settings.clarity = 0.0;
        settings.texture = 0.0;
        settings.dehaze = 0.0;
        if wb {
            settings.temperature = 0.0;
            settings.tint = 0.0;
        }
    }
    Ok(())
}

struct PendingRawSettings {
    source_name: String,
    settings: CameraRaw,
    crop: Option<photocraft_io::camera_raw_xmp::Crop>,
    unsupported: Vec<String>,
}

#[cfg(not(target_arch = "wasm32"))]
fn sidecar_path(path: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, ext)) if !ext.contains(['/', '\\']) => format!("{stem}.xmp"),
        _ => format!("{path}.xmp"),
    }
}

/// Load the adjacent sidecar from a single bounded regular-file handle. A rejected sidecar
/// returns an error so callers only fall back to embedded settings for a missing sidecar.
#[cfg(not(target_arch = "wasm32"))]
fn load_adjacent_sidecar(path: &str) -> Result<Option<(String, CameraRaw, photocraft_io::camera_raw_xmp::LoadReport)>> {
    use std::io::ErrorKind;
    let sidecar = sidecar_path(path);
    let cap = photocraft_io::camera_raw_xmp::MAX_XMP_BYTES;
    let bytes = match photocraft_format::read_file_limited(std::path::Path::new(&sidecar), cap as u64) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound && std::fs::symlink_metadata(&sidecar).is_err_and(|e| e.kind() == ErrorKind::NotFound) => {
            return Ok(None);
        }
        Err(error) if matches!(error.kind(), ErrorKind::FileTooLarge | ErrorKind::InvalidInput) => {
            return Err(EngineError::Other(format!("{sidecar}: RAW settings must be a regular file of at most {cap} bytes")));
        }
        Err(error) => return Err(EngineError::Other(format!("{sidecar}: {error}"))),
    };
    let mut settings = CameraRaw::default();
    let report = photocraft_io::camera_raw_xmp::load(&mut settings, &bytes).map_err(|error| EngineError::Other(format!("{sidecar}: {error}")))?;
    Ok(Some((sidecar, settings, report)))
}

enum SidecarRead {
    Loaded(Box<PendingRawSettings>),
    Absent,
    Rejected(String),
}

#[cfg(not(target_arch = "wasm32"))]
fn read_adjacent_sidecar(path: &str) -> SidecarRead {
    match load_adjacent_sidecar(path) {
        Ok(Some((sidecar, settings, report))) => SidecarRead::Loaded(Box::new(PendingRawSettings {
            source_name: super::paths::file_name(&sidecar),
            settings,
            crop: report.crop,
            unsupported: report.ignored,
        })),
        Ok(None) => SidecarRead::Absent,
        Err(error) => {
            let sidecar = sidecar_path(path);
            let msg = error.to_string();
            let reason = msg.strip_prefix(&format!("{sidecar}: ")).unwrap_or(&msg);
            SidecarRead::Rejected(format!("{}: sidecar ignored: {reason}", super::paths::file_name(&sidecar)))
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn read_adjacent_sidecar(_path: &str) -> SidecarRead {
    SidecarRead::Absent
}

/// Apply stored Camera Raw settings for default Batch and Image Processor folder runs unless
/// disabled by `ignore_xmp_sidecars`: only for a DNG that carries embedded settings, where an
/// adjacent `.xmp` sidecar overrides those embedded settings in a trusted session. An unreadable
/// or invalid adjacent sidecar falls back to RAW Defaults and returns a notice rather than
/// failing the file. RAW files without embedded DNG settings are left untouched (no sidecar is
/// read). Does not apply opening presets. Returns any unsupported-setting or ignored-sidecar
/// notice.
pub(super) fn apply_stored_raw_settings(
    name: &str,
    path: Option<&str>,
    trusted: bool,
    bytes: &[u8],
    defaults: &RawDefaults,
    document: &mut Document,
    warnings: &mut Vec<String>,
) -> Result<Option<String>> {
    if defaults.ignore_xmp_sidecars || !warnings.iter().any(|warning| warning.contains(photocraft_io::raw::DEVELOPED_NOTE)) {
        return Ok(None);
    }
    let Some((settings, report)) = photocraft_io::raw::dng_stored_settings(bytes) else {
        return Ok(None);
    };
    let pending = match path {
        Some(path) if trusted => match read_adjacent_sidecar(path) {
            SidecarRead::Loaded(pending) => *pending,
            SidecarRead::Absent => PendingRawSettings { source_name: name.to_string(), settings, crop: report.crop, unsupported: report.ignored },
            SidecarRead::Rejected(warning) => {
                warnings.push(warning.clone());
                return Ok(Some(warning));
            }
        },
        _ => PendingRawSettings { source_name: name.to_string(), settings, crop: report.crop, unsupported: report.ignored },
    };
    apply_raw_settings_to_document(name, bytes, defaults, document, warnings, pending)
}

/// Apply stored DNG develop settings (unless `ignore_xmp_sidecars` is on) or the session's
/// selected opening preset to a developed RAW before adding it to the caller's session.
///
/// The ordinary noninteractive open reads only the explicitly opened file (never an ambient
/// sidecar on disk) and keeps warning behaviour for unsupported stored keys. For a recorded
/// Batch open (`batch_open` set), a trusted session lets an adjacent `.xmp` sidecar override
/// embedded DNG settings (without reading ambient sidecars for RAWs without embedded settings
/// or in gated sessions), falls back to RAW Defaults with a notice if an adjacent sidecar
/// cannot be loaded, and reports unsupported stored keys as warnings/notices after applying
/// supported settings. With `ignore_xmp_sidecars` on, stored settings are ignored and the
/// configured opening preset applies instead.
pub fn apply_raw_opening_preset(s: &Session, name: &str, bytes: &[u8], document: &mut Document, warnings: &mut Vec<String>) -> Result<()> {
    let _ = apply_raw_opening_preset_with_notice(s, name, bytes, document, warnings)?;
    Ok(())
}

/// [`apply_raw_opening_preset`], returning any unsupported-setting or ignored-sidecar notice
/// produced from stored RAW settings so recorded Batch opens (`overrideOpen`) can surface it
/// in the Batch result.
pub(super) fn apply_raw_opening_preset_with_notice(
    s: &Session,
    name: &str,
    bytes: &[u8],
    document: &mut Document,
    warnings: &mut Vec<String>,
) -> Result<Option<String>> {
    if !warnings.iter().any(|warning| warning.contains(photocraft_io::raw::DEVELOPED_NOTE)) {
        return Ok(None);
    }
    let defaults = &s.prefs().raw_defaults;
    let stored = if defaults.ignore_xmp_sidecars { None } else { photocraft_io::raw::dng_stored_settings(bytes) };
    let mut sidecar_notice = None;
    let pending = match stored {
        Some((settings, report)) => {
            let sidecar = match &s.batch_open {
                Some(binding) if s.authorize.is_none() && !crate::jobs::authorization_installed() => read_adjacent_sidecar(&binding.path),
                _ => SidecarRead::Absent,
            };
            match sidecar {
                SidecarRead::Loaded(pending) => Some(*pending),
                SidecarRead::Absent => Some(PendingRawSettings { source_name: name.to_string(), settings, crop: report.crop, unsupported: report.ignored }),
                SidecarRead::Rejected(warning) => {
                    sidecar_notice = Some(warning);
                    None
                }
            }
        }
        None => None,
    };
    let pending = match pending {
        Some(pending) => pending,
        None => {
            let exif = document.metadata.exif.as_deref().map(Vec::as_slice);
            let Some(settings) = defaults.opening_preset(exif).cloned() else {
                if let Some(warning) = defaults.opening_preset_warning(exif) {
                    warnings.push(warning.into());
                }
                if let Some(notice) = &sidecar_notice {
                    warnings.push(notice.clone());
                }
                return Ok(sidecar_notice);
            };
            PendingRawSettings { source_name: name.to_string(), settings, crop: None, unsupported: Vec::new() }
        }
    };
    let notice = apply_raw_settings_to_document(name, bytes, defaults, document, warnings, pending)?;
    if let Some(sidecar_warning) = sidecar_notice {
        warnings.push(sidecar_warning.clone());
        return Ok(Some(sidecar_warning));
    }
    Ok(notice)
}

fn apply_raw_settings_to_document(
    name: &str,
    bytes: &[u8],
    defaults: &RawDefaults,
    document: &mut Document,
    warnings: &mut Vec<String>,
    pending: PendingRawSettings,
) -> Result<Option<String>> {
    if !photocraft_io::raw::is_raw(bytes) {
        return Ok(None);
    }
    let PendingRawSettings { source_name, mut settings, crop, unsupported } = pending;
    let demosaic = photocraft_io::raw::developed_demosaic(warnings).unwrap_or_else(|| defaults.demosaic.method());
    let tuning = sensor_tuning(&settings, demosaic, crop, warnings);
    develop_settings(name, bytes, document, warnings, &mut settings, &tuning).map_err(|error| crate::error::io_open_error(name, error))?;
    let unsupported_notice = unsupported_settings_notice(&source_name, &unsupported);
    warnings.extend(unsupported_notice.iter().cloned());
    if !settings.is_identity() {
        // Finish the RGB controls on the working-space import, before the caller's document
        // admission and profile policies. The scratch command only works on in-memory pixels.
        let mut scratch = Session::new();
        let index = scratch.add_document(document.clone(), None);
        apply_rgb_settings(&mut scratch, &settings)?;
        let state = scratch.close(index).ok_or(EngineError::NoDocument)?;
        let developed = state.into_document();
        *document = std::sync::Arc::try_unwrap(developed).unwrap_or_else(|doc| (*doc).clone());
    }
    Ok(unsupported_notice)
}

pub(super) fn unsupported_settings_notice(name: &str, ignored: &[String]) -> Option<String> {
    (!ignored.is_empty()).then(|| format!("Settings from {name}; {} not supported: {}", ignored.len(), ignored.join(", ")))
}

/// A saved installed RAW profile could not be used. Both open paths use the factory space.
pub const RAW_PROFILE_FALLBACK: &str = "The saved RAW color profile is unavailable. The image opened in Display P3.";

fn convert_profile(s: &mut Session, profile: &str, intent: RawIntent) -> Result<()> {
    s.execute("edit.convertToProfile", json!({"profile": profile, "intent": intent.name()})).map(|_| ())
}

/// Apply the RAW default space through the ordinary conversion command: a CMYK space with the
/// default's Intent, the other spaces Relative Colorimetric (#17772). Simulate Paper & Ink is
/// stored only and changes nothing here. A disappeared, unreadable or unsupported installed
/// profile falls back to the factory space, with a notice for the caller.
pub fn apply_raw_color_space(s: &mut Session, defaults: &RawDefaults) -> Result<Option<&'static str>> {
    let space = &defaults.color_space;
    if *space == RawColorSpace::ProPhoto {
        return Ok(None);
    }
    let cmyk_intent = |cmyk: bool| if cmyk { defaults.intent } else { RawIntent::Relative };
    if let RawColorSpace::Installed(path) = space {
        // Use the installed RGB and CMYK destination lists, never a free-form preference path. A
        // gated session does not acquire native profile reads through a saved preference.
        let trusted = s.authorize.is_none() && !crate::jobs::authorization_installed();
        let listed = trusted && RawColorSpace::installed_rgb().into_iter().chain(RawColorSpace::installed_cmyk()).any(|p| &p.path == path);
        // The listing is cached, so the Intent follows the file as it reads now, as the
        // conversion reads it, not the colour space it had when it was listed.
        if listed
            && let Ok(profile) = crate::color_cmds::resolve_profile(path, None, None)
            && convert_profile(s, path, cmyk_intent(profile.color_space == craft_cms::ColorSpace::Cmyk)).is_ok()
        {
            return Ok(None);
        }
        convert_profile(s, RawColorSpace::default().profile_id(), RawIntent::Relative)?;
        return Ok(Some(RAW_PROFILE_FALLBACK));
    }
    convert_profile(s, space.profile_id(), cmyk_intent(space.is_cmyk()))?;
    Ok(None)
}

/// Finish the same RGB filter and workflow conversions used by interactive Camera Raw opening.
pub(super) fn finish(s: &mut Session, settings: CameraRaw) -> Result<Option<&'static str>> {
    let defaults = s.batch_raw_open.clone().ok_or_else(|| EngineError::Other("RAW opening settings are missing".into()))?;
    apply_rgb_settings(s, &settings)?;
    let notice = apply_raw_color_space(s, &defaults)?;
    if defaults.bit_depth == crate::prefs::RawDepth::Eight {
        s.execute("image.mode.bits8", json!({}))?;
    }
    if defaults.open_as_smart_object {
        s.execute("layer.smartObjects.convertToSmartObject", json!({}))?;
    }
    Ok(notice)
}

fn apply_rgb_settings(s: &mut Session, settings: &CameraRaw) -> Result<()> {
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
    if !params.is_empty() {
        params.insert(crate::lens_cmds::OPEN_DEVELOP.into(), Value::Bool(true));
        s.execute("filter.cameraRaw", Value::Object(params))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "raw_defaults_sharpen_tests.rs"]
mod raw_defaults_sharpen_tests;

#[cfg(test)]
#[path = "raw_defaults_spaces_tests.rs"]
mod raw_defaults_spaces_tests;

#[cfg(test)]
#[path = "raw_opening_preset_tests.rs"]
mod raw_opening_preset_tests;

#[cfg(test)]
#[path = "raw_defaults_cmyk_tests.rs"]
mod raw_defaults_cmyk_tests;

#[cfg(test)]
#[path = "raw_open_last_filter_tests.rs"]
mod raw_open_last_filter_tests;
