//! Another grid size for a Warp grid whose points were moved first asks whether to go on (#27835): the new grid starts
//! flat. A warning icon beside the text, OK (the default) and Cancel, and a "Don't show again" box kept with the other
//! dialog preferences, after which the change goes ahead unasked. OK is one step of the open transform session; Cancel
//! or Escape changes nothing. A flat grid, the Default grid and a preset style never ask, and keep their shape.
//! `edit.transform.warpGrid` (scripts, agents, the control channel) never asks and always keeps the shape. An OK that
//! automation gives is judged as that command, and over the control channel a warp that changed since the question
//! opened refuses it with the question left open.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_geom::warp::Warp;
use serde_json::Value;

use super::alerts;
use crate::PhotocraftApp;

/// Its "Don't show again", under `Preferences::dialogs`.
pub(crate) const PREF: &str = "edit.transform.warpGrid.discard";

/// PhotoCraft's own wording of the reference application's warning.
const QUESTION: &str = "The new grid starts flat, so the changes you made to the warp are lost. Continue?";

/// The tag of the open question: the grid it asked about, which OK applies only to the warp it was asked for.
pub(crate) struct WarpGridAsk {
    session: u64,
    warp: Warp,
    params: Value,
}

/// The command the question's OK stands for: what automation policy judges it as.
const COMMAND: &str = "edit.transform.warpGrid";

fn open_warp(app: &PhotocraftApp) -> Option<(u64, &Warp)> {
    let t = app.ui.transform.as_ref()?;
    Some((t.id, &t.session.warp()?.warp))
}

/// Opens the question before the grid `params` (`edit.transform.warpGrid`'s) replaces the edited one. `false` when
/// "Don't show again" was ticked: the caller goes ahead. An `Err` is another question already open: nothing is
/// changed or queued, and the caller reports it.
pub(crate) fn ask(app: &mut PhotocraftApp, params: &Value) -> Result<bool, String> {
    if alerts::dismissed(app, PREF) {
        return Ok(false);
    }
    let Some((session, warp)) = open_warp(app) else { return Ok(false) };
    let ask = WarpGridAsk { session, warp: warp.clone(), params: params.clone() };
    let prompt = StandardPrompt::custom(tl!(QUESTION).to_owned())
        .title(tl!("Warp").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .dont_show_again()
        .tag(ask);
    alerts::open_prompt(app, prompt).map_err(|_| open_question_refusal())?;
    Ok(true)
}

fn open_question_refusal() -> String {
    tl!("Answer the open question first.").to_owned()
}

/// Why the question could not open now: another is open, and "Don't show again" was not ticked. [`ask`] refuses then,
/// and so does the Custom Grid Size dialog's OK before it closes.
pub(crate) fn blocked(app: &PhotocraftApp) -> Option<String> {
    (!alerts::dismissed(app, PREF) && alerts::prompt_open(app)).then(open_question_refusal)
}

/// The command and params the open question `id`'s OK is judged as by the automation policy; `None` for another dialog.
pub(crate) fn command_of(app: &PhotocraftApp, id: DialogId) -> Option<(String, Value)> {
    let ask = alerts::prompt_tag::<WarpGridAsk>(app).filter(|_| alerts::prompt_tagged::<WarpGridAsk>(app) == Some(id))?;
    Some((COMMAND.to_owned(), ask.params.clone()))
}

/// Why OK on the open question `id` cannot apply its grid now: the warp it asked about is no longer the open one. The
/// control channel refuses the answer with it, so the question stays open and no success is reported for a grid that
/// was not applied. `None` for another dialog or a warp that still matches.
pub(crate) fn refusal(app: &PhotocraftApp, id: DialogId) -> Option<String> {
    let ask = alerts::prompt_tag::<WarpGridAsk>(app).filter(|_| alerts::prompt_tagged::<WarpGridAsk>(app) == Some(id))?;
    stale(app, ask).err()
}

fn stale(app: &PhotocraftApp, ask: &WarpGridAsk) -> Result<(), String> {
    if open_warp(app) == Some((ask.session, &ask.warp)) { Ok(()) } else { Err(tl!("The warp changed before its grid could be changed.").into()) }
}

/// Whether automation may run the grid change `params` describe: judged as `edit.transform.warpGrid` is when sent
/// directly, for a pick or an answer that automation gives (a control request or synthetic input).
pub(crate) fn authorized(app: &PhotocraftApp, params: &Value) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    if app.automation_input
        && let Some(authorize) = app.services.automation_command.as_ref()
    {
        authorize(COMMAND, params).map_err(|error| error.to_string())?;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, params);
    Ok(())
}

/// The `PROMPTS` entry: OK gives the flat grid and keeps a ticked "Don't show again"; Cancel changes nothing. `false`
/// for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<WarpGridAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    let result = stale(app, &ask).and_then(|()| authorized(app, &ask.params)).and_then(|()| crate::transform_tool::flat_warp_grid(app, &ask.params));
    match result {
        Ok(()) if answer.skip => alerts::remember_skip(app, PREF),
        Ok(()) => {}
        Err(error) => alerts::report_error(app, error),
    }
    true
}
