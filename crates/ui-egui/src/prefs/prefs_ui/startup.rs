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

/// The Actions panel's set folders are kept across restarts (#10585) in `collapsedActionSets`, by set name. A folder
/// the panel closes or opens (by the user, or opened to show a recording) is written there; a change of the
/// preference from elsewhere (`prefs.set`, a reset, another instance's save) is shown in the panel.
pub(super) fn sync_action_sets(app: &mut PhotocraftApp) {
    let shown = app.ui.actions.panel.settings.collapsed_sets.clone();
    if let Some((_, matched)) = &app.prefs_rt.action_sets_state
        && *matched != shown
    {
        let closed: Vec<String> = shown.iter().filter(|set| !matched.contains(set)).cloned().collect();
        let opened: Vec<String> = matched.iter().filter(|set| !shown.contains(set)).cloned().collect();
        app.session.prefs.edit(|p| {
            for set in closed {
                p.collapsed_action_sets.insert(set, true);
            }
            for set in &opened {
                p.collapsed_action_sets.remove(set);
            }
        });
    } else if app.prefs_rt.action_sets_state.as_ref().map(|(rev, _)| *rev) != Some(app.session.prefs.rev()) {
        let saved: Vec<String> = app.session.prefs().collapsed_action_sets.iter().filter(|(_, collapsed)| **collapsed).map(|(set, _)| set.clone()).collect();
        app.ui.actions.panel.settings.collapsed_sets = saved;
    }
    app.prefs_rt.action_sets_state = Some((app.session.prefs.rev(), app.ui.actions.panel.settings.collapsed_sets.clone()));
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
    // This is the launch: the settings read only then take effect for the run (the undo keys, #14319).
    // A later merge from another instance goes through `set_saved_prefs` and leaves them alone.
    app.session.prefs.launch();
    #[cfg(target_arch = "wasm32")]
    {
        app.prefs_rt.saved_colors = Some(app.session.prefs().tool_colors.0.clone());
    }
    // Ctrl+Alt held at launch (#25984): the scratch disks can be changed before anything is written to them.
    if app.services.scratch_disk_keys_held == Some(true) {
        super::scratch_launch::open(app);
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
    // A set the stored Actions list no longer has keeps no folder state; this is handed to the store as a change.
    photocraft_engine::preset_store::prune_missing_action_set_preferences(&mut app.session);
    sync_action_sets(app);
    if !reset.is_empty() {
        repair_invalid(app, &reset);
    }
}

/// Takes the store's values into the session and reports damage or a file too large to load.
/// Returns the values reset to defaults, from either source.
#[cfg(not(target_arch = "wasm32"))]
fn adopt_stored(app: &mut PhotocraftApp) -> Vec<craft::settings::SectionError> {
    let Some((store, report)) = app.services.settings.as_mut() else { return Vec::new() };
    let saved = store.get().clone();
    let mut reset = report.section_errors.clone();
    let moved = report.broken_moved_to.clone();
    let oversized = matches!(
        report.read_only.as_ref(),
        Some(craft::settings::ReadOnlyReason::Unreadable(error)) if error.kind() == std::io::ErrorKind::FileTooLarge
    );
    reset.extend(app.session.set_saved_prefs(saved).iter().map(prefs::reset_value));
    photocraft_engine::prefs::settle_loaded(store, &app.session);
    if let Some(moved) = moved {
        let template = "Preferences were reset: {error}";
        let error = format!("the settings file was damaged and was kept as {}", moved.display());
        app.ui.status = crate::i18n::fmt(tl!(template), &[("error", &error)]);
    }
    if oversized {
        let id = crate::notices::post(
            app,
            "Preferences file is too large",
            vec![
                "PhotoCraft is using default settings. Changes to preferences and presets stored in config.toml will not be saved for this session.".into(),
                "Quit PhotoCraft and move config.toml out of the settings folder, keeping it as a backup. Reopen PhotoCraft to start with a fresh settings file."
                    .into(),
            ],
            crate::notices::Tone::Bad,
            None,
        );
        if let Some(notice) = app.ui.notices.iter_mut().find(|notice| notice.id == id) {
            notice.sticky = true;
        }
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
    report_unreadable(app, reset);
}

/// Saving waits until the settings file could be copied; see [`report_unreadable`].
#[cfg(not(target_arch = "wasm32"))]
pub(super) struct HeldSave {
    /// The values that could not be read, for the notice.
    paths: String,
    /// When a frame tries the copy again; none before the first frame with a change to save.
    retry_at: Option<std::time::Instant>,
}

/// How long the frames wait before they try the copy again.
#[cfg(not(target_arch = "wasm32"))]
pub(super) const COPY_RETRY: std::time::Duration = std::time::Duration::from_secs(5);

#[cfg(not(target_arch = "wasm32"))]
const HELD_TITLE: &str = "Preferences aren't being saved";

/// Copies the settings file aside before a save takes the values that could not be read out of it.
#[cfg(not(target_arch = "wasm32"))]
fn copy_aside(app: &PhotocraftApp) -> std::io::Result<Option<std::path::PathBuf>> {
    // A store that is read-only (a newer version's file) never writes the file, so there is nothing to keep it from.
    let path = app.services.settings.as_ref().filter(|(store, _)| !store.is_read_only()).and_then(|(store, _)| store.path());
    path.map_or(Ok(None), prefs::keep_unreadable)
}

/// Whether the settings file may be saved: tries the copy that failed once more, and says so when it is made.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn copy_held(app: &mut PhotocraftApp) -> bool {
    if app.prefs_rt.save_held.is_none() {
        return true;
    }
    let Ok(copy) = copy_aside(app) else { return false };
    crate::notices::remove_titled(app, HELD_TITLE);
    if let Some(held) = app.prefs_rt.save_held.take() {
        say_reset(app, held.paths, copy);
    }
    true
}

/// While saving is held: when to look again (`Some(None)`: there is no change to save), or none once the copy is made.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn held_until(app: &mut PhotocraftApp, now: std::time::Instant) -> Option<Option<std::time::Instant>> {
    if app.session.prefs.rev() == app.prefs_rt.saved_rev {
        return Some(None);
    }
    let at = *app.prefs_rt.save_held.as_mut()?.retry_at.get_or_insert(now + COPY_RETRY);
    if now < at {
        return Some(Some(at));
    }
    if copy_held(app) {
        return None;
    }
    let next = Some(now + COPY_RETRY);
    app.prefs_rt.save_held.as_mut()?.retry_at = next;
    Some(next)
}

