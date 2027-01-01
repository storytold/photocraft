//! Warp Text on a type layer that is all Faux Bold first asks whether to go on, as the warp then removes Faux Bold
//! (#32432). OK opens the dialog, whose OK removes Faux Bold and applies the warp in one step; Cancel opens nothing.
//! `type.warpText` itself (scripts, actions, the control channel) never asks.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{DocId, LayerContent, LayerId};

use super::alerts;
use crate::PhotocraftApp;

/// The layer the open question is about.
#[derive(PartialEq)]
pub(crate) struct WarpFauxBold {
    document: DocId,
    layer: LayerId,
}

impl WarpFauxBold {
    /// The one selected layer, when its text is all Faux Bold. Some Faux Bold, several layers and text being edited were
    /// not measured, and a layer that Lock All or its own position lock stops can't be warped: none of them asks.
    fn of_active(app: &PhotocraftApp) -> Option<Self> {
        if app.ui.text_edit.is_some() {
            return None;
        }
        let st = app.session.active()?;
        let &[layer] = st.selected_layers() else { return None };
        let LayerContent::Text(text) = &st.doc.layer(layer)?.content else { return None };
        // Only the locks that refuse the warp: Lock All of the layer or a group around it, and the layer's own position
        // lock. A group's position lock lets the warp pass.
        let refused = st.doc.effective_locks(layer).all || st.doc.layer(layer)?.locks.position;
        let asks = !refused && !text.text.is_empty() && text.char_runs().iter().all(|run| run.style.faux_bold);
        asks.then_some(Self { document: st.doc.id, layer })
    }
}

/// Opens Warp Text, or the question before it.
pub(crate) fn open(app: &mut PhotocraftApp, label: &str) -> Result<DialogId, String> {
    let Some(ask) = WarpFauxBold::of_active(app) else { return super::open_command_dialog(app, "type.warpText", label) };
    let prompt = StandardPrompt::custom(tl!("Warping this text removes its Faux Bold. Continue?").to_owned())
        .title(tl!("Warp Text").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(ask);
    alerts::open_prompt(app, prompt).map_err(|_| tl!("Answer the open question first.").to_owned())
}

/// The `PROMPTS` entry: OK opens the dialog for the layer the question was about. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<WarpFauxBold>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    let opened = if WarpFauxBold::of_active(app).as_ref() == Some(&asked) {
        super::filter_dialog::open_warp_text_removing_faux_bold(app).map(|_| ())
    } else {
        Err(tl!("The text layer changed before it could be warped.").into())
    };
    if let Err(error) = opened {
        alerts::report_error(app, error);
    }
    true
}
