//! The Note tool's alerts: "Delete this note?" (#11788) and "Are you sure you want to delete all
//! notes?" (#11791), as `StandardPrompt`s tagged with the question they ask.

use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{DocId, Note};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

/// The "Don't show again" choice of the delete question, kept with the other dialog preferences.
pub(crate) const DELETE_NOTE_PREF: &str = "notes.delete.confirmation";

/// Which question a prompt asks and which document it applies to.
pub(crate) enum NoteQuestion {
    /// Delete the note at `index` in the original note list.
    Delete {
        /// The document's id.
        document: DocId,
        /// The ordered notes when the confirmation opened.
        notes: Vec<Note>,
        /// The note's index.
        index: usize,
        /// Whether the Notes panel's trash asked, which selects a neighbouring note afterwards.
        from_panel: bool,
    },
    /// Delete every note of `document`.
    ClearAll {
        /// The document's id.
        document: u64,
    },
}

fn report(app: &mut PhotocraftApp, message: String) {
    app.ui.status = message;
    app.ui.status_error = true;
}

/// The note index Delete and Backspace act on: the Note tool is active, a note of the active document
/// is selected and no text is being edited. The tool host adds the focus and modifier rules.
pub(crate) fn deletable(app: &PhotocraftApp) -> Option<usize> {
    let index = super::selected_note(app)?;
    (app.ui.tool == Tool::Note && app.ui.text_edit.is_none()).then_some(index)
}

/// The Note tool's Clear All: asks first; OK deletes every note in one "Delete all Notes" step.
/// Nothing happens without notes in the active document.
pub(crate) fn ask_clear_notes(app: &mut PhotocraftApp) {
    let Some(document) = app.session.active().filter(|s| !s.doc.notes.is_empty()).map(|s| s.doc.id.0) else { return };
    app.framework.dialogs.open(
        StandardPrompt::custom(tl!("Are you sure you want to delete all notes?"))
            .title(tl!("Clear All"))
            .button(PromptChoice::Proceed, tl!("OK"))
            .button(PromptChoice::Cancel, tl!("Cancel"))
            .tag(NoteQuestion::ClearAll { document }),
    );
}

/// Selects what follows the deletion of note `index`: after the panel's trash the note that took its
/// place, or the previous one if it was the last (#31273); after the Delete key nothing.
fn select_after_delete(app: &mut PhotocraftApp, index: usize, from_panel: bool) {
    let left = app.session.active().map_or(0, |s| s.doc.notes.len());
    let next = (from_panel && left > 0).then(|| index.min(left.saturating_sub(1)));
    super::select_note(app, next);
    if let Some(i) = next {
        super::show_note_options(app, i);
    }
}

/// Deletes note `index` of the active document after the alert "Delete this note?", or at once when
/// "Don't show again" was ticked before. `from_panel` says who asks, see [`select_after_delete`].
pub(crate) fn ask_delete_note(app: &mut PhotocraftApp, index: usize, from_panel: bool) {
    let skip = app.session.prefs().dialogs.get(DELETE_NOTE_PREF).and_then(|v| v.get("skip")).and_then(Value::as_bool) == Some(true);
    let Some(state) = app.session.active() else { return };
    if skip {
        match app.run("notes.delete", json!({"index": index})) {
            Ok(_) => select_after_delete(app, index, from_panel),
            Err(e) => report(app, e),
        }
        return;
    }
    let question = NoteQuestion::Delete { document: state.doc.id, notes: state.doc.notes.clone(), index, from_panel };
    app.framework.dialogs.open(
        StandardPrompt::custom(tl!("Delete this note?"))
            .title(tl!("Delete Note"))
            .button(PromptChoice::Proceed, tl!("Yes"))
            .button(PromptChoice::Cancel, tl!("No"))
            .dont_show_again()
            .tag(question),
    );
}

/// The `PROMPTS` entry: acts on the answer of a note question and says whether the prompt was one.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(question) = answer.take_tag::<NoteQuestion>() else { return false };
    if !matches!(answer.choice, PromptChoice::Proceed) {
        return true;
    }
    let done = match question {
        NoteQuestion::Delete { document, notes, index, from_panel } => delete_confirmed(app, document, &notes, index, from_panel, answer.skip),
        NoteQuestion::ClearAll { document } => clear_confirmed(app, document),
    };
    if let Err(message) = done {
        report(app, message);
    }
    true
}

/// OK of the delete question: the note goes (one "Delete Note" step) and "Don't show again" is kept.
fn delete_confirmed(app: &mut PhotocraftApp, document: DocId, notes: &[Note], index: usize, from_panel: bool, skip: bool) -> Result<(), String> {
    // Notes have positional indices. A still-valid index can point to a different note after an edit.
    if app.session.active().is_none_or(|s| s.doc.id != document || index >= s.doc.notes.len() || s.doc.notes.as_slice() != notes) {
        return Err(tl!("The document or its notes changed. Please delete the note again.").into());
    }
    app.run("notes.delete", json!({"index": index}))?;
    select_after_delete(app, index, from_panel);
    if skip {
        app.session.edit_prefs(|prefs| {
            prefs.dialogs.insert(DELETE_NOTE_PREF.into(), json!({"skip": true}));
        });
        if let Err(error) = crate::prefs_ui::save_preferences(app) {
            report(app, crate::i18n::fmt(tl!("Note deleted, but the preference could not be saved: {error}"), &[("error", &error)]));
        }
    }
    Ok(())
}

/// OK of Clear All: every note goes in one step, nothing stays selected, and the options bar shows the
/// tool defaults again (a selected note had put its author and colour there).
fn clear_confirmed(app: &mut PhotocraftApp, document: u64) -> Result<(), String> {
    if app.session.active().map(|s| s.doc.id.0) != Some(document) {
        return Err(tl!("The document changed. Please choose Clear All again.").into());
    }
    app.run("notes.delete", json!({"all": true}))?;
    super::select_note(app, None);
    app.ui.analysis.restore_note_defaults();
    Ok(())
}

#[cfg(test)]
#[path = "../note_delete_key_tests.rs"]
mod note_delete_key_tests;

#[cfg(test)]
#[path = "../note_clear_all_tests.rs"]
mod note_clear_all_tests;
