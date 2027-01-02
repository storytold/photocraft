use super::convert::{RawStart, apply_raw_conversions, open_pixels, open_raw_pixels, output_sharpening, raw_conversions};
use super::sidecar::{read_configured_sidecar, write_sidecar};
use super::{CameraRaw, LayerId, PhotocraftApp, Rect, Value, json};
use photocraft_engine::color_cmds::ColorExt;

/// Where OK writes. A new filter keeps the channel target of its preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    NewFilter(Value),
    SmartFilter(usize),
    /// The open-time dialog of a raw file just opened (File › Open): OK is **Open**, Cancel
    /// closes the document again. See [`RawOpen`].
    OpenRaw,
}

/// A raw file opened interactively, shown in Camera Raw before it is kept (as Photoshop opens
/// raws in Adobe Camera Raw first). The document is already developed with the defaults; Open
/// re-develops it when Temperature, Tint, Exposure, Shadows, Highlights, Clarity, Texture,
/// Dehaze or the demosaic method changed, or the sidecar has a crop (those act on the sensor
/// data, see [`photocraft_io::raw::import_raw_tuned`]) and applies the other settings as one
/// Camera Raw step, then marks the document unmodified. Cancel closes it.
#[derive(Clone, Debug)]
pub struct RawOpen {
    pub document: photocraft_doc::DocId,
    pub name: String,
    pub path: Option<String>,
    /// The original RAW buffer, so redevelopment cannot pick up a replacement at the same path.
    pub bytes: Option<std::sync::Arc<Vec<u8>>>,
    /// The demosaic method the open developed it with.
    pub developed_with: photocraft_io::raw::Demosaic,
    /// The method chosen in the dialog: Open re-develops when it differs from `developed_with`.
    pub demosaic: photocraft_io::raw::Demosaic,
    /// The camera matching request the import used to choose the raw's base look.
    pub camera_matching: bool,
    /// The open's decode of the file, for Open's re-develop (the sensor data is 2 bytes per pixel):
    /// freed with the last copy of this, when the dialog closes or shows another raw. Without it
    /// the re-develop decodes the file again, in its job.
    pub decoded: Option<std::sync::Arc<photocraft_io::raw::RawDecode>>,
    /// The camera tone curve the dialog's preview develops with. The filmstrip keeps it, so a raw
    /// shown again is not read again.
    pub(super) curve: Option<std::sync::Arc<photocraft_io::raw::RawStage>>,
    /// The crop of the file's sidecar (in the raw's stored orientation): Open re-develops and
    /// crops to it. The settings have no crop, so the dialog previews the whole frame.
    pub crop: Option<photocraft_io::camera_raw_xmp::Crop>,
    /// The settings initially shown when RAW Defaults applies Auto. Reset still uses the original settings.
    pub(super) initial_auto: Option<std::sync::Arc<CameraRaw>>,
    /// The rating and label: its sidecar's, then the dialog's when it finishes. A sidecar written
    /// for it keeps them.
    pub marks: photocraft_io::camera_raw_xmp::Marks,
    /// The rating and label its sidecar held when the open read it: Open with unchanged settings
    /// writes the sidecar only when the dialog's marks differ from these.
    pub read_marks: photocraft_io::camera_raw_xmp::Marks,
    /// Marked for deletion in the dialog: Done moves the file to the system's trash.
    pub trash: bool,
    /// Whether the starting settings came from an automatically loaded sidecar.
    pub(super) original_from_sidecar: bool,
    /// Older `ProcessVersion` reported by the sidecar (`(file_name, version)`), so a never-shown
    /// filmstrip entry still warns when opened.
    pub(super) older_process_version: Option<(String, String)>,
    /// Whether the older `ProcessVersion` warning notice has already been posted for this raw.
    pub(super) older_process_version_warned: bool,
}

/// Should an interactive open of `name` show the open-time Camera Raw dialog? `warnings` are
/// the import's: only a raw developed from its sensor data qualifies (not a preview fallback).
pub fn wants_open_dialog(app: &PhotocraftApp, warnings: &[String]) -> bool {
    app.session.prefs().raw_defaults.open_in_camera_raw && warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE))
}

/// Whether the open-time dialog still has the raw `document`: queued on its filmstrip, shown, or being developed
/// by Open (a re-develop or its Camera Raw step that has not landed). Each of these makes the raw the active
/// document when it ends.
pub(crate) fn holds_open_raw(app: &PhotocraftApp, document: photocraft_doc::DocId) -> bool {
    app.raw_shelf.iter().any(|h| h.raw.document == document)
        || app.raw.as_ref().and_then(|d| d.raw_open.as_ref()).is_some_and(|raw| raw.document == document)
        || app.raw_redevelop.iter().any(|job| job.raw.document == document)
}

/// `warnings` without the "developed with default settings" note: the open-time dialog shows
/// how the raw is developed.
pub fn without_develop_note(warnings: &[String]) -> Vec<String> {
    warnings.iter().filter(|w| !w.contains(photocraft_io::raw::DEVELOPED_NOTE)).cloned().collect()
}

/// Marks `raw` and any matching filmstrip entry as warned for an older `ProcessVersion` and
/// returns `(file, version)` the first time, or `None` if already warned or ignored.
pub(super) fn take_older_process_version_once(app: &mut PhotocraftApp, raw: &mut RawOpen) -> Option<(String, String)> {
    if raw.older_process_version_warned || app.session.prefs().raw_defaults.ignore_xmp_sidecars {
        return None;
    }
    let warning = raw.older_process_version.clone()?;
    raw.older_process_version_warned = true;
    if let Some(held) = app.raw_shelf.iter_mut().find(|h| h.raw.document == raw.document) {
        held.raw.older_process_version = raw.older_process_version.clone();
        held.raw.older_process_version_warned = true;
    }
    Some(warning)
}

/// Posts the older `ProcessVersion` warning for `raw` if it has not been reported yet, and marks
/// both `raw` and any matching filmstrip entry as warned.
pub(super) fn warn_older_process_version_once(app: &mut PhotocraftApp, raw: &mut RawOpen) {
    if let Some((file, version)) = take_older_process_version_once(app, raw) {
        super::sidecar::post_batched_older_process_version_warning(app, &file, &version);
    }
}