/// Says which saved values could not be read. The next save takes them out of the settings file, so the file is copied
/// first; until that works, it is not saved.
pub(super) fn report_unreadable(app: &mut PhotocraftApp, reset: &[craft::settings::SectionError]) {
    let paths = reset.iter().map(|e| e.section.as_str()).collect::<Vec<_>>().join(", ");
    #[cfg(not(target_arch = "wasm32"))]
    let copy = match copy_aside(app) {
        Ok(copy) => copy,
        Err(error) => {
            app.prefs_rt.save_held = Some(HeldSave { paths: paths.clone(), retry_at: None });
            let id = crate::notices::post(
                app,
                HELD_TITLE,
                vec![
                    "The preferences file holds values PhotoCraft can't read for {paths}, and it could not be copied: {error}.".into(),
                    "PhotoCraft keeps trying and leaves the file as it is; until it is copied, changes to preferences and presets are lost when PhotoCraft closes.".into(),
                ],
                crate::notices::Tone::Bad,
                None,
            );
            if let Some(notice) = app.ui.notices.iter_mut().find(|n| n.id == id) {
                notice.sticky = true;
                notice.args.extend([("paths".into(), paths), ("error".into(), error.to_string())]);
            }
            return;
        }
    };
    #[cfg(target_arch = "wasm32")]
    let copy = None;
    say_reset(app, paths, copy);
}

