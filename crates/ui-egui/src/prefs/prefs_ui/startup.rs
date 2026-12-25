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
///
/// Documents another running PhotoCraft has open are not recovered. A PhotoCraft that just crashed
/// can still be ending when the next one starts, so those are looked for again for a while.
pub(super) fn recovery(app: &mut PhotocraftApp, now: web_time::Instant) {
    // A pending job that no longer runs was cancelled, and its event comes later in the frame:
    // looking now would take over entries nobody wants opened.
    if app.prefs_rt.recovery_pending.as_ref().is_some_and(|(job, _)| app.session.job(*job).is_none()) {
        return;
    }
    let until = match app.prefs_rt.recovery_retry {
        // The window may have slept past the end; documents must not open that late.
        Some((_, until)) if now > until => {
            app.prefs_rt.recovery_retry = None;
            None
        }
        Some((next, until)) if now >= next => Some(until),
        None if !app.prefs_rt.recovery_started => Some(now + RECOVERY_RETRY_FOR),
        _ => None,
    };
    app.prefs_rt.recovery_started = true;
    if let Some(until) = until {
        app.prefs_rt.recovery_retry = None;
        if app.session.prefs().file_handling.recover_on_launch
            && let Some(recover) = app.services.recover.as_mut()
        {
            app.prefs_rt.recovery_queue.extend(recover());
            if now < until && app.services.recovery_elsewhere.as_mut().is_some_and(|elsewhere| elsewhere()) {
                app.prefs_rt.recovery_retry = Some((now + RECOVERY_RETRY_EVERY, until));
            }
        }
    }
    start_next_recovery(app);
}

/// How often, and for how long after launch, [`recovery`] looks again for entries another process held.
const RECOVERY_RETRY_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
const RECOVERY_RETRY_FOR: std::time::Duration = std::time::Duration::from_secs(60);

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
            Err(e) => {
                release(app, &r.key);
                crate::notices::error(app, format!("{label}: {e}"));
            }
        }
    }
}

/// The entry `key` won't be opened here, so another PhotoCraft may.
fn release(app: &mut PhotocraftApp, key: &str) {
    if let Some(release) = app.services.release_recovery.as_mut() {
        release(key);
    }
}

fn finish_recovery(app: &mut PhotocraftApp, key: &str, v: &Value) {
    let recovered = v
        .get("documentId")
        .and_then(Value::as_u64)
        .zip(v.get("revision").and_then(Value::as_u64))
        .and_then(|(id, revision)| app.session.documents().iter().find(|st| st.doc.id.0 == id).map(|st| (st.doc.id, revision, st.doc.name.clone())));
    let Some((id, revision, name)) = recovered else {
        release(app, key);
        crate::notices::error(app, "The recovered document is no longer open".into());
        return;
    };
    // Track the admitted snapshot's revision, even if another job has already edited it. Without
    // the entry, the document needs an autosave of its own although nothing was edited.
    if app.services.adopt_autosave.as_mut().is_none_or(|adopt| adopt(id.0, key)) {
        app.autosave.mark_autosaved(id.0, revision);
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
        JobOutcome::Failed(err) => {
            release(app, &key);
            crate::notices::error(app, format!("{}: {err}", e.label));
        }
        JobOutcome::Cancelled => {
            // Native bundle decoding cannot stop midway. Cancel admission and the rest of the
            // batch so another large decoder isn't started while this worker finishes. The batch
            // includes entries still waiting for another process to let go of them.
            release(app, &key);
            for skipped in std::mem::take(&mut app.prefs_rt.recovery_queue) {
                release(app, &skipped.key);
            }
            app.prefs_rt.recovery_retry = None;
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
