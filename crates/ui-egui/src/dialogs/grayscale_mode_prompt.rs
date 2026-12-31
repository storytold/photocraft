//! Image › Mode › Grayscale asks before it throws the colour away (#23482), as the reference application does. A
//! document with more than one layer (hidden ones and groups count) is first asked whether to flatten (Flatten, the
//! default, Cancel and Don't Flatten, no box); then the colour question follows, with "Don't show again" kept only once
//! the confirmed conversion has run: from RGB it offers Discard (the default) and Cancel and points to Black & White; from
//! CMYK, Lab or Indexed Color it is a shorter warning with OK and Cancel. Both share the one box. Cancel or Escape in
//! either question ends the command with nothing changed. The Vibrance question ([`super::mode_change_vibrance`]) takes
//! the flatten question's place and the colour question follows it. With one channel active the conversion keeps only
//! that channel (#29064): a layered document is asked to flatten (Flatten or Cancel), then whether to discard the other
//! channels, with a "Don't show again" of its own. The menu and the Properties panel's Mode dropdown
//! ask; `image.mode.grayscale` run with params (scripts, actions, agents, the control channel) never does. The OK of
//! File › Automate › Conditional Mode Change asks the questions about the one active channel too.

use std::cell::Cell;

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{ColorMode, DocId, Document, SampleType};
use serde_json::{Value, json};

use super::{alerts, mode_change_vibrance};
use crate::PhotocraftApp;

/// The colour question's "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "image.mode.grayscale.discard";

/// The "Don't show again" of the question about the other channels.
pub const CHANNELS_PREF: &str = "image.mode.grayscale.discardChannels";

pub(super) const COMMAND: &str = "image.mode.grayscale";
const BITS32_COMMAND: &str = "image.mode.bits32";

/// PhotoCraft's own wording of the reference application's questions.
const FLATTEN_QUESTION: &str = "Changing the mode can change how the layers look. Flatten the image before changing the mode?";
const DISCARD_RGB_QUESTION: &str = "Discard the color information? Image > Adjustments > Black & White gives more control over the conversion.";
const DISCARD_QUESTION: &str = "Discard the color information?";
const CHANNEL_FLATTEN_QUESTION: &str = "Only the active channel is kept as the grayscale image. Flatten the layers?";
const CHANNEL_DISCARD_QUESTION: &str = "Keep only the active channel and discard all other channels?";

/// The question open and the document it was asked for.
struct GrayscaleAsk {
    document: DocId,
    revision: Cell<u64>,
    step: Step,
    /// The params of the Conditional Mode Change that asks; `None` for Image › Mode › Grayscale.
    conditional: Option<Value>,
}

