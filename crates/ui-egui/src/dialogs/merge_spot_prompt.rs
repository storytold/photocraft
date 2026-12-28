//! Merge Spot Channel in the Channels panel menu asks "Flatten layers?" (OK / Cancel) first when the document has more
//! than one layer, as in the reference application (#27563): OK merges the spot channel, which flattens the layers, in
//! one `Merge Spot Channel` step; Cancel and Escape change nothing. A document with one layer merges at once, and
//! `channel.mergeSpot` run directly (automation, the command line, an action) never asks.

use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;

const COMMAND: &str = "channel.mergeSpot";

/// What the question asked about: spot channel `channel` of `document`, in its `revision`. An edit or another
/// document meanwhile makes OK merge nothing.
pub(crate) struct MergeSpot {
    document: u64,
    revision: u64,
    channel: usize,
}

/// Merges spot channel `channel` of the active document: at once when it has one layer, otherwise after the question.
pub(crate) fn merge_or_ask(app: &mut PhotocraftApp, channel: usize) {
    let Some((document, revision, layers)) = app.session.active().map(|st| (st.doc.id.0, st.revision, st.doc.layer_count())) else { return };
    if layers <= 1 {
        let _ = app.run(COMMAND, json!({ "channel": channel }));
        return;
    }
    let prompt = StandardPrompt::custom(tl!("Flatten layers?").to_owned())
        .title(tl!("PhotoCraft").to_owned())
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(MergeSpot { document, revision, channel });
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
    let current = app.session.active().map(|st| (st.doc.id.0, st.revision));
    if current != Some((ask.document, ask.revision)) {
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
