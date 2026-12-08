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
//! it, and says so.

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
    /// The journal's length when the current save started: a save that wrote journals a step.
    journal: usize,
    /// Whether the current save journaled a step, which [`note_saves`] may have taken out since.
    wrote: bool,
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

/// Whether Save All has anything to do: no run going, and a document with unsaved changes.
pub(crate) fn enabled(app: &PhotocraftApp) -> bool {
    app.save_all.is_none() && app.services.export.is_some() && app.session.documents().iter().any(|d| d.is_dirty())
}

/// Starts saving every document with unsaved changes; the reply counts them. The saves themselves
/// run from [`take`], the first one right away.
pub(crate) fn start(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<Value, String> {
    if app.save_all.is_some() {
        return Err(tl!("Save All is already saving the open documents").into());
    }
    // Each save writes a document back over its own file, so automation is judged as for File › Save.
    crate::discard_ui::authorize_save(app, false)?;
    let queue: Vec<DocId> = app.session.documents().iter().filter(|d| d.is_dirty()).map(|d| d.doc.id).collect();
    let count = queue.len();
    if count > 0 {
        let active = app.session.active().map(|d| d.doc.id);
        app.save_all = Some(Run { queue, current: None, active, journal: 0, wrote: false, told: false, saved: Vec::new(), unsaved: Vec::new() });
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
    if app.save_all.as_ref().is_some_and(|run| run.current.is_some()) {
        note_saves(app);
    }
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
    ctx.request_repaint();
    if let Some(doc) = app.save_all.as_mut().and_then(|run| run.current.take()) {
        judge(app, doc);
    }
    let next = app.save_all.as_mut().and_then(|run| (!run.queue.is_empty()).then(|| run.queue.remove(0)));
    match next {
        Some(doc) => save(app, ctx, doc),
        None => finish(app),
    }
}

/// Counts the finished save of `doc`: saved once nothing is left unsaved, or, where the platform
/// can't confirm a write (a web download leaves the document marked unsaved), once the save
/// journaled a written step, so a cancelled dialog or format prompt doesn't count. A document
/// closed meanwhile counts as neither.
fn judge(app: &mut PhotocraftApp, doc: DocId) {
    note_saves(app);
    let Some(wrote) = app.save_all.as_ref().map(|run| run.wrote) else { return };
    let Some(i) = index_of(app, doc) else { return };
    let st = &app.session.documents()[i];
    let (name, clean, revision) = (st.doc.name.clone(), !st.is_dirty(), st.revision);
    let unconfirmed = app.services.write_unconfirmed;
    let Some(run) = app.save_all.as_mut() else { return };
    if clean {
        run.saved.push((doc, None));
    } else if unconfirmed && wrote {
        run.saved.push((doc, Some(revision)));
    } else {
        run.unsaved.push((doc, name));
    }
}

fn is_save(id: &str) -> bool {
    matches!(id, "file.save" | "file.saveAs")
}

/// Notes whether the current save journaled its step and, while an action is recorded, takes the
/// saves journaled since the save started back out of the journal, so they aren't recorded (see
/// the module doc); the first time, a notice says so. Steps journaled before the recording
/// started are not its own and stay.
fn note_saves(app: &mut PhotocraftApp) {
    let Some(from) = app.save_all.as_ref().map(|run| run.journal) else { return };
    if !app.session.journal.get(from..).is_some_and(|steps| steps.iter().any(|(id, _)| is_save(id))) {
        return;
    }
    let mut removed = false;
    if let Some((start, _)) = app.session.recording.target {
        let from = from.max(start);
        let mut at = 0;
        app.session.journal.retain(|(id, _)| {
            let keep = at < from || !is_save(id);
            removed |= !keep;
            at += 1;
            keep
        });
    }
    let Some(run) = app.save_all.as_mut() else { return };
    run.wrote = true;
    if removed && !std::mem::replace(&mut run.told, true) {
        let line = tl!("Its saves are left out of the action being recorded. Record File › Save on each document instead.").to_string();
        crate::notices::post(app, tl!("Save All is not recorded"), vec![line], Tone::Neutral, None);
    }
}

/// Starts File › Save on `doc`, unless it was closed or saved since the run started.
fn save(app: &mut PhotocraftApp, ctx: &egui::Context, doc: DocId) {
    let Some(i) = index_of(app, doc).filter(|&i| app.session.documents()[i].is_dirty()) else { return };
    let name = app.session.documents()[i].doc.name.clone();
    app.session.set_active(i);
    if let Some(run) = app.save_all.as_mut() {
        run.journal = app.session.journal.len();
        run.wrote = false;
    }
    let result = crate::menus::invoke_unguarded(app, ctx, "file.save", json!({}));
    note_saves(app);
    let Some(run) = app.save_all.as_mut() else { return };
    match result {
        Ok(_) => run.current = Some(doc),
        // Backing out of the Save dialog skips the document.
        Err(e) if e == crate::file_dialog::CANCELLED => run.unsaved.push((doc, name)),
        Err(e) => run.unsaved.push((doc, crate::i18n::fmt(tl!("{name}: {error}"), &[("name", &name), ("error", &e)]))),
    }
}

/// Ends the run: shows the tab that was active before it, and says what was saved and what not.
/// The report is of the documents open now: any that has unsaved changes again is named, whether
/// a later save took its file (#6597, also from a document that had nothing to save) or it was
/// edited meanwhile; one saved since its own save in the run failed, and a closed one, are left
/// out. A download the platform couldn't confirm counts as saved while its document holds the
/// revision it wrote.
fn finish(app: &mut PhotocraftApp) {
    let Some(mut run) = app.save_all.take() else { return };
    if let Some(i) = run.active.and_then(|doc| index_of(app, doc)) {
        app.session.set_active(i);
    }
    // A document closed since its save was written, so it counts.
    let kept = |app: &PhotocraftApp, (doc, revision): (DocId, Option<u64>)| {
        index_of(app, doc).map(|i| &app.session.documents()[i]).is_none_or(|st| revision.map_or(!st.is_dirty(), |r| st.revision == r))
    };
    let saved = run.saved.iter().filter(|&&saved| kept(app, saved)).count();
    run.unsaved.retain(|&(doc, _)| index_of(app, doc).is_some_and(|i| app.session.documents()[i].is_dirty()));
    for st in app.session.documents() {
        let id = st.doc.id;
        let downloaded = run.saved.contains(&(id, Some(st.revision)));
        if st.is_dirty() && !downloaded && !run.unsaved.iter().any(|(doc, _)| *doc == id) {
            run.unsaved.push((id, st.doc.name.clone()));
        }
    }
    let saved = saved.to_string();
    if run.unsaved.is_empty() {
        app.ui.status = crate::i18n::fmt(tl!("Documents saved: {saved}"), &[("saved", &saved)]);
        app.ui.status_error = false;
        return;
    }
    let unsaved = run.unsaved.len().to_string();
    app.ui.status = crate::i18n::fmt(tl!("Documents saved: {saved}. Not saved: {unsaved}"), &[("saved", &saved), ("unsaved", &unsaved)]);
    app.ui.status_error = true;
    let lines = run.unsaved.into_iter().map(|(_, line)| line).collect();
    crate::notices::post(app, tl!("Some documents were not saved"), lines, Tone::Bad, None);
}

#[cfg(test)]
#[path = "save_all_tests.rs"]
mod tests;
