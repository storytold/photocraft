//! A normal (non-Alt) click on the Channels panel's trash button asks before deleting an alpha or spot channel,
//! or leaving Quick Mask, as in the reference application. Alt+click, a row dropped on the button, the menus and
//! `channel.delete` run directly (automation, the command line) never ask.

#[cfg(not(target_arch = "wasm32"))]
use craft::ui::dialog::DialogId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;
use crate::panels::channels_panel::Row;

/// What the question asked about.
enum Target {
    /// An alpha or spot channel, by its identity: a replacement at the same index is another channel.
    Channel(photocraft_doc::ChannelId),
    QuickMask,
}

/// The pending question: the active document's identity when it was asked, and its target.
pub(crate) struct Pending {
    asked: Asked,
    target: Target,
}

/// The active document's ID, its admission serial, its revision, and the session's active generation.
type Asked = (u64, Option<u64>, u64, u64);

fn asked(app: &PhotocraftApp) -> Option<Asked> {
    let generation = app.session.active_generation();
    app.session.active().map(|st| (st.doc.id.0, app.session.document_serial(st.doc.id), st.revision, generation))
}

/// Asks before deleting `row`: an alpha or spot channel, or the Quick Mask row.
pub(crate) fn ask(app: &mut PhotocraftApp, row: Row) {
    let Some(asked) = asked(app) else { return };
    let (name, target) = match row {
        Row::Alpha(i) => {
            let Some(channel) = app.session.active().and_then(|st| st.doc.channels.get(i)) else { return };
            (channel.name.clone(), Target::Channel(channel.id.clone()))
        }
        Row::QuickMask => (tl!("Quick Mask").to_owned(), Target::QuickMask),
        _ => return,
    };
    let question = crate::i18n::fmt(tl!("Delete the channel “{name}”?"), &[("name", name.as_str())]);
    let prompt = StandardPrompt::custom(question)
        .title(tl!("Delete Channel").to_owned())
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .tag(Pending { asked, target });
    if alerts::open_prompt(app, prompt).is_err() {
        alerts::report_error(app, tl!("Answer the open question first, then delete the channel again."));
    }
}

/// The `PROMPTS` entry: Yes acts only while the document and the target are still the ones asked about;
/// No and Escape change nothing. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(pending) = answer.take_tag::<Pending>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if let Some(reason) = refusal_for(app, &pending) {
        alerts::report_error(app, reason);
        return true;
    }
    let result = match pending.target {
        Target::Channel(id) => {
            let Some(index) = app.session.active().and_then(|st| st.doc.channels.iter().position(|channel| channel.id.is(&id))) else {
                alerts::report_error(app, tl!("The document changed. Please request deletion again."));
                return true;
            };
            app.run("channel.delete", json!({ "channel": index }))
        }
        Target::QuickMask => crate::panels::run_quick_mask(app, json!({ "on": false })),
    };
    if let Err(error) = result {
        alerts::report_error(app, error);
    }
    true
}

/// Why an affirmative answer on the open question `id` cannot run now. The control channel answers with it and
/// leaves the question open, so it reports no success for a deletion that did not happen. `None` for another dialog
/// or a question that can still run.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn refusal(app: &PhotocraftApp, id: DialogId) -> Option<String> {
    pending_in(app, id).and_then(|pending| refusal_for(app, pending))
}

/// The command and params the open question `id`'s affirmative answer runs, judged by the automation policy; `None`
/// for another dialog or a stale question, whose refusal is reported instead.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn command_of(app: &PhotocraftApp, id: DialogId) -> Option<(String, serde_json::Value)> {
    let pending = pending_in(app, id)?;
    if refusal_for(app, pending).is_some() {
        return None;
    }
    match &pending.target {
        Target::Channel(id) => app
            .session
            .active()
            .and_then(|st| st.doc.channels.iter().position(|channel| channel.id.is(id)))
            .map(|index| ("channel.delete".to_owned(), json!({ "channel": index }))),
        Target::QuickMask => Some(("select.editInQuickMaskMode".to_owned(), json!({ "on": false }))),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn pending_in<'a>(app: &'a PhotocraftApp, id: DialogId) -> Option<&'a Pending> {
    alerts::prompt_tag::<Pending>(app).filter(|_| alerts::prompt_tagged::<Pending>(app) == Some(id))
}

fn refusal_for(app: &PhotocraftApp, pending: &Pending) -> Option<String> {
    let changed = || tl!("The document changed. Please request deletion again.").into();
    if asked(app) != Some(pending.asked) {
        return Some(changed());
    }
    match &pending.target {
        Target::Channel(id) => app
            .session
            .active()
            .and_then(|st| st.doc.channels.iter().find(|channel| channel.id.is(id)))
            .is_none()
            .then(changed),
        Target::QuickMask => app.session.active().is_none_or(|st| st.doc.quick_mask.is_none()).then(changed),
    }
}