/// Status text for a successful open of `raw`, including the translated older-version note when
/// its sidecar named an older `ProcessVersion`.
fn opened_status_with_older_version(raw: &RawOpen) -> String {
    let base = crate::i18n::fmt(tl!("Opened {name}"), &[("name", &raw.name)]);
    match &raw.older_process_version {
        Some((_, version)) => {
            let note = super::sidecar::older_process_version_note(version);
            format!("{base}; {note}")
        }
        None => base,
    }
}

/// Whether `warnings` hold an import warning beyond the routine notes saying how the raw was
/// developed (with the default settings, or again in RAW Develop): those alone keep the neutral
/// "Opened" status.
fn has_actionable_import_warnings(warnings: &[String]) -> bool {
    warnings.iter().any(|w| !w.contains(photocraft_io::raw::DEVELOPED_NOTE) && !w.contains(photocraft_io::raw::TUNED_DEVELOPED_NOTE))
}

/// Updates the status bar after an immediate or redeveloped RAW open finishes, preserving any
/// error reported during `finish_open_raw` / `commit_open_raw` and appending the older-version
/// note to the import warnings' status (keeping its warning tone) when `has_import_warnings`.
/// When a background filter step cleared `app.ui.status`, `saved_warning_status` restores the
/// import-warning text and warning tone before appending the note. The caller leaves the status
/// alone when another command has set it meanwhile.
fn apply_opened_older_version_status(
    app: &mut PhotocraftApp,
    raw: &RawOpen,
    has_import_warnings: bool,
    saved_warning_status: Option<&str>,
    notices_before: usize,
) {
    let reported_error = app.ui.notices.get(notices_before..).is_some_and(|slice| slice.iter().any(|n| n.tone == craft::theme::variant::Tone::Bad));
    if reported_error {
        return;
    }
    if has_import_warnings {
        if let Some(status) = saved_warning_status.filter(|s| !s.is_empty()) {
            app.ui.status = status.to_string();
            app.ui.status_error = true;
        }
        if let Some((_, version)) = &raw.older_process_version {
            let note = super::sidecar::older_process_version_note(version);
            if app.ui.status.is_empty() {
                app.ui.status = opened_status_with_older_version(raw);
            } else {
                app.ui.status = format!("{}; {note}", app.ui.status);
            }
        }
        return;
    }
    app.ui.status = opened_status_with_older_version(raw);
    app.ui.status_error = false;
}

/// Queues the open-time dialog for the document whose import completed, independent of the
/// active tab: the dialog shows on the next frame, or adds it to its filmstrip when it is already
/// open. A delayed completion for a closed document must not review another photograph.
/// `file` is the file at `path` as the import read it, from the handle it decoded (`None`: the import read bytes, or the
/// file changed while it was read): the filmstrip reads this raw's thumbnail stage only from that file, never from one
/// at `path` since. `warnings` are the import's: its note says which demosaic method the open developed with.
pub fn queue_open_dialog_with_file(
    app: &mut PhotocraftApp,
    document: photocraft_doc::DocId,
    name: &str,
    path: Option<&str>,
    bytes: Option<&std::sync::Arc<Vec<u8>>>,
    file: Option<photocraft_io::FileIdentity>,
    warnings: &[String],
) -> Result<(), String> {
    if document_index(app, document).is_none() {
        return Err("the imported raw document is missing".into());
    }
    // The method the open actually used (`jobs::import_options` at the job's start), from its
    // note: the preference may have changed while a background open ran.
    let method = photocraft_io::raw::developed_demosaic(warnings).unwrap_or_else(|| app.session.prefs().raw_defaults.demosaic.method());
    if app.raw_shelf.iter().any(|h| h.raw.document == document) {
        return Ok(());
    }
    // Read now: a filmstrip raw that is never shown still opens with its sidecar's crop, and its tile shows the
    // sidecar's rating and label.
    let (report, sidecar_file) =
        path.and_then(|path| read_configured_sidecar(app, document, path)).map(|(_, report, file)| (report, Some(file))).unwrap_or_default();
    let older_process_version = sidecar_file.zip(report.older_process_version);
    let raw = RawOpen {
        document,
        name: name.to_string(),
        path: path.map(str::to_string),
        bytes: bytes.cloned(),
        developed_with: method,
        demosaic: method,
        camera_matching: photocraft_io::raw::developed_camera_matching(warnings),
        decoded: None,
        curve: None,
        crop: report.crop,
        marks: report.marks.clone(),
        read_marks: report.marks,
        trash: false,
        initial_auto: None,
        original_from_sidecar: false,
        older_process_version,
        older_process_version_warned: false,
    };
    let mut held = super::filmstrip::HeldRaw::new(app, raw);
    held.file = file.filter(|_| path.is_some());
    app.raw_shelf.push(held);
    Ok(())
}

/// [`queue_open_dialog_with_file`] for an open that has no file handle to name: the filmstrip's thumbnail stage is not
/// read for this raw.
pub fn queue_open_dialog(
    app: &mut PhotocraftApp,
    document: photocraft_doc::DocId,
    name: &str,
    path: Option<&str>,
    bytes: Option<&std::sync::Arc<Vec<u8>>>,
    warnings: &[String],
) -> Result<(), String> {
    queue_open_dialog_with_file(app, document, name, path, bytes, None, warnings)
}

/// Opens the open-time dialog on a queued raw's (only) layer.
#[cfg(test)]
pub(super) fn open_raw(app: &mut PhotocraftApp, ctx: &egui::Context, raw: RawOpen) -> Result<(), String> {
    open_raw_with(app, ctx, raw, None)
}

