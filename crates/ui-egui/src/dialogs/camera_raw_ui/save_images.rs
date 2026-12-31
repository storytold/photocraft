//! RAW Develop's Save Images, the app's side: the workspace reports which raws to save and how
//! (`RawDevelopEvent::SaveImages`); this module hands each raw's file, settings and demosaic to the
//! engine's writer (`photocraft_engine::file_cmds::save_raw_images`, the same one `file.rawSaveImages`
//! runs without the GUI) as a background job, shows its progress in the workspace, stops it on
//! Stop Saving and reports the end: how many images were written and which failed, each failure in
//! a notice. The workspace stays open and usable meanwhile.

use craft::imaging::save_images::{NameInput, SaveFormat, SaveImagesOptions};
use craft::imaging::ui::raw_develop::SaveProgress;
use craft::ui::runtime::env::Label;
use photocraft_engine::file_cmds::{RAW_SAVE_IMAGES, RawSaveInput, raw_save_formats, raw_save_problem, save_raw_images};
use photocraft_engine::jobs::{JobCtx, JobEvent, JobId, JobOutcome, Started};

use super::filmstrip::{resume_settings, tile_sidecar_start};
use super::open::document_index;
use super::sidecar::read_configured_sidecar;
use super::{PhotocraftApp, RawOpen, Value, from_framework, hosted, hosted_mut, json, workspace_demosaic};

/// A Save Images job that is running.
pub(crate) struct RawSave {
    job: JobId,
    /// The raws it saves.
    count: usize,
}

/// The formats Save Images offers: those the engine writes in this build.
pub(super) fn formats() -> Vec<SaveFormat> {
    raw_save_formats()
}

/// What the file names read from `raw`: its file name, the name of its folder and its capture date.
fn name_input(app: &PhotocraftApp, raw: &RawOpen) -> NameInput {
    let mut input = NameInput::new(raw.name.clone());
    if let Some(path) = raw.path.as_deref() {
        let parent = std::path::Path::new(path).parent().and_then(|dir| dir.file_name()).map(|name| name.to_string_lossy().into_owned());
        input.folder = parent.unwrap_or_default();
    }
    let exif = document_index(app, raw.document).and_then(|i| app.session.documents().get(i)).and_then(|st| st.doc.metadata.exif.clone());
    if let Some(taken) = exif.and_then(|exif| photocraft_algo::exif::read(&exif).date_taken) {
        // EXIF writes `YYYY:MM:DD HH:MM:SS`; the names read ISO 8601.
        let (date, time) = taken.split_once(' ').unwrap_or((taken.as_str(), ""));
        let date = date.replacen(':', "-", 2);
        input.date = if time.is_empty() { date } else { format!("{date}T{time}") };
    }
    input
}

/// The raws of the filmstrip in its order (the raws held, then `raw` when it is not among them), or `raw` alone.
fn raws_in_order(app: &PhotocraftApp, raw: &RawOpen) -> Vec<RawOpen> {
    let mut raws: Vec<RawOpen> = app.raw_shelf.iter().map(|held| held.raw.clone()).collect();
    if !raws.iter().any(|held| held.document == raw.document) {
        raws.push(raw.clone());
    }
    raws
}

/// What the file names read from each raw of the filmstrip, in its order: the workspace's `save_inputs`.
pub(super) fn name_inputs(app: &PhotocraftApp, raw: &RawOpen) -> Vec<NameInput> {
    raws_in_order(app, raw).iter().map(|held| name_input(app, held)).collect()
}

/// Asks whoever judges automation requests whether this one may write files, as a Save is judged
/// (`discard_ui::authorize_save`): a control client's request must not write a file its policy keeps
/// it from. A request with no judge is refused.
fn authorize(app: &PhotocraftApp) -> Result<(), String> {
    if !(app.automation_input || app.session.authorize.is_some()) {
        return Ok(());
    }
    let params = json!({});
    let gate = app.session.authorize.or(app.services.automation_authorize);
    if let Some(gate) = gate {
        gate(RAW_SAVE_IMAGES, &params).map_err(|e| e.to_string())?;
    }
    match app.services.automation_command.as_ref() {
        Some(judge) => judge(RAW_SAVE_IMAGES, &params).map_err(|error| error.to_string()),
        None if gate.is_some() => Ok(()),
        None => Err(format!("automation command `{RAW_SAVE_IMAGES}` is refused: no automation policy is available to judge it")),
    }
}

/// The raws `raws` (filmstrip places) to save: each with its file, the settings the workspace holds for it and its
/// demosaic.
#[cfg(test)]
pub(super) fn inputs(app: &PhotocraftApp, raws: &[usize]) -> Vec<RawSaveInput> {
    inputs_with_notices(app, raws).0
}

