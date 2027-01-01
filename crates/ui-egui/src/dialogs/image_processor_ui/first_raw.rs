//! A run-owned RAW picker; its temporary document never becomes a source document.
use super::*;
use craft::imaging::ui::raw_develop::{RawDevelopResult, RawFinish};
use photocraft_doc::DocId;
use serde_json::json;
use std::sync::{Arc, Weak};

#[derive(Clone)]
struct Pending {
    params: Arc<Value>,
    document: DocId,
    previous: Option<DocId>,
    path: String,
    gate: Option<crate::AutomationAuthorizeFn>,
    implicit_sidecars: bool,
    workspace: Option<Weak<super::super::camera_raw_ui::PcRawSource>>,
}
fn key() -> egui::Id {
    egui::Id::unique("pc-image-processor-first-raw")
}
fn pending(app: &PhotocraftApp) -> Option<Pending> {
    app.ctx().data(|data| data.get_temp(key()))
}
/// A second run must not export the first run's unconfirmed temporary preview.
pub(crate) fn has_pending(app: &PhotocraftApp) -> bool {
    pending(app).is_some_and(|held| app.session.owns_image_processor_raw_preview(held.document))
}

/// Only this captured automation run's preview document skips adjacent sidecar reads. Another document of the
/// same file, such as the user's own open of it, still reads and keeps its sidecar. Keep the real source
/// path for titles, sensor access and explicitly requested operations; never change global RAW defaults.
pub(crate) fn skips_implicit_sidecar(app: &PhotocraftApp, document: DocId) -> bool {
    pending(app).is_some_and(|held| app.session.owns_image_processor_raw_preview(held.document) && !held.implicit_sidecars && held.document == document)
}

fn take(app: &PhotocraftApp) -> Option<Pending> {
    app.ctx().data_mut(|data| {
        let held = data.get_temp::<Pending>(key());
        data.remove::<Pending>(key());
        held
    })
}

/// Opens the first RAW's preview when `reply` asks for settings. The pending call and the preview's open are
/// a handshake, not steps of a recording: `journal_from` is the journal's length before the call, and both
/// leave the journal again, so only the final run with `rawSettings` can be recorded and played back.
pub(crate) fn start(app: &mut PhotocraftApp, params: Value, reply: Value, journal_from: usize) -> Result<Value, String> {
    let requested = reply.pointer("/rawSettingsRequired/path").is_some();
    let result = open_preview(app, params, reply);
    if requested {
        app.session.journal.truncate(journal_from);
    }
    result
}

fn open_preview(app: &mut PhotocraftApp, params: Value, reply: Value) -> Result<Value, String> {
    let Some(path) = reply.pointer("/rawSettingsRequired/path").and_then(Value::as_str) else { return Ok(reply) };
    if let Some(held) = pending(app)
        && !app.session.owns_image_processor_raw_preview(held.document)
    {
        let _ = take(app);
        cleanup(app, &held);
    }
    if pending(app).is_some() || app.raw.is_some() || !app.raw_shelf.is_empty() {
        return Err(tl!("Finish the current RAW dialog before starting Image Processor.").into());
    }
    let previous = app.session.active().map(|state| state.doc.id);
    let before: Vec<_> = app.session.documents().iter().map(|state| state.doc.id).collect();
    // Use Batch's registered explicit-file opener, inside the initiating authorization scope.
    // With no format override it detects the source normally and returns the admitted document.
    // Unlike the shell's File > Open route, it cannot queue an unrelated background open or picker.
    // Defer stored DNG and preset adjustments so the preview stays on the default-developed image
    // and RAW Develop resolves its settings once.
    let opened = app.session.with_deferred_raw_opening(|session| session.execute("file.openAs", json!({"path":path}))).map_err(|error| error.to_string())?;
    let document = opened
        .get("document")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| app.session.documents().get(index))
        .map(|state| state.doc.id)
        .ok_or_else(|| String::from(tl!("The first RAW preview is missing.")))?;
    if before.contains(&document) {
        return Err(tl!("The first RAW preview could not be opened separately.").into());
    }
    let mut held = Pending {
        params: Arc::new(params),
        document,
        previous,
        path: path.into(),
        gate: app.session.authorize.or(if app.automation_input { app.services.automation_authorize } else { None }),
        implicit_sidecars: !app.automation_input && app.session.authorize.is_none(),
        workspace: None,
    };
    app.session.hold_image_processor_raw_preview(document);
    // The policy must exist before queue_open_dialog and filmstrip initialization inspect XMP.
    app.ctx().data_mut(|data| data.insert_temp(key(), held.clone()));
    let warnings: Vec<_> = opened.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    let name = crate::file_open::display_name(path);
    let opened = if warnings.iter().any(|warning| warning.contains(photocraft_io::raw::DEVELOPED_NOTE)) {
        super::super::camera_raw_ui::open_processor_raw(app, document, &name, path, &warnings)
    } else {
        Err(tl!("The first image could not be fully developed as RAW.").into())
    };
    if let Err(error) = opened {
        let _ = take(app);
        cleanup(app, &held);
        return Err(error);
    }
    held.workspace = app.raw.as_ref().map(|raw| Arc::downgrade(&raw.source));
    app.ctx().data_mut(|data| data.insert_temp(key(), held));
    Ok(json!({"pending":true,"rawSettingsRequired":{"path":path}}))
}

