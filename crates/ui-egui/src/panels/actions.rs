//! Actions panel: record and replay command sequences.
//!
//! The list and the recording flag live on the engine session (`actions.record` / `stop` /
//! `play` / `list` / `get` / `delete` / `move` / `rename`), so the panel, the CLI and MCP share them.
//! The rows, the footer and the context menus are the framework's [`ActionsPanel`]; this module
//! keeps the panel's state, maps its events to engine commands ([`apply_actions_events`]) and holds
//! the selection rules Batch, Droplet and Play share.

use craft::automation::ui::actions::{
    ActionMove, ActionPlace, ActionSelection, ActionsEvent, ActionsPanel, ActionsPanelState, ActionsSettings, DIALOG_COLUMN, INCLUDE_COLUMN,
};
use craft::ui::contract::{Bind, Entry, Outcome as _, Props as _, Show as _, SweepStep, ToggleEdit};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::Label;
use photocraft_engine::actions_cmds::ActionsExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

use photocraft_engine::actions_cmds::{self, Action};

use crate::PhotocraftApp;

use host::PhotoActions;

pub(crate) mod dialogs;
mod files;
mod host;
pub(crate) mod library;
pub(crate) mod menu;
pub(crate) mod menu_item;
pub(crate) mod playback;
pub(crate) mod record_again;
pub(crate) mod runner;

#[cfg(test)]
pub(crate) use runner::play_targets;
pub(crate) use runner::{
    Gate, PausedPlaybacks, abandoned, authorize_owned, authorize_panel_preview, check_editor, fail_crop_doc_changed, is_editor, journal_view,
    open_recorded_editor, play, report_play, resume, resume_crop_step, resume_spelling, run_crop_step, run_paused, run_step_dialog, spelling_change, stopped,
    suspended_guard, token_of,
};

#[cfg(test)]
mod batch_set_action_tests;
#[cfg(test)]
mod crop_playback_tests;
#[cfg(test)]
mod drag_drop_tests;
#[cfg(test)]
mod files_tests;
#[cfg(test)]
mod library_tests;
#[cfg(test)]
mod menu_tests;
#[cfg(test)]
mod missing_layer_tests;
#[cfg(test)]
mod panel_menu_tests;
#[cfg(test)]
mod playback_tests;
#[cfg(test)]
mod record_again_tests;
#[cfg(test)]
mod runner_tests;
#[cfg(test)]
mod stop_tests;
#[cfg(test)]
mod tests;

/// The Actions panel's state: the framework panel's selection, expansion and settings. The action
/// list itself is [`ActionsExt::actions`](photocraft_engine::actions_cmds::ActionsExt::actions). Only Button Mode and the collapsed sets
/// are saved (see [`saved`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "saved::Saved", into = "saved::Saved")]
pub struct ActionsUi {
    /// What the framework panel keeps between passes.
    pub panel: ActionsPanelState,
    /// The action whose in-place rename the next pass opens (the panel menu's Rename), taken once.
    rename: Option<usize>,
}

/// The saved form of [`ActionsUi`], with the keys earlier saved states wrote.
mod saved {
    use serde::{Deserialize, Serialize};

    use super::{ActionsSettings, ActionsUi};

    /// Button Mode and the collapsed sets.
    #[derive(Default, Serialize, Deserialize)]
    #[serde(default)]
    pub(super) struct Saved {
        pub(super) button_mode: bool,
        pub(super) collapsed_sets: Vec<String>,
    }

    impl From<Saved> for ActionsUi {
        fn from(saved: Saved) -> Self {
            let mut ui = ActionsUi::default();
            ui.panel.settings = ActionsSettings::new(saved.button_mode, saved.collapsed_sets);
            ui
        }
    }

    impl From<ActionsUi> for Saved {
        fn from(ui: ActionsUi) -> Self {
            Saved { button_mode: ui.panel.settings.button_mode, collapsed_sets: ui.panel.settings.collapsed_sets }
        }
    }
}

