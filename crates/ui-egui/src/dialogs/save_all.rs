//! File › Save All (#20217): File › Save for every document with unsaved changes, one after
//! another in tab order, then a report of what was saved.
//!
//! A save can wait on the user (the Save dialog of a document with no file of its own, a format's
//! options, the question when another app changed the file) or on its background write. egui is
//! immediate-mode, so the run is parked in [`Run`] and [`take`] starts the next save only once the
//! last one has finished. A cancelled or failed save leaves that document unsaved and the run goes
//! on with the rest; the report names every document still unsaved.
//!
//! Save All is not recorded into an action: each save would record as File › Save without the tab
//! switch before it, so playback would save one document again and again. While an action is
//! recorded, the run takes each of its saves back out of the journal as soon as the save journals
//! it (right after `file.save` returns, the Save dialog's answer or a format prompt's), and says so.

use photocraft_doc::DocId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::notices::Tone;

/// The command id, a shell command like File › Save.
pub const COMMAND: &str = "file.saveAll";

/// A Save All under way.
pub struct Run {
    /// Documents still to save, in tab order.
    queue: Vec<DocId>,
    /// The document whose save has started and is not judged yet.
    current: Option<DocId>,
    /// The tab that was active when the run started, shown again at the end.
    active: Option<DocId>,
    /// `active` when another run (an Opened Files Batch waiting on a question) was only visiting it as this one
    /// started: it stays uncounted at the end.
    active_visited: Option<DocId>,
    /// Whether that tab is shown again already ([`show_first_tab`]).
    returned: bool,
    /// The journal's length when the current save started: a save that wrote journals a step.
    journal: usize,
    /// The current document's revision when its save started, the one the save writes: the job
    /// locks the document, and the Save dialog and format prompts are modal.
    revision: u64,
    /// Whether the current save journaled its step, which [`note_saves`] may have taken out since.
    wrote: bool,
    /// Why the current save failed once `file.save` had returned, as reported to [`failed`].
    error: Option<String>,
    /// Whether the current save wrote only a copy ([`writes_copy`]): a flat file, or TIFF with
    /// the layers discarded, which leaves the document unsaved.
    copy: bool,
    /// Whether the user was told that Save All is not recorded.
    told: bool,
    /// The documents saved so far, each with the revision written where the platform could not
    /// confirm the write (a web download, which leaves the document marked unsaved).
    saved: Vec<(DocId, Option<u64>)>,
    /// The documents left unsaved, each with its line in the report: its name, and why when its
    /// save failed.
    unsaved: Vec<(DocId, String)>,
}

fn index_of(app: &PhotocraftApp, id: DocId) -> Option<usize> {
    app.session.documents().iter().position(|d| d.doc.id == id)
}

/// Whether Save All has anything to do: no run going, a way to write documents, and a document
/// with unsaved changes.
pub(crate) fn enabled(app: &PhotocraftApp) -> bool {
    app.save_all.is_none() && app.services.export.is_some() && app.session.documents().iter().any(|d| !d.at_saved_revision())
}

