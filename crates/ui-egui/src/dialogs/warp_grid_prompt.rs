//! Another grid size for a Warp grid whose points were moved first asks whether to go on (#27835): the new grid starts
//! flat. A warning icon beside the text, OK (the default) and Cancel, and a "Don't show again" box kept with the other
//! dialog preferences, after which the change goes ahead unasked. OK is one step of the open transform session; Cancel
//! or Escape changes nothing. A flat grid, the Default grid and a preset style never ask, and keep their shape.
//! `edit.transform.warpGrid` (scripts, agents, the control channel) never asks and always keeps the shape.

use craft::behavior::IconId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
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

fn open_warp(app: &PhotocraftApp) -> Option<(u64, &Warp)> {
    let t = app.ui.transform.as_ref()?;
    Some((t.id, &t.session.warp()?.warp))
}

/// Opens the question before the grid `params` (`edit.transform.warpGrid`'s) replaces the edited one. `false` when
/// "Don't show again" was ticked: the caller goes ahead.
pub(crate) fn ask(app: &mut PhotocraftApp, params: &Value) -> bool {
    if alerts::dismissed(app, PREF) {
        return false;
    }
    let Some((session, warp)) = open_warp(app) else { return false };
    let ask = WarpGridAsk { session, warp: warp.clone(), params: params.clone() };
    let prompt = StandardPrompt::custom(tl!(QUESTION).to_owned())
        .title(tl!("Warp").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .dont_show_again()
        .tag(ask);
    // An `Err` is a question already open: the pick waits for its answer.
    let _ = alerts::open_prompt(app, prompt);
    true
}

/// The `PROMPTS` entry: OK gives the flat grid and keeps a ticked "Don't show again"; Cancel changes nothing. `false`
/// for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<WarpGridAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    let result = if open_warp(app) == Some((ask.session, &ask.warp)) {
        crate::transform_tool::flat_warp_grid(app, &ask.params)
    } else {
        Err(tl!("The warp changed before its grid could be changed.").into())
    };
    match result {
        Ok(()) if answer.skip => alerts::remember_skip(app, PREF),
        Ok(()) => {}
        Err(error) => alerts::report_error(app, error),
    }
    true
}
