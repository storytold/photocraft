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

/// The question every load of named styles asks: `duplicates` states how many names the document already has, `unique`
/// is the number of other styles, `effect` says what the buttons do. The caller adds its tag; the answers are Proceed
/// (Replace, the default), Alternate (Skip) and Cancel.
pub(crate) fn question(title: &str, duplicates: String, unique: usize, effect: &str) -> StandardPrompt {
    let lang = crate::i18n::current();
    StandardPrompt::custom(duplicates)
        .title(title.to_owned())
        .paragraph(crate::i18n::trn(lang, unique as u64, "{n} style is unique and will be added.", "{n} styles are unique and will be added."))
        .paragraph(effect.to_owned())
        .button(PromptChoice::Proceed, tl!("Replace").to_owned())
        .button(PromptChoice::Alternate, tl!("Skip").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
}

fn duplicates_text(kind: StyleKind, n: usize) -> String {
    let (one, other) = match kind {
        StyleKind::Paragraph => (
            "{n} saved paragraph style is a duplicate: the document already has a style with its name.",
            "{n} saved paragraph styles are duplicates: the document already has styles with their names.",
        ),
        StyleKind::Character => (
            "{n} saved character style is a duplicate: the document already has a style with its name.",
            "{n} saved character styles are duplicates: the document already has styles with their names.",
        ),
    };
    crate::i18n::trn(crate::i18n::current(), n as u64, one, other)
}

/// The tag of an open question: the load it holds back, with the answers given so far in its parameters.
pub(crate) struct StylesClash {
    doc: u64,
    kind: StyleKind,
    params: Value,
    /// Whether automation gave one of the answers: the load is then judged as its own.
    automated: bool,
}

pub(crate) fn intercept(app: &mut PhotocraftApp, command: &str, params: &Value) -> Option<Result<Value, String>> {
    if command != COMMAND || app.automation_input || app.programmatic_playback {
        return None;
    }
    ask(app, params, false)
}

/// Whether automation may run the load with `params`, asked when it gave one of the answers (`automated`).
fn authorized(app: &PhotocraftApp, params: &Value, automated: bool) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    if automated && let Some(authorize) = app.services.automation_command.as_ref() {
        authorize(COMMAND, params).map_err(|error| error.to_string())?;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, params, automated);
    Ok(())
}

/// Opens the next question `params` has no answer for. `None` when there is none left, or when a job on the document
/// refuses the load whatever the answer.
fn ask(app: &mut PhotocraftApp, params: &Value, automated: bool) -> Option<Result<Value, String>> {
    if app.session.job_conflict_reason(COMMAND).is_some() {
        return None;
    }
    crate::type_tool::note_mask_layer(app);
    let counts = default_style_counts(&app.session).ok()?;
    let asks = |kind: StyleKind, n: StyleCounts| (n.existing > 0 && params.get(kind.param()).is_none_or(Value::is_null)).then_some((kind, n));
    let (kind, n) = asks(StyleKind::Paragraph, counts.paragraph).or_else(|| asks(StyleKind::Character, counts.character))?;
    let doc = app.session.active()?.doc.id.0;
    let effect = tl!("Replace gives the document's styles the saved settings. Skip leaves them as they are. Cancel loads none of these styles.");
    let prompt = question(tl!("Load Default Type Styles"), duplicates_text(kind, n.existing), n.new, effect).tag(StylesClash {
        doc,
        kind,
        params: params.clone(),
        automated,
    });
    Some(match alerts::open_prompt(app, prompt) {
        Ok(id) => Ok(json!({"dialog": id.value(), "confirmationPending": true})),
        Err(_) => Err(tl!("Answer the open question first, then load the type styles again.").to_owned()),
    })
}

/// The `PROMPTS` entry: keeps the answer, then asks about the other kind or loads. The second question comes also when
/// the control channel answered the first. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(StylesClash { doc, kind, mut params, automated }) = answer.take_tag::<StylesClash>() else { return false };
    let choice = match answer.choice {
        PromptChoice::Proceed => "replace",
        PromptChoice::Alternate => "skip",
        _ => "cancel",
    };
    if !params.is_object() {
        params = json!({});
    }
    params[kind.param()] = json!(choice);
    let automated = automated || app.automation_input;
    // Cancel for both kinds loads nothing: there is nothing to judge, or to report when the load can't go on.
    let cancelled = [StyleKind::Paragraph, StyleKind::Character].iter().all(|kind| params[kind.param()] == "cancel");
    if app.session.active().is_none_or(|st| st.doc.id.0 != doc) {
        if !cancelled {
            alerts::report_error(app, tl!("The document changed. Please load the type styles again."));
        }
        return true;
    }
    if cancelled && app.session.job_conflict_reason(COMMAND).is_some() {
        return true;
    }
    let next = ask(app, &params, automated);
    let result = next.unwrap_or_else(|| authorized(app, &params, automated && !cancelled).and_then(|()| app.run_command(COMMAND, params)));
    alerts::report(app, result);
    true
}

#[cfg(test)]
#[path = "type_styles_clash_prompt_tests.rs"]
mod tests;
