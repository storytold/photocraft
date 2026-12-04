use std::sync::{Arc, Mutex, PoisonError};

use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_engine::prefs::SavedPrefsExt;
use photocraft_engine::preset_store::PresetStoreExt;

use super::{JobEvent, JobOutcome, PhotocraftApp, Started, Value, json, prefs};

/// View › Rulers follows `unitsAndRulers.showRulers` when the preference changes (at launch, from
/// `prefs.set` or a reset), so documents open with the rulers as last set.
pub(super) fn sync_rulers(app: &mut PhotocraftApp) {
    let want = app.session.prefs().units_and_rulers.show_rulers;
    if app.prefs_rt.show_rulers != Some(want) {
        app.ui.extras.rulers = want;
        app.prefs_rt.show_rulers = Some(want);
    }
}

/// View › Rulers was toggled: remember it for the next launch (Photoshop keeps the last state).
pub(crate) fn remember_rulers(app: &mut PhotocraftApp, on: bool) {
    if app.session.prefs().units_and_rulers.show_rulers != on {
        app.session.prefs.edit(|p| p.units_and_rulers.show_rulers = on);
    }
    app.prefs_rt.show_rulers = Some(on);
}

// ------------------------------------------------------------------ lifecycle

/// Load saved preferences once, when the app is created: the settings store opened with the
/// services (its `config.toml`, or the older `preferences.json` it imported) and its load report.
/// Recovery starts during frame upkeep.
pub fn load(app: &mut PhotocraftApp) {
    if app.prefs_rt.loaded {
        return;
    }
    app.prefs_rt.loaded = true;
    let reset = adopt_stored(app);
    #[cfg(target_arch = "wasm32")]
    {
        app.prefs_rt.saved_colors = Some(app.session.prefs().tool_colors.0.clone());
    }
    // Applies Memory Usage and the scratch disks even when the stored preferences were reset.
    app.session.apply_prefs();
    crate::dock::restore(app);
    crate::color_panel_ui::restore(app);
    crate::brush_picker::restore(app);
    crate::last_brush::restore(app);
    sync_rulers(app);
    crate::tool_memory::restore(app);
    crate::view_cmds::restore(app);
    app.sync_recent();
    // The store holds what was loaded; only a change from here on is handed to it.
    app.prefs_rt.saved_rev = app.session.prefs.rev();
    if !reset.is_empty() {
        repair_invalid(app, &reset);
    }
}

/// Takes the store's values into the session and reports what its load found: a damaged file
/// moved aside on the status line; the values reset to defaults, from either source, come back.
#[cfg(not(target_arch = "wasm32"))]
fn adopt_stored(app: &mut PhotocraftApp) -> Vec<craft::settings::SectionError> {
    let Some((store, report)) = app.services.settings.as_ref() else { return Vec::new() };
    let saved = store.get().clone();
    let mut reset = report.section_errors.clone();
    let moved = report.broken_moved_to.clone();
    reset.extend(app.session.set_saved_prefs(saved).iter().map(prefs::reset_value));
    if let Some(moved) = moved {
        let template = "Preferences were reset: {error}";
        let error = format!("the settings file was damaged and was kept as {}", moved.display());
        app.ui.status = crate::i18n::fmt(tl!(template), &[("error", &error)]);
    }
    reset
}

/// The web build reads `Services::load_prefs` (browser storage) until it opens its own settings
/// store (FW-264).
#[cfg(target_arch = "wasm32")]
fn adopt_stored(app: &mut PhotocraftApp) -> Vec<craft::settings::SectionError> {
    let Some(text) = app.services.load_prefs.as_mut().and_then(|f| f()) else { return Vec::new() };
    match app.session.load_prefs_json(&text) {
        Ok(found) => found.iter().map(prefs::reset_value).collect(),
        Err(e) => {
            let template = "Preferences were reset: {error}";
            app.ui.status = crate::i18n::fmt(tl!(template), &[("error", &e)]);
            Vec::new()
        }
    }
}

