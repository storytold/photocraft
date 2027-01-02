//! Image › Mode › CMYK Color says which CMYK profile it converts with before it does (#30429), as the reference application
//! does from RGB and from Grayscale; the other modes were not measured and convert at once. The question about a discarded
//! adjustment layer ([`super::mode_change_vibrance`]) comes first. The menu and the Properties panel's Mode dropdown show the
//! notice; `image.mode.cmyk` run with params (scripts, actions, agents, the control channel) never does, and neither does an
//! automation session whose working CMYK space is a profile file it may not read.

use std::cell::Cell;

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{ColorMode, DocId};
use photocraft_engine::color_cmds::ColorExt as _;
use serde_json::{Value, json};

use super::{alerts, grayscale_mode_prompt, mode_change_vibrance};
use crate::PhotocraftApp;

/// The notice's "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "image.mode.cmyk.profile";

pub(super) const COMMAND: &str = "image.mode.cmyk";

/// The open notice: the document it is about and the params its OK converts with.
struct CmykNotice {
    document: DocId,
    revision: Cell<u64>,
    params: Value,
}

/// Whether CMYK Color shows its notice for the active document. An automation session whose working CMYK space is a
/// profile file gets none: it may not read that file, so the notice would read it to name it and the conversion would
/// refuse it at OK. The command then runs at once and the engine refuses it.
pub(super) fn asks(app: &PhotocraftApp) -> bool {
    let measured = app.session.active().is_some_and(|state| matches!(state.doc.mode, ColorMode::Rgb | ColorMode::Grayscale));
    let automated = app.automation_input || app.session.authorize.is_some();
    let unreadable = automated && app.session.color().working_reads_file(None, ColorMode::Cmyk);
    measured && !unreadable && !alerts::dismissed(app, PREF)
}

/// Opens the notice for the active document; `None` when there is none to show and the command runs as it is.
pub(crate) fn ask(app: &mut PhotocraftApp) -> Option<Result<DialogId, String>> {
    let state = app.session.active()?;
    let (document, revision) = (state.doc.id, state.revision);
    open(app, document, revision, json!({}))
}

fn open(app: &mut PhotocraftApp, document: DocId, revision: u64, params: Value) -> Option<Result<DialogId, String>> {
    if !asks(app) {
        return None;
    }
    let working = app.session.color().working_name(ColorMode::Cmyk);
    // A working profile file that has not answered yet may not turn up (or may not be a CMYK profile): the conversion
    // then uses the built-in profile, and the notice says so.
    let text = match &working.stand_in {
        Some(stand_in) => crate::i18n::fmt(
            tl!(
                "The image will be converted with the working CMYK profile, {profile}, or with the built-in profile, {stand_in}, if that file cannot be read. To choose another profile, use Edit > Convert to Profile."
            ),
            &[("profile", &working.name), ("stand_in", stand_in)],
        ),
        None => crate::i18n::fmt(
            tl!("The image will be converted with the working CMYK profile, {profile}. To choose another profile, use Edit > Convert to Profile."),
            &[("profile", &working.name)],
        ),
    };
    let prompt = StandardPrompt::custom(text)
        .title(tl!("PhotoCraft"))
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("OK"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .dont_show_again()
        .tag(CmykNotice { document, revision: Cell::new(revision), params });
    Some(alerts::open_prompt(app, prompt).map_err(|_| tl!("Close the current confirmation before changing modes.").into()))
}

/// After the answer to the question about a discarded adjustment layer, whose conversion runs with `params`: the notice, or
/// the conversion at once when there is none to show.
pub(super) fn after_vibrance(app: &mut PhotocraftApp, document: DocId, revision: u64, params: Value) {
    match open(app, document, revision, params.clone()) {
        Some(Err(error)) => alerts::report_error(app, error),
        Some(Ok(_)) => {}
        None => run(app, params, false),
    }
}

/// What accepting the open notice `id` with `choice` does; `None` for another dialog.
pub(super) fn accepted(app: &PhotocraftApp, id: DialogId, choice: PromptChoice, skip: bool) -> Option<mode_change_vibrance::Accepted> {
    let notice = alerts::prompt_tag::<CmykNotice>(app).filter(|_| question(app) == Some(id) && choice == PromptChoice::Proceed)?;
    Some(mode_change_vibrance::Accepted {
        document: notice.document,
        revision: notice.revision.get(),
        command: COMMAND.into(),
        params: notice.params.clone(),
        asks_next: false,
        remember: skip.then_some(PREF),
    })
}

/// Moves the open notice on to `revision` of its document.
pub(super) fn follow(app: &PhotocraftApp, revision: u64) {
    if let Some(notice) = alerts::prompt_tag::<CmykNotice>(app) {
        notice.revision.set(revision);
    }
}

/// The open notice's id.
pub(super) fn question(app: &PhotocraftApp) -> Option<DialogId> {
    alerts::prompt_tagged::<CmykNotice>(app)
}

/// The `PROMPTS` entry: OK converts. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(notice) = answer.take_tag::<CmykNotice>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if let Err(error) = mode_change_vibrance::unchanged(app, notice.document, notice.revision.get()) {
        alerts::report_error(app, error);
        return true;
    }
    run(app, notice.params, answer.skip);
    true
}

/// Converts the active document as one history step. A ticked "Don't show again" (`skip`) is kept once it has converted.
fn run(app: &mut PhotocraftApp, params: Value, skip: bool) {
    let result = mode_change_vibrance::convert(app, COMMAND, params.clone());
    if let Ok(reply) = &result {
        grayscale_mode_prompt::converted(app, COMMAND, &params, reply, skip.then_some(PREF));
    }
    alerts::report(app, result.map_err(|error| error.to_string()));
}
