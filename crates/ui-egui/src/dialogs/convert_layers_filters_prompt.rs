//! Layer › Smart Objects › Convert to Layers on a smart object with smart filters first asks whether to keep them
//! (#18469), as the reference application does: Yes (the default) bakes them into the pixels, No drops them, and an
//! unticked "Don't show again" box kept with the other dialog preferences remembers the answer. Escape and the close
//! action cancel with nothing changed. A smart object without smart filters never asks, nor does the command run with
//! params (scripts, actions, agents, the control channel), which the menu arm leaves to `retainFilters`.

use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{DocId, LayerContent, LayerId};
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

/// Its "Don't show again", under `Preferences::dialogs`, with the remembered answer in `retainFilters`.
pub const PREF: &str = "layer.smartObjects.convertToLayers.smartFilters";

const COMMAND: &str = "layer.smartObjects.convertToLayers";

/// What the question asked about: converting `layer` of `document`.
pub(crate) struct ConvertLayersFilters {
    document: DocId,
    layer: LayerId,
}

/// The active layer, when it is a smart object with smart filters.
fn target(app: &PhotocraftApp) -> Option<(DocId, LayerId)> {
    let st = app.session.active()?;
    let id = st.active_layer?;
    let filtered = matches!(&st.doc.layer(id)?.content, LayerContent::Smart(sm) if !sm.smart_filters.is_empty());
    filtered.then_some((st.doc.id, id))
}

/// What the menu's Convert to Layers did about the question.
pub(crate) enum Before {
    /// The question is open.
    Asked(DialogId),
    /// A ticked "Don't show again" answered it: the command ran with that answer and replied this.
    Ran(Value),
}

/// The menu's Convert to Layers: `None` when there is nothing to ask (the command runs as it is), else the answer a
/// ticked "Don't show again" remembered, run straight away, or the question, opened.
pub(crate) fn before(app: &mut PhotocraftApp) -> Option<Result<Before, String>> {
    let (document, layer) = target(app)?;
    if alerts::dismissed(app, PREF) {
        let retain = app.session.prefs().dialogs.get(PREF).and_then(|v| v.get("retainFilters")).and_then(Value::as_bool).unwrap_or(true);
        return Some(convert(app, layer, retain).map(|reply| {
            report_discarded(app, retain, &reply);
            Before::Ran(reply)
        }));
    }
    let prompt = StandardPrompt::custom(tl!("Keep the smart filters? Yes applies them to the pixels of the converted layers; No discards them.").to_owned())
        .title(tl!("Convert to Layers").to_owned())
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Alternate, tl!("No").to_owned())
        .dont_show_again()
        .tag(ConvertLayersFilters { document, layer });
    Some(Ok(Before::Asked(alerts::open_prompt(app, prompt).unwrap_or_else(|open| open))))
}

fn convert(app: &mut PhotocraftApp, layer: LayerId, retain: bool) -> Result<Value, String> {
    app.run(COMMAND, json!({"layer": layer.0, "retainFilters": retain}))
}

/// When Yes could not keep every filter (contents of several layers, hidden filters), the status line says so, since
/// the question promised them. `true` when it did.
fn report_discarded(app: &mut PhotocraftApp, retain: bool, reply: &Value) -> bool {
    let discarded = reply.get("discardedSmartFilters").and_then(Value::as_u64).unwrap_or(0);
    if !retain || discarded == 0 {
        return false;
    }
    app.ui.status =
        crate::i18n::fmt(tl!("Converted to layers. Smart filters that could not be kept were discarded: {count}"), &[("count", &discarded.to_string())]);
    app.ui.status_error = true;
    true
}

/// The `PROMPTS` entry: Yes and No convert, keeping or dropping the filters, and a ticked "Don't show again" keeps
/// that answer; Cancel (Escape) changes nothing. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<ConvertLayersFilters>() else { return false };
    let retain = match answer.choice {
        PromptChoice::Proceed => true,
        PromptChoice::Alternate => false,
        _ => return true,
    };
    let result = if target(app) == Some((ask.document, ask.layer)) {
        convert(app, ask.layer, retain)
    } else {
        Err(tl!("The smart object changed before it could be converted.").into())
    };
    let reply = match result {
        Ok(reply) => reply,
        Err(error) => {
            alerts::report_error(app, error);
            return true;
        }
    };
    // Saving the remembered answer sets the status line too; the discarded count comes after it so it stays, with a
    // failed save's message kept beside it.
    let saved = if answer.skip { remember(app, retain) } else { Ok(()) };
    let reported = report_discarded(app, retain, &reply);
    if let Err(error) = saved {
        let message = crate::i18n::fmt(tl!("The preference could not be saved: {error}"), &[("error", &error)]);
        app.ui.status = if reported { format!("{} {message}", app.ui.status) } else { message };
        app.ui.status_error = true;
    }
    true
}

/// Keeps "Don't show again" with the answer it stands for.
fn remember(app: &mut PhotocraftApp, retain: bool) -> Result<(), String> {
    app.session.edit_prefs(|prefs| {
        prefs.dialogs.insert(PREF.into(), json!({"skip": true, "retainFilters": retain}));
    });
    crate::prefs_ui::save_preferences(app)
}
