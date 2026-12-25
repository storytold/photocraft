//! The question before Delete in the Character Styles panel (#27579). The command itself stays immediate.

use craft::behavior::IconId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::Document;
use photocraft_engine::Session;
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;

/// Its "Don't show again", under `Preferences::dialogs`.
pub(crate) const PREF: &str = "type.characterStyle.delete.confirmation";

/// The styles the question asked about, each with its name. A style id means something only in its document, and Yes
/// applies only to the styles the user saw. The document's revision is no measure of that: a playing timeline and an
/// arriving font move it too.
pub(crate) struct DeleteStyles {
    /// The tracked source of the document: a file closed and opened again has the same id, not the same source.
    source: u64,
    styles: Vec<(u64, String)>,
}

impl DeleteStyles {
    /// Whether the document of the question is in front and still has its styles, with the names the user read.
    fn hold(&self, session: &Session) -> bool {
        let Some(state) = session.active_tracked() else { return false };
        state.source() == self.source && self.styles.iter().all(|(id, name)| style_name(&state.doc, *id) == Some(name.as_str()))
    }
}

/// The name of the character style `id`, or `None` when `doc` has no such style.
fn style_name(doc: &Document, id: u64) -> Option<&str> {
    Some(doc.text_styles.char_style(u32::try_from(id).ok()?)?.name.as_str())
}

/// Delete the character styles `ids` once the user agrees, or at once after "Don't show again".
pub(crate) fn request(app: &mut PhotocraftApp, ids: &[u64]) {
    let Some(state) = app.session.active_tracked() else { return };
    // "None" (id 0) is never deleted.
    let ids: Vec<u64> = ids.iter().copied().filter(|id| *id != 0).collect();
    let source = state.source();
    let styles: Vec<(u64, String)> = ids.iter().filter_map(|id| Some((*id, style_name(&state.doc, *id)?.to_owned()))).collect();
    let question = match styles.as_slice() {
        [] => {
            // A row picked in another document can name a style this one lacks: nothing to ask about, the command refuses it.
            if !ids.is_empty() {
                delete(app, &ids);
            }
            return;
        }
        [(_, name)] => crate::i18n::fmt(tl!("Delete the character style \"{name}\"?"), &[("name", name)]),
        _ => tl!("Delete selected character styles?").to_owned(),
    };
    if alerts::dismissed(app, PREF) {
        delete(app, &ids);
        return;
    }
    let prompt = StandardPrompt::custom(question)
        .title(tl!("Character Styles").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .dont_show_again()
        .tag(DeleteStyles { source, styles });
    if alerts::open_prompt(app, prompt).is_err() {
        alerts::report_error(app, tl!("Answer the open question first."));
    }
}

/// Applies an answer to the question: Yes deletes while the document still has the styles it was asked about, and keeps
/// a ticked "Don't show again" once they are gone. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<DeleteStyles>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    let ids: Vec<u64> = asked.styles.iter().map(|(id, _)| *id).collect();
    if !asked.hold(&app.session) {
        alerts::report_error(app, tl!("The document changed. Please request deletion again."));
    } else if delete(app, &ids) && answer.skip {
        alerts::remember_skip(app, PREF);
    }
    true
}

/// Deletes the styles `ids` in one history step, and reports the first one refused. Returns whether all are gone.
fn delete(app: &mut PhotocraftApp, ids: &[u64]) -> bool {
    app.ui.type_panels.options = None;
    // The revision keeps a later delete from joining this step (#27582).
    let step = app.session.active_tracked().map(|st| format!("deleteStyles:{}:{}", st.source(), st.revision));
    for id in ids {
        if let Err(error) = app.run("type.characterStyle.delete", json!({"id": id, "coalesce": step})) {
            alerts::report_error(app, error);
            return false;
        }
    }
    true
}