/// [`open_raw`], or with `kept` settings and the settings they started from (a filmstrip raw
/// shown again).
pub(super) fn open_raw_with(app: &mut PhotocraftApp, ctx: &egui::Context, mut raw: RawOpen, kept: Option<(CameraRaw, CameraRaw)>) -> Result<(), String> {
    // A filmstrip entry may have captured its crop before the user changed this preference.
    // Recheck at display time so an ignored sidecar cannot affect the eventual open.
    if app.session.prefs().raw_defaults.ignore_xmp_sidecars {
        raw.crop = None;
        raw.marks = Default::default();
        raw.read_marks = Default::default();
        raw.older_process_version = None;
    }
    let kept = kept.map(|kept| super::filmstrip::resume_settings(app, &mut raw, kept)).transpose()?;
    let index = document_index(app, raw.document).ok_or("the raw document was closed")?;
    app.session.set_active(index);
    let (layer, surf, _) = crate::distort_ui::active_pixels(app)?;
    attach_decode(&mut raw);
    if let Some(held) = app.raw_shelf.iter_mut().find(|h| h.raw.document == raw.document) {
        held.raw.curve = raw.curve.clone();
    }
    if let Some((params, original)) = kept {
        warn_older_process_version_once(app, &mut raw);
        return open_raw_pixels(app, ctx, layer, surf, params, RawStart { raw, original: Some(original), auto_tone: false });
    }
    // The file's sidecar (`IMG_0001.xmp` beside it) fills the dialog, as Camera Raw's does; the
    // status bar names what it could not apply.
    let (params, auto_tone) = if let Some((loaded, report, file)) = raw.path.as_deref().and_then(|path| read_configured_sidecar(app, raw.document, path)) {
        raw.crop = report.crop;
        // A filmstrip raw keeps the marks its queueing read (`queue_open_dialog`): its tile shows
        // them, and Open compares the tile's with those, so a sidecar saved elsewhere since is kept.
        if !app.raw_shelf.iter().any(|h| h.raw.document == raw.document) {
            raw.marks = report.marks.clone();
            raw.read_marks = report.marks.clone();
        }
        raw.original_from_sidecar = true;
        raw.older_process_version = report.older_process_version.as_ref().map(|version| (file.clone(), version.clone()));
        app.ui.status = if report.ignored.is_empty() {
            crate::i18n::fmt(tl!("Settings from {name}"), &[("name", &file)])
        } else {
            crate::i18n::fmt(
                tl!("Settings from {name}; {count} not supported: {names}"),
                &[("name", &file), ("count", &report.ignored.len().to_string()), ("names", &report.ignored.join(", "))],
            )
        };
        app.ui.status_error = false;
        if let Some(version) = &report.older_process_version {
            let note = super::sidecar::older_process_version_note(version);
            app.ui.status = format!("{}; {note}", app.ui.status);
            warn_older_process_version_once(app, &mut raw);
        }
        (loaded, false)
    } else {
        raw.older_process_version = None;
        default_adjustments(app, raw.document, &raw.name)
    };
    open_raw_pixels(app, ctx, layer, surf, params, RawStart { raw, original: None, auto_tone })
}

/// Gives `raw` its preview curve and, when the open's decode is still kept, that decode for Open's re-develop. This
/// runs on the UI thread, so the file is decoded here only when the open kept neither. A raw that already has its curve,
/// or whose file is gone, is left as it is.
fn attach_decode(raw: &mut RawOpen) {
    if raw.curve.is_some() {
        return;
    }
    let file = match (&raw.bytes, &raw.path) {
        (Some(b), _) => Some(std::borrow::Cow::Borrowed(b.as_slice())),
        #[cfg(not(target_arch = "wasm32"))]
        (None, Some(p)) => std::fs::read(p).ok().map(std::borrow::Cow::Owned),
        _ => None,
    };
    if let Some(b) = file
        && let Ok(found) = photocraft_io::raw::preview_decode(&b)
    {
        match found.decoded {
            Some(decode) if decode.camera_matching() == raw.camera_matching => {
                raw.decoded = Some(decode);
                raw.curve = Some(std::sync::Arc::new(found.stage));
            }
            // A decode made for another camera matching request has another look and curve.
            Some(_) => {
                if let Ok(decode) = photocraft_io::raw::RawDecode::with_camera_matching(&b, raw.camera_matching) {
                    raw.curve = Some(std::sync::Arc::new(decode.raw_stage()));
                    raw.decoded = Some(std::sync::Arc::new(decode));
                }
            }
            None => raw.curve = Some(std::sync::Arc::new(found.stage)),
        }
    }
}

pub(super) fn document_index(app: &PhotocraftApp, id: photocraft_doc::DocId) -> Option<usize> {
    app.session.documents().iter().position(|st| st.doc.id == id)
}

// Called only after looking for per-photo settings. A valid sidecar bypasses the preset entirely.
fn default_adjustments(app: &mut PhotocraftApp, id: photocraft_doc::DocId, name: &str) -> (CameraRaw, bool) {
    let exif = document_index(app, id).and_then(|i| app.session.documents().get(i)).and_then(|st| st.doc.metadata.exif.as_deref().map(Vec::as_slice));
    if let Some(warning) = app.session.prefs().raw_defaults.opening_preset_warning(exif) {
        crate::notices::io_warnings(app, name, &[warning.into()]);
    }
    opening_adjustments(app, id)
}

pub(super) fn opening_adjustments(app: &PhotocraftApp, id: photocraft_doc::DocId) -> (CameraRaw, bool) {
    let exif = document_index(app, id).and_then(|i| app.session.documents().get(i)).and_then(|st| st.doc.metadata.exif.as_deref().map(Vec::as_slice));
    app.session.prefs().raw_defaults.opening_adjustments(exif)
}

/// The non-default settings of `p` as engine params.
pub(super) fn non_defaults(p: &CameraRaw) -> Value {
    let full = serde_json::to_value(p).unwrap_or(json!({}));
    let def = serde_json::to_value(CameraRaw::default()).unwrap_or(json!({}));
    let mut out = serde_json::Map::new();
    if let (Value::Object(f), Value::Object(d)) = (full, def) {
        for (k, v) in f {
            if d.get(&k) != Some(&v) {
                out.insert(k, v);
            }
        }
    }
    Value::Object(out)
}

/// The job id of an open-time re-develop (not an engine command: the shell starts it).
pub const REDEVELOP_JOB: &str = "cameraRaw.redevelop";

