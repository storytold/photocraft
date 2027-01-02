//! Layer › Video Layers › Restore All Frames asks before it discards the paint on every frame of the layer (#30677).
//! `engine.execute`, injected input and action playback are never asked; `ui.menu.invoke` is, like a menu click.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::LayerId;
use photocraft_engine::DocInstance;
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

const COMMAND: &str = "layer.videoLayers.restoreAllFrames";

/// The document and the layer the open question is about. The document as it was opened then: one that is closed and opened
/// again meanwhile can have the same ids.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct RestoreAllAsk(DocInstance, LayerId);

impl RestoreAllAsk {
    /// The layer the command would act on now.
    fn now(app: &PhotocraftApp) -> Option<Self> {
        app.session.active().and_then(|st| Some(Self(app.session.instance_of(st.doc.id)?, st.active_layer?)))
    }
}

/// Whether command `id` asks first: it came through `menus::invoke` without parameters, and several frames are painted. A
/// layer with one painted frame was not measured and is restored at once.
pub(crate) fn asks(app: &PhotocraftApp, id: &str, params: &Value) -> bool {
    let plain = params.is_null() || params.as_object().is_some_and(|object| object.is_empty());
    id == COMMAND && plain && !app.automation_input && !app.programmatic_playback && photocraft_engine::video_cmds::several_frames_painted(&app.session)
}

/// Opens the question for the active layer; `None` without one. Refused while another question is open.
pub(crate) fn open(app: &mut PhotocraftApp) -> Option<Result<DialogId, String>> {
    let asked = RestoreAllAsk::now(app)?;
    let layer = app.session.active()?.doc.layer(asked.1)?.name.clone();
    let question = crate::i18n::fmt(tl!("Discard the changes to all frames of the layer “{layer}”?"), &[("layer", &layer)]);
    let prompt = StandardPrompt::custom(question)
        .title(tl!("Restore All Frames").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("Discard").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(asked);
    Some(alerts::open_prompt(app, prompt).map_err(|_| tl!("Answer the open question first.").to_owned()))
}

/// The command Discard on the open question `id` runs, which the automation policy judges it as; `None` for another dialog.
pub(crate) fn command_of(app: &PhotocraftApp, id: DialogId) -> Option<(String, Value)> {
    (alerts::prompt_tagged::<RestoreAllAsk>(app) == Some(id)).then(|| (COMMAND.to_owned(), json!({})))
}

/// The `PROMPTS` entry: Discard restores the frames of the layer the question is about. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<RestoreAllAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    // The command takes the active layer: with another one active now it would clear frames nobody asked about.
    if RestoreAllAsk::now(app) != Some(asked) {
        alerts::report_error(app, tl!("The document or its active layer changed, so no frame was restored. Choose Restore All Frames again."));
        return true;
    }
    // Injected Enter and a click on the drawn Discard close the question without `dialogs::confirm`: it is judged here.
    if let Err(error) = super::purge_prompt::authorized(app, COMMAND) {
        alerts::report_error(app, error);
        return true;
    }
    // As from the menu: a held Type box drag is applied first, and the History panel shows the new state.
    crate::type_box_preview::end_drag(app);
    let history = crate::panels::history::mark(app);
    let result = app.run(COMMAND, json!({}));
    crate::panels::history::file(app, history);
    match result {
        Ok(_) => crate::palette::note_recent(app, COMMAND),
        Err(error) => alerts::report_error(app, error),
    }
    true
}
