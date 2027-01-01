//! The Adjustments panel's preset dialogs (#27438): the name dialog of New Preset, New Group and Rename, and the
//! question Delete asks first. The engine commands they run ask nothing.

use craft::ui::contract::Bind;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;
use photocraft_doc::DocId;
use photocraft_engine::cmd::adjustment_presets_cmds::{DELETE, MAX_NAME_CHARS, NEW_GROUP, RENAME, SAVE, library};
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

/// The key of the name dialog.
const NAME: &str = "adjustmentPresets.name";

/// The name dialog's result handler.
pub(crate) const NAME_FAMILY: super::params::ParamFamily = super::params::ParamFamily {
    check: Some(check_name),
    document: Some(name_document),
    ..super::params::ParamFamily::new(|key| key == NAME, run_name)
};

/// The document New Preset keeps layers of: the dialog closes with it. The other namings belong to no document.
fn name_document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// What the name dialog names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Naming {
    /// A new preset of the selected adjustment layers, first in the group (`None`: the first group).
    Preset { group: Option<String> },
    /// A new group, last in the group (`None`: at the top level).
    Group { parent: Option<String> },
    /// The preset or group `id`.
    Rename { id: String, group: bool },
}

/// What a dialog that was opened before the stored presets loaded says when it is answered after: the ids it holds
/// may name other presets now.
const STALE: &str = "The presets finished loading while this dialog was open. Open it again.";

/// Whether a dialog opened while the library was `attached` holds ids that may name other entries now: ids made
/// before the stored presets loaded are made anew when they load.
fn stale(app: &PhotocraftApp, attached: bool) -> bool {
    !attached && library(&app.session).is_attached()
}

/// Opens the name dialog; `default` is the name it offers, selected.
pub(crate) fn ask_name(app: &mut PhotocraftApp, naming: Naming, default: String) {
    let (title, mut captured, note, ok) = match &naming {
        Naming::Preset { group } => (tl!("New Preset"), json!({"action": "save", "group": group}), true, tl!("Save")),
        Naming::Group { parent } => (tl!("New Group"), json!({"action": "group", "parent": parent}), false, tl!("OK")),
        Naming::Rename { id, group } => {
            (if *group { tl!("Rename Group") } else { tl!("Rename Preset") }, json!({"action": "rename", "id": id}), false, tl!("OK"))
        }
    };
    // Only a dialog that holds an id can go stale when the stored presets load: one with no group named (first in the
    // first group, or at the top level) finds its place when it is answered.
    let holds_id = match &naming {
        Naming::Preset { group } => group.is_some(),
        Naming::Group { parent } => parent.is_some(),
        Naming::Rename { .. } => true,
    };
    captured["attached"] = json!(library(&app.session).is_attached() || !holds_id);
    captured["offered"] = json!(default.as_str());
    // New Preset keeps the layers selected now, in this document.
    if matches!(naming, Naming::Preset { .. })
        && let Some(st) = app.session.active()
    {
        captured["document"] = json!(st.doc.id.0);
        captured["layers"] = json!(st.selected_layers().iter().map(|layer| layer.0).collect::<Vec<_>>());
    }
    super::params::open_param_unsaved(app, NAME, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        let mut rows = vec![Param::new("name", tl!("Name:"), ParamKind::text(default.clone())).select_on_focus()];
        if note {
            rows.push(Param::read_only_text("note", Label::Empty, tl!("Only adjustment layers are included in the preset.")).full_width());
        }
        ParamDialog::command(NAME, title, rows).ok_label(Label::from(ok)).values(Bind::bound(fields))
    });
}

/// What New Preset says when another document became active while it was open.
const OTHER_DOCUMENT: &str = "Another document is active now. Open New Preset again.";

/// The message under the rows while the name is empty.
const EMPTY_NAME: &str = "Enter a name.";