/// An open-time re-develop running in the background: what to finish with when it lands.
#[derive(Clone, Debug)]
pub struct Redevelop {
    pub job: photocraft_engine::jobs::JobId,
    params: CameraRaw,
    raw: RawOpen,
    /// The job is the final Camera Raw step (`filter.cameraRaw`), not the re-develop: when it
    /// lands the Camera Raw Defaults' conversions follow and the document is marked unmodified.
    pub(super) filter_step: bool,
    /// The Camera Raw Defaults the open started with, for the conversions after the filter step.
    defaults: photocraft_engine::prefs::RawDefaults,
    /// The dialog's Open started this, from these settings: if the re-develop fails, the raw goes
    /// back to the filmstrip to be tried again or cancelled.
    back_to_filmstrip: Option<CameraRaw>,
    /// The raw was the one the dialog showed at Open: once the re-develop lands, its settings are
    /// the ones Apply Previous Settings gives.
    remember: bool,
    /// Fire Open Document only after the last worker has released its edit lock.
    notify_open: bool,
    /// For the filter step: the open's import reported a warning beyond the routine notes, so the
    /// older-version status keeps its warning tone when the step lands, as it does without a step.
    has_import_warnings: bool,
    /// For the filter step: the import-warning status bar text captured before starting the
    /// background filter job clears `app.ui.status`, restored when the step lands.
    import_warning_status: Option<String>,
}

/// Open: re-develop for raw-stage settings, apply the rest, keep the document unmodified.
///
/// Re-developing reads and decodes the whole raw again, so in the desktop app (background jobs
/// on) it runs as a job like the open itself: the reply is `{"job", "pending": true}`, the
/// document is locked meanwhile, and [`on_redevelop_event`] finishes when it lands. Elsewhere
/// (tests, the web) it runs inline.
pub(super) fn commit_open_raw(app: &mut PhotocraftApp, params: &CameraRaw, raw: &RawOpen, loaded: Option<&CameraRaw>) -> Result<Value, String> {
    let index = document_index(app, raw.document).ok_or("the raw document was closed")?;
    write_sidecar(app, raw, params, loaded);
    // `open_all` can commit never-shown filmstrip raws whose crop was captured before Ignore
    // was selected. Recheck at commit so the preference covers those cached entries too.
    let crop = if app.session.prefs().raw_defaults.ignore_xmp_sidecars { None } else { raw.crop };
    let tuning = photocraft_io::raw::RawTuning {
        temperature: params.temperature,
        tint: params.tint,
        exposure: params.exposure,
        demosaic: raw.demosaic,
        shadows: params.shadows,
        highlights: params.highlights,
        clarity: params.clarity,
        texture: params.texture,
        dehaze: params.dehaze,
        // The sidecar's crop: re-developing crops the document, before the Camera Raw step, so
        // the post-crop vignette centres on the crop as in Camera Raw.
        crop,
        camera_matching: raw.camera_matching,
    };
    // The open itself: the default settings, developed with the method it was opened with.
    let as_opened = photocraft_io::raw::RawTuning { demosaic: raw.developed_with, camera_matching: raw.camera_matching, ..Default::default() };
    // Without the file the raw-stage settings stay RGB adjustments, like the filter's.
    let source = match (&raw.bytes, &raw.path) {
        (Some(b), _) => Some(photocraft_engine::jobs::OpenSource::Bytes(b.clone())),
        #[cfg(not(target_arch = "wasm32"))]
        (None, Some(p)) => Some(photocraft_engine::jobs::OpenSource::Path(p.clone())),
        _ => None,
    };
    let Some(source) = source.filter(|_| tuning != as_opened) else {
        let defaults = app.session.prefs().raw_defaults.clone();
        return finish_open_raw(app, index, params.clone(), None, raw, &defaults);
    };
    app.session.set_active(index);
    let (name, doc_id, decoded) = (raw.name.clone(), raw.document, raw.decoded.clone());
    let work = move |ctx: &photocraft_engine::jobs::JobCtx| -> photocraft_engine::Result<(photocraft_io::ImportResult, bool)> {
        ctx.progress(0.0, "Reading");
        let bytes = match source {
            photocraft_engine::jobs::OpenSource::Bytes(b) => b,
            #[cfg(not(target_arch = "wasm32"))]
            photocraft_engine::jobs::OpenSource::Path(p) => {
                std::sync::Arc::new(read_raw_file(&p).map_err(|e| photocraft_engine::EngineError::Other(format!("{p}: {e}")))?)
            }
            #[cfg(target_arch = "wasm32")]
            photocraft_engine::jobs::OpenSource::Path(p) => return Err(photocraft_engine::EngineError::Other(format!("{p}: cannot read files here"))),
        };
        ctx.check()?;
        ctx.progress(0.05, "Developing");
        match &decoded {
            Some(d) => photocraft_io::raw::import_raw_tuned_from(&name, &bytes, &tuning, d),
            None => photocraft_io::raw::import_raw_tuned(&name, &bytes, &tuning),
        }
        .map_err(|e| photocraft_engine::EngineError::Other(e.to_string()))
    };
    let apply = move |s: &mut photocraft_engine::CoreSession, (r, wb): (photocraft_io::ImportResult, bool)| replace_raw_document(s, doc_id, r, wb);
    let label = crate::i18n::fmt(tl!("Developing {name}"), &[("name", &raw.name)]);
    let started = if app.background_jobs {
        app.session.start_job(REDEVELOP_JOB, json!({"name": raw.name}), &label, true, work, apply).map_err(|e| e.to_string())?
    } else {
        let v = work(&photocraft_engine::jobs::JobCtx::new()).and_then(|t| apply(&mut app.session, t)).map_err(|e| e.to_string())?;
        photocraft_engine::jobs::Started::Done(v)
    };
    match started {
        photocraft_engine::jobs::Started::Done(v) => {
            let defaults = app.session.prefs().raw_defaults.clone();
            finish_redevelop(app, params, raw, &v, &defaults)
        }
        photocraft_engine::jobs::Started::Job(job) => {
            let defaults = app.session.prefs().raw_defaults.clone();
            app.raw_redevelop.push(Redevelop {
                job,
                params: params.clone(),
                raw: raw.clone(),
                filter_step: false,
                defaults,
                back_to_filmstrip: None,
                remember: false,
                notify_open: false,
                has_import_warnings: false,
                import_warning_status: None,
            });
            app.ui.status = label;
            app.ui.status_error = false;
            Ok(json!({"job": job.0, "pending": true}))
        }
    }
}

