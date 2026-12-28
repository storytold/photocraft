use super::convert::{RawStart, apply_raw_conversions, open_pixels, open_raw_pixels, output_sharpening, raw_conversions};
use super::sidecar::{left_unsettled, may_develop, seen_sidecar, sidecar_snapshot, write_sidecar};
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
    /// The file, when it was opened from bytes (no path to read it again from).
    pub bytes: Option<std::sync::Arc<Vec<u8>>>,
    /// The demosaic method the open developed it with.
    pub developed_with: photocraft_io::raw::Demosaic,
    /// The method chosen in the dialog: Open re-develops when it differs from `developed_with`.
    pub demosaic: photocraft_io::raw::Demosaic,
    /// The open's decode of the file, for Open's re-develop (the sensor data is 2 bytes per pixel):
    /// freed with the last copy of this, when the dialog closes or shows another raw. Without it
    /// the re-develop decodes the file again, in its job.
    pub decoded: Option<std::sync::Arc<photocraft_io::raw::RawDecode>>,
    /// The camera tone curve the dialog's preview develops with. The filmstrip keeps it, so a raw
    /// shown again is not read again.
    pub(super) curve: Option<std::sync::Arc<Vec<[f32; 2]>>>,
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
    /// What this dialog last wrote to the sidecar, for a raw that stayed in it: later changes are
    /// measured from that, so that going back to an earlier value is written too.
    pub(super) sidecar_saved: Option<std::sync::Arc<CameraRaw>>,
    /// The sidecar as it was when the photo opened, with what this dialog wrote since; `None` when
    /// there was none. A change of the user's never goes over one made to the file meanwhile.
    pub(super) sidecar_seen: Option<std::sync::Arc<Vec<u8>>>,
    /// Why the sidecar could not be looked up or read when the photo joined; such a photo is not opened.
    pub(super) sidecar_unread: Option<String>,
    /// A sidecar write of this dialog that could not be verified: nothing is measured from it until the file is
    /// found to hold it.
    pub(super) unconfirmed: Option<std::sync::Arc<super::sidecar::Unconfirmed>>,
    /// The raw file as it was when its open read it: a different one at its path is not moved to the trash, and nothing
    /// is written beside it. `None` when it is not known which file was read.
    pub(super) file: Option<super::sidecar::FileMark>,
    /// What that file held: a change of its change time alone is not another photograph while it holds the same.
    pub(super) content: Option<photocraft_io::ContentDigest>,
    /// Marked for deletion in the dialog: Done moves the file to the system's trash.
    pub trash: bool,
    /// Whether the starting settings came from an automatically loaded sidecar.
    pub(super) original_from_sidecar: bool,
}

/// Should an interactive open of `name` show the open-time Camera Raw dialog? `warnings` are
/// the import's: only a raw developed from its sensor data qualifies (not a preview fallback).
pub fn wants_open_dialog(app: &PhotocraftApp, warnings: &[String]) -> bool {
    app.session.prefs().raw_defaults.open_in_camera_raw && warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE))
}

/// `warnings` without the "developed with default settings" note: the open-time dialog shows
/// how the raw is developed.
pub fn without_develop_note(warnings: &[String]) -> Vec<String> {
    warnings.iter().filter(|w| !w.contains(photocraft_io::raw::DEVELOPED_NOTE)).cloned().collect()
}

/// Queues the open-time dialog for the document whose import completed, independent of the
/// active tab: the dialog shows on the next frame, or adds it to its filmstrip when it is already
/// open. A delayed completion for a closed document must not review another photograph.
/// `warnings` are the import's: its note says which demosaic method the open developed with.
pub fn queue_open_dialog(
    app: &mut PhotocraftApp,
    document: photocraft_doc::DocId,
    name: &str,
    path: Option<&str>,
    bytes: Option<&std::sync::Arc<Vec<u8>>>,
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
    let (loaded, seen, unread) = path.map(|path| sidecar_snapshot(app, path)).unwrap_or_default();
    let report = loaded.map(|(_, report)| report).unwrap_or_default();
    let (file, content) = app.session.take_opened_file(document).map(|opened| (opened.identity, opened.content)).unzip();
    let raw = RawOpen {
        document,
        name: name.to_string(),
        path: path.map(str::to_string),
        bytes: bytes.cloned(),
        developed_with: method,
        demosaic: method,
        decoded: None,
        curve: None,
        crop: report.crop,
        read_marks: report.marks.clone(),
        sidecar_saved: None,
        sidecar_seen: seen,
        sidecar_unread: unread,
        marks: report.marks,
        unconfirmed: None,
        file,
        content,
        trash: false,
        initial_auto: None,
        original_from_sidecar: false,
    };
    super::filmstrip::tell_of_mark(app, document, name, path, raw.file.as_ref());
    super::resident::joined(app, document);
    // The raws that joined before, beyond the few the dialog keeps developed, let their pixels go. This one keeps
    // its own until the next joins or the dialog shows: what its open still does (a script event) finds them.
    super::resident::trim(app);
    let held = super::filmstrip::HeldRaw::new(app, raw);
    app.raw_shelf.push(held);
    Ok(())
}