/// Keeps the dialog open on an empty, blank or too long name, and says why under the rows.
fn check_name(_app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let name = result.fields.text("name").unwrap_or_default();
    if name.trim().is_empty() {
        return Err(Label::from(tl!(EMPTY_NAME)));
    }
    if name.trim().chars().count() > MAX_NAME_CHARS {
        return Err(Label::from(crate::i18n::fmt(tl!("Use at most {n} characters."), &[("n", &MAX_NAME_CHARS.to_string())])));
    }
    Ok(())
}

/// OK or Save: runs the command, then selects what it made. A rename to the name offered changes nothing, so a
/// built-in keeps following the interface language.
fn run_name(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let captured = super::params::captured(app, NAME);
    if stale(app, captured["attached"].as_bool().unwrap_or(true)) {
        alerts::report_error(app, tl!(STALE));
        return;
    }
    let name = result.fields.text("name").unwrap_or_default().trim().to_owned();
    let id_of = |key: &str| captured.get(key).and_then(Value::as_str).map(str::to_owned);
    if captured["action"] == "rename" && captured["offered"].as_str() == Some(name.as_str()) {
        return;
    }
    if captured["action"] == "save" && app.session.active().map(|st| st.doc.id.0) != captured["document"].as_u64() {
        alerts::report_error(app, tl!(OTHER_DOCUMENT));
        return;
    }
    let (cmd, params) = match captured["action"].as_str() {
        Some("save") => (SAVE, json!({"name": name, "group": id_of("group"), "layers": captured["layers"]})),
        Some("group") => (NEW_GROUP, json!({"name": name, "parent": id_of("parent")})),
        Some("rename") => (RENAME, json!({"name": name, "id": id_of("id")})),
        _ => return,
    };
    match app.run(cmd, params) {
        Ok(reply) => {
            let made = Made { command: cmd, id: reply["id"].as_str().unwrap_or_default().to_owned(), group: reply["group"].as_str().map(str::to_owned) };
            ctx.data_mut(|data| data.insert_temp(made_id(), Some(made)));
            ctx.request_repaint();
        }
        Err(error) => alerts::report_error(app, error),
    }
}

/// What the name dialog's command just made or renamed, for the panel to select.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Made {
    /// The command it ran.
    pub command: &'static str,
    /// The preset or group.
    pub id: String,
    /// The group a new preset went in.
    pub group: Option<String>,
}

/// Where [`Made`] waits for the panel, in the context's temporary data.
pub(crate) fn made_id() -> egui::Id {
    egui::Id::unique("photocraft.adjustments.presets.made")
}

/// Tags the open Delete question with what it deletes.
struct Doomed {
    id: String,
    group: bool,
    /// Whether the stored presets had loaded when the question was asked.
    attached: bool,
}

/// Asks before the preset or group `id`, named `name`, is deleted.
pub(crate) fn ask_delete(app: &mut PhotocraftApp, id: String, name: &str, group: bool) {
    let (title, question) = if group {
        (tl!("Delete Group"), crate::i18n::fmt(tl!("Delete the group “{name}” and its presets?"), &[("name", name)]))
    } else {
        (tl!("Delete Preset"), crate::i18n::fmt(tl!("Delete the preset “{name}”?"), &[("name", name)]))
    };
    let prompt = StandardPrompt::custom(question.clone())
        .title(title.to_owned())
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .tag(Doomed { id, group, attached: library(&app.session).is_attached() });
    match alerts::open_prompt(app, prompt) {
        Ok(_) => announce(app.ctx(), question, Politeness::Assertive),
        Err(_) => alerts::report_error(app, tl!("Answer the open question first, then delete again.")),
    }
}

/// OK deletes; Cancel leaves everything as it was.
pub(crate) fn answer_delete(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(doomed) = answer.take_tag::<Doomed>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if stale(app, doomed.attached) {
        alerts::report_error(app, tl!(STALE));
        return true;
    }
    match app.run(DELETE, json!({ "id": doomed.id })) {
        Ok(_) => announce(ctx, if doomed.group { tl!("Preset group deleted.") } else { tl!("Preset deleted.") }, Politeness::Polite),
        Err(error) => alerts::report_error(app, error),
    }
    true
}