/// `reply` is [`commit_open_raw`]'s from the dialog's Open: if it started a background re-develop
/// and that fails, the raw comes back to the filmstrip, its settings having started from `original`.
/// Keeps `params`, the settings of the raw the dialog showed at Open, for Apply Previous Settings
/// once the open `reply` answered has succeeded: at once, or when its background re-develop lands.
pub(super) fn remember_on_success(app: &mut PhotocraftApp, params: &CameraRaw, reply: &Value) {
    let job = reply.get("job").and_then(Value::as_u64);
    match app.raw_redevelop.iter_mut().find(|r| Some(r.job.0) == job && !r.filter_step) {
        Some(pending) => pending.remember = true,
        None => craft::imaging::ui::raw_develop::RawDevelopWorkspace::remember_previous(app.ctx(), params),
    }
}

pub(super) fn return_on_failure(app: &mut PhotocraftApp, reply: &Value, original: &CameraRaw) {
    let job = reply.get("job").and_then(Value::as_u64);
    if let Some(pending) = app.raw_redevelop.iter_mut().find(|r| Some(r.job.0) == job && !r.filter_step) {
        pending.back_to_filmstrip = Some(original.clone());
    }
}

/// Swap the default-developed document `doc_id` for the re-developed one, at the same place
/// in the tabs and the opening order and with the same path. Returns `{document, docId, previous, warnings, wb}`:
/// `document` is the tab index at apply time, `docId` is the replacement's stable identity.
pub(super) fn replace_raw_document(
    s: &mut photocraft_engine::CoreSession,
    doc_id: photocraft_doc::DocId,
    mut r: photocraft_io::ImportResult,
    wb: bool,
) -> photocraft_engine::Result<Value> {
    let index =
        s.documents().iter().position(|st| st.doc.id == doc_id).ok_or_else(|| photocraft_engine::EngineError::Other("the raw document was closed".into()))?;
    let path = s.documents().get(index).and_then(|st| st.path.clone());
    // The resolution it opened with (Preferences › Raw Defaults), which re-developing keeps.
    if let Some(st) = s.documents().get(index) {
        r.document.resolution_dpi = st.doc.resolution_dpi;
    }
    let opening = s.document_opening_order().iter().position(|id| *id == doc_id);
    let old_instance = s.instance_of(doc_id);
    s.close(index);
    let (opened, _) = s.open_document(r.document, path);
    let replacement = s.documents().get(opened).ok_or(photocraft_engine::EngineError::NoDocument)?.doc.id;
    // An order of use taken before, by a re-develop job that visited the raw, gives the replacement the old one's place.
    if let Some(old) = old_instance {
        s.note_replaced(old, replacement);
    }
    // It stands in for the document it replaces, in the opening order as in the tabs.
    if let Some(opening) = opening {
        s.move_in_opening_order(replacement, opening);
    }
    let index = match s.execute("document.move", json!({"document": opened, "to": index})) {
        Ok(moved) => moved.get("document").and_then(Value::as_u64).map_or(opened, |i| i as usize),
        Err(_) => opened,
    };
    s.set_active(index);
    Ok(json!({"document": index, "docId": replacement.0, "previous": doc_id.0, "warnings": r.warnings, "wb": wb}))
}

/// After the re-develop: keep the old document's view (zoom, scroll) on the new one, report
/// the import's notes, then apply the remaining settings.
pub(super) fn finish_redevelop(
    app: &mut PhotocraftApp,
    params: &CameraRaw,
    raw: &RawOpen,
    v: &Value,
    defaults: &photocraft_engine::prefs::RawDefaults,
) -> Result<Value, String> {
    // A preceding completion (for example Save and Close) may have shifted the tab indices.
    // Validate identity before remapping views, filtering or marking any document unmodified.
    let replacement = v.get("docId").and_then(Value::as_u64).map(photocraft_doc::DocId).ok_or("the re-develop returned no document identity")?;
    let index = document_index(app, replacement).ok_or("the re-developed document was closed")?;
    for id in app.view_docs.iter_mut().filter(|id| **id == raw.document) {
        *id = replacement;
    }
    crate::jobs_ui::replaced_in_batch(app, raw.document, replacement);
    let warnings: Vec<String> =
        v.get("warnings").and_then(Value::as_array).map(|a| a.iter().filter_map(|w| w.as_str().map(str::to_string)).collect()).unwrap_or_default();
    crate::notices::io_warnings(app, &format!("Opened {}", raw.name), &without_develop_note(&warnings));
    let has_import_warnings = has_actionable_import_warnings(&warnings);
    let import_warning_status = has_import_warnings.then(|| app.ui.status.clone()).filter(|s| !s.is_empty());
    let mut rest = params.clone();
    rest.exposure = 0.0;
    rest.shadows = 0.0;
    rest.highlights = 0.0;
    rest.clarity = 0.0;
    rest.texture = 0.0;
    rest.dehaze = 0.0;
    if v.get("wb").and_then(Value::as_bool) == Some(true) {
        rest.temperature = 0.0;
        rest.tint = 0.0;
    }
    let mut developed = raw.clone();
    developed.document = replacement;
    let res = finish_open_raw(app, index, rest, Some(true), &developed, defaults)?;
    note_filter_step_import_warnings(app, &res, has_import_warnings, import_warning_status);
    Ok(res)
}