/// Starts saving every document with unsaved changes, so not one that is only held; the reply counts them. The saves themselves
/// run from [`take`], the first one right away.
pub(crate) fn start(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<Value, String> {
    if app.save_all.is_some() {
        return Err(tl!("Save All is already saving the open documents").into());
    }
    // Each save writes a document back over its own file, so automation is judged as for File › Save.
    crate::discard_ui::authorize_save(app, false).map_err(|error| error.to_string())?;
    let queue: Vec<DocId> = app.session.documents().iter().filter(|d| !d.at_saved_revision()).map(|d| d.doc.id).collect();
    let count = queue.len();
    if count > 0 {
        let active = app.session.active().map(|d| d.doc.id);
        app.save_all = Some(Run {
            queue,
            current: None,
            active,
            active_visited: app.session.visited_active(),
            returned: false,
            journal: 0,
            revision: 0,
            wrote: false,
            error: None,
            copy: false,
            told: false,
            saved: Vec::new(),
            unsaved: Vec::new(),
        });
        take(app, ctx);
    }
    Ok(json!({"documents": count}))
}

/// The run's turn each pass (a `TAKERS` row): judges the save that finished and starts the next
/// one, or reports once none is left. It waits while a save is still asking or writing, and while
/// the unsaved-changes prompt is up, so the two never save the same document at once.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    // A save journals its step once it writes, maybe a while before the run can judge it (a
    // background write): take it out of a recording at once, before stopping the recording can
    // commit it.
    note_current_save(app);
    if app.save_all.is_none()
        || app.discard.is_some()
        || app.file_dialog_open()
        || app.save_options_open()
        || app.saving()
        || crate::dialogs::alerts::prompt_tagged::<crate::disk_change_prompt::HeldSave>(app).is_some()
    {
        // Nothing else may ask for a pass once the save is done (a format prompt's Cancel, a
        // background write ending), so look again shortly while the run waits.
        if app.save_all.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        return;
    }
    if let Some(doc) = app.save_all.as_mut().and_then(|run| run.current.take()) {
        judge(app, doc);
    }
    // A document held until an earlier save hears whether it lives in the file written is saved once that is known, after
    // the others; and only then is the report right. One whose file cannot be read is not waited for: its save asks for a name.
    let Some(run) = app.save_all.as_mut() else { return };
    match run.queue.iter().position(|&doc| !app.other_files.awaits(doc)) {
        Some(next) => {
            let doc = run.queue.remove(next);
            // The tab the user turned to during a wait is the one to come back to after this save.
            if std::mem::take(&mut run.returned) {
                (run.active, run.active_visited) = (app.session.active().map(|d| d.doc.id), app.session.visited_active());
            }
            ctx.request_repaint();
            save(app, ctx, doc);
        }
        None => {
            let held = app.other_files.any_awaited();
            // Before the wait, in which the user may turn to another tab.
            show_first_tab(app);
            // Esc ends the run, which reports the held documents with edits, and those it saved, as not saved.
            if held.is_none_or(|held| app.wait_for_held(held)) {
                ctx.request_repaint();
                finish(app);
            }
        }
    }
}

/// Shows the tab that was active before the run's saves again, once: a tab the user turns to after that stays.
fn show_first_tab(app: &mut PhotocraftApp) {
    if let Some(run) = app.save_all.as_mut().filter(|run| !run.returned) {
        run.returned = true;
        // Once that tab has closed, the one used most recently: the run's own visits don't count as use.
        app.session.return_from_visits(run.active, run.active_visited);
    }
}

/// Counts the finished save of `doc`: saved once nothing is left unsaved, or, where the platform
/// can't confirm a write (a web download leaves the document marked unsaved), once the save
/// journaled a written step that wasn't only a copy, so a cancelled dialog or format prompt, or a
/// download that dropped the layers, doesn't count. A document closed meanwhile counts as neither.
fn judge(app: &mut PhotocraftApp, doc: DocId) {
    note_saves(app);
    let Some((wrote, copy, revision)) = app.save_all.as_ref().map(|run| (run.wrote, run.copy, run.revision)) else { return };
    let Some(i) = index_of(app, doc) else { return };
    let st = &app.session.documents()[i];
    // The revision the save wrote, not the current one: "Save Document" script events run after
    // the write and may have edited the document since.
    let (name, clean) = (st.doc.name.clone(), st.at_saved_revision());
    let unconfirmed = app.services.write_unconfirmed;
    let Some(run) = app.save_all.as_mut() else { return };
    if clean {
        run.saved.push((doc, None));
    } else if unconfirmed && wrote && !copy {
        run.saved.push((doc, Some(revision)));
    } else {
        let line = match run.error.take() {
            Some(error) => crate::i18n::fmt(tl!("{name}: {error}"), &[("name", &name), ("error", &error)]),
            None => name,
        };
        run.unsaved.push((doc, line));
    }
}

/// A save of `doc` failed after `file.save` had returned: the Save dialog's answer, a format
/// prompt's, Replace in the disk-change prompt, or its background write. While it is the run's
/// current save, the report gives `error` as the reason.
pub(crate) fn failed(app: &mut PhotocraftApp, doc: DocId, error: &str) {
    if let Some(run) = app.save_all.as_mut().filter(|run| run.current == Some(doc)) {
        run.error = Some(error.to_owned());
    }
}

/// A save of `doc` writes only a copy (a flat file, or TIFF with its layers discarded): while it
/// is the run's current save, a web download of it doesn't count as saving the document.
pub(crate) fn writes_copy(app: &mut PhotocraftApp, doc: DocId) {
    if let Some(run) = app.save_all.as_mut().filter(|run| run.current == Some(doc)) {
        run.copy = true;
    }
}

