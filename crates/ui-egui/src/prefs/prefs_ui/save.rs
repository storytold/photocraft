use photocraft_engine::link_watch::LinkWatchExt;
use photocraft_engine::prefs::SavedPrefsExt;
use serde_json::Value;
use web_time::Instant;

use craft::platform::autosave::{AutosaveDoc, interval_for_minutes};

use super::appearance::{canvas_style, sync_appearance, sync_display_scale, sync_tooltips};
use super::startup::{load, presets_store, recovery, sync_action_sets, sync_rulers};
use super::{PhotocraftApp, prefs};

/// The notice a failed preferences write posts; a later successful write removes it.
pub(crate) const SAVE_FAILED_TITLE: &str = "Preferences can't be saved";

/// Per-frame upkeep: theme sync, persistence, autosave and the history log. `now` is the
/// caller's monotonic clock (logic also runs on hidden ticks, where egui's input time is that of
/// the last UI pass).
///
/// Nothing here reads the frame's input, so a second call in one frame does nothing new: the
/// preferences revision is already handed over, the store and the autosave timer have nothing
/// due at the same `now`, and the autosave results were drained by the first call.
pub fn tick(app: &mut PhotocraftApp, ctx: &egui::Context, now: Instant) {
    if !app.prefs_rt.loaded {
        load(app);
    }
    recovery(app);
    sync_rulers(app);
    sync_action_sets(app);
    sync_display_scale(app, ctx);
    sync_appearance(app, ctx);
    crate::theme::set_ui_font_size(ctx, app.session.prefs().interface.ui_font_size);
    presets_store(app);
    sync_tooltips(app, ctx);
    app.sync_recent();
    #[cfg(not(target_arch = "wasm32"))]
    super::agents::sync_agent_link(app, ctx);
    crate::workspace_ui::sync_own_toolbar(app);
    let save_at = store_preferences(app, now);
    let style = canvas_style(app);
    if let Some(gpu) = app.gpu.as_ref() {
        if app.prefs_rt.gpu_style != Some(style) {
            gpu.set_style(style);
            app.prefs_rt.gpu_style = Some(style);
        }
        gpu.set_foreground_composite_caching(app.session.prefs().performance.foreground_composite_caching);
    }
    autosave(app, now);
    if let Some(at) = [save_at, app.autosave.deadline()].into_iter().flatten().min() {
        ctx.request_repaint_after(at.saturating_duration_since(now));
    }
    #[cfg(not(target_arch = "wasm32"))]
    link_updates(app, ctx);
    history_log(app);
}

/// Hands a changed preferences revision to the settings store (`now`: the store's change time;
/// `None` reads the clock).
#[cfg(not(target_arch = "wasm32"))]
fn hand_over(app: &mut PhotocraftApp, now: Option<Instant>) {
    let rev = app.session.prefs.rev();
    if rev == app.prefs_rt.saved_rev || app.services.settings.is_none() {
        return;
    }
    let saved = app.session.saved_prefs();
    if let Some((store, _)) = app.services.settings.as_mut() {
        match now {
            Some(now) => store.update_at(now, |p| *p = saved),
            None => store.update(|p| *p = saved),
        };
    }
    app.prefs_rt.saved_rev = rev;
}

/// Shows the values a save merged from another window's file. A toolbar that belongs to the other window's workspace is
/// put right as a change of this window, which the next save writes.
#[cfg(not(target_arch = "wasm32"))]
fn adopt_merged(app: &mut PhotocraftApp, merged: photocraft_engine::prefs::SavedPrefs) {
    let previous_tool_colors = app.session.prefs().tool_colors.0.clone();
    let previous_toolbar = app.session.prefs().toolbar.clone();
    app.session.set_saved_prefs(merged);
    crate::tool_memory::restore_colors_after_merge(app, &previous_tool_colors);
    app.prefs_rt.saved_rev = app.session.prefs.rev();
    crate::workspace_ui::settle_merged_toolbar(app, previous_toolbar);
    // What this drops of a deleted workspace is a change of this window too.
    crate::workspace_ui::adopt_deleted(app);
}

/// Saves the preferences through the store: hands over a change, ticks the store (its debounce and
/// retry backoff), and reports a failed write once and its recovery. Returns when to tick again.
#[cfg(not(target_arch = "wasm32"))]
fn store_preferences(app: &mut PhotocraftApp, now: Instant) -> Option<Instant> {
    hand_over(app, Some(now));
    let (store, _) = app.services.settings.as_mut()?;
    let result = store.tick(now);
    // Another instance changed the file and the store merged it: show its values here too.
    let merged = store.take_merged_change().then(|| store.get().clone());
    match result.status {
        craft::settings::SaveStatus::Failed(e) => save_failed(app, &e.to_string()),
        craft::settings::SaveStatus::Saved => saved(app),
        craft::settings::SaveStatus::Idle | craft::settings::SaveStatus::Pending => {}
    }
    if let Some(merged) = merged {
        adopt_merged(app, merged);
    }
    result.next_deadline
}