/// Records on the pending filter step in `result` (a [`finish_open_raw`] reply) that the open's
/// import had warnings (and its warning status bar text before starting the background filter job
/// cleared it), for the status when the step lands. Nothing happens without a pending step.
fn note_filter_step_import_warnings(app: &mut PhotocraftApp, result: &Value, has_import_warnings: bool, import_warning_status: Option<String>) {
    let filter = result.get("filter");
    if filter.and_then(|f| f.get("pending")).and_then(Value::as_bool) != Some(true) {
        return;
    }
    let Some(job) = filter.and_then(|f| f.get("job")).and_then(Value::as_u64) else { return };
    if let Some(step) = app.raw_redevelop.iter_mut().find(|r| r.filter_step && r.job.0 == job) {
        step.has_import_warnings = has_import_warnings;
        step.import_warning_status = import_warning_status;
    }
}

/// The other settings as one Camera Raw step on document `index`, then the Camera Raw Defaults'
/// conversions, then the document is marked unmodified (developing is part of opening). The
/// step runs like any filter (in the background in the desktop app); the conversions follow and
/// the document is marked unmodified when it lands. The step works on the developed ProPhoto
/// pixels the dialog previewed, and the conversion to the workflow space comes last, as in
/// Camera Raw.
fn finish_open_raw(
    app: &mut PhotocraftApp,
    index: usize,
    mut rest: CameraRaw,
    redeveloped: Option<bool>,
    raw: &RawOpen,
    d: &photocraft_engine::prefs::RawDefaults,
) -> Result<Value, String> {
    app.session.set_active(index);
    app.sync_views();
    let mut result = json!({"document": index, "redeveloped": redeveloped.unwrap_or(false)});
    let mut applied = output_sharpening(d, &mut rest);
    applied.extend(raw_conversions(d));
    if !applied.is_empty() {
        result["defaults"] = json!(applied);
    }
    if !rest.is_identity() {
        let layer = app.session.active().and_then(|st| st.active_layer).ok_or("no layer to develop")?;
        let mut p = non_defaults(&rest);
        p["layer"] = json!(layer.0);
        p[photocraft_engine::lens_cmds::OPEN_DEVELOP] = json!(true);
        let r = app.run("filter.cameraRaw", p)?;
        if r.get("pending").and_then(Value::as_bool) == Some(true)
            && let Some(job) = r.get("job").and_then(Value::as_u64)
        {
            let job = photocraft_engine::jobs::JobId(job);
            app.raw_redevelop.push(Redevelop {
                job,
                params: rest.clone(),
                raw: raw.clone(),
                filter_step: true,
                defaults: d.clone(),
                back_to_filmstrip: None,
                remember: false,
                notify_open: false,
                has_import_warnings: false,
                import_warning_status: None,
            });
            result["filter"] = r;
            mark_unmodified(app, index);
            return Ok(result);
        }
        result["filter"] = r;
    }
    // The Camera Raw step has landed: a failed conversion is reported, and the open still
    // completes (a second Open would apply the step twice).
    if let Err(e) = apply_raw_conversions(app, index, d) {
        crate::notices::error(app, format!("{}: {e}", raw.name));
    }
    mark_unmodified(app, index);
    Ok(result)
}