pub(crate) fn label_of(id: &str) -> String {
    photocraft_engine::commands::find(id)
        .map(|c| c.label)
        .or_else(|| crate::menus::UI_COMMANDS.iter().find(|c| c.0 == id).map(|c| c.1))
        // Shell menu items recorded as steps, like Save a Copy (#4373).
        .or_else(|| crate::menu_catalog::CATALOG.iter().find(|c| c.3 == id).map(|c| c.1))
        .map(|label| label.trim_end_matches('…').to_string())
        .unwrap_or_else(|| id.to_string())
}

/// The action a selected row belongs to: the action itself or the action of a selected step.
fn selected_action_index(app: &PhotocraftApp) -> Option<usize> {
    match app.ui.actions.panel.selected.as_ref()? {
        ActionSelection::Action(i) | ActionSelection::Step(i, _) => Some(*i).filter(|i| *i < app.session.actions().list.actions().len()),
        _ => None,
    }
}

/// The selected action, else the first action of the selected set (Batch and Create Droplet start
/// on the panel's selection), else the first one.
pub fn selected_action(app: &PhotocraftApp) -> Option<&Action> {
    let list = &app.session.actions().list;
    selected_action_index(app)
        .and_then(|i| list.action(i))
        .or_else(|| selected_set_actions(app).first().and_then(|i| list.action(*i)))
        .or_else(|| list.action(0))
}

/// One Action dropdown entry of the Batch and Create Droplet dialogs.
pub struct ActionChoice {
    /// The action's index in the action list.
    pub index: usize,
    /// The action's name: what the dropdown lists and what the form sends. The list keeps action names unique
    /// across all its sets, so a name picks the same one action its position does, and a recorded step keeps
    /// naming that action when the list is reordered or shortened.
    pub name: String,
}

/// One Set dropdown entry of those dialogs: the set it shows and the actions it offers. The
/// actions outside any set form one entry with the empty id, which the dialogs show as the
/// reference application words it.
pub struct ActionSetChoices {
    /// The set the entry shows; `""` stands for the actions outside any set, which the form sends
    /// without a set.
    pub id: String,
    /// The entry's actions in list order - actions without steps included - each by its index in
    /// the action list and its name; empty for an empty set.
    pub actions: Vec<ActionChoice>,
}

/// The Set dropdown of the Batch and Create Droplet dialogs, as in the reference application
/// (#13672): the actions outside any set first when the list holds any, then every set in
/// panel order, empty sets included - and each entry's actions in list order, actions without
/// steps included. The list keeps action names unique across all its sets, so no entry repeats
/// a name the reference application's would.
pub fn action_form_choices(app: &PhotocraftApp) -> Vec<ActionSetChoices> {
    let list = &app.session.actions().list;
    let offered = |indices: Vec<usize>| -> Vec<ActionChoice> {
        indices.into_iter().filter_map(|index| list.action(index).map(|action| ActionChoice { index, name: action.name.clone() })).collect()
    };
    let mut choices = Vec::new();
    let loose: Vec<usize> = (0..list.actions().len()).filter(|index| list.set_of(*index).is_none()).collect();
    if !loose.is_empty() {
        choices.push(ActionSetChoices { id: String::new(), actions: offered(loose) });
    }
    for set in list.sets() {
        choices.push(ActionSetChoices { id: set.to_owned(), actions: offered(set_actions(app, set)) });
    }
    choices
}

/// The action the two forms open on, as its index in the list: the same selection rule as
/// [`selected_action`] (#10612).
fn opened_action_index(app: &PhotocraftApp) -> Option<usize> {
    let list = &app.session.actions().list;
    selected_action_index(app)
        .or_else(|| selected_set_actions(app).first().copied())
        .or_else(|| if list.actions().is_empty() { None } else { Some(0) })
        .filter(|index| list.action(*index).is_some())
}