#[cfg(test)]
impl Redevelop {
    /// A develop of `raw` that does not land.
    pub(super) fn standing(job: photocraft_engine::jobs::JobId, raw: RawOpen) -> Self {
        Self {
            job,
            params: CameraRaw::default(),
            raw,
            filter_step: false,
            defaults: Default::default(),
            back_to_filmstrip: None,
            remember: false,
            of_open: true,
        }
    }
}

/// Opens the open-time dialog on a queued raw's (only) layer.
#[cfg(test)]
pub(super) fn open_raw(app: &mut PhotocraftApp, ctx: &egui::Context, raw: RawOpen) -> Result<(), String> {
    open_raw_with(app, ctx, raw, None)
}

/// [`open_raw`], or with `kept` settings and the settings they started from (a filmstrip raw
/// shown again).
pub(super) fn open_raw_with(app: &mut PhotocraftApp, ctx: &egui::Context, raw: RawOpen, kept: Option<(CameraRaw, CameraRaw)>) -> Result<(), String> {
    start_raw(app, ctx, raw, kept)?;
    // The dialog is back after a Done that could not keep everything: that outlasts the name of a sidecar.
    if let Some(status) = app.raw_done_status.take() {
        app.ui.status = status;
        app.ui.status_error = true;
    }
    Ok(())
}

fn start_raw(app: &mut PhotocraftApp, ctx: &egui::Context, mut raw: RawOpen, kept: Option<(CameraRaw, CameraRaw)>) -> Result<(), String> {
    // A filmstrip entry may have captured its crop before the user changed this preference.
    // Recheck at display time so an ignored sidecar cannot affect the eventual open.
    if app.session.prefs().raw_defaults.ignore_xmp_sidecars {
        raw.crop = None;
        raw.marks = Default::default();
        raw.read_marks = Default::default();
    }
    let kept = kept.map(|kept| super::filmstrip::resume_settings(app, &mut raw, kept)).transpose()?;
    let index = document_index(app, raw.document).ok_or("the raw document was closed")?;
    app.session.set_active(index);
    attach_decode(&mut raw);
    // A filmstrip raw whose develop was let go is developed again, as its open developed it.
    super::resident::restore(app, &mut raw)?;
    // Only once the file was accepted: another photograph's curve must not stay with this one.
    if let Some(held) = app.raw_shelf.iter_mut().find(|h| h.raw.document == raw.document) {
        held.raw.curve = raw.curve.clone();
    }
    let (layer, surf, _) = crate::distort_ui::active_pixels(app)?;
    if let Some((params, original)) = kept {
        return open_raw_pixels(app, ctx, layer, surf, params, RawStart { raw, original: Some(original), auto_tone: false });
    }
    // The file's sidecar (`IMG_0001.xmp` beside it) fills the dialog, as Camera Raw's does; the
    // status bar names what it could not apply.
    let mut params = CameraRaw::default();
    // A raw with a tile was read when it joined the dialog. What is shown and what later changes are compared with
    // both come from that one read, so a change made elsewhere since is never taken for the user's, or written over.
    let tiled = app.raw_shelf.iter().any(|held| held.raw.document == raw.document);
    if !tiled && let Some(path) = raw.path.as_deref() {
        (_, raw.sidecar_seen, raw.sidecar_unread) = sidecar_snapshot(app, path);
    }
    if let Some((loaded, report, file)) = seen_sidecar(app, &raw) {
        params = loaded;
        raw.crop = report.crop;
        // A filmstrip raw keeps the marks its queueing read (`queue_open_dialog`): its tile shows
        // them, and Open compares the tile's with those, so a sidecar saved elsewhere since is kept.
        if !tiled {
            raw.marks = report.marks.clone();
            raw.read_marks = report.marks.clone();
        }
        raw.original_from_sidecar = true;
        app.ui.status = if report.ignored.is_empty() {
            crate::i18n::fmt(tl!("Settings from {name}"), &[("name", &file)])
        } else {
            crate::i18n::fmt(
                tl!("Settings from {name}; {count} not supported: {names}"),
                &[("name", &file), ("count", &report.ignored.len().to_string()), ("names", &report.ignored.join(", "))],
            )
        };
        app.ui.status_error = false;
    }
    // Camera Raw Defaults › Apply auto tone: a file without its own settings opens with Auto.
    let auto_tone = !raw.original_from_sidecar && app.session.prefs().raw_defaults.apply_auto_tone;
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
        raw.decoded = found.decoded;
        raw.curve = Some(std::sync::Arc::new(found.tone_curve));
    }
}