/// Some saved values couldn't be read and took their defaults (#6611): say which, and mark the
/// preferences changed so the next save writes the defaults over them and the next launch reads
/// a clean file.
fn repair_invalid(app: &mut PhotocraftApp, reset: &[craft::settings::SectionError]) {
    app.session.prefs.edit(|_| ());
    let paths = reset.iter().map(|e| e.section.as_str()).collect::<Vec<_>>().join(", ");
    let (title, line) = (
        "Some preferences were reset",
        "The preferences file held values PhotoCraft can't read for {paths}. Those settings are back to their defaults; the rest of your preferences loaded.",
    );
    // Notices keep their English source and are translated when drawn.
    let id = crate::notices::post(app, title, vec![line.into()], craft::theme::variant::Tone::Neutral, None);
    if let Some(notice) = app.ui.notices.iter_mut().find(|n| n.id == id) {
        notice.args.push(("paths".into(), paths));
    }
}

/// Discover recovery entries after construction, then decode one at a time without blocking
/// the window. Only the completed job's apply step touches the session.
pub(super) fn recovery(app: &mut PhotocraftApp) {
    if !app.prefs_rt.recovery_started {
        app.prefs_rt.recovery_started = true;
        if app.session.prefs().file_handling.recover_on_launch
            && let Some(recover) = app.services.recover.as_mut()
        {
            app.prefs_rt.recovery_queue.extend(recover());
        }
    }
    start_next_recovery(app);
}

pub(super) struct RecoveryAdmission {
    key: String,
    snapshot: Arc<Mutex<Option<crate::SnapshotRecoveryOffer>>>,
    #[cfg(windows)]
    binding: std::sync::mpsc::Receiver<RecoveryBinding>,
}

#[cfg(windows)]
struct RecoveryBinding {
    path: Option<String>,
    claim: Option<crate::update_file_ownership::UpdateDocumentClaim>,
    digest: Option<String>,
    detached: Option<String>,
}

#[cfg(windows)]
impl RecoveryBinding {
    fn verify(
        path: Option<String>,
        owner: Option<&crate::update_file_ownership::UpdateFileOwnership>,
        proof: Option<&photocraft_format::autosave::UpdateRecoveryFile>,
    ) -> Self {
        let Some((owner, original)) = owner.zip(path.as_deref()) else {
            return Self { path, claim: None, digest: None, detached: None };
        };
        match owner.claim_recovery_document(original, proof) {
            Ok((claim, digest)) => Self { path, claim: Some(claim), digest, detached: None },
            Err(error) => Self { path: None, claim: None, digest: None, detached: Some(error.to_string()) },
        }
    }
}

#[cfg(windows)]
pub(crate) fn enqueue_editing_session(app: &mut PhotocraftApp, entry: crate::Recoverable) {
    app.prefs_rt.recovery_queue.push_back(entry);
    start_next_recovery(app);
    app.ctx().request_repaint();
}

