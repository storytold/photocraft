//! Properties › Document: a canvas size with a shorter side first asks whether to cut the canvas (#30112). Proceed (the
//! default), Cancel and a "Don't show again" box kept with the other dialog preferences. `image.canvasSize` itself never
//! asks, so scripts, actions and automation don't wait, nor does the Image › Canvas Size dialog.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{DocId, Document};
use serde_json::Value;

use super::alerts;
use crate::PhotocraftApp;

/// Its "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "properties.canvasSize.clipping";

const COMMAND: &str = "image.canvasSize";

/// The document the open question is about, its edit count then, and the size asked for.
pub(crate) struct CanvasClipAsk {
    document: DocId,
    revision: u64,
    size: Value,
}

/// Asks before the panel's command `id` runs, if it is a canvas size that cuts the canvas; `false` when it can run
/// right away. A size the document refuses now is left to the command's own error.
pub(crate) fn ask(app: &mut PhotocraftApp, id: &str, params: &Value) -> bool {
    if id != COMMAND || alerts::dismissed(app, PREF) || !crate::menus::is_enabled(app, id) {
        return false;
    }
    let Some(st) = app.session.active().filter(|st| cuts(&st.doc, params)) else { return false };
    let prompt = StandardPrompt::custom(
        tl!("The new canvas is smaller than the current one, so part of the image will be cut off. Resize the canvas anyway?").to_owned(),
    )
    .title(tl!("Canvas Size").to_owned())
    .icon(IconId::new("warning"))
    .button(PromptChoice::Proceed, tl!("Proceed").to_owned())
    .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
    .dont_show_again()
    .tag(CanvasClipAsk { document: st.doc.id, revision: st.revision, size: params.clone() });
    // With another question open the canvas keeps its size: that one is answered first.
    let _ = alerts::open_prompt(app, prompt);
    true
}

/// Whether the canvas size `params` has a side shorter than the document's.
fn cuts(doc: &Document, params: &Value) -> bool {
    let shorter = |key: &str, now: u32| params.get(key).and_then(Value::as_f64).is_some_and(|side| side < f64::from(now));
    shorter("width", doc.size.width) || shorter("height", doc.size.height)
}

/// The command a Proceed on the question `id` runs.
pub(crate) fn command_of(app: &PhotocraftApp, id: DialogId) -> Option<(String, Value)> {
    let asked = app.framework.dialogs.get_by_id::<StandardPrompt>(id)?.tag_as::<CanvasClipAsk>()?;
    Some((COMMAND.to_owned(), asked.size.clone()))
}

/// The `PROMPTS` entry: Proceed keeps a ticked "Don't show again" and sets the size asked for; Cancel changes nothing.
/// `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<CanvasClipAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    let same = app.session.active().is_some_and(|st| (st.doc.id, st.revision) == (asked.document, asked.revision));
    let resized =
        if same { crate::menus::invoke(app, ctx, COMMAND, asked.size) } else { Err(tl!("The document changed before its canvas could be resized.").into()) };
    // After the resize, which clears an error from the status bar when it works, and before a refusal is reported, which
    // must not be hidden by a failed save.
    if answer.skip {
        alerts::remember_skip(app, PREF);
    }
    alerts::report(app, resized);
    true
}
