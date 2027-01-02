use super::open::RawOpen;
use super::{CameraRaw, PhotocraftApp, Value, hosted_mut, json, settings};

/// The sidecar beside a raw file: `IMG_0001.xmp` for `IMG_0001.CR2`, as Camera Raw names it.
pub fn sidecar_path(path: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, ext)) if !ext.contains(['/', '\\']) => format!("{stem}.xmp"),
        _ => format!("{path}.xmp"),
    }
}

/// A DNG carries its settings inside the file in Camera Raw; a sidecar is read for one too,
/// but never written beside it.
fn is_dng(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("dng"))
}

/// The settings of the sidecar beside `path`, when there is one that parses: the settings, what
/// the loader skipped, and the sidecar's file name. A sidecar that doesn't parse is ignored (the
/// raw still opens) and reported in the log.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_sidecar(path: &str) -> Option<(CameraRaw, photocraft_io::camera_raw_xmp::LoadReport, String)> {
    let sidecar = sidecar_path(path);
    let Some(bytes) = read_bounded(&sidecar) else {
        log::warn!("{sidecar}: not a readable sidecar of at most {} bytes, ignored", photocraft_io::camera_raw_xmp::MAX_XMP_BYTES);
        return None;
    };
    let mut params = CameraRaw::default();
    match photocraft_io::camera_raw_xmp::load(&mut params, &bytes) {
        Ok(report) => Some((params, report, crate::file_open::display_name(&sidecar))),
        Err(e) => {
            log::warn!("{sidecar}: sidecar ignored: {e}");
            None
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn read_sidecar(_: &str) -> Option<(CameraRaw, photocraft_io::camera_raw_xmp::LoadReport, String)> {
    None
}

/// Read a sidecar for the app's automatic open and filmstrip paths, unless the user chose to
/// ignore adjacent XMP files or `document` is Image Processor's gated first preview (another document
/// of the same file still reads it). Explicit Load Settings remains a separate file-picker action.
pub(super) fn read_configured_sidecar(
    app: &PhotocraftApp,
    document: photocraft_doc::DocId,
    path: &str,
) -> Option<(CameraRaw, photocraft_io::camera_raw_xmp::LoadReport, String)> {
    if app.session.prefs().raw_defaults.ignore_xmp_sidecars || crate::dialogs::image_processor_ui::first_raw::skips_implicit_sidecar(app, document) {
        None
    } else {
        read_sidecar(path)
    }
}

/// Keep the develop settings beside the raw file (RAW Defaults › Sidecars):
/// written when the settings aren't the defaults or PhotoCraft's own sidecar is there, so a
/// file reopens as it was developed. `loaded` are the settings the open started from: nothing
/// is written when they didn't change, nor the rating and label the open read. Not for DNGs, never over a sidecar another application
/// wrote (Lightroom's and Bridge's hold crops, masks, ratings and keywords PhotoCraft can't keep),
/// never for a control or MCP request (it has no authority to write beside the user's files), and
/// never fatal: a folder that can't be written to is reported in a notice.
pub(super) fn write_sidecar(app: &mut PhotocraftApp, raw: &RawOpen, params: &CameraRaw, loaded: Option<&CameraRaw>) {
    let defaults = &app.session.prefs().raw_defaults;
    if defaults.ignore_xmp_sidecars || !defaults.write_xmp_sidecars {
        return;
    }
    // A rating or label given in the dialog is kept even when no setting moved. The marks the
    // open read are compared as the dialog's tile shows them, so a label it has no colour for isn't
    // a change, and a sidecar saved elsewhere since the open isn't overwritten.
    if loaded == Some(params) && shown_marks(&raw.marks) == shown_marks(&raw.read_marks) {
        return;
    }
    store_sidecar(app, raw, params);
}

/// `marks` as the dialog's tile holds them (`filmstrip::film_item`): a label is one of its colours
/// or none.
fn shown_marks(marks: &photocraft_io::camera_raw_xmp::Marks) -> photocraft_io::camera_raw_xmp::Marks {
    use craft::imaging::ui::raw_develop::RawLabel;
    let label = marks.label.as_deref().and_then(RawLabel::from_xmp).map(|label| label.xmp_name().to_owned());
    photocraft_io::camera_raw_xmp::Marks { rating: marks.rating.min(5), label }
}

/// What [`store_sidecar`] did.
#[derive(Debug, PartialEq)]
pub(super) enum Stored {
    /// Written: the sidecar's name.
    Written(String),
    /// Nothing to keep: default settings, no rating or label, and no sidecar of ours to update.
    Defaults,
    /// This raw can't keep a sidecar here: an automation request, a DNG or a raw without a path,
    /// another application's sidecar, or no file writer.
    Skipped,
    /// The write failed (already reported in a notice).
    Failed,
}

/// Writes `params`, with `raw`'s rating and label, to `raw`'s sidecar for Open or Done when sidecars are in use.
pub(super) fn store_sidecar(app: &mut PhotocraftApp, raw: &RawOpen, params: &CameraRaw) -> Stored {
    if app.automation_input || app.session.authorize.is_some() {
        log::info!("{}: sidecar not written for an automation request", raw.name);
        return Stored::Skipped;
    }
    if app.session.prefs().raw_defaults.ignore_xmp_sidecars {
        log::info!("{}: sidecar not written because sidecars are ignored", raw.name);
        return Stored::Skipped;
    }
    let Some(path) = raw.path.as_deref().filter(|p| !is_dng(p)) else { return Stored::Skipped };
    let sidecar = sidecar_path(path);
    let name = crate::file_open::display_name(&sidecar);
    match existing_sidecar_is_ours(&sidecar) {
        Some(false) => {
            let kept = crate::i18n::fmt(tl!("Kept {name}: written by another application"), &[("name", &name)]);
            crate::notices::post(app, kept, Vec::new(), craft::theme::variant::Tone::Neutral, None);
            return Stored::Skipped;
        }
        None if params.is_identity() && raw.marks.is_empty() => return Stored::Defaults,
        _ => {}
    }
    // The crop it opened with stays in the file, though the dialog has no control for it; the rating and label go
    // beside the settings.
    let bytes = photocraft_io::camera_raw_xmp::save_sidecar(params, raw.crop, &raw.marks).into_bytes();
    let Some(write) = app.services.write.as_mut() else { return Stored::Skipped };
    if let Err(e) = write(&sidecar, &bytes) {
        crate::notices::error(app, crate::i18n::fmt(tl!("Could not write {name}: {error}"), &[("name", &name), ("error", &e)]));
        return Stored::Failed;
    }
    Stored::Written(name)
}

/// `None` when there is no sidecar at `sidecar`, else whether PhotoCraft wrote it. One that
/// can't be read or is too large to be ours counts as another application's.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn existing_sidecar_is_ours(sidecar: &str) -> Option<bool> {
    std::fs::symlink_metadata(sidecar).ok()?;
    Some(read_bounded(sidecar).is_some_and(|b| photocraft_io::camera_raw_xmp::is_photocraft_xmp(&b)))
}

/// The bytes of the regular file at `path` when it holds at most
/// [`photocraft_io::camera_raw_xmp::MAX_XMP_BYTES`]; `None` for anything else (missing, a folder,
/// a pipe or device that might never end, larger). Never reads more than the cap plus one byte, and
/// never blocks opening a pipe.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_bounded(path: &str) -> Option<Vec<u8>> {
    // One nonblocking open judged by the opened handle (regular file, at most the cap): a name
    // checked and then opened again could be swapped for a pipe in between.
    photocraft_format::read_file_limited(std::path::Path::new(path), photocraft_io::camera_raw_xmp::MAX_XMP_BYTES as u64).ok()
}