/// The web build saves through `Services::save_prefs` (browser storage) until it opens its own
/// settings store (FW-264): the whole document on every change, no retry.
#[cfg(target_arch = "wasm32")]
fn store_preferences(app: &mut PhotocraftApp, _now: Instant) -> Option<Instant> {
    let rev = app.session.prefs.rev();
    if rev == app.prefs_rt.saved_rev {
        return None;
    }
    match write_browser_preferences(app) {
        Ok(()) => {
            app.prefs_rt.saved_rev = rev;
            saved(app);
        }
        Err(e) => save_failed(app, &e),
    }
    None
}

/// A preferences write failed; the store retries it. The first failure in a row sets the status
/// line and posts the notice; the notice being shown keeps later failures quiet.
fn save_failed(app: &mut PhotocraftApp, error: &str) {
    if crate::notices::shown_titled(app, SAVE_FAILED_TITLE) {
        return;
    }
    let template = "Couldn't save preferences: {error}. Retrying…";
    app.ui.status = crate::i18n::fmt(tl!(template), &[("error", error)]);
    app.ui.status_error = true;
    let lines = vec![error.to_string(), "PhotoCraft keeps retrying; until a save succeeds, preference changes are lost when it closes.".into()];
    crate::notices::post(app, SAVE_FAILED_TITLE, lines, craft::theme::variant::Tone::Bad, None);
}

/// A preferences write succeeded: after a failure, say so and take the notice down.
fn saved(app: &mut PhotocraftApp) {
    if !crate::notices::shown_titled(app, SAVE_FAILED_TITLE) {
        return;
    }
    crate::notices::remove_titled(app, SAVE_FAILED_TITLE);
    let message = "Preferences saved";
    app.ui.status = tl!(message).into();
    app.ui.status_error = false;
}

/// Write the preferences now, for choices that need the result immediately (recovery, "don't
/// show again"). As in a frame, the toolbar a workspace keeps as its own is brought up to date first.
pub(crate) fn save_preferences(app: &mut PhotocraftApp) -> Result<(), String> {
    crate::workspace_ui::sync_own_toolbar(app);
    write_preferences(app)
}

/// Writes the preferences as they are, for the write after Reset Preferences On Quit: its default toolbar must not
/// replace the one a workspace keeps as its own. The change stays pending in the store, and is retried, when the write
/// fails.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_preferences(app: &mut PhotocraftApp) -> Result<(), String> {
    hand_over(app, None);
    let Some((store, _)) = app.services.settings.as_mut() else { return Ok(()) };
    store.flush().map_err(|e| e.to_string())?;
    let merged = store.take_merged_change().then(|| store.get().clone());
    if let Some(merged) = merged {
        adopt_merged(app, merged);
        // What the merge left to put right is written now too: this can be the last save before the exit.
        hand_over(app, None);
        if let Some((store, _)) = app.services.settings.as_mut() {
            store.flush().map_err(|e| e.to_string())?;
        }
    }
    saved(app);
    Ok(())
}

