//! The Layer Comps panel's trash button asks before it deletes a comp (#30484). The command `layerComp.delete` itself
//! never asks.

use craft::behavior::IconId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{DocId, LayerComp};
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;
use crate::panels::comps_ui;

/// Its "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "layerComp.delete.confirmation";

/// The comp the open question is about, as it was then: a deleted comp's id can go to a new one.
pub(crate) struct DeleteComp {
    document: DocId,
    comp: LayerComp,
}

/// The trash button on `comp`: opens the question, or deletes at once after "Don't show again".
pub(crate) fn delete(app: &mut PhotocraftApp, comp: u32) {
    let Some(doc) = app.session.active().map(|st| &st.doc) else { return };
    let Some(comp) = doc.comp(comp).cloned() else { return };
    let name = comp.name.clone();
    let asked = DeleteComp { document: doc.id, comp };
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
    let unchanged = app.session.active().is_some_and(|st| st.doc.id == asked.document && st.doc.comp(asked.comp.id) == Some(&asked.comp));
    if !unchanged {
        return Err(tl!("The document changed before the comp could be deleted.").into());
    }
    app.run("layerComp.delete", json!({"comp": asked.comp.id}))?;
    comps_ui::clear_selection(app);
    Ok(())
}

fn report(app: &mut PhotocraftApp, deleted: Result<(), String>) {
    if let Err(error) = deleted {
        alerts::report_error(app, error);
    }
}