fn inputs_with_notices(app: &PhotocraftApp, raws: &[usize]) -> (Vec<RawSaveInput>, Vec<(photocraft_doc::DocId, String)>) {
    let (Some(session_raw), Some(hosted)) = (app.raw.as_ref().and_then(|s| s.raw_open.clone()), hosted(app)) else {
        return (Vec::new(), Vec::new());
    };
    let workspace = hosted.workspace();
    let order = raws_in_order(app, &session_raw);
    let mut notices = Vec::new();
    let out = raws
        .iter()
        .filter_map(|index| {
            let held = order.get(*index)?;
            let shown = held.document == session_raw.document;
            // The shown raw as the session has it: its crop is the one Open applies, which a sidecar read when it was
            // first shown may have set after the shelf copy was made.
            let mut raw = if shown { session_raw.clone() } else { held.clone() };
            // The shown raw and a raw shown before (its settings kept) have their crop resolved already.
            let shelf_held = app.raw_shelf.iter().find(|held| held.raw.document == raw.document);
            let retained = shown || shelf_held.is_some_and(|held| held.kept.is_some());
            let notice_reported = shelf_held.is_some_and(|held| held.notice_reported);
            let kept = shelf_held.and_then(|held| held.kept.clone());
            let mut unsupported_notice = if shown { None } else { shelf_held.and_then(|held| held.pending_notice.clone()) };
            let (settings, original) = match (workspace.item_settings(*index).cloned(), kept) {
                (Some(settings), Some((_, original))) => (settings, original),
                (Some(settings), None) => {
                    // Under Ignore a new read finds no sidecar: a never-shown raw starts from the sidecar settings its
                    // tile was loaded with, as an edit synced onto it does.
                    let original = if shown {
                        app.raw.as_ref().map(|s| s.original.clone())
                    } else if let Some(came) = tile_sidecar_start(app, *index) {
                        raw.original_from_sidecar = true;
                        Some(came)
                    } else {
                        let (_, orig, notice) = super::filmstrip::first_settings_with_notice(app, &mut raw);
                        unsupported_notice = notice;
                        orig
                    };
                    let original = original.unwrap_or_else(|| settings.clone());
                    (settings, original)
                }
                (None, Some(kept)) => kept,
                (None, None) => {
                    let (settings, original, notice) = super::filmstrip::first_settings_with_notice(app, &mut raw);
                    unsupported_notice = notice;
                    let original = original.unwrap_or_else(|| settings.clone());
                    (settings, original)
                }
            };
            // Under Ignore XMP Sidecars the sidecar's edits move onto the defaults, as Open moves them.
            let settings = resume_settings(app, &mut raw, (settings.clone(), original)).map_or(settings, |(resumed, _)| resumed);
            let demosaic = if shown {
                workspace_demosaic(hosted).unwrap_or(raw.demosaic)
            } else {
                workspace.filmstrip().get(*index).and_then(|tile| tile.demosaic).map_or(raw.demosaic, from_framework)
            };
            // The sidecar's crop as Open applies it: none with Ignore XMP Sidecars on. A raw whose settings the dialog
            // already holds keeps the crop it was read with, as Open does; one never read yet is read now, with its
            // crop, as `first_settings` reads it for Open.
            let crop = if app.session.prefs().raw_defaults.ignore_xmp_sidecars {
                None
            } else if retained {
                raw.crop
            } else {
                let fallback = if raw.crop.is_none() || unsupported_notice.is_none() {
                    read_configured_sidecar(app, raw.document, raw.path.as_deref(), &raw.name)
                } else {
                    None
                };
                if let Some((_, report, file)) = fallback {
                    if unsupported_notice.is_none() {
                        unsupported_notice = super::sidecar::unsupported_settings_notice(&file, &report.ignored);
                    }
                    raw.crop.or(report.crop)
                } else {
                    raw.crop
                }
            };
            if !shown
                && !notice_reported
                && !app.session.prefs().raw_defaults.ignore_xmp_sidecars
                && let Some(notice) = unsupported_notice
            {
                notices.push((raw.document, notice));
            }
            let mut input = RawSaveInput::new(raw.name.clone(), raw.path.clone(), settings, demosaic).crop(crop);
            input.camera_matching = raw.camera_matching;
            if let Some(bytes) = raw.bytes.clone() {
                input = input.bytes(bytes);
            }
            Some(input)
        })
        .collect();
    (out, notices)
}

/// Starts saving raws `raws` with `options`: in the background where the app has workers, else at once. A refusal
/// (an automation policy, an option PhotoCraft can't honour) ends the save in the workspace and is the error.
pub(super) fn start(app: &mut PhotocraftApp, raws: &[usize], options: SaveImagesOptions) -> Result<Value, String> {
    let checked = authorize(app).and_then(|()| raw_save_problem(&options).map_or(Ok(()), Err));
    if let Err(error) = checked {
        end(app, Label::from(crate::i18n::fmt(tl!("Save Images failed: {error}"), &[("error", &error)])));
        return Err(error);
    }
    if app.raw_save.is_some() {
        return Err(tl!("A Save Images is still running").to_string());
    }
    let (inputs, unsupported_notices) = inputs_with_notices(app, raws);
    for (doc_id, notice) in unsupported_notices {
        if let Some(held) = app.raw_shelf.iter_mut().find(|h| h.raw.document == doc_id) {
            held.pending_notice = None;
            held.notice_reported = true;
        }
        crate::notices::post(app, notice, Vec::new(), craft::theme::variant::Tone::Warn, None);
    }
    let count = inputs.len();
    let prefs = app.session.prefs().clone();
    if !app.background_jobs {
        let report = save_raw_images(&prefs, &inputs, &options, &JobCtx::new());
        finish(app, count, Ok(report.clone()));
        return Ok(report);
    }
    let label = crate::i18n::fmt(tl!("Saving {count} images"), &[("count", &count.to_string())]);
    let work = move |ctx: &JobCtx| Ok(save_raw_images(&prefs, &inputs, &options, ctx));
    match app.session.start_job(RAW_SAVE_IMAGES, json!({}), &label, false, work, |_, report| Ok(report)).map_err(|e| e.to_string())? {
        Started::Job(job) => {
            app.raw_save = Some(RawSave { job, count });
            Ok(json!({"job": job.0, "pending": true}))
        }
        Started::Done(report) => {
            finish(app, count, Ok(report.clone()));
            Ok(report)
        }
    }
}

