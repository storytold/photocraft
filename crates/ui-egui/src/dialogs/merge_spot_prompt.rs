//! Merge Spot Channel in the Channels panel menu asks "Flatten layers?" (OK / Cancel) first when the document has more
//! than one layer, as in the reference application (#27563): OK merges the spot channel, which flattens the layers, in
//! one `Merge Spot Channel` step; Cancel and Escape change nothing. A document with one layer merges at once, and
//! `channel.mergeSpot` run directly (automation, the command line, an action) never asks.

use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;

const COMMAND: &str = "channel.mergeSpot";

/// What the question asked about: spot channel `channel` of the active document, as [`asked`] reads it. An edit, another
/// document, or a switch away and back meanwhile makes OK merge nothing.
pub(crate) struct MergeSpot {
    asked: Asked,
    channel: usize,
}

/// The active document's ID, its admission serial (`Session::document_serial`: a document reopened with the same ID is
/// another), its revision, and the session's active generation, which changes with every switch of the active
/// document, also away and back.
type Asked = (u64, Option<u64>, u64, u64);

fn asked(app: &PhotocraftApp) -> Option<Asked> {
    let generation = app.session.active_generation();
    app.session.active().map(|st| (st.doc.id.0, app.session.document_serial(st.doc.id), st.revision, generation))
}

/// Merges spot channel `channel` of the active document: at once when it has one layer, or when the merge is refused
/// (it then refuses as without the question), otherwise after the question.
pub(crate) fn merge_or_ask(app: &mut PhotocraftApp, channel: usize) {
    let params = json!({ "channel": channel });
    // Every layer counts, also two that share an ID.
    let layers = app.session.active().map_or(0, |st| st.doc.walk().len());
    let Some(asked) = asked(app) else { return };
    if layers <= 1 || app.session.disabled_reason_with(COMMAND, &params).is_some() {
        let _ = app.run(COMMAND, params);
        return;
    }
    let prompt = StandardPrompt::custom(tl!("Flatten layers?").to_owned())
        .title(tl!("PhotoCraft").to_owned())
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(MergeSpot { asked, channel });
    if alerts::open_prompt(app, prompt).is_err() {
        alerts::report_error(app, tl!("Answer the open question first, then merge the spot channel again."));
    }
}

/// The `PROMPTS` entry: OK merges the spot channel; Cancel changes nothing. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<MergeSpot>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if asked(app) != Some(ask.asked) {
        alerts::report_error(app, tl!("The document changed. Choose Merge Spot Channel again."));
        return true;
    }
    // As the menu runs it: the Layers and History panels show the new layer and step.
    let revealed = crate::layer_reveal::mark(app);
    let history = crate::panels::history::mark(app);
    let result = app.run(COMMAND, json!({ "channel": ask.channel }));
    crate::layer_reveal::file(app, revealed);
    crate::panels::history::file(app, history);
    if let Err(error) = result {
        alerts::report_error(app, error);
    }
    true
}