#[cfg(target_arch = "wasm32")]
fn existing_sidecar_is_ours(_: &str) -> Option<bool> {
    None
}

const DEFAULT_SETTINGS_FILE: &str = "RAW Develop Settings.xmp";

/// The suggested `.xmp` file name for Save Settings…: the shown raw photo's name with `.xmp`, or
/// [`DEFAULT_SETTINGS_FILE`] in the filter (which has no photo file) or when the photo has no
/// usable name.
fn settings_file_name(app: &PhotocraftApp) -> String {
    let raw = app.raw.as_ref().and_then(|s| s.raw_open.as_ref());
    let stem = raw.and_then(|raw| file_stem(&raw.name).or_else(|| raw.path.as_deref().and_then(file_stem)));
    match stem {
        Some(stem) => format!("{stem}.xmp"),
        None => DEFAULT_SETTINGS_FILE.to_string(),
    }
}

fn file_stem(name: &str) -> Option<String> {
    let stem = std::path::Path::new(name).file_stem()?.to_string_lossy();
    (!stem.trim().is_empty()).then(|| stem.into_owned())
}

/// Save Settings…: the dialog's settings as a Camera Raw `.xmp` settings file.
pub(super) fn save_settings(app: &mut PhotocraftApp) -> Result<Value, String> {
    let current = settings(app).ok_or(tl!("RAW Develop isn't open"))?;
    let bytes = photocraft_io::camera_raw_xmp::save(current).into_bytes();
    let suggested = settings_file_name(app);
    app.pick_save(&suggested, move |app, path| {
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        Ok(json!({"path": path}))
    })
}

/// Status/notice note when a settings file names an older `ProcessVersion`.
pub(crate) fn older_process_version_note(version: &str) -> String {
    crate::i18n::fmt(tl!("made for an older version ({version}) and may look different"), &[("version", version)])
}

/// Posts the warning notice for an older `ProcessVersion` settings file and returns its title.
pub(super) fn post_older_process_version_warning(app: &mut PhotocraftApp, file: &str, version: &str) -> String {
    let note = older_process_version_note(version);
    let title = crate::i18n::fmt(tl!("{file}: {note}"), &[("file", file), ("note", &note)]);
    crate::notices::post(app, title.clone(), Vec::new(), craft::theme::variant::Tone::Warn, None);
    title
}

