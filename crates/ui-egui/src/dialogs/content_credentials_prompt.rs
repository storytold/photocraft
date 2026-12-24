//! The question before the document tab's menu turns Content Credentials off (#27779).

use craft::behavior::IconId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::DocId;
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;

/// The document the question is about. Its place in the list can change before the answer, its id can't.
pub(crate) struct DisableFor(DocId);

/// Asks whether to turn Content Credentials off for the open document `doc`.
pub(crate) fn ask(app: &mut PhotocraftApp, doc: DocId) {
    let Some(name) = app.session.documents().iter().find(|st| st.doc.id == doc).map(|st| st.doc.name.clone()) else { return };
    // Named, since the clicked tab's document may not be the one on the canvas.
    let prompt = StandardPrompt::custom(crate::i18n::fmt(tl!("Turn off Content Credentials for “{name}”?"), &[("name", &name)]))
        .title(tl!("Content Credentials"))
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("Yes"))
        .button(PromptChoice::Cancel, tl!("No"))
        .tag(DisableFor(doc));
    if alerts::open_prompt(app, prompt).is_err() {
        alerts::report_error(app, tl!("Answer the open question first, then turn off Content Credentials again.").to_owned());
    }
}

/// The `PROMPTS` entry: Yes turns them off, No and Escape change nothing. `false` for another prompt's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(DisableFor(doc)) = answer.take_tag::<DisableFor>() else { return false };
    if answer.choice == PromptChoice::Proceed
        && let Some(index) = crate::canvas::tabs::document_index(app, doc)
        && let Err(error) = crate::menus::invoke(app, ctx, "file.setContentCredentials", json!({"document": index, "enabled": false}))
    {
        alerts::report_error(app, error);
    }
    true
}