/// The name of the action `value` names in the list's `names`: a name as it is, or an index into
/// the list, as the two commands take both.
fn action_name(names: &[String], value: &Value) -> Option<String> {
    match value {
        Value::String(name) => Some(name.clone()),
        index => index.as_u64().and_then(|index| usize::try_from(index).ok()).and_then(|index| names.get(index)).cloned(),
    }
}

/// The Set and Action rows of the Batch and Create Droplet forms (#13672). Set is always shown
/// with every entry of [`action_form_choices`]; the rows open on the panel's selected action
/// (#10612), or on the step's own set and action in a recorded step's editor (`recorded`), where a
/// set or action that is not loaded stays selectable so confirming the editor keeps it. The Action
/// dropdown lists only the chosen set's actions, in list order, and holds the chosen action's name
/// (a script may write its list index; the row turns it into the name). It follows the Set row like
/// Match Color's layer follows its document: an action the chosen set does not hold falls back to
/// that set's first action, so changing the set selects it. An empty set offers no action and sends
/// none, which the command refuses as its own.
pub(crate) fn set_and_action_rows(app: &PhotocraftApp, recorded: Option<&Value>) -> Option<Vec<Param>> {
    use crate::menus::view_cmds::dialogs::{BATCH_KEPT_CHOICE, batch_kept_label};
    let list = &app.session.actions().list;
    let names: Vec<String> = list.actions().iter().map(|action| action.name.clone()).collect();
    let kept_set = recorded.and_then(|values| values.get("set")).filter(|set| !set.is_null() && !set.is_string());
    let recorded_set = if kept_set.is_some() {
        BATCH_KEPT_CHOICE.to_owned()
    } else {
        recorded.and_then(|values| values.get("set")).and_then(Value::as_str).unwrap_or_default().to_owned()
    };
    let recorded_action = recorded.and_then(|values| values.get("action")).and_then(|action| action_name(&names, action)).filter(|name| !name.is_empty());
    let kept_action = recorded.and_then(|values| values.get("action")).filter(|action| action.is_number() && recorded_action.is_none()).cloned();
    let (open_set, open_action) = match recorded {
        Some(_) => (recorded_set.clone(), recorded_action.clone().unwrap_or_default()),
        None => {
            let open = opened_action_index(app)?;
            (list.set_of(open).unwrap_or_default().to_owned(), names.get(open).cloned().unwrap_or_default())
        }
    };
    let mut listing: Vec<(String, Vec<String>)> =
        action_form_choices(app).into_iter().map(|entry| (entry.id, entry.actions.into_iter().map(|action| action.name).collect())).collect();
    if recorded.is_some() {
        if !listing.iter().any(|(id, _)| *id == recorded_set) {
            listing.push((recorded_set.clone(), Vec::new()));
        }
        if let Some(name) = recorded_action
            && let Some((_, offered)) = listing.iter_mut().find(|(id, _)| *id == recorded_set)
            && !offered.contains(&name)
        {
            offered.push(name);
        }
    }
    let set_options: Vec<(String, Label)> = listing
        .iter()
        .map(|(id, _)| {
            let shown = if id == BATCH_KEPT_CHOICE
                && let Some(kept) = kept_set
            {
                batch_kept_label(kept)
            } else if id.is_empty() {
                Label::from(tl!("Ungrouped Actions"))
            } else {
                Label::from(id.clone())
            };
            (id.clone(), shown)
        })
        .collect();
    let set_row = Param::new("set", tl!("Set"), ParamKind::choice(set_options, Some(open_set)));
    let set_row = if kept_set.is_some() {
        set_row.disabled_options([BATCH_KEPT_CHOICE]).not_remembered()
    } else if kept_action.is_some() {
        set_row.not_remembered()
    } else {
        set_row
    };
    let listing = Arc::new(listing);
    let label = Label::from(tl!("Action"));
    Some(vec![
        set_row,
        Param::custom("action", label.clone(), move |ui, fields, _cx| {
            let set = fields.text("set").unwrap_or_default().to_owned();
            let offered: &[String] = listing.iter().find(|(id, _)| *id == set).map(|(_, offered)| offered.as_slice()).unwrap_or_default();
            if let Some(kept) = kept_action.as_ref()
                && set == recorded_set
                && fields.get("action").is_some_and(|field| serde_json::to_value(field).ok().as_ref() == Some(kept))
            {
                let mut entries = Vec::with_capacity(offered.len() + 1);
                entries.push(Entry::new(BATCH_KEPT_CHOICE.to_owned(), batch_kept_label(kept)));
                entries.extend(offered.iter().map(|name| Entry::new(name.clone(), Label::from(name.clone()))));
                let out = Select::new(label.clone(), Bind::given(BATCH_KEPT_CHOICE.to_owned()), &entries).enabled(true).show(ui);
                if let Some(name) = out.value().cloned()
                    && name != BATCH_KEPT_CHOICE
                {
                    fields.set("action", FieldValue::Text(name));
                }
                return out.response().clone();
            }
            let held = fields.text("action").map(str::to_owned).or_else(|| fields.int("action").and_then(|index| action_name(&names, &json!(index))));
            let shown = held.filter(|name| offered.contains(name)).or_else(|| offered.first().cloned());
            if fields.text("action") != shown.as_deref() {
                match &shown {
                    Some(name) => fields.set("action", FieldValue::Text(name.clone())),
                    // An empty set offers nothing: the key goes, and the command reports.
                    None => drop(fields.remove("action")),
                }
            }
            let entries: Vec<Entry<String>> = offered.iter().map(|name| Entry::new(name.clone(), Label::from(name.clone()))).collect();
            let out = Select::new(label.clone(), Bind::given(shown.unwrap_or_default()), &entries).enabled(!offered.is_empty()).show(ui);
            if let Some(name) = out.value().cloned() {
                fields.set("action", FieldValue::Text(name));
            }
            out.response().clone()
        })
        .opens_with(FieldValue::Text(open_action)),
    ])
}

