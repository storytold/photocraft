//! Image › Mode › Grayscale asks before it throws the colour away (#23482), as the reference application does. A
//! document with more than one layer (hidden ones and groups count) is first asked whether to flatten (Flatten, the
//! default, Cancel and Don't Flatten, no box); then the colour question follows, with "Don't show again" kept only when
//! the conversion is confirmed: from RGB it offers Discard (the default) and Cancel and points to Black & White; from
//! CMYK, Lab or Indexed Color it is a shorter warning with OK and Cancel. Both share the one box. Cancel or Escape in
//! either question ends the command with nothing changed. The Vibrance question ([`super::mode_change_vibrance`]) takes
//! the flatten question's place and the colour question follows it. The menu and the Properties panel's Mode dropdown
//! ask; `image.mode.grayscale` run with params (scripts, actions, agents, the control channel) never does.

use std::cell::Cell;

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{ColorMode, DocId, Document};
use serde_json::json;

use super::{alerts, mode_change_vibrance};
use crate::PhotocraftApp;

/// The colour question's "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "image.mode.grayscale.discard";

pub(super) const COMMAND: &str = "image.mode.grayscale";

/// PhotoCraft's own wording of the reference application's questions.
const FLATTEN_QUESTION: &str = "Changing the mode can change how the layers look. Flatten the image before changing the mode?";
const DISCARD_RGB_QUESTION: &str = "Discard the color information? Image > Adjustments > Black & White gives more control over the conversion.";
const DISCARD_QUESTION: &str = "Discard the color information?";

/// The question open and the document it was asked for.
struct GrayscaleAsk {
    document: DocId,
    revision: Cell<u64>,
    step: Step,
}

#[derive(Clone, Copy)]
enum Step {
    Flatten,
    Discard { flatten: bool },
}

/// Whether converting `doc` to Grayscale throws colour away: it is in a colour mode.
fn discards_colour(doc: &Document) -> bool {
    matches!(doc.mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab | ColorMode::Indexed)
}

/// Whether `doc` holds more than one layer, so the flatten question comes first; a lone layer, Background or not, is
/// converted as it is.
fn layered(doc: &Document) -> bool {
    doc.layers.len() > 1
}

/// Opens the first question the menu's Grayscale asks for the active document; `None` when it asks nothing and the
/// command runs as it is.
pub(crate) fn ask(app: &mut PhotocraftApp) -> Option<Result<DialogId, String>> {
    let state = app.session.active()?;
    if !discards_colour(&state.doc) {
        return None;
    }
    let (document, revision) = (state.doc.id, state.revision);
    if layered(&state.doc) {
        let prompt = StandardPrompt::custom(tl!(FLATTEN_QUESTION))
            .title(tl!("PhotoCraft"))
            .icon(IconId::new("warning"))
            .button(PromptChoice::Proceed, tl!("Flatten"))
            .button(PromptChoice::Cancel, tl!("Cancel"))
            .button(PromptChoice::Alternate, tl!("Don't Flatten"))
            .tag(GrayscaleAsk { document, revision: Cell::new(revision), step: Step::Flatten });
        return Some(open(app, prompt));
    }
    ask_discard(app, document, revision, false)
}

/// The colour question, or `None` when "Don't show again" was ticked on it.
fn ask_discard(app: &mut PhotocraftApp, document: DocId, revision: u64, flatten: bool) -> Option<Result<DialogId, String>> {
    if alerts::dismissed(app, PREF) {
        return None;
    }
    let from_rgb = app.session.active().is_some_and(|state| state.doc.mode == ColorMode::Rgb);
    let prompt = if from_rgb {
        StandardPrompt::custom(tl!(DISCARD_RGB_QUESTION)).button(PromptChoice::Proceed, tl!("Discard"))
    } else {
        StandardPrompt::custom(tl!(DISCARD_QUESTION)).icon(IconId::new("warning")).button(PromptChoice::Proceed, tl!("OK"))
    };
    let prompt = prompt.title(tl!("PhotoCraft")).button(PromptChoice::Cancel, tl!("Cancel")).dont_show_again().tag(GrayscaleAsk {
        document,
        revision: Cell::new(revision),
        step: Step::Discard { flatten },
    });
    Some(open(app, prompt))
}

