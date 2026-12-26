//! The Layer Comps panel's trash button asks before it deletes a comp (#30484). The command `layerComp.delete` itself
//! never asks.

use craft::behavior::IconId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::DocId;
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;
use crate::panels::comps_ui;

/// Its "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "layerComp.delete.confirmation";

/// The comp the open question is about. The id counts only at `revision` of this opening of `document`: a deleted
/// comp's id can go to a new one, and a closed document's id to another opening of it.
pub(crate) struct DeleteComp {
    document: DocId,
    opening: Option<u64>,
    revision: u64,
    comp: u32,
}

/// The trash button on `comp`: opens the question, or deletes at once after "Don't show again".
pub(crate) fn delete(app: &mut PhotocraftApp, comp: u32) {
    let Some(st) = app.session.active() else { return };
    let Some(name) = st.doc.comp(comp).map(|comp| comp.name.clone()) else { return };
    let asked = DeleteComp { document: st.doc.id, opening: app.session.document_serial(st.doc.id), revision: st.revision, comp };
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
    let _ = alerts::open_prompt(app, prompt);
}

/// The `PROMPTS` entry: Yes keeps a ticked "Don't show again" and deletes the comp. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<DeleteComp>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    match run(app, asked) {
        Ok(()) if answer.skip => alerts::remember_skip(app, PREF),
        deleted => report(app, deleted),
    }
    true
}

/// Deletes the comp from the document it was asked about and leaves none selected.
fn run(app: &mut PhotocraftApp, asked: DeleteComp) -> Result<(), String> {
    let unchanged = app
        .session
        .active()
        .is_some_and(|st| (st.doc.id, st.revision) == (asked.document, asked.revision) && app.session.document_serial(st.doc.id) == asked.opening);
    if !unchanged {
        return Err(tl!("The document changed before the comp could be deleted.").into());
    }
    app.run("layerComp.delete", json!({"comp": asked.comp}))?;
    comps_ui::clear_selection(app);
    Ok(())
}

fn report(app: &mut PhotocraftApp, deleted: Result<(), String>) {
    if let Err(error) = deleted {
        alerts::report_error(app, error);
    }
}