/// The action the Batch and Create Droplet forms send at OK (#13672). The Action row follows the
/// Set row in its draw, but a value can lag the set between two writes no frame drew between them
/// (a set picked and OK pressed at once, or a script writing a list index): a missing action, or
/// one another set offers, becomes the chosen set's first action, the pick its dropdown shows. The
/// action goes to the command by its name, with its set (`filter_dialog::command_params` drops the
/// ungrouped entry's empty set): names are unique in the list, so the pair names exactly the action
/// the row showed. A recorded step keeps naming it when the list changes later, and an action
/// deleted while the dialog was open is refused by the command instead of being replaced by the one
/// that took its place.
pub(crate) fn playback_params(app: &PhotocraftApp, command: &str, fields: &DialogFields, params: Value) -> Value {
    if !matches!(command, "file.automate.batch" | "file.automate.createDroplet") {
        return params;
    }
    let mut params = params;
    let Some(map) = params.as_object_mut() else { return params };
    let Some(set) = fields.text("set") else { return params };
    let names: Vec<String> = app.session.actions().list.actions().iter().map(|action| action.name.clone()).collect();
    let raw = map.get("action").filter(|action| !action.is_null()).cloned();
    let held = raw.as_ref().and_then(|action| action_name(&names, action));
    let choices = action_form_choices(app);
    let Some(entry) = choices.iter().find(|choice| choice.id == set) else {
        // The chosen set is not loaded (gone since the dialog opened, or a recorded step's): the
        // command judges the pair as chosen.
        if let Some(name) = held {
            drop(map.insert("action".into(), json!(name)));
        }
        return params;
    };
    let offered = |name: &str| entry.actions.iter().any(|action| action.name == name);
    let chosen = match (held, raw) {
        // An action no set holds (deleted while the dialog was open) is the command's to refuse.
        (Some(name), _) if offered(&name) || !names.contains(&name) => Some(json!(name)),
        // So is an index past the end of the list.
        (None, Some(index)) if index.is_number() => Some(index),
        _ => entry.actions.first().map(|action| json!(action.name)),
    };
    match chosen {
        Some(action) => drop(map.insert("action".into(), action)),
        None => drop(map.remove("action")),
    }
    if command == "file.automate.batch" {
        crate::menus::view_cmds::dialogs::batch_playback_params(app, fields, map);
    }
    params
}