/// When a step of the run's save of `doc` left the Save dialog open, the answer's failure goes to
/// [`failed`]. Tied to `doc` here: the answer runs on it without making it the active tab, which
/// may be another document by then (a background open activates its tab).
pub(crate) fn follow_dialog(app: &mut PhotocraftApp, doc: DocId) {
    if !app.save_all.as_ref().is_some_and(|run| run.current == Some(doc)) {
        return;
    }
    app.after_file_dialog(move |app, r| {
        if let Err(e) = &r
            && e != crate::file_dialog::CANCELLED
        {
            failed(app, doc, e);
        }
        r
    });
}

/// The steps a File › Save journals: an Edit Contents document saves back into its smart object.
fn is_save(id: &str) -> bool {
    matches!(id, "file.save" | "file.saveAs" | "layer.smartObjects.saveContents")
}

/// [`note_saves`] while a save of the run is under way: each pass, and once the Save dialog's or
/// a format prompt's answer has run, which come after the run's own turn in the pass, so nothing
/// can save or stop the recording first.
pub(crate) fn note_current_save(app: &mut PhotocraftApp) {
    if app.save_all.as_ref().is_some_and(|run| run.current.is_some()) {
        note_saves(app);
    }
}

/// Notes whether the current save journaled its step and, while an action is recorded, takes that
/// step back out of the journal, so it isn't recorded (see the module doc); the first time, a
/// notice says so. The run looks right after each place its save can journal, so its step is the
/// newest save there; once found, later saves are the user's own (File › Save on another tab while
/// this one writes in the background) and stay, as do steps from before the recording started.
/// The one exception: a save that goes on from its smart object to the Save dialog (see [`save`])
/// starts looking again for the dialog's answer.
fn note_saves(app: &mut PhotocraftApp) {
    let Some(from) = app.save_all.as_ref().filter(|run| !run.wrote).map(|run| run.journal) else { return };
    let Some(at) = app.session.journal.iter().enumerate().skip(from).rfind(|(_, (id, _))| is_save(id)).map(|(at, _)| at) else { return };
    let recorded = app.session.recording.target.is_some_and(|(start, _)| at >= start);
    if recorded {
        app.session.journal.remove(at);
    }
    let Some(run) = app.save_all.as_mut() else { return };
    run.wrote = true;
    if recorded && !std::mem::replace(&mut run.told, true) {
        let line = tl!("Its saves are left out of the action being recorded. Record File › Save on each document instead.").to_string();
        crate::notices::post(app, tl!("Save All is not recorded"), vec![line], Tone::Neutral, None);
    }
}

/// Starts File › Save on `doc`, unless it was closed or saved since the run started.
fn save(app: &mut PhotocraftApp, ctx: &egui::Context, doc: DocId) {
    let Some(i) = index_of(app, doc).filter(|&i| !app.session.documents()[i].at_saved_revision()) else { return };
    let (name, revision) = (app.session.documents()[i].doc.name.clone(), app.session.documents()[i].revision);
    app.session.visit(i);
    if let Some(run) = app.save_all.as_mut() {
        run.journal = app.session.journal.len();
        run.revision = revision;
        run.wrote = false;
        run.error = None;
        run.copy = false;
        // Already while `file.save` runs, which can write a copy right away.
        run.current = Some(doc);
    }
    let result = crate::menus::invoke_unguarded(app, ctx, "file.save", json!({}));
    note_saves(app);
    // Contents with a file of their own save into their smart object first (journaled, taken out
    // just now) and then open the Save dialog for that file: its answer journals a second step,
    // which is looked for anew. A cancelled dialog leaves the save unwritten.
    let dialog_open = app.file_dialog_open();
    let journal = app.session.journal.len();
    let Some(run) = app.save_all.as_mut() else { return };
    if dialog_open && result.is_ok() {
        run.wrote = false;
        run.journal = journal;
    }
    match result {
        Ok(_) => follow_dialog(app, doc),
        // Backing out of the Save dialog skips the document.
        Err(e) if e == crate::file_dialog::CANCELLED => {
            run.current = None;
            run.unsaved.push((doc, name));
        }
        Err(e) => {
            run.current = None;
            run.unsaved.push((doc, crate::i18n::fmt(tl!("{name}: {error}"), &[("name", &name), ("error", &e)])));
        }
    }
}

