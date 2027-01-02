//! Hold a Brushes panel deletion of a group, or of several selected presets (#27161), until the user confirms it. Direct
//! engine commands stay immediate.

use super::alerts;
use crate::PhotocraftApp;
use crate::panels::brush_panel::brushes::{BrushKey, preset_params};
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::runtime::access::{Politeness, announce};
use serde_json::json;

/// What the open question asks about.
enum Doomed {
    /// A group, by the name its presets store.
    Group(String),
    /// Several presets.
    Presets(Vec<BrushKey>),
}

struct Pending {
    what: Doomed,
    revision: craft::tracked::Revision,
}

pub(crate) fn ask(app: &mut PhotocraftApp, group: &str, label: &str) {
    let question = crate::i18n::fmt(tl!("Delete the group “{group}” and its brushes?"), &[("group", label)]);
    let refused = tl!("Answer the open question first, then delete the group again.");
    open(app, tl!("Delete Group"), question, Doomed::Group(group.to_owned()), refused);
}

/// Asks once before the presets `keys` are deleted together.
pub(crate) fn ask_presets(app: &mut PhotocraftApp, keys: Vec<BrushKey>) {
    let lang = crate::i18n::current();
    let question = crate::i18n::trn(lang, keys.len() as u64, "Delete the {n} selected brush preset?", "Delete the {n} selected brush presets?");
    let refused = tl!("Answer the open question first, then delete the brush presets again.");
    open(app, tl!("Delete Brush Presets"), question, Doomed::Presets(keys), refused);
}

fn open(app: &mut PhotocraftApp, title: &str, question: String, what: Doomed, refused: &str) {
    let prompt = StandardPrompt::custom(question.clone())
        .title(title.to_owned())
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(Pending { what, revision: app.session.tools.presets.revision() });
    match alerts::open_prompt(app, prompt) {
        Ok(_) => announce(app.ctx(), question, Politeness::Assertive),
        Err(_) => alerts::report_error(app, refused),
    }
}

pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(pending) = answer.take_tag::<Pending>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    // Groups and presets are addressed by name. A replacement could have the same name as the one we displayed.
    if app.session.tools.presets.revision() != pending.revision {
        alerts::report_error(app, tl!("The brush presets changed. Please request deletion again."));
        return true;
    }
    let (deleted, said) = match pending.what {
        Doomed::Group(group) => (app.run("brush.presets.deleteGroup", json!({"group": group})).map(drop), tl!("Brush group deleted.")),
        Doomed::Presets(keys) => (delete_presets(app, keys), tl!("Brush presets deleted.")),
    };
    match deleted {
        Ok(()) => {
            // A preset that shares a deleted one's name does not take over the panel's selection.
            crate::brush_panel::brushes::reset_selection(app);
            announce(ctx, said, Politeness::Polite);
        }
        Err(error) => alerts::report_error(app, error),
    }
    true
}

/// Deletes the presets `keys`. Presets sharing a name are told apart by how many come before them, so the later ones go
/// first. An error says how many went before it.
fn delete_presets(app: &mut PhotocraftApp, mut keys: Vec<BrushKey>) -> Result<(), String> {
    keys.sort_by_key(|key| std::cmp::Reverse(key.preset_name().map(|(_, nth)| nth)));
    for (gone, (name, nth)) in keys.iter().filter_map(BrushKey::preset_name).enumerate() {
        let Err(error) = app.run("brush.presets.delete", preset_params(name, nth)) else { continue };
        if gone == 0 {
            return Err(error);
        }
        let went = crate::i18n::trn(crate::i18n::current(), gone as u64, "{n} brush preset was deleted.", "{n} brush presets were deleted.");
        return Err(format!("{error} {went}"));
    }
    Ok(())
}
