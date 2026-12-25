//! Layer › Flatten Image on a document with hidden layers first asks whether to discard them (#30584). Scripts, actions
//! and automation are never asked.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::DocId;
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

/// Its "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "layer.flattenImage.hiddenLayers";

const COMMAND: &str = "layer.flattenImage";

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

/// Whether command `id` is the menu's Flatten Image and asks first: a person chose it, a layer is hidden, and "Don't
/// show again" was not ticked.
pub(crate) fn asks(app: &PhotocraftApp, id: &str, params: &Value) -> bool {
    let from_menu = id == COMMAND && params.as_object().is_none_or(|object| object.is_empty());
    from_menu && !app.automation_input && !app.programmatic_playback && hides_a_layer(app) && !alerts::dismissed(app, PREF)
}

/// Whether the active document has a hidden layer. A hidden group alone doesn't count: whether it asks was not measured.
fn hides_a_layer(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.doc.walk().iter().any(|(_, _, layer)| !layer.visible && !layer.is_group()))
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
        flatten(app)
    } else {
        Err(tl!("The document changed before it could be flattened.").into())
    };
    if let Err(error) = flattened {
        alerts::report_error(app, error);
    }
    true
}

/// Flattens as the menu does: a held Type box drag is applied first, and the panels show the new state and layer.
fn flatten(app: &mut PhotocraftApp) -> Result<(), String> {
    crate::type_box_preview::end_drag(app);
    let revealed = crate::layer_reveal::mark(app);
    let history = crate::panels::history::mark(app);
    let result = app.run(COMMAND, json!({}));
    crate::layer_reveal::file(app, revealed);
    crate::panels::history::file(app, history);
    result.map(|_| ())
}
