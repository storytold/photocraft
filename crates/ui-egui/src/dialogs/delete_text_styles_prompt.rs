//! The question before Delete in the Character Styles (#27579) and Paragraph Styles (#31491) panels. The commands
//! themselves stay immediate.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::Document;
use photocraft_doc::text_styles::{CharacterStyleDef, ParagraphStyleDef};
use photocraft_engine::Session;
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;

/// Its "Don't show again", under `Preferences::dialogs`: one for each panel.
fn pref(paragraph: bool) -> &'static str {
    if paragraph { "type.paragraphStyle.delete.confirmation" } else { "type.characterStyle.delete.confirmation" }
}

/// A paragraph or character style as the user saw it. Its id alone does not name it: a style deleted and made again
/// can get the same id and name, with other attributes.
#[derive(Clone, PartialEq)]
enum StyleDef {
    Paragraph(ParagraphStyleDef),
    Character(CharacterStyleDef),
}

impl StyleDef {
    fn name(&self) -> &str {
        match self {
            Self::Paragraph(style) => &style.name,
            Self::Character(style) => &style.name,
        }
    }
}

/// The styles the question asked about, each as the user saw it. A style id means something only in its document, and
/// Yes applies only to the styles the user saw. The document's revision is no measure of that: a playing timeline and
/// an arriving font move it too.
pub(crate) struct DeleteStyles {
    /// The tracked source of the document: a file closed and opened again has the same id, not the same source.
    source: u64,
    /// Whether they are paragraph styles, not character styles.
    paragraph: bool,
    styles: Vec<(u64, StyleDef)>,
}

impl DeleteStyles {
    pub(crate) fn pref(&self) -> &'static str {
        pref(self.paragraph)
    }

    /// Whether the document of the question is in front and still has its styles, as the user saw them.
    fn hold(&self, session: &Session) -> bool {
        let Some(state) = session.active_tracked() else { return false };
        state.source() == self.source && self.styles.iter().all(|(id, def)| style_def(&state.doc, self.paragraph, *id).as_ref() == Some(def))
    }
}

/// The paragraph or character style `id`, or `None` when `doc` has no such style.
fn style_def(doc: &Document, paragraph: bool, id: u64) -> Option<StyleDef> {
    let id = u32::try_from(id).ok()?;
    let styles = &doc.text_styles;
    if paragraph { styles.para_style(id).cloned().map(StyleDef::Paragraph) } else { styles.char_style(id).cloned().map(StyleDef::Character) }
}

fn changed_refusal() -> String {
    tl!("The document changed. Please request deletion again.").to_owned()
}

/// Why Yes on the open question `id` could not delete now: the document or a style is not as the question asked about
/// it. The control channel refuses the answer with it, so the question stays open and no success is reported for
/// styles that were not deleted. `None` for another dialog or styles that still match.
pub(crate) fn refusal(app: &PhotocraftApp, id: DialogId) -> Option<String> {
    let asked = alerts::prompt_tag::<DeleteStyles>(app).filter(|_| alerts::prompt_tagged::<DeleteStyles>(app) == Some(id))?;
    (!asked.hold(&app.session)).then(changed_refusal)
}

/// Whether automation may delete the styles the open question `id` asked about: each is judged as its delete command is
/// when sent directly, before Yes closes the question, so a refusal is the control reply's error and the question stays
/// open. `Ok` for another dialog or when no policy is installed.
pub(crate) fn authorize(app: &PhotocraftApp, id: DialogId) -> Result<(), photocraft_engine::EngineError> {
    let Some(asked) = alerts::prompt_tag::<DeleteStyles>(app).filter(|_| alerts::prompt_tagged::<DeleteStyles>(app) == Some(id)) else { return Ok(()) };
    let Some(authorize) = app.services.automation_command.as_ref() else { return Ok(()) };
    for (style, _) in &asked.styles {
        authorize(command(asked.paragraph), &json!({"id": style}))?;
    }
    Ok(())
}

/// The command that deletes one paragraph or character style.
fn command(paragraph: bool) -> &'static str {
    if paragraph { "type.paragraphStyle.delete" } else { "type.characterStyle.delete" }
}

/// Delete the paragraph or character styles `ids` once the user agrees, or at once after "Don't show again".
pub(crate) fn request(app: &mut PhotocraftApp, paragraph: bool, ids: &[u64]) {
    let Some(state) = app.session.active_tracked() else { return };
    // "None" and "Basic Paragraph" (id 0) are never deleted.
    let ids: Vec<u64> = ids.iter().copied().filter(|id| *id != 0).collect();
    let source = state.source();
    let styles: Vec<(u64, StyleDef)> = ids.iter().filter_map(|id| Some((*id, style_def(&state.doc, paragraph, *id)?))).collect();
    let question = match styles.as_slice() {
        [] => {
            // A row picked in another document can name a style this one lacks: nothing to ask about, the command refuses it.
            if !ids.is_empty() {
                delete(app, paragraph, &ids);
            }
            return;
        }
        [(_, style)] => {
            let question = if paragraph { tl!("Delete the paragraph style \"{name}\"?") } else { tl!("Delete the character style \"{name}\"?") };
            crate::i18n::fmt(question, &[("name", style.name())])
        }
        _ if paragraph => tl!("Delete selected paragraph styles?").to_owned(),
        _ => tl!("Delete selected character styles?").to_owned(),
    };
    if alerts::dismissed(app, pref(paragraph)) {
        delete(app, paragraph, &ids);
        return;
    }
    let prompt = StandardPrompt::custom(question)
        .title(if paragraph { tl!("Paragraph Styles") } else { tl!("Character Styles") }.to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .dont_show_again()
        .tag(DeleteStyles { source, paragraph, styles });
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
        alerts::report_error(app, changed_refusal());
    } else if delete(app, asked.paragraph, &ids) && answer.skip {
        alerts::remember_skip(app, asked.pref());
    }
    true
}

/// Deletes the styles `ids`, and reports the first one refused. Returns whether all are gone.
fn delete(app: &mut PhotocraftApp, paragraph: bool, ids: &[u64]) -> bool {
    app.ui.type_panels.options = None;
    for id in ids {
        let mut params = json!({"id": id});
        // During a text edit a paragraph style's deletion is part of the edit's state, so Cancel takes it back with the
        // rest (#31560).
        if paragraph && let Some(edit) = crate::type_tool::active_edit(app) {
            params["coalesce"] = json!(edit.session);
        }
        if let Err(error) = app.run(command(paragraph), params) {
            alerts::report_error(app, error);
            return false;
        }
        if paragraph {
            crate::type_tool::name_edit_history(app);
        }
    }
    true
}
