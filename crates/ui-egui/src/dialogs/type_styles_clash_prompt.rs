//! Type › Load Default Type Styles asks what to do with saved styles whose names the document already has (#28285):
//! first about paragraph styles, then about character styles, each only when that kind has some. Replace (the default)
//! gives the document's styles the saved attributes, Skip keeps them, Cancel loads nothing of the kind; the answers
//! don't affect each other. The command runs once, after the last answer, with the answers as its parameters, so a
//! recorded step does not ask again. Automation and `engine.execute` never ask: the engine refuses with the counts.

use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_engine::type_extra_cmds::{StyleCounts, default_style_counts};
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

const COMMAND: &str = "type.loadDefaultTypeStyles";

/// The kind of style a question is about.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StyleKind {
    Paragraph,
    Character,
}

impl StyleKind {
    /// The engine command's parameter for the answer.
    fn param(self) -> &'static str {
        match self {
            Self::Paragraph => "paragraph",
            Self::Character => "character",
        }
    }
}

/// The question about `counts` styles of `kind`, for any command that loads named styles. The caller adds its tag;
/// the answers are Proceed (Replace), Alternate (Skip) and Cancel.
pub(crate) fn question(title: &str, kind: StyleKind, counts: StyleCounts) -> StandardPrompt {
    let trn = |n: usize, one, other| crate::i18n::trn(crate::i18n::current(), n as u64, one, other);
    let (existing, new, effect) = match kind {
        StyleKind::Paragraph => (
            trn(
                counts.existing,
                "{n} paragraph style to load has the name of a style in the document.",
                "{n} paragraph styles to load have the names of styles in the document.",
            ),
            trn(counts.new, "{n} other paragraph style is new.", "{n} other paragraph styles are new."),
            tl!(
                "Replace changes the document's paragraph styles and the text that uses them. Skip keeps them. Both add the new styles. Cancel loads no paragraph styles."
            ),
        ),
        StyleKind::Character => (
            trn(
                counts.existing,
                "{n} character style to load has the name of a style in the document.",
                "{n} character styles to load have the names of styles in the document.",
            ),
            trn(counts.new, "{n} other character style is new.", "{n} other character styles are new."),
            tl!(
                "Replace changes the document's character styles and the text that uses them. Skip keeps them. Both add the new styles. Cancel loads no character styles."
            ),
        ),
    };
    StandardPrompt::custom(existing)
        .title(title.to_owned())
        .paragraph(new)
        .paragraph(effect.to_owned())
        .button(PromptChoice::Proceed, tl!("Replace").to_owned())
        .button(PromptChoice::Alternate, tl!("Skip").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
}

/// The tag of an open question: the load it holds back, with the answers given so far in its parameters.
pub(crate) struct StylesClash {
    doc: u64,
    kind: StyleKind,
    params: Value,
}

pub(crate) fn intercept(app: &mut PhotocraftApp, command: &str, params: &Value) -> Option<Result<Value, String>> {
    if command != COMMAND || app.automation_input || app.programmatic_playback {
        return None;
    }
    ask(app, params)
}

/// Opens the next question `params` has no answer for. `None` when there is none left.
fn ask(app: &mut PhotocraftApp, params: &Value) -> Option<Result<Value, String>> {
    crate::type_tool::note_mask_layer(app);
    let counts = default_style_counts(&app.session).ok()?;
    let asks = |kind: StyleKind, n: StyleCounts| (n.existing > 0 && params.get(kind.param()).is_none_or(Value::is_null)).then_some((kind, n));
    let (kind, n) = asks(StyleKind::Paragraph, counts.paragraph).or_else(|| asks(StyleKind::Character, counts.character))?;
    let doc = app.session.active()?.doc.id.0;
    let prompt = question(tl!("Load Default Type Styles"), kind, n).tag(StylesClash { doc, kind, params: params.clone() });
    Some(match alerts::open_prompt(app, prompt) {
        Ok(id) => Ok(json!({"dialog": id.value(), "confirmationPending": true})),
        Err(_) => Err(tl!("Answer the open question first, then load the type styles again.").to_owned()),
    })
}

/// The `PROMPTS` entry: keeps the answer, then asks about the other kind or loads. The second question comes also when
/// the control channel answered the first. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(StylesClash { doc, kind, mut params }) = answer.take_tag::<StylesClash>() else { return false };
    let choice = match answer.choice {
        PromptChoice::Proceed => "replace",
        PromptChoice::Alternate => "skip",
        _ => "cancel",
    };
    if app.session.active().is_none_or(|st| st.doc.id.0 != doc) {
        alerts::report_error(app, tl!("The document changed. Please load the type styles again."));
        return true;
    }
    if !params.is_object() {
        params = json!({});
    }
    params[kind.param()] = json!(choice);
    let next = ask(app, &params);
    if let Err(error) = next.unwrap_or_else(|| app.run_command(COMMAND, params)) {
        alerts::report_error(app, error);
    }
    true
}

#[cfg(test)]
#[path = "type_styles_clash_prompt_tests.rs"]
mod tests;