fn say_reset(app: &mut PhotocraftApp, paths: String, copy: Option<std::path::PathBuf>) {
    let (title, line) = (
        "Some preferences were reset",
        "The preferences file held values PhotoCraft can't read for {paths}. Those settings are back to their defaults; the rest of your preferences loaded.",
    );
    // Notices keep their English source and are translated when drawn.
    let mut lines = vec![line.to_string()];
    if copy.is_some() {
        lines.push("Preset libraries keep the presets that could be read. The file as it was is kept as {copy}.".into());
    }
    let id = crate::notices::post(app, title, lines, craft::theme::variant::Tone::Neutral, None);
    if let Some(notice) = app.ui.notices.iter_mut().find(|n| n.id == id) {
        notice.args.push(("paths".into(), paths));
        notice.args.extend(copy.map(|copy| ("copy".into(), copy.display().to_string())));
    }
}

/// Discover recovery entries after construction, then decode one at a time without blocking
/// the window. Only the completed job's apply step touches the session.
pub(super) fn recovery(app: &mut PhotocraftApp) {
    if super::scratch_launch_waiting(app) {
        return;
    }
    for paths in std::mem::take(&mut app.prefs_rt.held_launch_files) {
        app.open_paths(&paths);
    }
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

fn start_next_recovery(app: &mut PhotocraftApp) {
    while app.prefs_rt.recovery_pending.is_none() {
        let Some(r) = app.prefs_rt.recovery_queue.pop_front() else { return };
        let label = format!("Recovering {}", r.name);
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
                Ok(doc)
            },
            move |s, doc| {
                let active = s.active().map(|st| st.doc.id);
                let first = s.documents().is_empty();
                s.add_document(doc, r.path);
                let st = s.active_mut().ok_or(photocraft_engine::EngineError::NoDocument)?;
                st.saved_revision = 0;
                let (id, revision) = (st.doc.id, st.revision);
                if let Some(index) = active.and_then(|id| s.documents().iter().position(|st| st.doc.id == id)) {
                    s.set_active(index);
                }
                Ok(json!({"documentId": id.0, "revision": revision, "firstDocument": first}))
            },
        );
        match started {
            Ok(Started::Job(job)) => app.prefs_rt.recovery_pending = Some((job, r.key)),
            Ok(Started::Done(v)) => finish_recovery(app, &r.key, &v),
            Err(e) => crate::notices::error(app, format!("{label}: {e}")),
        }
    }
}

fn finish_recovery(app: &mut PhotocraftApp, key: &str, v: &Value) {
    let recovered = v
        .get("documentId")
        .and_then(Value::as_u64)
        .zip(v.get("revision").and_then(Value::as_u64))
        .and_then(|(id, revision)| app.session.documents().iter().find(|st| st.doc.id.0 == id).map(|st| (st.doc.id, revision, st.doc.name.clone())));
    let Some((id, revision, name)) = recovered else {
        crate::notices::error(app, "The recovered document is no longer open".into());
        return;
    };
    // Track the admitted snapshot's revision, even if another job has already edited it.
    app.autosave.mark_autosaved(id.0, revision);
    if let Some(adopt) = app.services.adopt_autosave.as_mut() {
        adopt(id.0, key);
    }
    if v.get("firstDocument").and_then(Value::as_bool) == Some(true) {
        app.ui.chrome.home = None;
    }
    app.sync_views();
    let template = "Recovered {name}";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("name", &name)]);
    app.ui.status_error = false;
}

/// Recovery uses the existing job polling/progress/cancel path. Its successful result adopts
/// the original entry on the UI thread, using identity rather than a mutable tab position.
pub(crate) fn on_recovery_event(app: &mut PhotocraftApp, e: &JobEvent) -> bool {
    if !app.prefs_rt.recovery_pending.as_ref().is_some_and(|(job, _)| *job == e.id) {
        return false;
    }
    let Some((_, key)) = app.prefs_rt.recovery_pending.take() else { return false };
    match &e.outcome {
        JobOutcome::Done(v) => finish_recovery(app, &key, v),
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