/// After the Vibrance question's OK (`flatten` false) or Flatten: the colour question, or the conversion at once when
/// "Don't show again" was ticked on it.
pub(crate) fn after_vibrance(app: &mut PhotocraftApp, document: DocId, revision: u64, flatten: bool) {
    match ask_discard(app, document, revision, flatten) {
        Some(Err(error)) => alerts::report_error(app, error),
        Some(Ok(_)) => {}
        None => {
            run(app, flatten);
        }
    }
}

/// What accepting the open question `id` with `choice` does; `None` for another dialog.
pub(super) fn accepted(app: &PhotocraftApp, id: DialogId, choice: PromptChoice, skip: bool) -> Option<mode_change_vibrance::Accepted> {
    let ask = alerts::prompt_tag::<GrayscaleAsk>(app).filter(|_| question(app) == Some(id))?;
    let (flatten, asks_next, remember) = match ask.step {
        Step::Flatten => (choice == PromptChoice::Proceed, !alerts::dismissed(app, PREF), None),
        Step::Discard { flatten } => (flatten, false, skip.then_some(PREF)),
    };
    let (document, revision) = (ask.document, ask.revision.get());
    Some(mode_change_vibrance::Accepted { document, revision, command: COMMAND.into(), params: json!({"flatten": flatten}), asks_next, remember })
}

/// Moves the open question on to `revision` of its document.
pub(super) fn follow(app: &PhotocraftApp, revision: u64) {
    if let Some(ask) = alerts::prompt_tag::<GrayscaleAsk>(app) {
        ask.revision.set(revision);
    }
}

/// The open question's id.
pub(super) fn question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<GrayscaleAsk>(app)
}

/// The open question and whether it is the flatten one.
#[cfg(test)]
pub(crate) fn open_question(app: &PhotocraftApp) -> Option<(DialogId, bool)> {
    let flatten = matches!(alerts::prompt_tag::<GrayscaleAsk>(app)?.step, Step::Flatten);
    Some((alerts::prompt_tagged::<GrayscaleAsk>(app)?, flatten))
}

fn open(app: &mut PhotocraftApp, prompt: StandardPrompt) -> Result<DialogId, String> {
    alerts::open_prompt(app, prompt).map_err(|_| tl!("Close the current confirmation before changing modes.").into())
}

/// The `PROMPTS` entry. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<GrayscaleAsk>() else { return false };
    // A ticked box is kept only once the conversion ran: a refused answer leaves the question in place.
    let mut remember = false;
    let flatten = match (ask.step, answer.choice) {
        (Step::Flatten, PromptChoice::Proceed) => true,
        (Step::Flatten, PromptChoice::Alternate) => false,
        (Step::Discard { flatten }, PromptChoice::Proceed) => {
            remember = answer.skip;
            flatten
        }
        _ => return true,
    };
    let revision = ask.revision.get();
    if let Err(error) = mode_change_vibrance::unchanged(app, ask.document, revision) {
        alerts::report_error(app, error);
        return true;
    }
    if let Step::Flatten = ask.step
        && let Some(opened) = ask_discard(app, ask.document, revision, flatten)
    {
        if let Err(error) = opened {
            alerts::report_error(app, error);
        }
        return true;
    }
    if run(app, flatten) && remember {
        alerts::remember_skip(app, PREF);
    }
    true
}

/// Converts the active document, flattened first when `flatten`, as one history step; whether it converted.
fn run(app: &mut PhotocraftApp, flatten: bool) -> bool {
    let result = mode_change_vibrance::convert(app, COMMAND, json!({"flatten": flatten}));
    let converted = result.is_ok();
    alerts::report(app, result.map_err(|error| error.to_string()));
    converted
}