pub(super) fn document_index(app: &PhotocraftApp, id: photocraft_doc::DocId) -> Option<usize> {
    app.session.documents().iter().position(|st| st.doc.id == id)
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
    pub(super) raw: RawOpen,
    /// The job is the final Camera Raw step (`filter.cameraRaw`), not the re-develop: when it
    /// lands the Camera Raw Defaults' conversions follow and the document is marked unmodified.
    filter_step: bool,
    /// The Camera Raw Defaults the open started with, for the conversions after the filter step.
    defaults: photocraft_engine::prefs::RawDefaults,
    /// The dialog's Open started this, from these settings: if the re-develop fails, the raw goes
    /// back to the filmstrip to be tried again or cancelled.
    back_to_filmstrip: Option<CameraRaw>,
    /// The raw was the one the dialog showed at Open: once the re-develop lands, its settings are
    /// the ones Apply Previous Settings gives.
    remember: bool,
    /// The dialog's Open started this: its failure is that Open's. Any other develop (a filter, or an
    /// open without the dialog) only makes the Open wait.
    pub(super) of_open: bool,
}

/// The sliders a raw open applies while developing, before the tone curve (as Camera Raw does).
pub(super) fn raw_stage(p: &CameraRaw) -> photocraft_io::raw::Tone {
    photocraft_io::raw::Tone { shadows: p.shadows, highlights: p.highlights, clarity: p.clarity, texture: p.texture, dehaze: p.dehaze }
}

/// Open: re-develop for raw-stage settings, apply the rest, keep the document unmodified. The
/// caller has dealt with the sidecar.
///
/// Re-developing reads and decodes the whole raw again, so in the desktop app (background jobs
/// on) it runs as a job like the open itself: the reply is `{"job", "pending": true}`, the
/// document is locked meanwhile, and [`on_redevelop_event`] finishes when it lands. Elsewhere
/// (tests, the web) it runs inline.
pub(super) fn commit_open_raw(app: &mut PhotocraftApp, params: &CameraRaw, raw: &RawOpen) -> Result<Value, String> {
    let index = document_index(app, raw.document).ok_or("the raw document was closed")?;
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
    };
    // The open itself: the default settings, developed with the method it was opened with.
    let as_opened = photocraft_io::raw::RawTuning { demosaic: raw.developed_with, ..Default::default() };
    // Without the file the raw-stage settings stay RGB adjustments, like the filter's.
    let source = match (&raw.bytes, &raw.path) {
        (Some(b), _) => Some(photocraft_engine::jobs::OpenSource::Bytes(b.clone())),
        #[cfg(not(target_arch = "wasm32"))]
        (None, Some(p)) => Some(photocraft_engine::jobs::OpenSource::Path(p.clone())),
        _ => None,
    };
    // A filmstrip raw whose develop was let go has no pixels to apply the settings to: it is developed from its file.
    let released = super::resident::released(app, raw.document);
    if released && source.is_none() {
        return Err("the raw file is not available to develop".into());
    }
    // Its thumbnail and settings are the opened photograph's: another file at its path is not developed with them.
    super::resident::same_file_beside(app, raw)?;
    super::resident::as_released(app, raw)?;
    // The develop reads it from a handle that is still that file, wherever it runs.
    #[cfg(not(target_arch = "wasm32"))]
    let joined = released.then(|| (raw.file.clone(), raw.content));
    let Some(source) = source.filter(|_| tuning != as_opened || released) else {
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
                let read = match &joined {
                    Some((joined, content)) => super::resident::read_joined(&name, &p, joined.as_ref(), *content),
                    None => read_raw_file(&p).map_err(|e| format!("{p}: {e}")),
                };
                std::sync::Arc::new(read.map_err(photocraft_engine::EngineError::Other)?)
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
                of_open: false,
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
    finish_open_raw(app, index, rest, Some(true), raw, defaults)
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
                of_open: false,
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
        // The document is not what was asked for: its original is not to be moved.
        result["conversionFailed"] = json!(true);
    }
    mark_unmodified(app, index);
    Ok(result)
}

