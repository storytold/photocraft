//! Image › Mode › Indexed Color, Multichannel and Bitmap ask before they flatten a layered document (#30423), as the
//! reference application does: "Flatten the layers?" with OK (the default) and Cancel. Cancel ends the command with
//! nothing changed. A document with one layer, Background or not, is not asked.
//!
//! After OK, Multichannel converts at once. Indexed Color and Bitmap open their dialog on the flattened document: the
//! Layers panel shows only the Background while the dialog is open. Cancel in that dialog brings the layers back
//! without a history state; its OK converts the document as it was before the question, so the conversion (which
//! flattens) is one history state named after the entry and one Undo brings the layers back. A document without a
//! visible Background is not flattened before its dialog opens, since Flatten Image would fill its transparent pixels
//! with white, which the conversion keeps or mattes as the dialog says. Nor is a document with an undone edit to redo:
//! the flatten would end that redo for good.
//!
//! The menu and the Properties panel's Mode dropdown ask; the commands run with params (scripts, actions, agents, the
//! control channel's `engine.execute`) never do.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{DocId, Document};
use serde_json::json;

use super::{alerts, mode_change_vibrance};
use crate::PhotocraftApp;

/// The modes that flatten the document and ask first.
pub(crate) const COMMANDS: [&str; 3] = [INDEXED, MULTICHANNEL, BITMAP];

const INDEXED: &str = "image.mode.indexedColor";
const MULTICHANNEL: &str = "image.mode.multichannel";
const BITMAP: &str = "image.mode.bitmap";
const FLATTEN: &str = "layer.flattenImage";

/// PhotoCraft's own wording of the reference application's question.
pub(crate) const QUESTION: &str = "Flatten the layers?";

/// The question open, the document it was asked for and the mode it stands for.
struct FlattenAsk {
    document: DocId,
    revision: u64,
    command: &'static str,
}

/// The dialog opened on a document flattened only to be shown, and that document's state after the flatten.
#[derive(Clone, Copy)]
struct Shown {
    dialog: DialogId,
    document: DocId,
    revision: u64,
}

fn shown_key() -> egui::Id {
    egui::Id::unique("photocraft.flattenLayersQuestion.shown")
}

/// Whether `doc` holds more than one layer (groups and hidden layers count), so the question comes first.
fn layered(doc: &Document) -> bool {
    doc.layer_count() > 1
}

/// Whether Flatten Image gives the image the conversion flattens: a visible Background leaves no transparent pixel.
fn shows_flattened(doc: &Document) -> bool {
    doc.background().is_some_and(|background| background.visible)
}

/// Opens the question the menu's `command` asks for the active document; `None` when it asks nothing and the command
/// goes on as it is.
pub(crate) fn ask(app: &mut PhotocraftApp, command: &str) -> Option<Result<DialogId, String>> {
    let command = COMMANDS.into_iter().find(|c| *c == command)?;
    if !app.session.is_enabled(command) {
        return None;
    }
    let state = app.session.active()?;
    if !layered(&state.doc) {
        return None;
    }
    let ask = FlattenAsk { document: state.doc.id, revision: state.revision, command };
    let prompt = StandardPrompt::custom(tl!(QUESTION))
        .title(tl!("PhotoCraft"))
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .tag(ask);
    Some(alerts::open_prompt(app, prompt).map_err(|_| tl!("Close the current confirmation before changing modes.").into()))
}

/// The open question's id.
#[cfg(test)]
pub(crate) fn question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<FlattenAsk>(app)
}

/// The `PROMPTS` entry. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<FlattenAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if let Err(error) = mode_change_vibrance::unchanged(app, ask.document, ask.revision) {
        alerts::report_error(app, error);
        return true;
    }
    if ask.command == MULTICHANNEL {
        let result = mode_change_vibrance::convert(app, MULTICHANNEL, json!({}));
        alerts::report(app, result.map_err(|error| error.to_string()));
        return true;
    }
    if let Err(error) = open_flattened(app, ask.command) {
        alerts::report_error(app, error);
    }
    true
}

/// Flattens the active document to show it (when that shows what the conversion flattens), then opens `command`'s
/// dialog. A dialog that does not open takes the flatten back.
fn open_flattened(app: &mut PhotocraftApp, command: &str) -> Result<DialogId, String> {
    // A held Type box applies its box first, as before any conversion.
    crate::type_box_preview::end_drag(app);
    // An undone edit to redo would be lost: the flatten is a new history state, and taking it back is no Undo that
    // could bring the redo states back. The dialog then opens on the layers.
    let flatten = app.session.active().is_some_and(|state| shows_flattened(&state.doc) && !state.history.can_redo());
    let before = app.session.active().map(|state| state.revision);
    if flatten {
        app.run(FLATTEN, json!({}))?;
    }
    let flattened = app.session.active().filter(|state| flatten && Some(state.revision) != before).map(|state| (state.doc.id, state.revision));
    let opened = crate::filter_dialog::open(app, command);
    match (flattened, &opened) {
        (Some((document, revision)), Ok(dialog)) => {
            let shown = Shown { dialog: *dialog, document, revision };
            app.ctx().data_mut(|data| data.insert_temp(shown_key(), shown));
        }
        (Some((document, revision)), Err(_)) => take_back(app, document, revision),
        (None, _) => {}
    }
    opened
}

/// Dialog `dialog` closes, with OK or Cancel: when it was opened on a document flattened only to be shown, the flatten
/// is taken back, so Cancel leaves the layers and the history as they were and OK converts the layered document as one
/// history state.
pub(crate) fn dialog_closes(app: &mut PhotocraftApp, dialog: DialogId) {
    let key = shown_key();
    let Some(shown) = app.ctx().data(|data| data.get_temp::<Shown>(key)).filter(|shown| shown.dialog == dialog) else { return };
    app.ctx().data_mut(|data| data.remove::<Shown>(key));
    take_back(app, shown.document, shown.revision);
}

/// Takes back the flatten that left `document` at `revision`, unless the document changed since. Not an Undo: nothing
/// is left to redo, and a recorded action does not keep the step either.
fn take_back(app: &mut PhotocraftApp, document: DocId, revision: u64) {
    if !app.session.active().is_some_and(|state| state.doc.id == document && state.revision == revision) {
        return;
    }
    if app.session.rollback() && app.session.journal.last().is_some_and(|(id, _)| id == FLATTEN) {
        app.session.journal.pop();
    }
}