/// The source allocation identifies this actual RAW workspace, unlike a persisted DocId or
/// the shared dialog kind id. A weak handle does not retain its preview surfaces after closing.
fn owns_workspace(app: &PhotocraftApp, held: &Pending) -> bool {
    held.workspace.as_ref().is_some_and(|source| app.raw.as_ref().is_some_and(|raw| source.ptr_eq(&Arc::downgrade(&raw.source))))
}

fn cleanup(app: &mut PhotocraftApp, held: &Pending) {
    let owned = app.session.release_image_processor_raw_preview(held.document);
    let owned_active = owned && app.session.active().is_some_and(|state| state.doc.id == held.document);
    let workspace = owns_workspace(app, held);
    if workspace {
        let ctx = app.ctx().clone();
        super::super::camera_raw_ui::dismiss(app, &ctx);
    }
    // queue_open_dialog may have admitted the preview before workspace construction failed.
    if owned || workspace {
        app.raw_shelf.retain(|raw| raw.raw.document != held.document);
    }
    if owned && let Some(index) = app.session.documents().iter().position(|state| state.doc.id == held.document) {
        app.session.close(index);
    }
    if let Some(index) = held.previous.filter(|_| owned_active).and_then(|id| app.session.documents().iter().position(|state| state.doc.id == id)) {
        app.session.set_active(index);
    }
    app.sync_views();
}

pub(crate) fn cancel(app: &mut PhotocraftApp) {
    if let Some(held) = take(app) {
        cleanup(app, &held);
        app.ui.status = tl!("Image Processor was canceled before processing any files.").into();
        app.ui.status_error = false;
    }
}

/// Open and Done confirm the settings for this run only. Neither writes a sidecar.
pub(crate) fn finish(app: &mut PhotocraftApp, result: &RawDevelopResult) -> Option<Result<Value, String>> {
    let held = pending(app)?;
    if !owns_workspace(app, &held) {
        let _ = take(app);
        cleanup(app, &held);
        return None;
    }
    let _ = take(app);
    if !app.session.owns_image_processor_raw_preview(held.document) {
        cleanup(app, &held);
        let error = tl!("The first RAW preview was closed; Image Processor did not run.");
        crate::notices::error(app, error.into());
        return Some(Ok(json!({"failed":true,"error":error})));
    }
    let mut defaults = app.session.prefs().raw_defaults.clone();
    if let Some(method) = result.demosaic {
        use craft::imaging::raw::Demosaic;
        use photocraft_engine::prefs::RawDemosaic;
        defaults.demosaic = match method {
            Demosaic::Mhc => RawDemosaic::Mhc,
            Demosaic::Bilinear => RawDemosaic::Bilinear,
            _ => RawDemosaic::Ahd,
        };
    }
    let mut params = held.params.as_ref().clone();
    let Some(fields) = params.as_object_mut() else {
        cleanup(app, &held);
        return Some(Ok(json!({"failed":true,"error":tl!("The captured Image Processor parameters are missing.")})));
    };
    let crop = app
        .raw
        .as_ref()
        .and_then(|raw| raw.raw_open.as_ref())
        .and_then(|raw| raw.crop)
        .map(|crop| json!({"top":crop.top,"left":crop.left,"bottom":crop.bottom,"right":crop.right}));
    fields.insert("rawSettings".into(), json!({"firstPath":held.path,"settings":result.settings,"defaults":defaults,"crop":crop}));
    cleanup(app, &held);
    if !matches!(result.finish, RawFinish::Open | RawFinish::Done) {
        app.ui.status_error = false;
        app.ui.status = tl!("Image Processor was canceled before processing any files.").into();
        return Some(Ok(json!({"cancelled":true})));
    }
    // A person confirming the preview does not authorize the automation client's action steps.
    let previous = app.session.authorize;
    app.session.authorize = previous.or(held.gate);
    let outcome = app.run(COMMAND, params);
    app.session.authorize = previous;
    Some(match outcome {
        Ok(reply) => {
            super::super::filter_dialog::report_file_errors(app, COMMAND, &reply);
            Ok(reply)
        }
        Err(error) => {
            crate::notices::error(app, error.clone());
            Ok(json!({"failed":true,"error":error}))
        }
    })
}

/// Successful files may still disclose a profile fallback. Keep the structured notices in the
/// reply for headless callers and surface them once at the normal app command boundary.
pub(crate) fn report_notices(app: &mut PhotocraftApp, reply: &Value) {
    let lines: Vec<String> = reply
        .get("notices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|notice| {
            let file = notice.get("file").and_then(Value::as_str).unwrap_or_default();
            notice.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(move |warning| format!("{file}: {warning}"))
        })
        .collect();
    crate::notices::io_warnings(app, tl!("Image Processor"), &lines);
}