/// Writes the preferences as they are (the web build's storage).
#[cfg(target_arch = "wasm32")]
pub(crate) fn write_preferences(app: &mut PhotocraftApp) -> Result<(), String> {
    let rev = app.session.prefs.rev();
    write_browser_preferences(app)?;
    app.prefs_rt.saved_rev = rev;
    saved(app);
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn write_browser_preferences(app: &mut PhotocraftApp) -> Result<(), String> {
    let mut ours = app.session.prefs_value();
    let colors = ours.get("toolColors").cloned().unwrap_or_default();
    let stored = app.services.load_prefs.as_mut().and_then(|load| load()).and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    if let (Some(base), Some(theirs)) = (&app.prefs_rt.saved_colors, stored.as_ref().and_then(|v| v.get("toolColors"))) {
        ours["toolColors"] = prefs::merge_tool_colors(base, &colors, theirs);
    }
    let Some(save) = app.services.save_prefs.as_mut() else { return Ok(()) };
    save(&serde_json::to_string_pretty(&ours).map_err(|e| e.to_string())?)?;
    app.prefs_rt.saved_colors = Some(colors);
    Ok(())
}

/// Linked smart objects follow their files while the document is open, as in Photoshop: every two
/// seconds, and as soon as the window comes back to the front (after saving in another app), stamp
/// the active document's linked files on a worker thread and re-render the layers of the ones that
/// changed ([`photocraft_engine::link_watch`]).
#[cfg(not(target_arch = "wasm32"))]
fn link_updates(app: &mut PhotocraftApp, ctx: &egui::Context) {
    match app.session.poll_link_scan() {
        Some(Ok(r)) => {
            if let Some(n) = r["updated"].as_array().map(Vec::len).filter(|n| *n > 0) {
                app.ui.status = crate::i18n::trn(
                    crate::i18n::current(),
                    n as u64,
                    "Updated {n} linked smart object changed on disk",
                    "Updated {n} linked smart objects changed on disk",
                );
            }
            crate::notices::io_result_warnings(app, &r, tl!("Updated linked smart objects changed on disk"));
        }
        Some(Err(e)) => app.ui.status = e.to_string(),
        None => {}
    }
    let (last_key, focus_key) = (egui::Id::unique("linkWatch.lastScan"), egui::Id::unique("linkWatch.focused"));
    let now = ctx.input(|i| i.time);
    let focused = ctx.input(|i| i.focused);
    let was_focused: bool = ctx.data(|d| d.get_temp(focus_key)).unwrap_or(focused);
    ctx.data_mut(|d| d.insert_temp(focus_key, focused));
    let has_links = app.session.active().is_some_and(|d| app.doc_queries.has_linked_files(&app.session, d));
    if !has_links {
        return;
    }
    let last: f64 = ctx.data(|d| d.get_temp(last_key)).unwrap_or(f64::NEG_INFINITY);
    if now - last >= 2.0 || (focused && !was_focused) {
        ctx.data_mut(|d| d.insert_temp(last_key, now));
        app.session.start_link_scan();
    }
    let wait = if app.session.link_scan.is_some() { 100 } else { 2000 };
    ctx.request_repaint_after(std::time::Duration::from_millis(wait));
}

/// Background autosave of documents with unsaved changes every N minutes (File Handling). The
/// timer (`app.autosave`) decides which documents are due and which recovery copies to discard;
/// the write goes through `Services::autosave`.
///
/// A saved or closed document needs no `Autosave::forget` here: the timer's next `due` finds it
/// clean or gone and lists it in `discard` (craft-platform autosave/timer.rs:124-132).
fn autosave(app: &mut PhotocraftApp, now: Instant) {
    if app.services.autosave.is_none() {
        return;
    }
    let fh = &app.session.prefs().file_handling;
    let interval = fh.autosave.then(|| interval_for_minutes(prefs::nearest_autosave_minutes(fh.autosave_minutes))).flatten();
    app.autosave.set_interval(interval);
    // A successful queue operation is not a successful disk write. Poll each frame, including
    // frames before the next autosave interval, so failures are visible.
    if let Some(results) = app.services.autosave_results.as_mut() {
        for (id, revision, result) in results() {
            if let Some(failed) = app.autosave.finished(id, revision, result) {
                autosave_failed(app, failed);
            }
        }
    }
    // Nor is the performance report's test document, and a write would slow what it times.
    #[cfg(not(target_arch = "wasm32"))]
    if crate::perf_report::busy(app) {
        return;
    }
    // Apply Data Set's Preview is not the document: autosave waits until the preview ends, and
    // the timer keeps what is due for the next tick.
    if crate::panels::apply_data_set_ui::previewing(app) {
        return;
    }
    let docs: Vec<AutosaveDoc> = app.session.documents().iter().map(|d| AutosaveDoc { id: d.doc.id.0, revision: d.revision, dirty: d.is_dirty() }).collect();
    let due = app.autosave.due(now, docs);
    if let Some(discard) = app.services.discard_autosave.as_mut() {
        for id in &due.discard {
            discard(*id);
        }
    }
    let jobs: Vec<_> = due
        .save
        .iter()
        .filter_map(|id| app.session.documents().iter().find(|d| d.doc.id.0 == *id))
        .map(|d| (d.doc.clone(), d.revision, d.path.clone()))
        .collect();
    let reports_later = app.services.autosave_results.is_some();
    for (doc, revision, path) in jobs {
        let Some(save) = app.services.autosave.as_mut() else { return };
        let queued = save(&doc, revision, path.as_deref());
        // Synchronous or mocked services report completion on return; a failure to queue is the
        // write's failure either way.
        if (queued.is_err() || !reports_later)
            && let Some(failed) = app.autosave.finished(doc.id.0, revision, queued)
        {
            autosave_failed(app, failed);
        }
    }
}

/// The status line of a failed autosave (`Autosave::finished`'s text); the next interval retries.
fn autosave_failed(app: &mut PhotocraftApp, text: String) {
    app.ui.status = text;
    app.ui.status_error = true;
}

/// Makes the next tick autosave every dirty document that has none in flight (tests, `prefs`
/// changes).
pub fn autosave_now(app: &mut PhotocraftApp) {
    app.autosave.autosave_now();
}

/// Consume each new journal batch once and append the configured text representation, and write
/// the opened documents and the steps to the documents' XMP History (#25931,
/// [`history_log_documents`]).
/// Disabled, filtered and failed batches stay consumed: a failed append may have written
/// a prefix already. Report its path and I/O error without rolling back successful edits;
/// successful or skipped writes leave unrelated status messages untouched.
pub(crate) fn history_log(app: &mut PhotocraftApp) {
    history_log_documents(app);
    let n = app.session.journal.len();
    let start = app.prefs_rt.log_len.min(n);
    app.prefs_rt.log_len = n;
    let hl = app.session.prefs().history_log.clone();
    if n == start || !hl.enabled || hl.file_path.is_empty() || hl.destination == prefs::LogDestination::Metadata {
        return;
    }
    let Some(append) = app.services.append_text.as_mut() else { return };
    let mut text = String::new();
    for (id, params) in &app.session.journal[start..] {
        let label = photocraft_engine::commands::find(id).map_or(id.as_str(), |c| c.label).trim_end_matches('…');
        match hl.detail {
            prefs::LogDetail::SessionsOnly => {
                if matches!(id.as_str(), "file.new" | "file.open" | "file.close" | "file.openAs") {
                    text.push_str(&format!("{label}\n"));
                }
            }
            prefs::LogDetail::Concise => text.push_str(&format!("{label}\n")),
            prefs::LogDetail::Detailed => text.push_str(&format!("{label}  {id} {params}\n")),
        }
    }
    if !text.is_empty()
        && let Err(e) = append(&hl.file_path, &text)
    {
        // Keep the batch consumed: the append may already have written part of it.
        // Even in an LTR interface, adjacent RTL directory names can swap across a separator.
        let direction =
            hl.file_path.split(['/', '\\']).filter_map(craft_i18n::base_direction).find(|d| d.is_rtl()).unwrap_or_else(|| crate::i18n::current().dir());
        let path = craft_i18n::path(&hl.file_path, direction);
        app.ui.status = craft_i18n::fmt(tl!("{log} ({path}): {error}"), &[("log", tl!("History Log")), ("path", &path), ("error", &e)]);
        app.ui.status_error = true;
    }
}

/// One opening of an open document: its id and [`photocraft_engine::Session::instance_of`]. The
/// History Log keeps its lines and steps by opening and not by id alone: a `.pcraft` file keeps its
/// id when it is closed and opened again, and what the closed session logged is not the new one's.
pub(super) type Opening = (photocraft_doc::DocId, Option<photocraft_engine::DocInstance>);

/// What a save takes for its document's XMP History besides the text already there: the lines
/// that were held back for the document then (`held`) and the saved line. The document gets both
/// when the save finishes; a save that does not finish gives `held` back.
pub(super) struct SaveLines {
    held: String,
    saved: String,
}

/// The metadata half of [`history_log`]: each journal entry is dealt with once, by the entry's
/// own mark, so a step taken out or put back anywhere in the journal (Undo Typing) neither hides
/// the next one nor is logged twice. A save brings the documents up to date before it encodes
/// ([`history_log_for_save`]) and leaves the text file to the next upkeep pass, whose error then
/// stays on the status line after the save's message. Metadata and Both append to the documents'
/// XMP History, Both with an empty text file path too; Text File leaves an existing History
/// unchanged (#25931).
fn history_log_documents(app: &mut PhotocraftApp) {
    let opened = opened_documents(app);
    let steps = app.session.journal.unlogged();
    if steps.is_empty() && opened.is_empty() && app.prefs_rt.log_pending.is_empty() {
        return;
    }
    let hl = &app.session.prefs().history_log;
    let (writes, detail) = (hl.enabled && hl.destination != prefs::LogDestination::TextFile, hl.detail);
    history_log_metadata(app, writes, detail, &opened, &steps);
}

/// A History Log session line: `<local time with offset><TAB>File <what>`, at Detailed followed by
/// the event name and a tab.
fn session_line(detail: prefs::LogDetail, what: &str, event: &str) -> String {
    let what = one_line(what);
    let stamp = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z");
    if detail == prefs::LogDetail::Detailed { format!("{stamp}\t{what}\n{event}\t\n") } else { format!("{stamp}\t{what}\n") }
}

/// The opening of the open document `doc` now.
fn opening_of(app: &PhotocraftApp, doc: photocraft_doc::DocId) -> Opening {
    (doc, app.session.instance_of(doc))
}

/// The active document as a save to `path` writes it when the History Log goes to the metadata:
/// with the lines and steps the log still holds back for it and the saved line of this save in its
/// XMP History, so the file holds its own saved line as the reference application's does, after
/// everything logged before it (#25931). A document a job or a suspended action waits on keeps its
/// lines aside, so a save takes them here: they are the file's, and the open document gets them
/// with the saved line when the save has finished ([`history_log_saved`]); a failed or cancelled
/// save leaves no saved line and gives them back. `None`: the log writes no metadata (the save is
/// then recorded as prepared without a line: log settings changed while it runs do not give it
/// one), or the packet cannot take the lines. The document is written as it is; a packet that
/// cannot take them still has them kept as logged when the save finishes.
pub(crate) fn history_log_for_save(app: &mut PhotocraftApp, path: &str) -> Option<std::sync::Arc<photocraft_engine::doc::Document>> {
    history_log_documents(app);
    let opening = opening_of(app, app.session.active()?.doc.id);
    let hl = &app.session.prefs().history_log;
    let (writes, detail) = (hl.enabled && hl.destination != prefs::LogDestination::TextFile, hl.detail);
    let held = if writes { take_held(app, opening, detail) } else { String::new() };
    let saved = session_line(detail, &format!("File {path} saved"), "Save");
    let written = writes
        .then(|| {
            let st = app.session.active()?;
            let xmp = st.logged_history_with(&format!("{held}{saved}"))?;
            let mut written = photocraft_engine::doc::Document::clone(&st.doc);
            written.metadata.xmp = Some(xmp.into());
            Some(std::sync::Arc::new(written))
        })
        .flatten();
    app.prefs_rt.log_saving.push((opening, path.to_string(), writes.then_some(SaveLines { held, saved })));
    written
}

/// Records that the save of the open document `doc` to `path` encoded no saved line
/// ([`history_log_saved`] then gives the document none).
pub(crate) fn history_log_save_prepared(app: &mut PhotocraftApp, doc: photocraft_doc::DocId, path: &str) {
    let opening = opening_of(app, doc);
    app.prefs_rt.log_saving.push((opening, path.to_string(), None));
}

/// Holds `text` for the open `opening`, after what is held for it, or before it with `first`. One
/// entry per opening, so the lines keep their order. Nothing is held for an opening that is gone.
fn hold(app: &mut PhotocraftApp, opening: Opening, text: &str, first: bool) {
    if text.is_empty() || opening.1.is_none() || app.session.instance_of(opening.0) != opening.1 {
        return;
    }
    match app.prefs_rt.log_pending.iter_mut().find(|(to, _)| *to == opening) {
        Some((_, all)) if first => all.insert_str(0, text),
        Some((_, all)) => all.push_str(text),
        None => app.prefs_rt.log_pending.push((opening, text.to_string())),
    }
}

/// Puts `held` lines, taken for a save, back in front of what is held for `opening`.
fn hold_back(app: &mut PhotocraftApp, opening: Opening, held: String) {
    hold(app, opening, &held, true);
}

/// Takes the lines the log holds back for `opening`, for a save to write: the settled ones, then the
/// steps of the document's still in the journal (which wait while a job or a suspended action uses
/// the document), each dealt with as the pass would. A step of another opening of the id is
/// dropped. The lines are the save's now ([`SaveLines`]).
fn take_held(app: &mut PhotocraftApp, opening: Opening, detail: prefs::LogDetail) -> String {
    let mut text = String::new();
    if let Some(at) = app.prefs_rt.log_pending.iter().position(|(to, _)| *to == opening) {
        text = app.prefs_rt.log_pending.remove(at).1;
    }
    let active = app.session.active().map(|st| st.doc.id);
    for at in app.session.journal.unlogged() {
        let Some(info) = app.session.journal.info().get(at).copied() else { continue };
        if info.doc.or(active) != Some(opening.0) {
            continue;
        }
        app.session.journal.mark_logged(at);
        let (id, params) = &app.session.journal[at];
        if info.opening.is_none_or(|was| Some(was) == opening.1)
            && info.interactive
            && let Some(step) = step_text(id, params, detail)
        {
            text.push_str(&step);
        }
    }
    text
}

/// A save of the open document `doc` starts: the record of an earlier save of it that never
/// finished is dropped, so no later save finds it, whatever the log is set to by then (#25931); the
/// lines that save took are held for the document again. Records of documents closed since go too.
pub(crate) fn history_log_save_starts(app: &mut PhotocraftApp, doc: photocraft_doc::DocId) {
    if app.prefs_rt.log_saving.is_empty() {
        return;
    }
    let open = app.session.document_opening_order().to_vec();
    for (opening, path, lines) in std::mem::take(&mut app.prefs_rt.log_saving) {
        // A record of another document that is open stays, whatever its opening is by now: its
        // own save's completion tells it apart.
        if opening.0 != doc && open.contains(&opening.0) {
            app.prefs_rt.log_saving.push((opening, path, lines));
        } else if let Some(lines) = lines.filter(|_| opening.0 == doc) {
            hold_back(app, opening, lines.held);
        }
    }
}

/// A save of the open document `doc` failed or was cancelled: nothing was written, so its record
/// goes, the document gets no saved line and the lines the save took are held for it again
/// (#25931).
pub(crate) fn history_log_save_ended(app: &mut PhotocraftApp, doc: photocraft_doc::DocId) {
    for (opening, path, lines) in std::mem::take(&mut app.prefs_rt.log_saving) {
        match lines {
            Some(lines) if opening.0 == doc => hold_back(app, opening, lines.held),
            _ if opening.0 == doc => {}
            lines => app.prefs_rt.log_saving.push((opening, path, lines)),
        }
    }
}

/// A finished save of the open document `doc` made `path` its file: the document gets the lines
/// the file was written with ([`history_log_for_save`]), and none when the save was prepared
/// without a saved line, whatever the log is set to now (#25931). Only a completion that has no
/// record at all, for a save nothing prepared, gets a new line. A record of another opening of the
/// id, a document closed and opened again meanwhile, is dropped and gives the new one nothing.
/// Told by the save itself, when the bytes are written: the journal has the step from the save's
/// start, when a Save As has not renamed the document yet.
/// The lines are written into that document only: the steps still in the journal, and the lines
/// held for any other document, are left for the next log pass.
pub(crate) fn history_log_saved(app: &mut PhotocraftApp, doc: photocraft_doc::DocId, path: &str) {
    let opening = opening_of(app, doc);
    let record = app.prefs_rt.log_saving.iter().position(|(saving, to, _)| saving.0 == doc && to == path).map(|i| app.prefs_rt.log_saving.swap_remove(i));
    app.prefs_rt.log_saving.retain(|(saving, _, _)| saving.0 != doc);
    let hl = &app.session.prefs().history_log;
    let lines = match record {
        Some((saving, _, _)) if saving != opening => return,
        Some((_, _, lines)) => lines.map(|lines| format!("{}{}", lines.held, lines.saved)),
        None if hl.enabled && hl.destination != prefs::LogDestination::TextFile => Some(session_line(hl.detail, &format!("File {path} saved"), "Save")),
        None => None,
    };
    if let Some(lines) = lines {
        hold(app, opening, &lines, false);
        write_held(app, opening);
    }
}

/// Writes what the log holds back for `opening` into its document, and nothing of any other
/// document: a save that finishes under another tab runs with the saved document made active, so
/// the full pass would write the lines of the document the user works in through the branch that
/// does not keep its Paths panel selection and tool state ([`append_logged`]). Those lines wait for
/// the next pass, when that document is the active one again. A document a job or a suspended
/// action waits on keeps its lines.
fn write_held(app: &mut PhotocraftApp, opening: Opening) {
    if opening.1.is_none() || app.session.instance_of(opening.0) != opening.1 || app.session.document_in_use(opening.0) {
        return;
    }
    if let Some(at) = app.prefs_rt.log_pending.iter().position(|(to, _)| *to == opening) {
        let (_, text) = app.prefs_rt.log_pending.remove(at);
        append_logged(app, opening.0, &text);
    }
}

/// Appends History Log `lines` to the XMP History of the open document `doc` (#25931). The append
/// is no edit, but it leaves the document another allocation at the same revision, which is how a
/// document opened again looks: in the active document the Paths panel selection, the anchors
/// Direct Selection holds, a path being drawn and the finished paths Undo gives back follow it
/// there, as a path being drawn follows a save's change of the name. `false` when the stored
/// packet cannot take the text.
fn append_logged(app: &mut PhotocraftApp, doc: photocraft_doc::DocId, lines: &str) -> bool {
    let weak = |app: &PhotocraftApp| app.session.active().map(|st| (st.doc.id, st.revision, std::sync::Arc::downgrade(&st.doc)));
    let Some((_, _, before)) = weak(app).filter(|(active, ..)| *active == doc) else {
        return app.session.document_mut(doc).is_some_and(|st| st.append_logged_history(lines));
    };
    let viewed = app.path_document.as_ref().is_some_and(|(id, _, source)| *id == doc && source.ptr_eq(&before));
    let mut taken = false;
    crate::direct_select::keeping_selection(app, |app| {
        crate::vector_ui::keeping_draft(app, |app| taken = app.session.active_mut().is_some_and(|st| st.append_logged_history(lines)));
    });
    if viewed {
        app.path_document = weak(app);
    }
    taken
}

/// The documents that joined the open ones since the last pass, each with the name its opened
/// line shows: the file name, or a new document's name. Read from the open documents and not from
/// the journal, so every way of opening reaches the log. The view is kept whether or not the log
/// writes: turning the log on writes no old event.
fn opened_documents(app: &mut PhotocraftApp) -> Vec<(Opening, String)> {
    let docs = app.session.documents();
    let seen = &app.prefs_rt.log_docs;
    // A document closed and opened again between two passes keeps a persisted id: its opening tells them apart.
    let opening = |d: &photocraft_engine::DocState| (d.doc.id, app.session.instance_of(d.doc.id));
    // Every frame asks: nothing is built while the documents are the ones last seen.
    if docs.len() == seen.len() && docs.iter().zip(seen).all(|(d, was)| opening(d) == *was) {
        return Vec::new();
    }
    let opened = docs
        .iter()
        .filter(|d| !seen.contains(&opening(d)))
        .map(|d| (opening(d), d.path.as_deref().map_or_else(|| d.doc.name.clone(), |path| path.rsplit(['/', '\\']).next().unwrap_or(path).to_string())))
        .collect();
    app.prefs_rt.log_docs = docs.iter().map(|d| opening(d)).collect();
    opened
}

/// Writes the History Log lines to the documents' XMP `History` property, creating it on the
/// first logged event (#25931). An opened document is `<local time with offset><TAB>File <name>
/// opened` in its own document, at Detailed followed by `Open<TAB>`. A step (the journal entries
/// `steps`) is its name (Detailed: the name, then the name, a tab and its parameters) in the
/// document it ran in; only a step the user made counts, not one an automation request, a script,
/// a played action or a batch ran. Sessions Only keeps only the session lines and the saved line,
/// which the save writes ([`history_log_for_save`]). The commands behind the session lines, New,
/// Close, Save a Copy and every Export write no step. No document is edited: no History state, and
/// none becomes dirty. A packet that cannot take the text is left as it is, and the lines are kept
/// as logged for one that can.
///
/// A document a background job or a suspended action waits on keeps its lines aside, and its
/// steps stay in the journal, until the job's result or rollback and the action are through: the
/// write leaves the document another allocation, which those refuse. What is held is kept for the
/// opening of the document it was logged in: a document closed and opened again under its id gets
/// none of it. A save of the document takes what is held ([`history_log_for_save`]). `writes` is
/// whether the log goes to the metadata now.
fn history_log_metadata(app: &mut PhotocraftApp, writes: bool, detail: prefs::LogDetail, opened: &[(Opening, String)], steps: &[usize]) {
    let mut lines: Vec<(Opening, String)> = std::mem::take(&mut app.prefs_rt.log_pending);
    let mut add = |opening: Opening, text: String| match lines.iter_mut().find(|(to, _)| *to == opening) {
        Some((_, all)) => all.push_str(&text),
        None => lines.push((opening, text)),
    };
    if writes {
        for (opening, name) in opened {
            add(*opening, session_line(detail, &format!("File {name} opened"), "Open"));
        }
    }
    let active = app.session.active().map(|st| st.doc.id);
    for &at in steps {
        let Some(info) = app.session.journal.info().get(at).copied() else { continue };
        let Some(doc) = info.doc.or(active) else {
            app.session.journal.mark_logged(at);
            continue;
        };
        if app.session.document_in_use(doc) {
            continue;
        }
        app.session.journal.mark_logged(at);
        // A step of a document that was closed since, or of another opening of its id, is no step
        // of the document that has the id now.
        let opening = (doc, app.session.instance_of(doc));
        if info.opening.is_some_and(|was| Some(was) != opening.1) || !writes || !info.interactive {
            continue;
        }
        let (id, params) = &app.session.journal[at];
        if let Some(text) = step_text(id, params, detail) {
            add(opening, text);
        }
    }
    for (opening, text) in lines {
        if opening.1.is_none() || app.session.instance_of(opening.0) != opening.1 {
            // Closed since, or another opening of the id: these lines are the closed session's.
            continue;
        }
        if app.session.document_in_use(opening.0) {
            app.prefs_rt.log_pending.push((opening, text));
        } else {
            append_logged(app, opening.0, &text);
        }
    }
}

/// The History lines of a journal step `id` with `params`: its name, and at Detailed the name, a tab
/// and its parameters. `None` for what writes no step: Sessions Only, the commands that are session
/// lines ([`not_a_step`]), and one the registry and the shell's own list do not name.
fn step_text(id: &str, params: &Value, detail: prefs::LogDetail) -> Option<String> {
    if detail == prefs::LogDetail::SessionsOnly || not_a_step(id) {
        return None;
    }
    let name = command_label(id)?;
    let mut text = format!("{name}\n");
    if detail == prefs::LogDetail::Detailed {
        let fields = parameter_lines(id, params).join(", ");
        text.push_str(&format!("{name}\t{}\n", one_line(&fields)));
    }
    Some(text)
}

/// The commands that are session lines, or leave the document, not steps: opening, closing, the
/// saves and every export, which write nothing to the metadata; nor does Browse, the call that
/// runs a script (the steps the script runs are no user's steps either).
fn not_a_step(id: &str) -> bool {
    matches!(id, "file.new" | "file.open" | "file.openAs" | "file.scripts.browse")
        || id.starts_with("file.close")
        || id.starts_with("file.export.")
        || photocraft_engine::actions_cmds::shell_save_command(id)
}

/// The name a command has in the History: its label in the registry, or in the shell's own list
/// (Zoom In is the shell's); `None` when neither has it.
fn command_label(id: &str) -> Option<String> {
    let label = photocraft_engine::commands::find(id).map(|c| c.label).or_else(|| crate::menus::UI_COMMANDS.iter().find(|c| c.0 == id).map(|c| c.1))?;
    Some(one_line(label.trim_end_matches('…')))
}

/// `text` on one line: a line end or tab in it would start another History line or field.
fn one_line(text: &str) -> String {
    text.replace("\r\n", "\\n").replace(['\r', '\n'], "\\n").replace('\t', "\\t")
}

/// A parameter key in words: `radius` gives "Radius", `useLegacy` "Use legacy".
fn key_words(key: &str) -> String {
    let mut out = String::new();
    for (i, c) in key.chars().enumerate() {
        if i == 0 {
            out.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else if c == '_' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

/// The most items of a list a History line writes: a longer one (the points of a painting stroke
/// run to thousands) is written as its count, so a step's line stays short however long the
/// stroke was, and the packet does not grow with it.
const MAX_LISTED_ITEMS: usize = 16;

/// A parameter value as text: whole numbers without a fraction, text without quotes, a switch as
/// On or Off, a list as its items (or as its count past [`MAX_LISTED_ITEMS`]) and nested settings
/// as `Name: value`, each joined with ", ".
fn readable(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(on) => if *on { "On" } else { "Off" }.to_string(),
        Value::String(text) => text.clone(),
        Value::Number(n) if n.is_i64() || n.is_u64() => n.to_string(),
        // A float's display drops a zero fraction: 1.0 reads "1".
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |f| format!("{f}")),
        Value::Array(items) if items.len() > MAX_LISTED_ITEMS => format!("{} items", items.len()),
        Value::Array(items) => items.iter().map(readable).collect::<Vec<_>>().join(", "),
        Value::Object(map) => map
            .iter()
            .filter(|(key, _)| !key.starts_with('_'))
            .map(|(key, value)| format!("{}: {}", key_words(key), readable(value)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// Detailed's parameters of a step, each `Name: value unit`: the unit is the one the command's
/// parameter doc names, `px` written as "pixels". Keys starting with `_` are bookkeeping and are
/// left out.
fn parameter_lines(id: &str, params: &Value) -> Vec<String> {
    let Some(map) = params.as_object() else { return Vec::new() };
    let schema = photocraft_engine::commands::find(id).and_then(photocraft_engine::param_schema::of);
    map.iter()
        .filter(|(key, _)| !key.starts_with('_'))
        .map(|(key, value)| {
            let unit = schema.and_then(|schema| schema.param(key)).and_then(|param| param.unit()).map(|unit| if unit == "px" { "pixels" } else { unit });
            match unit {
                Some(unit) => format!("{}: {} {unit}", key_words(key), readable(value)),
                None => format!("{}: {}", key_words(key), readable(value)),
            }
        })
        .collect()
}

#[cfg(test)]
mod history_log_metadata_tests;
#[cfg(test)]
mod history_log_tests;