#[derive(Clone, Copy)]
enum Step {
    Flatten,
    Discard {
        flatten: bool,
    },
    /// One channel is active: flatten the layers.
    ChannelFlatten,
    /// One channel is active: discard the others.
    ChannelDiscard {
        flatten: bool,
    },
    /// RGB 8 to 32 Bits/Channel: flatten or keep the layers, then convert at once (#30425).
    Bits32Flatten,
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

/// The shared flatten question (Flatten, Cancel, Don't Flatten) for Grayscale and RGB 8→32 Bits/Channel.
fn flatten_prompt(document: DocId, revision: u64, step: Step) -> StandardPrompt {
    StandardPrompt::custom(tl!(FLATTEN_QUESTION))
        .title(tl!("PhotoCraft"))
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("Flatten"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .button(PromptChoice::Alternate, tl!("Don't Flatten"))
        .tag(GrayscaleAsk { document, revision: Cell::new(revision), step, conditional: None })
}

/// The params of 32 Bits/Channel after the flatten question: Flatten runs it with `flatten: true`, Don't Flatten with
/// none, which converts the same way on the documents that reach the question and stays a plain step an Actions file can
/// hold (`Dpth 32`).
fn bits32_params(flatten: bool) -> Value {
    if flatten { json!({"flatten": true}) } else { json!({}) }
}

/// Opens the first question the menu's Grayscale asks for the active document; `None` when it asks nothing and the
/// command runs as it is.
pub(crate) fn ask(app: &mut PhotocraftApp) -> Option<Result<DialogId, String>> {
    let state = app.session.active()?;
    if !discards_colour(&state.doc) {
        return None;
    }
    let (document, revision) = (state.doc.id, state.revision);
    if photocraft_engine::color_cmds::grayscale_keeps_one_channel(state) {
        return ask_channel(app, None);
    }
    if layered(&state.doc) {
        return Some(open(app, flatten_prompt(document, revision, Step::Flatten)));
    }
    ask_discard(app, document, revision, false)
}

/// Opens the flatten question for Image › Mode › 32 Bits/Channel on a layered RGB 8-bit document (#30425), one with
/// more than one layer counting those nested in groups, so a lone group holding layers asks; `None` for a flat document
/// or unmeasured sources (16-bit, Grayscale).
pub(crate) fn ask_bits32(app: &mut PhotocraftApp) -> Option<Result<DialogId, String>> {
    let state = app.session.active()?;
    if state.doc.mode != ColorMode::Rgb || state.doc.depth != SampleType::U8 || state.doc.layer_count() <= 1 {
        return None;
    }
    Some(open(app, flatten_prompt(state.doc.id, state.revision, Step::Bits32Flatten)))
}

/// The first question about the one active channel, asked by Conditional Mode Change with its params in `conditional`;
/// `None` when no such channel is active or nothing is left to ask.
pub(crate) fn ask_channel(app: &mut PhotocraftApp, conditional: Option<Value>) -> Option<Result<DialogId, String>> {
    let state = app.session.active()?;
    if !photocraft_engine::color_cmds::grayscale_keeps_one_channel(state) {
        return None;
    }
    let (document, revision) = (state.doc.id, state.revision);
    // Everything is flattened, so the layers of a lone group count too.
    if state.doc.layer_count() <= 1 {
        return ask_discard_channels(app, document, revision, false, conditional);
    }
    let prompt = StandardPrompt::custom(tl!(CHANNEL_FLATTEN_QUESTION))
        .title(tl!("PhotoCraft"))
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("Flatten"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .tag(GrayscaleAsk { document, revision: Cell::new(revision), step: Step::ChannelFlatten, conditional });
    Some(open(app, prompt))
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
        conditional: None,
    });
    Some(open(app, prompt))
}

/// The question about the other channels, or `None` when "Don't show again" was ticked on it.
fn ask_discard_channels(
    app: &mut PhotocraftApp,
    document: DocId,
    revision: u64,
    flatten: bool,
    conditional: Option<Value>,
) -> Option<Result<DialogId, String>> {
    if alerts::dismissed(app, CHANNELS_PREF) {
        return None;
    }
    let prompt = StandardPrompt::custom(tl!(CHANNEL_DISCARD_QUESTION))
        .title(tl!("PhotoCraft"))
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("Discard"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .dont_show_again()
        .tag(GrayscaleAsk { document, revision: Cell::new(revision), step: Step::ChannelDiscard { flatten }, conditional });
    Some(open(app, prompt))
}

/// After the Vibrance question's OK (`flatten` false) or Flatten: the colour question, or the conversion at once when
/// "Don't show again" was ticked on it.
pub(crate) fn after_vibrance(app: &mut PhotocraftApp, document: DocId, revision: u64, flatten: bool) {
    match ask_discard(app, document, revision, flatten) {
        Some(Err(error)) => alerts::report_error(app, error),
        Some(Ok(_)) => {}
        None => run(app, COMMAND, flatten, None, None),
    }
}

/// What accepting the open question `id` with `choice` does; `None` for another dialog.
pub(super) fn accepted(app: &PhotocraftApp, id: DialogId, choice: PromptChoice, skip: bool) -> Option<mode_change_vibrance::Accepted> {
    let ask = alerts::prompt_tag::<GrayscaleAsk>(app).filter(|_| question(app) == Some(id))?;
    let (flatten, asks_next, remember) = match ask.step {
        Step::Flatten => (choice == PromptChoice::Proceed, !alerts::dismissed(app, PREF), None),
        Step::Discard { flatten } => (flatten, false, skip.then_some(PREF)),
        // Its only button besides Cancel is Flatten.
        Step::ChannelFlatten if choice != PromptChoice::Proceed => return None,
        Step::ChannelFlatten => (true, !alerts::dismissed(app, CHANNELS_PREF), None),
        Step::ChannelDiscard { flatten } => (flatten, false, skip.then_some(CHANNELS_PREF)),
        Step::Bits32Flatten => (choice == PromptChoice::Proceed, false, None),
    };
    let (command, params) = match &ask.conditional {
        Some(params) => (super::conditional_mode_change_dialog::COMMAND, params.clone()),
        None if matches!(ask.step, Step::Bits32Flatten) => (BITS32_COMMAND, bits32_params(flatten)),
        None => (COMMAND, json!({"flatten": flatten})),
    };
    let (document, revision) = (ask.document, ask.revision.get());
    Some(mode_change_vibrance::Accepted { document, revision, command: command.into(), params, asks_next, remember })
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
    let flatten = matches!(alerts::prompt_tag::<GrayscaleAsk>(app)?.step, Step::Flatten | Step::ChannelFlatten | Step::Bits32Flatten);
    Some((alerts::prompt_tagged::<GrayscaleAsk>(app)?, flatten))
}

fn open(app: &mut PhotocraftApp, prompt: StandardPrompt) -> Result<DialogId, String> {
    alerts::open_prompt(app, prompt).map_err(|_| tl!("Close the current confirmation before changing modes.").into())
}

/// The `PROMPTS` entry. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<GrayscaleAsk>() else { return false };
    // A ticked box is kept only once the conversion ran: a refused answer, a failed or a cancelled conversion leaves
    // the question in place.
    let mut remember = None;
    let flatten = match (ask.step, answer.choice) {
        (Step::Flatten | Step::ChannelFlatten | Step::Bits32Flatten, PromptChoice::Proceed) => true,
        (Step::Flatten | Step::Bits32Flatten, PromptChoice::Alternate) => false,
        (Step::Discard { flatten }, PromptChoice::Proceed) => {
            remember = answer.skip.then_some(PREF);
            flatten
        }
        (Step::ChannelDiscard { flatten }, PromptChoice::Proceed) => {
            remember = answer.skip.then_some(CHANNELS_PREF);
            flatten
        }
        _ => return true,
    };
    let revision = ask.revision.get();
    if let Err(error) = mode_change_vibrance::unchanged(app, ask.document, revision) {
        alerts::report_error(app, error);
        return true;
    }
    let next = match ask.step {
        Step::Flatten => ask_discard(app, ask.document, revision, flatten),
        Step::ChannelFlatten => ask_discard_channels(app, ask.document, revision, flatten, ask.conditional.clone()),
        Step::Discard { .. } | Step::ChannelDiscard { .. } | Step::Bits32Flatten => None,
    };
    if let Some(opened) = next {
        if let Err(error) = opened {
            alerts::report_error(app, error);
        }
        return true;
    }
    let command = if matches!(ask.step, Step::Bits32Flatten) { BITS32_COMMAND } else { COMMAND };
    run(app, command, flatten, remember, ask.conditional);
    true
}

/// Converts the active document, flattened first when `flatten`, as one history step. With `remember`, the preference
/// of a ticked "Don't show again", the tick is kept once it has converted: now, or when its background job is done. With
/// `conditional` the Conditional Mode Change that asked runs instead.
fn run(app: &mut PhotocraftApp, command: &str, flatten: bool, remember: Option<&'static str>, conditional: Option<Value>) {
    let (command, params) = match conditional {
        Some(params) => (super::conditional_mode_change_dialog::COMMAND, params),
        None if command == BITS32_COMMAND => (command, bits32_params(flatten)),
        None => (command, json!({"flatten": flatten})),
    };
    let result = mode_change_vibrance::convert(app, command, params.clone());
    if let Ok(reply) = &result {
        converted(app, command, &params, reply, remember);
    }
    alerts::report(app, result.map_err(|error| error.to_string()));
}

/// Keeps what a conversion that ran leaves to keep: the settings of the Conditional Mode Change that asked and the ticked
/// "Don't show again", which waits for the background job of a conversion that is still running.
pub(super) fn converted(app: &mut PhotocraftApp, command: &str, params: &Value, reply: &Value, remember: Option<&'static str>) {
    if command == super::conditional_mode_change_dialog::COMMAND {
        super::conditional_mode_change_dialog::remember(app, params, reply);
    }
    if let Some(pref) = remember {
        match crate::jobs_ui::pending_job(reply) {
            Some(job) => app.jobs.skip_when_done.push((job, pref)),
            None => alerts::remember_skip(app, pref),
        }
    }
}

#[cfg(test)]
#[path = "bits32_flatten_prompt_tests.rs"]
mod bits32_flatten_prompt_tests;