/// The selected set folder, if it still exists.
pub(crate) fn selected_set(app: &PhotocraftApp) -> Option<&str> {
    match app.ui.actions.panel.selected.as_ref()? {
        ActionSelection::Set(name) if app.session.actions().list.sets().contains(&name.as_str()) => Some(name),
        _ => None,
    }
}

/// The actions of `set`, in list order (empty for an empty or unknown set).
fn set_actions(app: &PhotocraftApp, set: &str) -> Vec<usize> {
    let list = &app.session.actions().list;
    (0..list.actions().len()).filter(|i| list.set_of(*i) == Some(set)).collect()
}

/// The actions of the selected set, in list order (empty when no set is selected, or it is empty).
fn selected_set_actions(app: &PhotocraftApp) -> Vec<usize> {
    selected_set(app).map(|set| set_actions(app, set)).unwrap_or_default()
}

#[cfg(test)]
/// What Play plays: the selected action; with a set folder selected, every action of that set in
/// order, as Photoshop plays a selected set (nothing for an empty set); else the first action.
pub(crate) fn playback_targets(app: &PhotocraftApp) -> Vec<usize> {
    if selected_set(app).is_some() {
        return selected_set_actions(app);
    }
    playback_selection(app).into_iter().collect()
}

#[cfg(test)]
/// Index of the playback target. Photoshop's Play button uses the first action when
/// the panel has actions but none of its rows is selected.
fn playback_selection(app: &PhotocraftApp) -> Option<usize> {
    if app.session.actions().list.actions().is_empty() { None } else { Some(selected_action_index(app).unwrap_or(0)) }
}

/// Steps in the `[[id, params], …]` shape batch and droplets already accept, without the
/// steps switched off in the panel.
pub fn action_steps(action: &Action) -> Vec<Value> {
    action.enabled_steps().map(|(_, step)| json!([step.command, step.params])).collect()
}

/// Named action bindings use the existing persisted shortcut overrides. Keeping the
/// name in the key means selecting or deleting another row cannot retarget F6; where names repeat,
/// each action has its own id ([`actions_cmds::play_shortcut_id`]), which the engine moves when
/// the list changes.
pub(crate) const SHORTCUT_PREFIX: &str = actions_cmds::PLAY_SHORTCUT_PREFIX;

/// The function-key id of the action at `index` (`None` past the list).
pub(crate) fn shortcut_id(list: &[Action], index: usize) -> Option<String> {
    actions_cmds::play_shortcut_id(list, index)
}

pub(crate) fn assign_shortcut(app: &mut PhotocraftApp, action: usize, shortcut: &str) -> Result<Value, String> {
    use photocraft_engine::prefs::normalize_shortcut;
    let id = shortcut_id(app.session.actions().list.actions(), action).ok_or("no such action")?;
    let mut set = serde_json::Map::new();
    let mut alternates = serde_json::Map::new();
    // A function key belongs to only one action, as its main key or an alternate, however the
    // key was spelled. Ordinary menu bindings remain intact and become available again when the
    // action binding is removed.
    if let Some(key) = normalize_shortcut(shortcut) {
        let same = |assigned: &String| normalize_shortcut(assigned).as_ref() == Some(&key);
        let prefs = app.session.prefs();
        for (other, assigned) in &prefs.shortcuts {
            if other.starts_with(SHORTCUT_PREFIX) && other != &id && same(assigned) {
                set.insert(other.clone(), json!(""));
            }
        }
        for (other, assigned) in &prefs.alternate_shortcuts {
            if other.starts_with(SHORTCUT_PREFIX) && other != &id && assigned.iter().any(same) {
                alternates.insert(other.clone(), json!(assigned.iter().filter(|a| !same(a)).collect::<Vec<_>>()));
            }
        }
    }
    set.insert(id, json!(shortcut));
    app.run("edit.keyboardShortcuts", json!({"set": set, "alternates": alternates, "allowUnknown": true, "removeConflicts": false}))
}