/// Whether an open's `reply` says that one of the Camera Raw Defaults' conversions failed after its develop.
pub(super) fn conversion_failed(reply: &Value) -> bool {
    reply.get("conversionFailed").and_then(Value::as_bool) == Some(true)
}

/// A raw that opened without the dialog (Camera Raw Defaults › Open in Camera Raw off): its
/// sidecar's settings develop it as the dialog's Open would, and the Camera Raw Defaults apply.
/// `warnings` are the import's; only a developed raw qualifies. A sidecar with an unresolved write, or one that can't
/// be read, is not applied: the raw stays at the default settings, uncropped, and a notice says so.
pub fn opened_without_dialog(app: &mut PhotocraftApp, index: usize, name: &str, path: Option<&str>, warnings: &[String]) {
    if !warnings.iter().any(|w| w.contains(photocraft_io::raw::DEVELOPED_NOTE)) {
        return;
    }
    let Some(document) = app.session.documents().get(index).map(|st| st.doc.id) else { return };
    let (file, content) = app.session.take_opened_file(document).map(|opened| (opened.identity, opened.content)).unzip();
    super::filmstrip::tell_of_mark(app, document, name, path, file.as_ref());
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
        crop: None,
        initial_auto: None,
        marks: Default::default(),
        read_marks: Default::default(),
        sidecar_saved: None,
        sidecar_seen: None,
        sidecar_unread: None,
        unconfirmed: None,
        file,
        content,
        trash: false,
        original_from_sidecar: false,
    };
    let mut params = CameraRaw::default();
    let (loaded, seen, unread) = path.map(|path| sidecar_snapshot(app, path)).unwrap_or_default();
    raw.sidecar_seen = seen;
    raw.sidecar_unread = unread;
    // There is no dialog to keep: the raw still opens, but with nothing from a sidecar that may not be a whole version.
    let usable = may_develop(app, &raw).is_ok() && !left_unsettled(app, &raw);
    if !usable {
        let message = crate::i18n::fmt(tl!("Opened {name} with default settings; its sidecar was not applied"), &[("name", name)]);
        crate::notices::error(app, message);
    }
    let sidecar = loaded.filter(|_| usable).map(|(loaded, report)| {
        raw.crop = report.crop;
        raw.read_marks = report.marks.clone();
        raw.marks = report.marks;
        raw.original_from_sidecar = true;
        loaded
    });
    if let Some(loaded) = &sidecar {
        params = loaded.clone();
    } else if usable
        && app.session.prefs().raw_defaults.apply_auto_tone
        && let Some(px) = app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).and_then(|l| l.surface()).map(|s| sample_pixels(s, 512))
    {
        photocraft_algo::camera_raw::auto_tone(&px, &mut params);
    }
    let r = if params.is_identity() && raw.crop.is_none() {
        let defaults = app.session.prefs().raw_defaults.clone();
        finish_open_raw(app, index, params, None, &raw, &defaults)
    } else {
        // A failed write is in a notice too. Unusable sidecars never get here: their settings stay the defaults.
        let _ = write_sidecar(app, &raw, &params, sidecar.as_ref());
        commit_open_raw(app, &params, &raw)
    };
    if let Err(e) = r {
        app.ui.status = e;
        app.ui.status_error = true;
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

/// A finished background re-develop ([`REDEVELOP_JOB`]) or open-time Camera Raw step. `true`
/// when the event was one of those (handled here).
pub fn on_redevelop_event(app: &mut PhotocraftApp, e: &photocraft_engine::jobs::JobEvent) -> bool {
    let Some(at) = app.raw_redevelop.iter().position(|r| r.job == e.id) else { return false };
    let pending = app.raw_redevelop.remove(at);
    if pending.filter_step {
        let mut failed = !matches!(e.outcome, photocraft_engine::jobs::JobOutcome::Done(_));
        // The Camera Raw Defaults' conversions follow the Camera Raw step, whatever its outcome:
        // the document still opens in the workflow's colour space and depth.
        if let Some(index) = e.document.and_then(|id| document_index(app, id)) {
            let active = app.session.active_index();
            let used = app.session.use_order();
            if let Err(err) = apply_raw_conversions(app, index, &pending.defaults) {
                crate::notices::error(app, format!("{}: {err}", pending.raw.name));
                failed = true;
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
        if pending.of_open && failed {
            super::filmstrip::drop_incomplete(app, pending.raw.document);
        }
        super::filmstrip::settle_open(app, pending.of_open && failed);
        // The usual filter reporting still applies.
        return false;
    }
    let document = pending.raw.document;
    let of_open = pending.of_open;
    let running = app.raw_redevelop.len();
    let failed = match &e.outcome {
        photocraft_engine::jobs::JobOutcome::Done(v) => match finish_redevelop(app, &pending.params, &pending.raw, v, &pending.defaults) {
            Ok(reply) => {
                if pending.remember {
                    craft::imaging::ui::raw_develop::RawDevelopWorkspace::remember_previous(app.ctx(), &pending.params);
                }
                app.ui.status = crate::i18n::fmt(tl!("Opened {name}"), &[("name", &pending.raw.name)]);
                app.ui.status_error = false;
                conversion_failed(&reply)
            }
            Err(err) => {
                crate::notices::error(app, format!("{}: {err}", e.label));
                true
            }
        },
        outcome => {
            // The document stays open, developed with the defaults; from the dialog, it goes back
            // to the filmstrip with its settings and mark, which may have no sidecar to keep them.
            if let Some(original) = pending.back_to_filmstrip
                && document_index(app, pending.raw.document).is_some()
            {
                let mut held = super::filmstrip::HeldRaw::new(app, pending.raw);
                held.kept = Some((pending.params, original));
                app.raw_shelf.push(held);
                // Back in the filmstrip it carries its own mark.
                app.raw_after_open.marked.retain(|m| m.document != document);
            }
            app.sync_views();
            if let photocraft_engine::jobs::JobOutcome::Failed(err) = outcome {
                crate::notices::error(app, format!("{}: {err}", e.label));
            } else {
                app.ui.status = crate::i18n::fmt(tl!("Canceled {label}"), &[("label", &e.label)]);
                app.ui.status_error = false;
            }
            true
        }
    };
    // The Camera Raw step that follows a re-develop belongs to the same open.
    for next in app.raw_redevelop.iter_mut().skip(running) {
        next.of_open = of_open;
    }
    // One back in the filmstrip carries its own mark by now.
    if of_open && failed {
        super::filmstrip::drop_incomplete(app, document);
    }
    super::filmstrip::settle_open(app, of_open && failed);
    true
}

/// Cancel: closes the dialog; for the open-time dialog also the documents it was opening (every
/// raw in its filmstrip). A raw that joined after it opened keeps waiting, and gets the next dialog.
pub(super) fn cancel(app: &mut PhotocraftApp) {
    let shown = super::filmstrip::dialog_raws(app);
    super::filmstrip::forget_marks(app, &shown);
    let Some(d) = app.raw.take() else { return };
    if let (Target::OpenRaw, Some(raw)) = (d.target, &d.raw_open) {
        app.raw_shelf.retain(|h| !shown.contains(&h.raw.document));
        for id in shown {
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
/// must be a regular file, so a pathname swapped for a pipe or a never-ending device is refused without
/// waiting for it, and reading stops one byte past the cap.
#[cfg(not(target_arch = "wasm32"))]
fn read_raw_file(path: &str) -> std::io::Result<Vec<u8>> {
    read_raw_handle(&photocraft_format::read::open_regular_file(std::path::Path::new(path))?.0)
}

/// [`read_raw_file`] of an opened file.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_raw_handle(mut file: &std::fs::File) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind, Read};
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
    Read::by_ref(&mut file).take(MAX_RAW_REREAD_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_RAW_REREAD_BYTES {
        return Err(Error::new(ErrorKind::InvalidData, "file is too large"));
    }
    Ok(bytes)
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

    /// A pipe has no writer: opening it as a file would wait for one, and the window with it.
    #[cfg(unix)]
    #[test]
    fn a_pipe_in_the_place_of_a_photo_is_refused_without_waiting() {
        let path = std::env::temp_dir().join(format!("pc-raw-reread-pipe-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert!(std::process::Command::new("mkfifo").arg(&path).status().unwrap().success());
        let (done, answer) = std::sync::mpsc::channel();
        let pipe = path.to_string_lossy().into_owned();
        std::thread::spawn(move || done.send(read_raw_file(&pipe).is_err()));
        assert_eq!(answer.recv_timeout(std::time::Duration::from_secs(60)), Ok(true));
        std::fs::remove_file(&path).unwrap();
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