/// Ends the run: shows the tab that was active before it (or, if that one closed, the last used one), and says what was saved and what not.
/// The report is of the documents open now: any that has unsaved changes again is named, whether
/// a later save took its file (#6597, also from a document that had nothing to save) or it was
/// edited meanwhile, or a document saved in the run is still held for the answer about its file (Esc
/// ended the wait); one saved since its own save in the run failed, and a closed one, are left
/// out. A download the platform couldn't confirm counts as saved while its document holds the
/// revision it wrote.
fn finish(app: &mut PhotocraftApp) {
    show_first_tab(app);
    let Some(mut run) = app.save_all.take() else { return };
    // A document closed since its save was written, so it counts.
    // One still held, as Esc ended the wait for its file, may have been written over by a later save: not known to be saved.
    let kept = |app: &PhotocraftApp, (doc, revision): (DocId, Option<u64>)| {
        index_of(app, doc)
            .map(|i| &app.session.documents()[i])
            .is_none_or(|st| !st.file_in_question && revision.map_or(st.at_saved_revision(), |r| st.revision == r))
    };
    let unconfirmed = app.services.write_unconfirmed;
    let started = run.saved.iter().filter(|&&(doc, rev)| rev.is_some() || kept(app, (doc, rev))).count();
    let saved = run.saved.iter().filter(|&&saved| kept(app, saved)).count();
    run.unsaved.retain(|&(doc, _)| index_of(app, doc).is_some_and(|i| !app.session.documents()[i].at_saved_revision()));
    for st in app.session.documents() {
        let id = st.doc.id;
        let downloaded = run.saved.contains(&(id, Some(st.revision)));
        // A document this run saved, whose file is in question since.
        let unknown = st.file_in_question && run.saved.iter().any(|&(doc, _)| doc == id);
        if (unknown || (!st.at_saved_revision() && !downloaded)) && !run.unsaved.iter().any(|(doc, _)| *doc == id) {
            run.unsaved.push((id, st.doc.name.clone()));
        }
    }
    if run.unsaved.is_empty() {
        let count = if unconfirmed { started } else { saved }.to_string();
        let template = if unconfirmed { tl!("Downloads started: {saved}") } else { tl!("Documents saved: {saved}") };
        app.ui.status = crate::i18n::fmt(template, &[("saved", &count)]);
        app.ui.status_error = false;
        return;
    }
    let (status, title) = if unconfirmed {
        let started = started.to_string();
        let edited_after = run.unsaved.iter().filter(|&&(doc, _)| run.saved.iter().any(|&(d, _)| d == doc)).count();
        let not_downloaded = run.unsaved.len().saturating_sub(edited_after);
        match (not_downloaded, edited_after) {
            (0, edited) => {
                let edited = edited.to_string();
                (
                    crate::i18n::fmt(tl!("Downloads started: {saved}. Unsaved changes: {unsaved}"), &[("saved", &started), ("unsaved", &edited)]),
                    tl!("Some documents have unsaved changes"),
                )
            }
            (missing, 0) => {
                let missing = missing.to_string();
                (
                    crate::i18n::fmt(tl!("Downloads started: {saved}. Not downloaded: {unsaved}"), &[("saved", &started), ("unsaved", &missing)]),
                    tl!("Some documents were not downloaded"),
                )
            }
            (missing, edited) => {
                let (missing, edited) = (missing.to_string(), edited.to_string());
                (
                    crate::i18n::fmt(
                        tl!("Downloads started: {saved}. Not downloaded: {missing}. Unsaved changes: {unsaved}"),
                        &[("saved", &started), ("missing", &missing), ("unsaved", &edited)],
                    ),
                    tl!("Some documents were not downloaded or have unsaved changes"),
                )
            }
        }
    } else {
        let (saved, unsaved) = (saved.to_string(), run.unsaved.len().to_string());
        (
            crate::i18n::fmt(tl!("Documents saved: {saved}. Not saved: {unsaved}"), &[("saved", &saved), ("unsaved", &unsaved)]),
            tl!("Some documents were not saved"),
        )
    };
    app.ui.status = status;
    app.ui.status_error = true;
    let lines = run.unsaved.into_iter().map(|(_, line)| line).collect();
    crate::notices::post(app, title, lines, Tone::Bad, None);
}

#[cfg(test)]
#[path = "save_all_tests.rs"]
mod tests;