/// After Clear All, Reset, Replace or their undo the rows hold other actions: none stays
/// selected, open or in rename.
pub(crate) fn library_changed(app: &mut PhotocraftApp) {
    let ui = &mut app.ui.actions;
    ui.panel.selected = None;
    ui.panel.expanded.clear();
    ui.rename = None;
}

/// The set New Action records into: the selected action's, else the selected set folder's.
pub(crate) fn new_action_set(app: &PhotocraftApp) -> Option<String> {
    match selected_action_index(app) {
        Some(i) => app.session.actions().list.set_of(i).map(str::to_owned),
        None => selected_set(app).map(str::to_owned),
    }
}

/// Start recording: into action `into`, or into a new action in [`new_action_set`] when `None`.
/// The recorded action is selected and shown open, with its set open.
pub(crate) fn begin_recording(app: &mut PhotocraftApp, into: Option<usize>) {
    if app.session.recording.target.is_some() {
        return;
    }
    let params = match into {
        Some(i) => json!({"action": i}),
        None => new_action_set(app).map_or(json!({}), |set| json!({"set": set})),
    };
    let Ok(v) = app.run("actions.record", params) else { return };
    let Some(i) = v.get("index").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()) else { return };
    let Some(action) = app.session.actions().list.action(i) else { return };
    let set = action.set.clone();
    let panel = &mut app.ui.actions.panel;
    panel.selected = Some(ActionSelection::Action(i));
    panel.set_expanded(&app.session.actions().list, i, true);
    // Its set too, in case its folder is collapsed.
    if let Some(set) = set {
        panel.settings.collapsed_sets.retain(|c| *c != set);
    }
}

/// Duplicate one action or step and select the copy. A copied action is open when its source is;
/// the action of a copied step opens.
fn duplicate_row(app: &mut PhotocraftApp, action: usize, step: Option<usize>) -> Result<Value, String> {
    let source_open = app.ui.actions.panel.is_expanded(&app.session.actions().list, action);
    let result = app.run("actions.duplicate", json!({"action": action, "step": step}))?;
    let index = result["index"].as_u64().and_then(|i| usize::try_from(i).ok()).ok_or("the copy has no action index")?;
    let copied_step = result.get("step").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
    let panel = &mut app.ui.actions.panel;
    panel.selected = Some(match copied_step {
        Some(s) => ActionSelection::Step(index, s),
        None => ActionSelection::Action(index),
    });
    if step.is_some() || source_open {
        panel.set_expanded(&app.session.actions().list, index, true);
    }
    Ok(result)
}

/// Delete one action or step. False when the engine refused.
fn delete_row(app: &mut PhotocraftApp, action: usize, step: Option<usize>) -> bool {
    let mut params = json!({"action": action});
    if let Some(step) = step {
        params["step"] = json!(step);
    }
    // Expansion is keyed by name and count among namesakes, so a delete moves later namesakes' keys.
    let before = step.is_none().then(|| app.session.actions().list.clone());
    let deleted = app.run("actions.delete", params).is_ok();
    if let Some(before) = before.filter(|before| app.session.actions().list.actions().len() < before.actions().len()) {
        app.ui.actions.panel.remove_expanded(&before, action);
    }
    deleted
}

fn rename_action(app: &mut PhotocraftApp, index: usize, name: String) {
    let before = app.session.actions().list.clone();
    match app.run("actions.rename", json!({"action": index, "name": name})) {
        Ok(_) => {
            // Expansion is keyed by name and count among namesakes, so a rename moves namesakes' keys.
            if let Some(renamed) = app.session.actions().list.action(index).map(|action| action.name.clone()) {
                app.ui.actions.panel.rename_expanded(&before, index, &renamed);
            }
        }
        Err(e) => {
            let template = "Could not rename the action: {error}";
            app.ui.status = crate::i18n::fmt(tl!(template), &[("error", &e)]);
            app.ui.status_error = true;
        }
    }
}

