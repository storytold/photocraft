//! Image › Mode › 8 Bits/Channel and 16 Bits/Channel of a layered RGB 32-bit document ask whether to merge the layers
//! first (#30427), as the reference application does: Merge (the default) merges them into one layer before the
//! conversion, Don't Merge converts every layer as it is, and Cancel or Escape changes nothing. Either answer is one
//! history step. A Grayscale document, a lone layer and a run with params (scripts, actions, agents, the control
//! channel's `engine.execute`) are not asked; params pass the choice as `merge`.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{ColorMode, DocId, SampleType};
use serde_json::json;

use super::{alerts, mode_change_vibrance};
use crate::PhotocraftApp;

/// PhotoCraft's own wording of the reference application's question.
const QUESTION: &str =
    "Merge the layers before reducing the bit depth? Merging keeps the look of the 32-bit image; not merging converts each layer on its own.";

/// The question open and what it was asked for.
struct DepthMergeAsk {
    document: DocId,
    revision: u64,
    command: String,
}

/// Opens the question for `command` on the active document; `None` when it asks nothing and the command runs as it is.
pub(crate) fn ask(app: &mut PhotocraftApp, command: &str) -> Option<Result<DialogId, String>> {
    if !matches!(command, "image.mode.bits8" | "image.mode.bits16") {
        return None;
    }
    let state = app.session.active()?;
    let doc = &state.doc;
    // Grayscale and a lone layer were not measured and keep converting at once.
    if doc.depth != SampleType::F32 || doc.mode != ColorMode::Rgb || doc.layer_count() <= 1 {
        return None;
    }
    let prompt = StandardPrompt::custom(tl!(QUESTION))
        .title(tl!("PhotoCraft"))
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("Merge"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .button(PromptChoice::Alternate, tl!("Don't Merge"))
        .tag(DepthMergeAsk { document: doc.id, revision: state.revision, command: command.into() });
    Some(alerts::open_prompt(app, prompt).map_err(|_| tl!("Close the current confirmation before changing modes.").into()))
}

/// The `PROMPTS` entry: Merge and Don't Merge convert, Cancel changes nothing. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<DepthMergeAsk>() else { return false };
    let merge = match answer.choice {
        PromptChoice::Proceed => true,
        PromptChoice::Alternate => false,
        _ => return true,
    };
    if let Err(error) = mode_change_vibrance::unchanged(app, ask.document, ask.revision) {
        alerts::report_error(app, error);
        return true;
    }
    let result = mode_change_vibrance::convert(app, &ask.command, json!({"merge": merge}));
    alerts::report(app, result.map_err(|error| error.to_string()));
    true
}
