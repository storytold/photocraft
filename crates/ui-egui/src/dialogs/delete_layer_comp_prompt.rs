//! The Layer Comps panel's trash button asks before it deletes a comp (#30484). The command `layerComp.delete` itself
//! never asks.

use craft::behavior::IconId;
#[cfg(not(target_arch = "wasm32"))]
use craft::ui::dialog::DialogId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::DocId;
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;
use crate::panels::{comps_ui, timeline_ui};

/// Its "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "layerComp.delete.confirmation";
const COMMAND: &str = "layerComp.delete";

/// The comp the open question is about. The id counts only at `revision` of this opening of `document`: a deleted
/// comp's id can go to a new one, and a closed document's id to another opening of it. `playing`: the timeline played
/// when the question opened, which stopped it; a No or Escape starts it again.
pub(crate) struct DeleteComp {
    document: DocId,
    opening: Option<u64>,
    revision: u64,
    comp: u32,
    playing: bool,
}

/// The trash button on `comp`: opens the question, or deletes at once after "Don't show again".
pub(crate) fn delete(app: &mut PhotocraftApp, comp: u32) {
    let Some(st) = app.session.active() else { return };
    let Some(name) = st.doc.comp(comp).map(|comp| comp.name.clone()) else { return };
    let asked =
        DeleteComp { document: st.doc.id, opening: app.session.document_serial(st.doc.id), revision: st.revision, comp, playing: app.ui.timeline.playing() };
    if alerts::dismissed(app, PREF) {
        let deleted = run(app, asked);
        return report(app, deleted);
    }
    let prompt = StandardPrompt::custom(crate::i18n::fmt(tl!("Delete the comp \"{name}\"?"), &[("name", &name)]))
        .title(tl!("PhotoCraft").to_owned())
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .dont_show_again()
        .tag(asked);
    // An `Err` is another question already open: this one waits for a new click.
    if alerts::open_prompt(app, prompt).is_ok() {
        // A playing timeline sets its frame all the time, which moves the revision the Yes is judged against. Stopping
        // keeps the playhead at the frame shown and leaves the document as it is; a No plays it again from there.
        timeline_ui::stop(app);
    }
}

/// The `PROMPTS` entry: Yes keeps a ticked "Don't show again" and deletes the comp; any other answer keeps it and
/// plays the timeline again if the question stopped it. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<DeleteComp>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        // Only in the document the playback was stopped in, and as it was left: another one has its own playhead.
        if asked.playing && stale(app, &asked).is_ok() {
            timeline_ui::resume(app, ctx.input(|i| i.time));
        }
        return true;
    }
    match run(app, asked) {
        Ok(()) if answer.skip => alerts::remember_skip(app, PREF),
        deleted => report(app, deleted),
    }
    true
}

/// The command and params the open question `id`'s Yes is judged as by the automation policy; `None` for another dialog.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn command_of(app: &PhotocraftApp, id: DialogId) -> Option<(String, serde_json::Value)> {
    asked_in(app, id).map(|asked| (COMMAND.to_owned(), json!({"comp": asked.comp})))
}

/// Why Yes on the open question `id` cannot delete its comp now. The control channel answers with it and leaves the
/// question open, so it reports no success for a comp that stays. `None` for another dialog or a comp that can go.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn refusal(app: &PhotocraftApp, id: DialogId) -> Option<String> {
    let asked = asked_in(app, id)?;
    stale(app, asked).err().or_else(|| app.session.job_conflict_reason(COMMAND))
}

#[cfg(not(target_arch = "wasm32"))]
fn asked_in(app: &PhotocraftApp, id: DialogId) -> Option<&DeleteComp> {
    alerts::prompt_tag::<DeleteComp>(app).filter(|_| alerts::prompt_tagged::<DeleteComp>(app) == Some(id))
}

fn stale(app: &PhotocraftApp, asked: &DeleteComp) -> Result<(), String> {
    let unchanged = app
        .session
        .active()
        .is_some_and(|st| (st.doc.id, st.revision) == (asked.document, asked.revision) && app.session.document_serial(st.doc.id) == asked.opening);
    if unchanged { Ok(()) } else { Err(tl!("The document changed before the comp could be deleted.").into()) }
}

/// Deletes the comp from the document it was asked about and leaves none selected.
fn run(app: &mut PhotocraftApp, asked: DeleteComp) -> Result<(), String> {
    stale(app, &asked)?;
    app.run(COMMAND, json!({"comp": asked.comp}))?;
    comps_ui::clear_selection(app);
    Ok(())
}

fn report(app: &mut PhotocraftApp, deleted: Result<(), String>) {
    if let Err(error) = deleted {
        alerts::report_error(app, error);
    }
}