fn start_next_recovery(app: &mut PhotocraftApp) {
    while app.prefs_rt.recovery_pending.is_none() {
        if app.prefs_rt.recovery_snapshot.is_some() {
            if app.framework.dialogs.is_empty() && !app.automation_input && !app.programmatic_playback {
                prompt_recovery_snapshot(app);
            }
            return;
        }
        let Some(r) = app.prefs_rt.recovery_queue.pop_front() else { return };
        let label = format!("Recovering {}", r.name);
        let path = r.path;
        #[cfg(windows)]
        let owner = app.update_file_ownership.clone();
        #[cfg(windows)]
        let (sender, binding) = std::sync::mpsc::sync_channel(1);
        let snapshot = Arc::new(Mutex::new(None));
        let store_snapshot = Arc::clone(&snapshot);
        let admission = RecoveryAdmission {
            key: r.key,
            snapshot,
            #[cfg(windows)]
            binding,
        };
        let started = app.session.start_job(
            "file.recover",
            json!({}),
            &label,
            false,
            move |ctx| {
                ctx.check()?;
                ctx.progress(0.0, "Loading recovery data");
                let doc = (r.load)().map_err(photocraft_engine::EngineError::Other)?;
                ctx.check()?;
                #[cfg(windows)]
                let doc = {
                    let binding = match &doc {
                        crate::RecoveredDocument::Snapshot(_) => Some(RecoveryBinding::verify(path, owner.as_ref(), r.update_file.as_ref())),
                        crate::RecoveredDocument::Editing(_) | crate::RecoveredDocument::SnapshotOffer(_) => None,
                    };
                    (doc, binding)
                };
                ctx.check()?;
                Ok(doc)
            },
            move |s, doc| {
                #[cfg(windows)]
                let (doc, binding) = doc;
                let active = s.active().map(|st| st.doc.id);
                let first = s.documents().is_empty();
                #[cfg(windows)]
                let (path, opened_file) = match binding {
                    Some(mut binding) => {
                        let path = binding.path.take();
                        let opened_file = binding.claim.as_ref().map(|claim| photocraft_engine::jobs::OpenedFile {
                            path: claim.path().to_owned(),
                            identity: claim.identity(),
                            content_digest: binding.digest.take(),
                        });
                        sender.send(binding).map_err(|_| photocraft_engine::EngineError::Other("The recovery result is no longer active".into()))?;
                        (path, opened_file)
                    }
                    None => (None, None),
                };
                let native_snapshot = match doc {
                    crate::RecoveredDocument::Snapshot(doc) => {
                        s.add_document(*doc, path);
                        let state = s.active_mut().ok_or(photocraft_engine::EngineError::NoDocument)?;
                        #[cfg(windows)]
                        {
                            state.opened_file = opened_file;
                        }
                        state.saved_revision = 0;
                        true
                    }
                    crate::RecoveredDocument::Editing(document) => {
                        document.recover(s)?;
                        false
                    }
                    crate::RecoveredDocument::SnapshotOffer(offer) => {
                        *store_snapshot.lock().unwrap_or_else(PoisonError::into_inner) = Some(offer);
                        return Ok(json!({"snapshotOffer": true}));
                    }
                };
                let st = s.active().ok_or(photocraft_engine::EngineError::NoDocument)?;
                let (id, revision) = (st.doc.id, st.revision);
                if let Some(index) = active.and_then(|id| s.documents().iter().position(|st| st.doc.id == id)) {
                    s.set_active(index);
                }
                Ok(json!({"documentId": id.0, "revision": revision, "firstDocument": first, "nativeSnapshot": native_snapshot}))
            },
        );
        match started {
            Ok(Started::Job(job)) => app.prefs_rt.recovery_pending = Some((job, admission)),
            Ok(Started::Done(v)) => finish_recovery(app, admission, &v),
            Err(e) => crate::notices::error(app, format!("{label}: {e}")),
        }
    }
}

fn finish_recovery(app: &mut PhotocraftApp, admission: RecoveryAdmission, v: &Value) {
    if v.get("snapshotOffer").and_then(Value::as_bool) == Some(true) {
        app.prefs_rt.recovery_snapshot = admission.snapshot.lock().unwrap_or_else(PoisonError::into_inner).take();
        return;
    }
    let recovered = v
        .get("documentId")
        .and_then(Value::as_u64)
        .zip(v.get("revision").and_then(Value::as_u64))
        .and_then(|(id, revision)| app.session.documents().iter().find(|st| st.doc.id.0 == id).map(|st| (st, revision)));
    let Some((state, revision)) = recovered else {
        crate::notices::error(app, "The recovered document is no longer open".into());
        return;
    };
    let (id, name) = (state.doc.id, state.doc.name.clone());
    #[cfg(windows)]
    if state.path.is_none() && app.update_file_ownership.as_ref().is_some_and(crate::update_file_ownership::UpdateFileOwnership::is_recovering_receiver) {
        app.recovered_update_copies.insert(id);
    }
    #[cfg(windows)]
    let detached = if let Ok(binding) = admission.binding.try_recv() {
        if let Some(claim) = binding.claim
            && state.path.as_deref() == Some(claim.path())
        {
            app.remember_published_update_file(Some(claim));
        }
        binding.detached
    } else {
        None
    };
    // Track the admitted snapshot's revision, even if another job has already edited it.
    app.autosave.mark_autosaved(id.0, revision);
    if v.get("nativeSnapshot").and_then(Value::as_bool) == Some(true)
        && let Some(adopt) = app.services.adopt_autosave.as_mut()
    {
        adopt(id.0, &admission.key);
    }
    if v.get("firstDocument").and_then(Value::as_bool) == Some(true) {
        app.ui.chrome.home = None;
    }
    app.sync_views();
    let template = "Recovered {name}";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("name", &name)]);
    app.ui.status_error = false;
    #[cfg(windows)]
    if let Some(reason) = detached {
        crate::notices::post(
            app,
            "Recovered as an unsaved copy",
            vec![crate::i18n::fmt(tl!("{name} was recovered without its original save location. Choose a location with Save As."), &[("name", &name)]), reason],
            craft::theme::variant::Tone::Neutral,
            None,
        );
    }
}