/// A raw that opened without the dialog (Camera Raw Defaults › Open in Camera Raw off): its
/// sidecar's settings develop it as the dialog's Open would, and the Camera Raw Defaults apply.
/// `warnings` are the import's; only a developed raw qualifies.
pub fn opened_without_dialog(
    app: &mut PhotocraftApp,
    index: usize,
    name: &str,
    path: Option<&str>,
    bytes: Option<&std::sync::Arc<Vec<u8>>>,
    warnings: &[String],
) {
    if !warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE)) {
        return;
    }
    let Some(document) = app.session.documents().get(index).map(|st| st.doc.id) else { return };
    let method = photocraft_io::raw::developed_demosaic(warnings).unwrap_or_else(|| app.session.prefs().raw_defaults.demosaic.method());
    let mut raw = RawOpen {
        document,
        name: name.to_string(),
        path: path.map(str::to_string),
        bytes: None,
        decoded: None,
        curve: None,
        developed_with: method,
        demosaic: method,
        camera_matching: photocraft_io::raw::developed_camera_matching(warnings),
        crop: None,
        initial_auto: None,
        marks: Default::default(),
        read_marks: Default::default(),
        trash: false,
        original_from_sidecar: false,
        older_process_version: None,
        older_process_version_warned: false,
    };
    let sidecar = path.and_then(|path| read_configured_sidecar(app, document, path)).map(|(loaded, report, file)| {
        raw.crop = report.crop;
        raw.read_marks = report.marks.clone();
        raw.marks = report.marks;
        raw.original_from_sidecar = true;
        if let Some(version) = &report.older_process_version {
            raw.older_process_version = Some((file.clone(), version.clone()));
            super::sidecar::post_batched_older_process_version_warning(app, &file, version);
            raw.older_process_version_warned = true;
        }
        loaded
    });
    let (mut params, auto_tone) = sidecar.as_ref().map_or_else(|| default_adjustments(app, document, name), |settings| (settings.clone(), false));
    // Preserve the existing no-dialog Auto behavior for pathless raws.
    raw.bytes = bytes.filter(|_| !auto_tone || path.is_some()).cloned();
    if auto_tone && let Some(px) = app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).and_then(|l| l.surface()).map(|s| sample_pixels(s, 512)) {
        photocraft_algo::camera_raw::auto_tone(&px, &mut params);
    }
    let has_import_warnings = has_actionable_import_warnings(warnings);
    let import_warning_status = has_import_warnings.then(|| app.ui.status.clone()).filter(|s| !s.is_empty());
    let notices_before = app.ui.notices.len();
    let r = if params.is_identity() && raw.crop.is_none() {
        let defaults = app.session.prefs().raw_defaults.clone();
        finish_open_raw(app, index, params, None, &raw, &defaults)
    } else {
        commit_open_raw(app, &params, &raw, (!auto_tone).then_some(&params))
    };
    match r {
        Ok(ref v) => {
            note_filter_step_import_warnings(app, v, has_import_warnings, import_warning_status);
            let pending = v.get("pending").and_then(Value::as_bool) == Some(true)
                || v.get("filter").and_then(|f| f.get("pending")).and_then(Value::as_bool) == Some(true);
            if !pending && raw.older_process_version.is_some() {
                apply_opened_older_version_status(app, &raw, has_import_warnings, None, notices_before);
            }
        }
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// Every k-th pixel of a surface's content, k chosen so the longer side has about `max_side`
/// samples: enough for a histogram (Auto tone) without reading a whole raw.
pub(super) fn sample_pixels(surf: &photocraft_raster::Surface, max_side: usize) -> Vec<[f32; 4]> {
    let area = surf.content_bounds();
    let (w, h) = (area.x1.saturating_sub(area.x0).max(0) as usize, area.y1.saturating_sub(area.y0).max(0) as usize);
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let k = w.max(h).div_ceil(max_side.max(1)).max(1);
    let mut out = Vec::with_capacity(w.div_ceil(k) * h.div_ceil(k));
    let mut row = vec![[0.0f32; 4]; w];
    for y in (0..h).step_by(k) {
        let yy = area.y0.saturating_add(y as i32);
        surf.read_rgba_into(Rect::new(area.x0, yy, area.x1, yy.saturating_add(1)), &mut row);
        out.extend(row.iter().step_by(k).copied());
    }
    out
}

fn mark_unmodified(app: &mut PhotocraftApp, index: usize) {
    let active = app.session.active_index();
    let used = app.session.use_order();
    app.session.set_active(index);
    if let Some(st) = app.session.active_mut() {
        st.saved_revision = st.revision;
    }
    if let Some(i) = active {
        app.session.set_active(i);
        app.session.restore_use_order(used);
    }
    app.sync_views();
}

/// A no-dialog open can start a sensor job followed by a filter job. Each completion
/// transfers the event to the next job, or fires it for the original document once unlocked.
pub(crate) fn document_ready(app: &mut PhotocraftApp, document: photocraft_doc::DocId) {
    if let Some(job) = app.raw_redevelop.iter_mut().find(|job| job.raw.document == document) {
        job.notify_open = true;
        return;
    }
    let Some(index) = document_index(app, document) else { return };
    let previous = app.session.active().map(|state| state.doc.id);
    app.session.set_active(index);
    crate::canvas::compare_split::end_before_scripts(app, "openDocument");
    photocraft_engine::automate_cmds::document_opened(&mut app.session);
    // A script that picked a preset hands it to the tool active now, not to a later command's.
    app.apply_picked_preset_captures();
    if let Some(id) = previous.filter(|id| *id != document)
        && let Some(index) = document_index(app, id)
    {
        app.session.set_active(index);
    }
}

/// A finished background re-develop ([`REDEVELOP_JOB`]) or open-time Camera Raw step. `true`
/// when the event was one of those (handled here).
pub fn on_redevelop_event(app: &mut PhotocraftApp, e: &photocraft_engine::jobs::JobEvent) -> bool {
    let Some(at) = app.raw_redevelop.iter().position(|r| r.job == e.id) else { return false };
    let pending = app.raw_redevelop.remove(at);
    let notify = pending.notify_open.then(|| match &e.outcome {
        photocraft_engine::jobs::JobOutcome::Done(v) if !pending.filter_step => {
            v.get("docId").and_then(Value::as_u64).map(photocraft_doc::DocId).unwrap_or(pending.raw.document)
        }
        _ => pending.raw.document,
    });
    if pending.filter_step {
        // The Camera Raw Defaults' conversions follow the Camera Raw step, whatever its outcome:
        // the document still opens in the workflow's colour space and depth.
        let notices_before = app.ui.notices.len();
        // Starting the background step emptied the status bar: anything in it now is another
        // command's message, which the older-version note must not replace or join.
        let status_untouched = app.ui.status.is_empty();
        if let Some(index) = e.document.and_then(|id| document_index(app, id)) {
            let active = app.session.active_index();
            let used = app.session.use_order();
            if let Err(err) = apply_raw_conversions(app, index, &pending.defaults) {
                crate::notices::error(app, format!("{}: {err}", pending.raw.name));
            }
            if let Some(i) = active {
                app.session.set_active(i);
                app.session.restore_use_order(used);
            }
            if matches!(e.outcome, photocraft_engine::jobs::JobOutcome::Done(_)) {
                mark_unmodified(app, index);
            }
            app.sync_views();
        }
        if let Some(document) = notify {
            document_ready(app, document);
        }
        if let photocraft_engine::jobs::JobOutcome::Done(ref result) = e.outcome
            && pending.raw.older_process_version.is_some()
        {
            // A conversion error's notice (after `notices_before`) keeps its error status.
            if status_untouched {
                apply_opened_older_version_status(app, &pending.raw, pending.has_import_warnings, pending.import_warning_status.as_deref(), notices_before);
            }
            app.tell_side_results(&e.command, result);
            return true;
        }
        // The usual filter reporting still applies.
        return false;
    }
    match &e.outcome {
        photocraft_engine::jobs::JobOutcome::Done(v) => {
            let notices_before = app.ui.notices.len();
            let imported: Vec<String> =
                v.get("warnings").and_then(Value::as_array).map_or_else(Vec::new, |a| a.iter().filter_map(|w| w.as_str().map(str::to_string)).collect());
            let has_import_warnings = has_actionable_import_warnings(&imported);
            match finish_redevelop(app, &pending.params, &pending.raw, v, &pending.defaults) {
                Ok(ref res) => {
                    if pending.remember {
                        craft::imaging::ui::raw_develop::RawDevelopWorkspace::remember_previous(app.ctx(), &pending.params);
                    }
                    let filter_pending = res.get("filter").and_then(|f| f.get("pending")).and_then(Value::as_bool) == Some(true);
                    if !filter_pending {
                        apply_opened_older_version_status(app, &pending.raw, has_import_warnings, None, notices_before);
                    }
                }
                Err(err) => crate::notices::error(app, format!("{}: {err}", e.label)),
            }
        }
        photocraft_engine::jobs::JobOutcome::Failed(err) => {
            // The document stays open, developed with the defaults; from the dialog, it goes back
            // to the filmstrip with its settings, which may have no sidecar to keep them.
            if let Some(original) = pending.back_to_filmstrip
                && document_index(app, pending.raw.document).is_some()
            {
                let mut held = super::filmstrip::HeldRaw::new(app, pending.raw);
                held.kept = Some((pending.params, original));
                app.raw_shelf.push(held);
            }
            app.sync_views();
            crate::notices::error(app, format!("{}: {err}", e.label));
        }
        photocraft_engine::jobs::JobOutcome::Cancelled => {
            app.ui.status = crate::i18n::fmt(tl!("Canceled {label}"), &[("label", &e.label)]);
            app.ui.status_error = false;
        }
    }
    if let Some(document) = notify {
        document_ready(app, document);
    }
    true
}

/// Cancel: closes the dialog; for the open-time dialog also the documents it was opening (every
/// raw in its filmstrip).
pub(super) fn cancel(app: &mut PhotocraftApp) {
    let Some(d) = app.raw.take() else { return };
    if let (Target::OpenRaw, Some(raw)) = (d.target, &d.raw_open) {
        let mut opening: Vec<_> = std::mem::take(&mut app.raw_shelf).into_iter().map(|h| h.raw.document).collect();
        opening.push(raw.document);
        for id in opening {
            if let Some(index) = document_index(app, id) {
                app.session.close(index);
            }
        }
        app.sync_views();
        app.ui.status = crate::i18n::fmt(tl!("Canceled opening {name}"), &[("name", &raw.name)]);
        app.ui.status_error = false;
    }
}

/// What limits the preview: the document selection (a new filter applies through it, as the
/// engine does), a smart object's filter mask, or nothing.
pub(super) enum Coverage {
    Selection,
    Mask(photocraft_doc::LayerMask),
    None,
}

pub fn open(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    let (layer, surf, target) = crate::distort_ui::dialog_source(app, photocraft_engine::lens_cmds::RAW)?;
    open_pixels(app, ctx, layer, surf.clone(), CameraRaw::default(), Coverage::Selection, Target::NewFilter(target))
}

/// Opens Camera Raw on smart filter `index` of smart layer `layer`, with its stored settings and
/// the pixels below it; OK updates that filter (`layer.smartFilter.setParams`), as double-clicking
/// a Camera Raw smart filter does in Photoshop.
pub fn open_smart_filter(app: &mut PhotocraftApp, ctx: &egui::Context, layer: LayerId, index: usize) -> Result<(), String> {
    use photocraft_engine::lens_cmds::{RAW, raw_params};
    // The Control Protocol opens it without the Layers panel: a locked layer refuses the edit on OK, so it stays closed.
    if let Some(why) = crate::smart_ui::locked_refusal(app, layer) {
        return Err(why);
    }
    let st = app.session.active().ok_or("no document")?;
    let Some(photocraft_doc::LayerContent::Smart(sm)) = st.doc.layer(layer).map(|l| &l.content) else {
        return Err("the layer is not a smart object".into());
    };
    let filter = sm.smart_filters.get(index).ok_or("no such smart filter")?;
    if filter.command != RAW {
        return Err("the smart filter is not a RAW Develop filter".into());
    }
    let params = raw_params(RAW, &filter.params).map_err(|e| e.to_string())?;
    let surf = photocraft_engine::smart_cmds::render_below_filter(&st.doc, sm, index)
        .map_err(|e| e.to_string())?
        .ok_or("the smart object's contents are unavailable (missing linked file?)")?;
    let coverage = sm.filter_mask.clone().filter(|m| m.enabled).map_or(Coverage::None, Coverage::Mask);
    open_pixels(app, ctx, layer, surf, params, coverage, Target::SmartFilter(index))
}

/// Largest RAW file re-read for a tuned develop: the RAW decoder's default allocation ceiling
/// (`photocraft_raw::Limits::default().max_alloc`, 2 GiB), which the decode's buffers exceed for any file this large.
#[cfg(not(target_arch = "wasm32"))]
const MAX_RAW_REREAD_BYTES: u64 = 2 << 30;

/// The bytes of the regular file at `path`, at most [`MAX_RAW_REREAD_BYTES`]: the opened handle
/// must be a regular file, so a pathname swapped for a never-ending device is refused, and reading
/// stops one byte past the cap.
#[cfg(not(target_arch = "wasm32"))]
fn read_raw_file(path: &str) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind, Read};
    let file = std::fs::File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(Error::new(ErrorKind::InvalidInput, "not a regular file"));
    }
    if metadata.len() > MAX_RAW_REREAD_BYTES {
        return Err(Error::new(ErrorKind::InvalidData, "file is too large"));
    }
    let expected = usize::try_from(metadata.len()).map_err(|_| Error::new(ErrorKind::InvalidData, "file is too large"))?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(expected).map_err(|_| Error::new(ErrorKind::OutOfMemory, "cannot reserve RAW read buffer"))?;
    file.take(MAX_RAW_REREAD_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RAW_REREAD_BYTES {
        return Err(Error::new(ErrorKind::InvalidData, "file is too large"));
    }
    Ok(bytes)
}

