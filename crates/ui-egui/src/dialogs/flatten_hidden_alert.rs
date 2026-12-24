//! Layer › Flatten Image on a document with hidden layers first asks whether to discard them (#30584). Scripts, actions
//! and automation are never asked.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::DocId;
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;

/// Its "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "layer.flattenImage.hiddenLayers";

pub const COMMAND: &str = "layer.flattenImage";

/// The document the open question is about, and its edit count then.
#[derive(PartialEq)]
pub(crate) struct FlattenHidden {
    document: DocId,
    revision: u64,
}

impl FlattenHidden {
    fn of_active(app: &PhotocraftApp) -> Option<Self> {
        app.session.active().map(|st| Self { document: st.doc.id, revision: st.revision })
    }
}

/// Whether the menu's Flatten Image asks first: a person chose it, a layer is hidden, and "Don't show again" was not ticked.
pub(crate) fn asks(app: &PhotocraftApp) -> bool {
    if app.automation_input || app.programmatic_playback {
        return false;
    }
    let hides_a_layer = app.session.active().is_some_and(|st| st.doc.walk().iter().any(|(_, _, layer)| !layer.visible));
    hides_a_layer && !alerts::dismissed(app, PREF)
}

/// Opens the question about the active document; the id of the question already open when there is one.
pub(crate) fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    let prompt = StandardPrompt::custom(tl!("Flattening the image discards its hidden layers. Flatten it anyway?").to_owned())
        .title(tl!("Flatten Image").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .dont_show_again()
        .tag(FlattenHidden::of_active(app)?);
    Some(alerts::open_prompt(app, prompt).unwrap_or_else(|open| open))
}

/// The `PROMPTS` entry: OK keeps a ticked "Don't show again" and flattens the document the question was about.
/// `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<FlattenHidden>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if answer.skip {
        alerts::remember_skip(app, PREF);
    }
    let flattened = if FlattenHidden::of_active(app).as_ref() == Some(&asked) {
        app.run(COMMAND, json!({})).map(|_| ())
    } else {
        Err(tl!("The document changed before it could be flattened.").into())
    };
    if let Err(error) = flattened {
        alerts::report_error(app, error);
    }
    true
}
