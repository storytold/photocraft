//! Hold a Brushes panel group deletion until the user confirms it. Direct engine commands stay immediate.

use super::alerts;
use crate::PhotocraftApp;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::runtime::access::{Politeness, announce};
use serde_json::json;

struct Pending {
    group: String,
    revision: craft::tracked::Revision,
}

pub(crate) fn ask(app: &mut PhotocraftApp, group: &str, label: &str) {
    let question = crate::i18n::fmt(tl!("Delete the group “{group}” and its brushes?"), &[("group", label)]);
    let prompt = StandardPrompt::custom(question.clone())
        .title(tl!("Delete Group").to_owned())
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(Pending { group: group.to_owned(), revision: app.session.tools.presets.revision() });
    match alerts::open_prompt(app, prompt) {
        Ok(_) => announce(app.ctx(), question, Politeness::Assertive),
        Err(_) => alerts::report_error(app, tl!("Answer the open question first, then delete the group again.")),
    }
}

pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(pending) = answer.take_tag::<Pending>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    // A group is addressed by name. A replacement could have the same name as the one we displayed.
    if app.session.tools.presets.revision() != pending.revision {
        alerts::report_error(app, tl!("The brush presets changed. Please request deletion again."));
        return true;
    }
    match app.run("brush.presets.deleteGroup", json!({"group": pending.group})) {
        Ok(_) => {
            // A preset that shares a deleted one's name does not take over the panel's selection.
            crate::brush_panel::brushes::reset_selection(app);
            announce(ctx, tl!("Brush group deleted."), Politeness::Polite);
        }
        Err(error) => alerts::report_error(app, error),
    }
    true
}