/// Shows how far the running save has got in the workspace.
pub(super) fn sync_progress(app: &mut PhotocraftApp) {
    let Some(save) = app.raw_save.as_ref() else { return };
    let Some(info) = app.session.job(save.job) else { return };
    let done = ((info.progress.clamp(0.0, 1.0) * save.count as f32).floor() as usize).min(save.count);
    let progress = SaveProgress::new(done, save.count);
    if let Some(hosted) = hosted_mut(app) {
        hosted.workspace_mut().set_save_progress(Some(progress));
    }
}

/// Stop Saving: the job ends after the file it is writing.
pub(super) fn stop(app: &mut PhotocraftApp) {
    if let Some(job) = app.raw_save.as_ref().map(|save| save.job) {
        crate::jobs_ui::cancel(app, job);
    }
}

/// The end of a Save Images job: reports it. `false` for any other job.
pub fn on_save_event(app: &mut PhotocraftApp, e: &JobEvent) -> bool {
    if app.raw_save.as_ref().is_none_or(|save| save.job != e.id) {
        return false;
    }
    let Some(save) = app.raw_save.take() else { return false };
    let outcome = match &e.outcome {
        JobOutcome::Done(report) => Ok(report.clone()),
        JobOutcome::Failed(error) => Err(Some(error.clone())),
        JobOutcome::Cancelled => Err(None),
    };
    finish(app, save.count, outcome);
    true
}

/// Reports a save of `count` raws: `Ok` with the writer's report, `Err(Some)` when it failed, `Err(None)` when it was
/// stopped. Each file that failed gets a notice; the summary shows in the workspace and is announced.
fn finish(app: &mut PhotocraftApp, count: usize, outcome: Result<Value, Option<String>>) {
    let message = match outcome {
        Ok(report) => {
            let written = report.get("files").and_then(Value::as_array).map_or(0, Vec::len);
            let failures: Vec<String> = report
                .get("errors")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|failure| {
                    let file = failure.get("file").and_then(Value::as_str).unwrap_or_default();
                    let error = failure.get("error").and_then(Value::as_str).unwrap_or_default();
                    format!("{file}: {error}")
                })
                .collect();
            for failure in &failures {
                crate::notices::error(app, failure.clone());
            }
            // A file written with a note (Limit File Size not met, completion not confirmed) is saved, and says so.
            let notes: Vec<String> = report
                .get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|note| {
                    let file = note.get("file").and_then(Value::as_str).map(crate::file_open::display_name).unwrap_or_default();
                    let warning = note.get("warning").and_then(Value::as_str).unwrap_or_default();
                    format!("{file}: {warning}")
                })
                .collect();
            if !notes.is_empty() {
                crate::notices::post(app, tl!("Saved with notes").to_string(), notes, craft::theme::variant::Tone::Warn, None);
            }
            let (written_text, count_text) = (written.to_string(), count.to_string());
            if report.get("stopped").and_then(Value::as_bool) == Some(true) {
                crate::i18n::fmt(tl!("Save Images stopped. Images saved: {written} of {count}"), &[("written", &written_text), ("count", &count_text)])
            } else if failures.is_empty() {
                crate::i18n::fmt(tl!("Images saved: {written}"), &[("written", &written_text)])
            } else {
                let failed = failures.len().to_string();
                crate::i18n::fmt(
                    tl!("Images saved: {written} of {count}. Could not be saved: {failed}"),
                    &[("written", &written_text), ("count", &count_text), ("failed", &failed)],
                )
            }
        }
        Err(Some(error)) => {
            crate::notices::error(app, error.clone());
            crate::i18n::fmt(tl!("Save Images failed: {error}"), &[("error", &error)])
        }
        Err(None) => tl!("Save Images stopped; the images saved before are kept").to_string(),
    };
    end(app, Label::from(message));
}

/// Ends the save in the workspace with `message`, or in the status line once the workspace has closed.
fn end(app: &mut PhotocraftApp, message: Label) {
    let ctx = app.ctx().clone();
    app.ui.status = message.as_str().to_owned();
    app.ui.status_error = false;
    if let Some(hosted) = hosted_mut(app) {
        hosted.workspace_mut().save_ended(&ctx, message);
    }
}