struct RecoverySnapshotPrompt;

pub(crate) fn recovery_snapshot_prompt(app: &PhotocraftApp) -> Option<DialogId> {
    crate::dialogs::alerts::prompt_tagged::<RecoverySnapshotPrompt>(app)
}

fn prompt_recovery_snapshot(app: &mut PhotocraftApp) {
    let Some(offer) = &app.prefs_rt.recovery_snapshot else { return };
    let message = crate::i18n::fmt(
        tl!("PhotoCraft could read the snapshot for {name}. Undo and redo history are unavailable. You can open the snapshot as a separate unsaved copy."),
        &[("name", offer.copy.name())],
    );
    let prompt = StandardPrompt::custom(message)
        .title(tl!("Recover an Unsaved Copy"))
        .details(tl!("Recovery details"), offer.reason.clone())
        .button(PromptChoice::Proceed, tl!("Open Copy"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .default_choice(PromptChoice::Cancel)
        .tag(RecoverySnapshotPrompt);
    let _ = crate::dialogs::alerts::open_prompt(app, prompt);
}

pub(crate) fn answer_recovery_snapshot(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if answer.take_tag::<RecoverySnapshotPrompt>().is_none() {
        return false;
    }
    if app.automation_input || app.programmatic_playback || app.session.authorize.is_some() {
        ctx.request_repaint();
        return true;
    }
    if let Some(offer) = app.prefs_rt.recovery_snapshot.take()
        && answer.choice == PromptChoice::Proceed
    {
        match offer.copy.open_as_copy(&mut app.session) {
            Ok(_) => {
                app.ui.chrome.home = None;
                app.sync_views();
                app.ui.status = tl!("Recovered as an unsaved copy").into();
                app.ui.status_error = false;
            }
            Err(error) => crate::notices::error(app, error.to_string()),
        }
    }
    ctx.request_repaint();
    true
}

/// Recovery uses the existing job polling/progress/cancel path. Its successful result adopts
/// the original entry on the UI thread, using identity rather than a mutable tab position.
pub(crate) fn on_recovery_event(app: &mut PhotocraftApp, e: &JobEvent) -> bool {
    if !app.prefs_rt.recovery_pending.as_ref().is_some_and(|(job, _)| *job == e.id) {
        return false;
    }
    let Some((_, admission)) = app.prefs_rt.recovery_pending.take() else { return false };
    match &e.outcome {
        JobOutcome::Done(v) => finish_recovery(app, admission, v),
        JobOutcome::Failed(err) => crate::notices::error(app, format!("{}: {err}", e.label)),
        JobOutcome::Cancelled => {
            // Native bundle decoding cannot stop midway. Cancel admission and the rest of the
            // batch so another large decoder isn't started while this worker finishes.
            app.prefs_rt.recovery_queue.clear();
            app.ui.status = crate::i18n::fmt(tl!("Canceled {label}"), &[("label", tl!(&e.label))]);
            app.ui.status_error = false;
        }
    }
    start_next_recovery(app);
    true
}

/// Attach the brush preset store once its background load finishes, and surface write
/// failures in the status bar.
pub(super) fn presets_store(app: &mut PhotocraftApp) {
    if let Some(rx) = &app.services.preset_store {
        match rx.try_recv() {
            Ok(opened) => {
                app.services.preset_store = None;
                let warnings = app.session.attach_preset_store(opened);
                if let Some(w) = warnings.first() {
                    app.ui.status = if warnings.len() == 1 {
                        w.clone()
                    } else {
                        crate::i18n::fmt(
                            &crate::i18n::trn(
                                crate::i18n::current(),
                                (warnings.len() - 1) as u64,
                                "{warning} (+{n} more brush preset warning)",
                                "{warning} (+{n} more brush preset warnings)",
                            ),
                            &[("warning", w)],
                        )
                    };
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => app.services.preset_store = None,
        }
    }
    if let Some(w) = app.session.preset_store_mut().map(|s| s.take_warnings()).and_then(|w| w.into_iter().next()) {
        app.ui.status = w;
    }
}
