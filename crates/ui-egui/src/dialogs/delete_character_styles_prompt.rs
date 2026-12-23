//! The question before Delete in the Character Styles panel (#27579). The command itself stays immediate.

use craft::behavior::IconId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;

/// Its "Don't show again", under `Preferences::dialogs`.
pub(crate) const PREF: &str = "type.characterStyle.delete.confirmation";

/// The styles the question asked about. A style id means something only in `document`, and Yes applies only to the
/// `revision` of it the user saw.
pub(crate) struct DeleteStyles {
    document: u64,
    revision: u64,
    ids: Vec<u64>,
}

/// Delete the character styles `ids` once the user agrees, or at once after "Don't show again".
pub(crate) fn request(app: &mut PhotocraftApp, ids: &[u64]) {
    let Some(state) = app.session.active() else { return };
    // "None" (id 0) is never deleted.
    let ids: Vec<u64> = ids.iter().copied().filter(|id| *id != 0).collect();
    let question = match ids.as_slice() {
        [] => return,
        [id] => {
            let name = u32::try_from(*id).ok().and_then(|id| state.doc.text_styles.char_style(id)).map_or("", |style| style.name.as_str());
            crate::i18n::fmt(tl!("Delete the character style \"{name}\"?"), &[("name", name)])
        }
        _ => tl!("Delete selected character styles?").to_owned(),
    };
    let asked = DeleteStyles { document: state.doc.id.0, revision: state.revision, ids };
    if alerts::dismissed(app, PREF) {
        delete(app, &asked.ids);
        return;
    }
    let prompt = StandardPrompt::custom(question)
        .title(tl!("Character Styles").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .dont_show_again()
        .tag(asked);
    if alerts::open_prompt(app, prompt).is_err() {
        alerts::report_error(app, tl!("Answer the open question first."));
    }
}

/// Applies an answer to the question: Yes deletes while the document is still the one it was asked about, and keeps a
/// ticked "Don't show again" once the styles are gone. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<DeleteStyles>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if app.session.active().is_none_or(|state| (state.doc.id.0, state.revision) != (asked.document, asked.revision)) {
        alerts::report_error(app, tl!("The document changed. Please request deletion again."));
    } else if delete(app, &asked.ids) && answer.skip {
        alerts::remember_skip(app, PREF);
    }
    true
}

/// Deletes the styles `ids`, and reports the first one refused. Returns whether all are gone.
fn delete(app: &mut PhotocraftApp, ids: &[u64]) -> bool {
    app.ui.type_panels.options = None;
    for id in ids {
        if let Err(error) = app.run("type.characterStyle.delete", json!({"id": id})) {
            alerts::report_error(app, error);
            return false;
        }
    }
    true
}