/// The notice text for the `(file, version)` pairs in `entries`: the one warning itself for a
/// single pair, else a count with one line per pair.
fn older_process_version_notice(entries: &[(String, String)]) -> Option<(String, Vec<String>)> {
    match entries {
        [] => None,
        [(file, version)] => {
            let note = older_process_version_note(version);
            Some((crate::i18n::fmt(tl!("{file}: {note}"), &[("file", file), ("note", &note)]), Vec::new()))
        }
        many => {
            let title = crate::i18n::trn(
                crate::i18n::current(),
                many.len() as u64,
                "{n} RAW settings file uses an older version",
                "{n} RAW settings files use an older version",
            );
            let lines = many
                .iter()
                .map(|(file, version)| {
                    let note = older_process_version_note(version);
                    crate::i18n::fmt(tl!("{file}: {note}"), &[("file", file), ("note", &note)])
                })
                .collect();
            Some((title, lines))
        }
    }
}

/// Posts one warning notice for every `(file, version)` pair in `entries` so opening more than
/// three affected filmstrip entries in one pass never drops warnings at the toast queue's limit.
pub(super) fn post_older_process_version_warnings(app: &mut PhotocraftApp, entries: &[(String, String)]) {
    if let Some((title, lines)) = older_process_version_notice(entries) {
        crate::notices::post(app, title, lines, craft::theme::variant::Tone::Warn, None);
    }
}

/// Posts the warning for one RAW that opened without a dialog. Warnings posted before the notice
/// outbox is next handed to the toast queue (for example by several opens that finish in one
/// pass) join one notice, so the queue's card limit never drops one of them.
pub(super) fn post_batched_older_process_version_warning(app: &mut PhotocraftApp, file: &str, version: &str) {
    let mut entries = match app.ui.older_version_batch.take() {
        Some((id, entries)) if app.ui.notices.iter().any(|n| n.id == id) => {
            app.ui.notices.retain(|n| n.id != id);
            entries
        }
        _ => Vec::new(),
    };
    entries.push((file.to_string(), version.to_string()));
    let Some((title, lines)) = older_process_version_notice(&entries) else { return };
    let id = crate::notices::post(app, title, lines, craft::theme::variant::Tone::Warn, None);
    app.ui.older_version_batch = Some((id, entries));
}

/// Load Settings…: applies a Camera Raw `.xmp` settings file's supported settings over the
/// dialog's; the status bar names how many were not supported.
pub(super) fn load_settings(app: &mut PhotocraftApp) -> Result<Value, String> {
    settings(app).ok_or(tl!("RAW Develop isn't open"))?;
    if let Some(session) = app.raw.as_mut() {
        session.last_settings_load = None;
    }
    app.pick_file_bytes_filtered(&["xmp"], |app, name, bytes| {
        let file = crate::file_open::display_name(&name);
        let original = app.raw.as_ref().ok_or(tl!("RAW Develop isn't open"))?.original.clone();
        let ctx = app.ctx().clone();
        let workspace = hosted_mut(app).ok_or(tl!("RAW Develop isn't open"))?.workspace_mut();
        let mut next = workspace.session().clone();
        let mut report = photocraft_io::camera_raw_xmp::load(&mut next, &bytes).map_err(|e| format!("{file}: {e}"))?;
        // A crop only applies as a raw file opens; the filter has none, so it is not supported.
        if report.crop.take().is_some() {
            report.applied = report.applied.saturating_sub(1);
            report.ignored.extend(photocraft_io::camera_raw_xmp::CROP_KEYS.iter().take(4).map(|k| k.to_string()));
        }
        next.validate_changes(&original).map_err(|e| format!("{file}: {e}"))?;
        // One history step; nothing changes when the file holds the settings already.
        workspace.load(&ctx, next);
        app.ui.status_error = false;
        app.ui.status = if report.ignored.is_empty() {
            crate::i18n::fmt(tl!("Loaded RAW Develop settings from {file}"), &[("file", &file)])
        } else {
            let template = "Loaded RAW Develop settings from {file} ({n} not supported)";
            crate::i18n::fmt(tl!(template), &[("file", &file), ("n", &report.ignored.len().to_string())])
        };
        let mut result = json!({"applied": report.applied, "ignored": report.ignored});
        if let Some(version) = &report.older_process_version {
            let note = older_process_version_note(version);
            app.ui.status = format!("{}; {note}", app.ui.status);
            let title = post_older_process_version_warning(app, &file, version);
            if let Some(obj) = result.as_object_mut() {
                obj.insert("olderProcessVersion".into(), Value::String(version.clone()));
                obj.insert("warning".into(), Value::String(title));
            }
        }
        if let Some(session) = app.raw.as_mut() {
            session.last_settings_load = Some(result.clone());
        }
        Ok(result)
    })
}

pub(super) fn report_file_error(app: &mut PhotocraftApp, r: Result<Value, String>) {
    if let Err(e) = r
        && e != crate::file_dialog::CANCELLED
    {
        app.ui.status_error = true;
        app.ui.status = e;
    }
}

#[cfg(test)]
#[path = "save_settings_name_tests.rs"]
mod save_settings_name_tests;