/// Draws the Actions panel and runs what the user did in it.
pub fn panel(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let rename = app.ui.actions.rename.take();
    let paced = playback::pending(app);
    let host = PhotoActions::new(&app.session, paced);
    let mut widget = ActionsPanel::new(&mut app.ui.actions.panel, &app.session.actions().list).host(&host);
    if let Some(action) = rename {
        widget = widget.start_rename(action);
    }
    let out = widget.show(ui);
    apply_actions_events(app, out.events);
}

/// Runs the events of the panel, its footer, its row menus and its panel menu, in order. An error
/// other than a cancelled dialog goes to the status bar. A pass applies only the events it was
/// given.
pub(crate) fn apply_actions_events(app: &mut PhotocraftApp, events: Vec<ActionsEvent>) {
    for event in events {
        if let Err(e) = apply_event(app, event)
            && e != "cancelled"
        {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// Plays `targets` from step `from` and reports the result in the status bar.
fn play_and_report(app: &mut PhotocraftApp, targets: &[usize], from: usize) {
    match runner::play_targets(app, targets, from, 0) {
        Ok(Some(v)) => runner::report_play(app, &v),
        Ok(None) => {}
        Err(e) => {
            let template = "Action playback failed: {error}";
            app.ui.status = crate::i18n::fmt(tl!(template), &[("error", &e)]);
            app.ui.status_error = true;
        }
    }
}

/// The action and the step position after the selected row, for inserting a step.
fn insert_target(app: &PhotocraftApp) -> Result<(usize, Option<usize>), String> {
    match app.ui.actions.panel.selected.as_ref() {
        Some(ActionSelection::Action(i)) if *i < app.session.actions().list.actions().len() => Ok((*i, None)),
        Some(ActionSelection::Step(i, s)) if *i < app.session.actions().list.actions().len() => Ok((*i, Some(s.saturating_add(1)))),
        _ => Err(tl!("Select an action first.").to_string()),
    }
}

fn apply_event(app: &mut PhotocraftApp, event: ActionsEvent) -> Result<(), String> {
    match event {
        ActionsEvent::Play { action, from, .. } => play_and_report(app, &[action], from),
        ActionsEvent::PlaySet(set) => {
            let targets = set_actions(app, &set);
            play_and_report(app, &targets, 0);
        }
        ActionsEvent::BeginRecording { into, .. } => begin_recording(app, into),
        ActionsEvent::NewAction => begin_recording(app, None),
        ActionsEvent::StopRecording => {
            if !playback::stop(app) && app.session.recording.target.is_some() {
                app.run("actions.stop", json!({}))?;
            }
        }
        ActionsEvent::NewSet => dialogs::new_set_dialog(app).map(drop)?,
        ActionsEvent::InsertStop => dialogs::insert_stop_dialog(app).map(drop)?,
        ActionsEvent::Load => files::load_dialog(app).map(drop)?,
        ActionsEvent::ClearAll => library::clear_all(app).map(drop)?,
        ActionsEvent::Reset => library::reset(app).map(drop)?,
        ActionsEvent::Replace => library::replace(app).map(drop)?,
        ActionsEvent::Save { set, .. } => files::save_dialog(app, set).map(drop)?,
        ActionsEvent::Delete(row) => {
            let deleted = match row {
                ActionSelection::Action(i) => delete_row(app, i, None),
                ActionSelection::Step(i, s) => delete_row(app, i, Some(s)),
                // Deleting a whole set is not offered.
                _ => false,
            };
            if deleted {
                // The panel cannot tell which rows the delete removed.
                app.ui.actions.panel.selected = None;
            }
        }
        ActionsEvent::Duplicate(row) => match row {
            ActionSelection::Action(i) => duplicate_row(app, i, None).map(drop)?,
            ActionSelection::Step(i, s) => duplicate_row(app, i, Some(s)).map(drop)?,
            ActionSelection::Set(set) => {
                let result = app.run("actions.duplicate", json!({"set": set}))?;
                if let Some(copy) = result["set"].as_str() {
                    app.ui.actions.panel.selected = Some(ActionSelection::Set(copy.to_owned()));
                }
            }
            _ => {}
        },
        ActionsEvent::Rename { action, text, .. } => rename_action(app, action, text),
        ActionsEvent::SetColor { action, color, .. } => {
            app.run("actions.setColor", json!({"action": action, "color": color.name()}))?;
        }
        ActionsEvent::AssignShortcut { action, choice, .. } => {
            let key = choice.map_or_else(String::new, |c| photocraft_engine::atn_cmds::function_key_name(u16::from(c.key), c.shift, c.command));
            assign_shortcut(app, action, &key)?;
        }
        ActionsEvent::Reorder(ActionMove { row, place, .. }) => reorder(app, row, place)?,
        ActionsEvent::Toggle(SweepStep::Flip(edit) | SweepStep::Restore(edit)) => toggle_cell(app, &edit)?,
        ActionsEvent::RecordAgain { action, step, .. } => record_again::open(app, action, step).map(drop)?,
        ActionsEvent::InsertMenuItem => {
            let (action, at) = insert_target(app)?;
            menu_item::open(app, action, at).map(drop)?;
        }
        ActionsEvent::InsertPath => {
            let (action, at) = insert_target(app)?;
            app.run("actions.insertPath", json!({"action": action, "at": at, "name": app.ui.selected_path}))?;
        }
        ActionsEvent::PlaybackOptions => playback::open_dialog(app).map(drop)?,
        ActionsEvent::ToolRecording(on) => {
            app.run("actions.allowToolRecording", json!({"enabled": on}))?;
        }
        // Set Options and Batch are not offered; ShowOnly and its undo never arrive, the panel
        // reports per-cell Flip and Restore steps.
        _ => {}
    }
    Ok(())
}

/// A drop of an action (into a set or out of one) or of a step (within its action). A step has no
/// place in another action: the engine moves steps only inside their action. `index` is the final
/// position `actions.move` takes.
fn reorder(app: &mut PhotocraftApp, row: ActionSelection, place: ActionPlace) -> Result<(), String> {
    match (row, place) {
        (ActionSelection::Action(action), ActionPlace::Action { index, set, .. }) => {
            app.run("actions.move", json!({"action": action, "to": index}))?;
            let current = app.session.actions().list.set_of(index).map(str::to_owned);
            if current != set {
                app.run("actions.assignSet", json!({"action": index, "set": set}))?;
            }
        }
        (ActionSelection::Step(action, step), ActionPlace::Step { action: into, index, .. }) if action == into => {
            app.run("actions.move", json!({"action": action, "step": step, "to": index}))?;
        }
        _ => {}
    }
    Ok(())
}

/// Sets the cell a sweep step names: a step's include or dialog cell, or every step of an action
/// for its include cell.
fn toggle_cell(app: &mut PhotocraftApp, edit: &ToggleEdit<ActionSelection>) -> Result<(), String> {
    let include = edit.column == INCLUDE_COLUMN;
    if !include && edit.column != DIALOG_COLUMN {
        return Ok(());
    }
    match &edit.key {
        ActionSelection::Step(action, step) => set_step_cell(app, *action, *step, include, edit.on),
        ActionSelection::Action(action) if include => app.run("actions.toggle", json!({"action": action, "enabled": edit.on})).map(drop),
        _ => Ok(()),
    }
}

/// Sets one step's include (`include`) or dialog flag to `on`. With `enabled` the engine commands
/// set the flag; without it they flip it.
fn set_step_cell(app: &mut PhotocraftApp, action: usize, step: usize, include: bool, on: bool) -> Result<(), String> {
    let command = if include { "actions.toggle" } else { "actions.dialog" };
    app.run(command, json!({"action": action, "step": step, "enabled": on})).map(drop)
}