/// [`read_raw_file`], only while the file at `path` is still `file`. It is checked before the path is opened, so a pipe
/// put there since is never opened, and again after the read.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_unchanged_raw_file(path: &str, file: &photocraft_io::FileIdentity) -> Option<Vec<u8>> {
    let unchanged = || photocraft_io::FileIdentity::of_path(std::path::Path::new(path)).is_ok_and(|now| now == *file);
    if !unchanged() {
        return None;
    }
    let bytes = read_raw_file(path).ok()?;
    unchanged().then_some(bytes)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod read_tests {
    use super::*;

    #[test]
    fn an_oversized_raw_file_is_refused_from_its_length_without_reading_it() {
        let path = std::env::temp_dir().join(format!("pc-raw-reread-{}", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        // Sparse: one byte past the cap, never stored or read.
        file.set_len(MAX_RAW_REREAD_BYTES + 1).unwrap();
        let e = read_raw_file(path.to_str().unwrap()).unwrap_err();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_small_raw_file_reads_back() {
        let path = std::env::temp_dir().join(format!("pc-raw-reread-small-{}", std::process::id()));
        std::fs::write(&path, [5u8; 6]).unwrap();
        let bytes = read_raw_file(path.to_str().unwrap());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(bytes.unwrap(), vec![5u8; 6]);
    }
}
