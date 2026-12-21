//! Brush-engine command translation for the shared picker browser.

mod projection;
pub use projection::UNGROUPED;
pub(crate) use projection::{BrushBrowserProjection, BrushContainer, ROOT_ITEMS_GROUP, project_brush_browser, reconcile_brush_layout, root_group_key};
use projection::{container_for_preset, folder_key, key_label, saved_child_key};

use std::collections::{BTreeMap, BTreeSet};

use photocraft_engine::paint::BrushPreset;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::pickers::browser::asset_browser::{BrowserAction, GroupView};
use crate::pickers::browser::dragging_model::DropMoveIntent;
use crate::pickers::browser::identity::PickerNodeIdentity;
use crate::pickers::browser::path_identity_model::{ContainerId, DropPosition, PickerBrowserHierarchy, PickerId};
use crate::pickers::state::PresetUi;

/// Explicit convenience boundary for callers that need a current projection from mutable picker
/// state. Reconciliation owns layout repair; projection itself remains read-only.
pub(crate) fn reconcile_and_project_brush_browser<'a>(presets: &'a [BrushPreset], state: &mut PresetUi, panel: &str) -> BrushBrowserProjection<'a> {
    reconcile_brush_layout(presets, state, panel);
    project_brush_browser(presets, state, panel)
}

/// Append the built-in library without disturbing the user's mixed root ordering. The engine
/// command returns the newly-created group names; append those groups to the existing root order.
pub(crate) fn append_default_brush_library(app: &mut PhotocraftApp, panel: &str) {
    let mut state = std::mem::take(&mut app.ui.asset_browser_ui);
    reconcile_and_project_brush_browser(&app.session.tools.presets, &mut state, panel);
    match app.run("brush.presets.appendDefaults", json!({})) {
        Ok(result) => {
            use crate::pickers::state::HierarchyOrderEntry;
            let mut root_order = state.layout.hierarchy_order.get(panel).and_then(|orders| orders.get("")).cloned().unwrap_or_default();
            let mut seen = Vec::new();
            root_order.retain(|entry| {
                if seen.contains(entry) {
                    false
                } else {
                    seen.push(entry.clone());
                    true
                }
            });
            if let Some(groups) = result.get("groups").and_then(Value::as_array) {
                for group in groups.iter().filter_map(Value::as_str) {
                    let entry = HierarchyOrderEntry::Group(root_group_key(group));
                    if !root_order.contains(&entry) {
                        root_order.push(entry);
                    }
                }
            }
            state.layout.set_hierarchy_order(panel, "", root_order);
            reconcile_and_project_brush_browser(&app.session.tools.presets, &mut state, panel);
            app.ui.status_error = false;
            app.ui.status = tl!("Append Default Brushes…").to_owned();
        }
        Err(error) => {
            app.ui.status = error;
            app.ui.status_error = true;
        }
    }
    app.ui.asset_browser_ui = state;
}

#[cfg(test)]
pub fn group_view_key(label: &str, path: &[String]) -> String {
    if path.is_empty() { root_group_key(label) } else { folder_key(label, path) }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Renaming {
    pub group: bool,
    pub name: String,
    pub folder: Vec<String>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
#[allow(private_interfaces)]
pub enum Action {
    Select(String),
    Choose(String),
    ToggleGroup(String),
    Status(String),
    Rename(Renaming),
    RenameItem { panel: String, name: String, text: String },
    RenameGroup { panel: String, group: String, text: String },
    RenameNestedGroup { panel: String, group: String, folder: Vec<String>, text: String },
    Delete(String),
    DeleteOccurrence { name: String, group: String, folder: Vec<String> },
    DeleteGroup { panel: String, group: String },
    DeleteNestedGroup { panel: String, group: String, folder: Vec<String> },
    MoveItem { panel: String, name: String, destination: BrushContainer, before: Option<String> },
    MoveItemToKey { panel: String, name: String, destination: String, before: Option<String> },
    MoveGroup { panel: String, source: BrushContainer, destination: Option<BrushContainer>, before: Option<BrushContainer>, reorder: bool },
    NewPreset { group: String, folder: Vec<String>, index: usize },
    NewAtSelection { panel: String, selection: Option<crate::pickers::state::BrowserSelectionSnapshot> },
    NewNamed { panel: String, name: String, selection: Option<crate::pickers::state::BrowserSelectionSnapshot> },
    AppendDefault,
    Import,
    ExportSelected(Vec<String>),
    CreateGroup { group: String, targets: Vec<crate::pickers::browser::selection::SelectionTarget> },
    CreateGroupInPanel { panel: String, group: String, selection: crate::pickers::browser::selection::BrowserSelection },
}

pub fn preview_identity(preset: &BrushPreset) -> String {
    // Main guarantees name uniqueness for name-addressed preset commands. Names are stable across
    // moves, unlike the former address-based preview identity or location-qualified keys.
    preset.name.clone()
}

pub fn preset_by_identity<'a>(presets: &'a [BrushPreset], key: &str) -> Option<&'a BrushPreset> {
    presets.iter().find(|preset| preset.name == key)
}

pub fn run_or_status(app: &mut PhotocraftApp, command: &str, params: Value) -> bool {
    match app.run(command, params) {
        Ok(_) => {
            app.ui.status_error = false;
            true
        }
        Err(error) => {
            app.ui.status = error;
            app.ui.status_error = true;
            false
        }
    }
}

fn rename_item(app: &mut PhotocraftApp, name: &str, text: &str) {
    if run_or_status(app, "brush.presets.rename", json!({ "name": name, "newName": text })) {
        app.ui.asset_browser_ui.rename_item_key(name, text);
    }
}

pub(crate) fn container_key_for_preset(projection: &BrushBrowserProjection<'_>, preset: &BrushPreset) -> String {
    container_for_preset(&projection.containers, preset)
        .map(|container| container.key.clone())
        .unwrap_or_else(|| if preset.group.is_empty() { ROOT_ITEMS_GROUP.into() } else { root_group_key(&preset.group) })
}

pub(crate) fn active_brush_selection(state: &PresetUi, panel: &str) -> Option<crate::pickers::state::BrowserSelectionSnapshot> {
    use crate::pickers::browser::selection::{BrowserSelection, SelectionTarget};

    if let Some(selection) = state.browser_selection_snapshot.get(panel).filter(|selection| !selection.targets.is_empty()) {
        return Some(selection.clone());
    }
    if let Some(key) = state.selected.get(panel) {
        let group = state.selected_group.get(panel).cloned().unwrap_or_else(|| ROOT_ITEMS_GROUP.into());
        let path = state.selected_group_path.get(panel).cloned().unwrap_or_default();
        return Some(BrowserSelection { targets: vec![SelectionTarget::Item { group, path, key: key.clone() }], ..Default::default() });
    }
    let group = state.selected_group.get(panel)?.clone();
    Some(BrowserSelection { targets: vec![SelectionTarget::Group(group)], ..Default::default() })
}

pub(crate) fn new_preset_destination(
    presets: &[BrushPreset],
    state: &mut PresetUi,
    panel: &str,
    selection: Option<&crate::pickers::state::BrowserSelectionSnapshot>,
) -> (String, Vec<String>, usize) {
    use crate::pickers::browser::selection::SelectionTarget;

    let projection = reconcile_and_project_brush_browser(presets, state, panel);
    let target = selection.and_then(|selection| selection.targets.last());
    match target {
        Some(SelectionTarget::Item { key, .. }) => {
            if let Some(preset) = preset_by_identity(presets, key) {
                let group = preset.group.clone();
                let folder = preset.folder.clone();
                let index = presets.iter().filter(|candidate| candidate.group == group).take_while(|candidate| candidate.name != preset.name).count() + 1;
                (group, folder, index)
            } else {
                (String::new(), Vec::new(), 0)
            }
        }
        Some(SelectionTarget::Group(key)) | Some(SelectionTarget::Folder { group: key, .. }) => projection
            .containers
            .get(key)
            .map(|container| {
                let last = presets
                    .iter()
                    .enumerate()
                    .filter(|(_, preset)| preset.group == container.engine_group && preset.folder.starts_with(&container.folder))
                    .map(|(index, _)| index)
                    .max();
                let index = last
                    .map(|last| presets[..=last].iter().filter(|preset| preset.group == container.engine_group).count())
                    .unwrap_or_else(|| presets.iter().filter(|preset| preset.group == container.engine_group).count());
                (container.engine_group.clone(), container.folder.clone(), index)
            })
            .unwrap_or_else(|| (String::new(), Vec::new(), 0)),
        None => (String::new(), Vec::new(), presets.iter().filter(|preset| preset.group.is_empty()).count()),
    }
}

pub fn browser_actions_to_actions_for_panel(
    presets: &[BrushPreset],
    panel: &str,
    browser_actions: Vec<BrowserAction>,
    selection: Option<&crate::pickers::state::BrowserSelectionSnapshot>,
) -> Vec<Action> {
    browser_actions
        .into_iter()
        .filter_map(|action| match action {
            BrowserAction::SelectItem { key, .. } => Some(Action::Select(key)),
            BrowserAction::RenameItem { key, text, .. } => Some(Action::RenameItem { panel: panel.to_owned(), name: key, text }),
            BrowserAction::RenameGroup(group, text) => Some(Action::RenameGroup { panel: panel.to_owned(), group, text }),
            BrowserAction::RenameNestedGroup { group, group_path, text } => {
                Some(Action::RenameNestedGroup { panel: panel.to_owned(), group, folder: group_path, text })
            }
            BrowserAction::DeleteItem { key, .. } => preset_by_identity(presets, &key).map(|preset| Action::DeleteOccurrence {
                name: preset.name.clone(),
                group: preset.group.clone(),
                folder: preset.folder.clone(),
            }),
            BrowserAction::DeleteGroup(group) => Some(Action::DeleteGroup { panel: panel.to_owned(), group }),
            BrowserAction::DeleteNestedGroup { group, group_path } => Some(Action::DeleteNestedGroup { panel: panel.to_owned(), group, folder: group_path }),
            BrowserAction::Move(key, destination) => Some(Action::MoveItemToKey { panel: panel.to_owned(), name: key, destination, before: None }),
            BrowserAction::New => Some(Action::NewAtSelection { panel: panel.to_owned(), selection: selection.cloned() }),
            BrowserAction::NewNamed(name) => Some(Action::NewNamed { panel: panel.to_owned(), name, selection: selection.cloned() }),
            BrowserAction::CreateGroup(group) => {
                Some(Action::CreateGroupInPanel { panel: panel.to_owned(), group, selection: selection.cloned().unwrap_or_default() })
            }
            BrowserAction::AppendDefault => Some(Action::AppendDefault),
            BrowserAction::Import => Some(Action::Import),
            BrowserAction::ExportSelected(keys) => Some(Action::ExportSelected(keys)),
            BrowserAction::ExportAll(_) => Some(Action::ExportSelected(presets.iter().map(|preset| preset.name.clone()).collect())),
            BrowserAction::Drop(_, _)
            | BrowserAction::NewGroup
            | BrowserAction::CopyItem { .. }
            | BrowserAction::BeginInlineRenameItem(..)
            | BrowserAction::CancelInlineRenameItem
            | BrowserAction::BeginInlineRenameGroup { .. }
            | BrowserAction::CancelInlineRenameGroup
            | BrowserAction::BeginRenameSelection { .. } => None,
        })
        .collect()
}

fn set_current_preset(app: &mut PhotocraftApp, name: &str) {
    run_or_status(app, "tools.setBrush", json!({ "preset": name }));
    app.ui.asset_browser_ui.selected.remove("brush-texture-patterns");
}

fn rename_container(app: &mut PhotocraftApp, panel: &str, key: &str, text: &str) {
    let presets = app.session.tools.presets.clone();
    let projection = reconcile_and_project_brush_browser(&presets, &mut app.ui.asset_browser_ui, panel);
    let Some(container) = projection.containers.get(key).cloned() else {
        app.ui.status = "The brush group or folder no longer exists.".into();
        app.ui.status_error = true;
        return;
    };
    let new_key = if container.root_group {
        root_group_key(text)
    } else {
        folder_key(
            &container.engine_group,
            &container.folder[..container.folder.len().saturating_sub(1)].iter().cloned().chain(std::iter::once(text.to_owned())).collect::<Vec<_>>(),
        )
    };
    let populated = presets.iter().any(|preset| preset.group == container.engine_group && preset.folder.starts_with(&container.folder));
    if populated {
        let mut params = json!({ "group": container.engine_group, "newName": text });
        if !container.folder.is_empty() {
            params["folder"] = json!(container.folder);
        }
        if let Err(error) = app.run("brush.presets.renameGroup", params) {
            app.ui.status = error;
            app.ui.status_error = true;
            return;
        }
    }
    app.ui.asset_browser_ui.layout.rename_group(panel, key, &new_key);
    app.ui.status_error = false;
}

fn delete_container(app: &mut PhotocraftApp, panel: &str, key: &str) {
    let presets = app.session.tools.presets.clone();
    let projection = reconcile_and_project_brush_browser(&presets, &mut app.ui.asset_browser_ui, panel);
    let Some(container) = projection.containers.get(key).cloned() else {
        app.ui.status = "The brush group or folder no longer exists.".into();
        app.ui.status_error = true;
        return;
    };
    let populated = presets.iter().any(|preset| preset.group == container.engine_group && preset.folder.starts_with(&container.folder));
    if populated {
        let mut params = json!({ "group": container.engine_group });
        if !container.folder.is_empty() {
            params["folder"] = json!(container.folder);
        }
        if let Err(error) = app.run("brush.presets.deleteGroup", params) {
            app.ui.status = error;
            app.ui.status_error = true;
            return;
        }
    }
    app.ui.asset_browser_ui.layout.delete_group(panel, key);
    app.ui.asset_browser_ui.clear_browser_selection(panel);
    app.ui.status_error = false;
}

fn rename_nested_container(app: &mut PhotocraftApp, panel: &str, group: &str, folder: &[String], text: &str) {
    let presets = app.session.tools.presets.clone();
    let projection = reconcile_and_project_brush_browser(&presets, &mut app.ui.asset_browser_ui, panel);
    let key =
        projection.containers.values().find(|container| container.engine_group == group && container.folder == folder).map(|container| container.key.clone());
    if let Some(key) = key {
        rename_container(app, panel, &key, text);
    } else {
        app.ui.status = "The brush folder no longer exists.".into();
        app.ui.status_error = true;
    }
}

fn delete_nested_container(app: &mut PhotocraftApp, panel: &str, group: &str, folder: &[String]) {
    let presets = app.session.tools.presets.clone();
    let projection = reconcile_and_project_brush_browser(&presets, &mut app.ui.asset_browser_ui, panel);
    let key =
        projection.containers.values().find(|container| container.engine_group == group && container.folder == folder).map(|container| container.key.clone());
    if let Some(key) = key {
        delete_container(app, panel, &key);
    } else {
        app.ui.status = "The brush folder no longer exists.".into();
        app.ui.status_error = true;
    }
}

fn move_item(app: &mut PhotocraftApp, name: &str, target: &BrushContainer, before: Option<&str>) {
    let mut params = json!({ "name": name, "group": target.engine_group, "folder": target.folder });
    if let Some(before) = before {
        params["before"] = json!(before);
    }
    run_or_status(app, "brush.presets.move", params);
}

fn move_group(app: &mut PhotocraftApp, source_container: &BrushContainer, target: Option<&BrushContainer>, before: Option<&BrushContainer>, reorder: bool) {
    let presets = app.session.tools.presets.clone();
    let source_presets: Vec<&BrushPreset> =
        presets.iter().filter(|preset| preset.group == source_container.engine_group && preset.folder.starts_with(&source_container.folder)).collect();
    if source_presets.is_empty() {
        return; // Empty containers are pure layout nodes.
    }

    let destination_has_contents =
        target.is_none_or(|target| presets.iter().any(|preset| preset.group == target.engine_group && preset.folder.starts_with(&target.folder)));
    if !destination_has_contents && let Some(target) = target {
        // Main has no empty-group command. Populate an empty destination with ordinary item moves;
        // a moved root group/folder becomes a named child folder as moveGroup would do.
        let leaf = source_container.folder.last().cloned().unwrap_or_else(|| source_container.label.clone());
        for preset in source_presets {
            let tail = preset.folder.get(source_container.folder.len()..).unwrap_or_default();
            let folder = target.folder.iter().cloned().chain(std::iter::once(leaf.clone())).chain(tail.iter().cloned()).collect::<Vec<_>>();
            run_or_status(app, "brush.presets.move", json!({ "name": preset.name, "group": target.engine_group, "folder": folder }));
            if app.ui.status_error {
                return;
            }
        }
        return;
    }

    let mut params = json!({ "group": source_container.engine_group });
    if !source_container.folder.is_empty() {
        params["folder"] = json!(source_container.folder);
    }
    if reorder {
        if let Some(before_container) = before {
            params["before"] = json!(if source_container.folder.is_empty() { before_container.engine_group.clone() } else { before_container.label.clone() });
        }
    } else if let Some(target) = target {
        params["into"] = json!({ "group": target.engine_group, "folder": target.folder });
        if let Some(before_container) = before {
            params["before"] = json!(before_container.label);
        }
    } else {
        // Promoting a folder to the root uses `into: {}`. A root group reorder has no `into`.
        params["into"] = json!({});
    }
    run_or_status(app, "brush.presets.moveGroup", params);
}

pub fn apply(app: &mut PhotocraftApp, actions: Vec<Action>) {
    for action in actions {
        match action {
            Action::Select(name) => {
                if app.session.tools.current_preset.as_deref() != Some(name.as_str()) {
                    set_current_preset(app, &name);
                }
            }
            Action::Choose(name) => {
                if app.session.tools.current_preset.as_deref() != Some(name.as_str()) {
                    set_current_preset(app, &name);
                }
                if app.ui.brush_picker.is_some() {
                    app.ui.brush_picker = None;
                }
            }
            Action::ToggleGroup(_) => {}
            Action::Status(message) => {
                app.ui.status = message;
                app.ui.status_error = true;
            }
            Action::Rename(rename) if rename.group => rename_container(app, "brushes", &rename.name, &rename.text),
            Action::Rename(rename) => rename_item(app, &rename.name, &rename.text),
            Action::RenameItem { name, text, .. } => rename_item(app, &name, &text),
            Action::RenameGroup { panel, group, text } => rename_container(app, &panel, &group, &text),
            Action::RenameNestedGroup { panel, group, folder, text } => rename_nested_container(app, &panel, &group, &folder, &text),
            Action::Delete(name) => {
                if run_or_status(app, "brush.presets.delete", json!({ "name": name })) {
                    app.ui.asset_browser_ui.delete_item_key(&name);
                }
            }
            Action::DeleteOccurrence { name, .. } => {
                if run_or_status(app, "brush.presets.delete", json!({ "name": name })) {
                    app.ui.asset_browser_ui.delete_item_key(&name);
                }
            }
            Action::DeleteGroup { panel, group } => delete_container(app, &panel, &group),
            Action::DeleteNestedGroup { panel, group, folder } => delete_nested_container(app, &panel, &group, &folder),
            Action::MoveItem { name, destination, before, .. } => move_item(app, &name, &destination, before.as_deref()),
            Action::MoveItemToKey { panel, name, destination, before } => {
                let presets = app.session.tools.presets.clone();
                let projection = reconcile_and_project_brush_browser(&presets, &mut app.ui.asset_browser_ui, &panel);
                if let Some(target) = projection.containers.get(&destination).cloned() {
                    move_item(app, &name, &target, before.as_deref());
                } else {
                    app.ui.status = "The brush destination no longer exists.".into();
                    app.ui.status_error = true;
                }
            }
            Action::MoveGroup { source, destination, before, reorder, .. } => move_group(app, &source, destination.as_ref(), before.as_ref(), reorder),
            Action::NewPreset { group, folder, index } => {
                crate::brush_preset_dialog::open_at(app, None, Some((group, folder, index)));
            }
            Action::NewAtSelection { panel, selection } => {
                let destination = new_preset_destination(&app.session.tools.presets, &mut app.ui.asset_browser_ui, &panel, selection.as_ref());
                crate::brush_preset_dialog::open_at_panel(app, &panel, None, Some(destination));
            }
            Action::NewNamed { panel, name, selection } => {
                let destination = new_preset_destination(&app.session.tools.presets, &mut app.ui.asset_browser_ui, &panel, selection.as_ref());
                crate::brush_preset_dialog::open_at_panel_named(app, &panel, None, Some(destination), Some(&name));
            }
            Action::AppendDefault => {
                append_default_brush_library(app, "brushes");
            }
            Action::Import => {
                if let Err(error) = crate::preset_files_ui::import_brushes(app)
                    && error != crate::file_dialog::CANCELLED
                {
                    app.ui.status = error;
                    app.ui.status_error = true;
                }
            }
            Action::ExportSelected(keys) => {
                if let Err(error) = crate::brush_panel::export_selected_brushes(app, &keys)
                    && error != crate::file_dialog::CANCELLED
                {
                    app.ui.status = error;
                    app.ui.status_error = true;
                }
            }
            Action::CreateGroup { group, targets } => create_brush_group(app, "brushes", &group, &targets),
            Action::CreateGroupInPanel { panel, group, selection } => create_brush_group_with_selection(app, &panel, &group, &selection),
        }
    }
}

fn create_brush_group(app: &mut PhotocraftApp, panel: &str, name: &str, targets: &[crate::pickers::browser::selection::SelectionTarget]) {
    let selection = crate::pickers::browser::selection::BrowserSelection { targets: targets.to_vec(), ..Default::default() };
    create_brush_group_with_selection(app, panel, name, &selection);
}

fn create_brush_group_with_selection(app: &mut PhotocraftApp, panel: &str, name: &str, selection: &crate::pickers::browser::selection::BrowserSelection) {
    let presets = app.session.tools.presets.clone();
    let projection = reconcile_and_project_brush_browser(&presets, &mut app.ui.asset_browser_ui, panel);
    let name = name.trim();
    if name.is_empty() || name == UNGROUPED {
        brush_group_creation_error(app, panel, "Enter a valid brush group name.");
        return;
    }
    use crate::pickers::browser::selection::BrowserSelection;
    use crate::pickers::state::HierarchyOrderEntry as Entry;

    // The shared creation planner works with hierarchy-node identities. Brush folder targets
    // arrive in engine coordinates, so normalize them to the projected folder keys first.
    let normalized_targets = selection
        .targets
        .iter()
        .map(|target| match target {
            crate::pickers::browser::selection::SelectionTarget::Folder { group, path } => {
                crate::pickers::browser::selection::SelectionTarget::Group(folder_key(group, path))
            }
            other => (*other).clone(),
        })
        .collect::<Vec<_>>();
    let normalized_selection = BrowserSelection { targets: normalized_targets, ..Default::default() };
    let plan = crate::pickers::browser::hierarchy_actions::folder_creation_plan(&app.ui.asset_browser_ui, panel, &normalized_selection, Some(ROOT_ITEMS_GROUP));
    let parent_key = plan.as_ref().and_then(|plan| plan.parent.last()).cloned();
    let parent = parent_key.as_ref().and_then(|key| projection.containers.get(key)).cloned();
    let nested = parent.as_ref().is_some_and(|parent| !parent.root_items);
    if nested && parent.as_ref().is_some_and(|parent| saved_child_key(&app.ui.asset_browser_ui, panel, &parent.key, name).is_some()) {
        brush_group_creation_error(app, panel, &format!("A brush folder named `{name}` already exists in this location."));
        return;
    }
    if !nested
        && (presets.iter().any(|preset| preset.group == name)
            || projection.containers.values().any(|container| container.root_group && container.label == name))
    {
        brush_group_creation_error(app, panel, &format!("A brush group named `{name}` already exists."));
        return;
    }
    let destination_folder = parent
        .as_ref()
        .filter(|_| nested)
        .map(|parent| parent.folder.iter().cloned().chain(std::iter::once(name.to_owned())).collect::<Vec<_>>())
        .unwrap_or_default();
    if destination_folder.len() > crate::pickers::browser::hierarchy::MAX_HIERARCHY_DEPTH {
        brush_group_creation_error(
            app,
            panel,
            &format!("Brush folders can be nested at most {} levels deep.", crate::pickers::browser::hierarchy::MAX_HIERARCHY_DEPTH),
        );
        return;
    }
    let destination_group = parent.as_ref().filter(|_| nested).map(|parent| parent.engine_group.clone()).unwrap_or_else(|| name.to_owned());
    let key = if nested { folder_key(&destination_group, &destination_folder) } else { root_group_key(name) };
    let destination = BrushContainer {
        key: key.clone(),
        engine_group: destination_group.clone(),
        folder: destination_folder.clone(),
        label: name.to_owned(),
        root_group: !nested,
        root_items: false,
    };

    // Brush groups are layout-backed because the engine has no empty-group command. Commit the
    // newly-created container before attempting moves so a later move failure does not erase it.
    let parent_sequence = parent_key.as_deref().unwrap_or("");
    let mut parent_entries =
        app.ui.asset_browser_ui.layout.hierarchy_order.get(panel).and_then(|orders| orders.get(parent_sequence)).cloned().unwrap_or_default();
    let mut insertion_at = plan
        .as_ref()
        .and_then(|plan| plan.before.as_ref())
        .and_then(|before| parent_entries.iter().position(|entry| entry == before))
        .map(|index| index + usize::from(plan.as_ref().is_some_and(|plan| plan.after)))
        .unwrap_or(parent_entries.len());
    let group_entry = Entry::Group(key.clone());
    parent_entries.retain(|entry| entry != &group_entry);
    parent_entries.insert(insertion_at.min(parent_entries.len()), group_entry);
    app.ui.asset_browser_ui.layout.set_hierarchy_order(panel, parent_sequence, parent_entries.clone());
    app.ui.asset_browser_ui.layout.set_hierarchy_order(panel, &key, Vec::new());

    let selected = plan.as_ref().map(|plan| plan.selected.as_slice()).unwrap_or_default();
    // Validate virtual containers before the first command. Item occurrences are checked by each
    // move command in sequence so a later failure preserves earlier successful moves.
    for (target, _) in selected {
        match target {
            crate::pickers::browser::selection::SelectionTarget::Group(group) => {
                if !projection.containers.contains_key(group) {
                    brush_group_creation_error(app, panel, "A selected brush group no longer exists; no brushes were moved.");
                    return;
                }
            }
            crate::pickers::browser::selection::SelectionTarget::Folder { group, path } if !projection.containers.contains_key(&folder_key(group, path)) => {
                brush_group_creation_error(app, panel, "A selected brush folder no longer exists; no brushes were moved.");
                return;
            }
            _ => {}
        }
    }

    app.ui.status_error = false;
    let mut new_children = Vec::new();
    for (index, (target, node)) in selected.iter().enumerate() {
        let source_key = match target {
            crate::pickers::browser::selection::SelectionTarget::Group(group) => group.clone(),
            crate::pickers::browser::selection::SelectionTarget::Folder { group, path } => folder_key(group, path),
            crate::pickers::browser::selection::SelectionTarget::Item { .. } => String::new(),
        };
        let old_entry = node.entry.clone();
        let old_parent = node.parent.last().map(String::as_str).unwrap_or("");
        match target {
            crate::pickers::browser::selection::SelectionTarget::Item { key, .. } => {
                if let Err(error) = app.run("brush.presets.move", json!({ "name": key, "group": destination_group, "folder": destination_folder })) {
                    brush_group_creation_error(app, panel, &error);
                    retain_failed_brush_group_targets(&mut app.ui.asset_browser_ui, panel, selection, selected, index);
                    return;
                }
                new_children.push(Entry::Item(key.clone()));
            }
            crate::pickers::browser::selection::SelectionTarget::Group(_) | crate::pickers::browser::selection::SelectionTarget::Folder { .. } => {
                if let Some(source) = projection.containers.get(&source_key) {
                    move_group(app, source, Some(&destination), None, false);
                    if app.ui.status_error {
                        let error = app.ui.status.clone();
                        // `move_group` can fall back to a sequence of item moves when the new
                        // destination is empty. Reproject the actual engine result so any earlier
                        // successful moves are reflected before the failed source stays selected.
                        let current_presets = app.session.tools.presets.clone();
                        reconcile_and_project_brush_browser(&current_presets, &mut app.ui.asset_browser_ui, panel);
                        brush_group_creation_error(app, panel, &error);
                        retain_failed_brush_group_targets(&mut app.ui.asset_browser_ui, panel, selection, selected, index);
                        return;
                    }
                }
                // The old key is the stable picker identity. Projection will associate it with
                // the new engine path through the destination's saved child entry.
                new_children.push(Entry::Group(source_key));
            }
        }
        let mut old_entries = app.ui.asset_browser_ui.layout.hierarchy_order.get(panel).and_then(|orders| orders.get(old_parent)).cloned().unwrap_or_default();
        old_entries.retain(|entry| entry != &old_entry);
        app.ui.asset_browser_ui.layout.set_hierarchy_order(panel, old_parent, old_entries);
        if old_parent == parent_sequence
            && let Some(position) = parent_entries.iter().position(|entry| entry == &old_entry)
        {
            if position < insertion_at {
                insertion_at -= 1;
            }
            parent_entries.remove(position);
        }
        app.ui.asset_browser_ui.layout.set_hierarchy_order(panel, parent_sequence, parent_entries.clone());
        app.ui.asset_browser_ui.layout.set_hierarchy_order(panel, &key, new_children.clone());
    }
    app.ui.asset_browser_ui.selected.remove(panel);
    app.ui.asset_browser_ui.selected_group.insert(panel.to_owned(), key);
    app.ui.asset_browser_ui.selected_group_path.insert(panel.to_owned(), Vec::new());
    app.ui.asset_browser_ui.clear_browser_selection(panel);
    app.ui.status_error = false;
}

fn retain_failed_brush_group_targets(
    state: &mut PresetUi,
    panel: &str,
    selection: &crate::pickers::browser::selection::BrowserSelection,
    selected: &[(crate::pickers::browser::selection::SelectionTarget, crate::pickers::browser::hierarchy_actions::FolderNodePath)],
    failed_index: usize,
) {
    use crate::pickers::browser::selection::SelectionTarget;

    let previous_anchor = state.browser_selection_anchor.get(panel).cloned();
    let failed_normalized = selected[failed_index..].iter().map(|(target, _)| target).collect::<Vec<_>>();
    let failed_targets = selection
        .targets
        .iter()
        .filter(|target| {
            let normalized = match target {
                SelectionTarget::Folder { group, path } => SelectionTarget::Group(folder_key(group, path)),
                other => (*other).clone(),
            };
            failed_normalized.iter().any(|failed| **failed == normalized)
        })
        .cloned()
        .collect::<Vec<_>>();
    let mut remaining = selection.clone();
    remaining.retain_targets(&failed_targets);
    let ids = remaining.target_ids.iter().map(|(id, _)| id.clone()).collect::<BTreeSet<_>>();
    if ids.is_empty() {
        state.browser_selection.remove(panel);
        state.browser_selection_anchor.remove(panel);
    } else {
        state.browser_selection.insert(panel.to_owned(), ids.clone());
        if let Some(anchor) = previous_anchor.filter(|id| ids.contains(id)) {
            state.browser_selection_anchor.insert(panel.to_owned(), anchor);
        } else if let Some((anchor, _)) = remaining.target_ids.first() {
            state.browser_selection_anchor.insert(panel.to_owned(), anchor.clone());
        } else {
            state.browser_selection_anchor.remove(panel);
        }
    }
    state.clear_selected(panel);
    if ids.is_empty()
        && let Some(target) = remaining.targets.first()
    {
        match target {
            SelectionTarget::Item { group, path, key } => state.set_selected_item(panel, group, path, key),
            SelectionTarget::Group(group) => {
                state.selected_group.insert(panel.to_owned(), group.clone());
                state.selected_group_path.insert(panel.to_owned(), Vec::new());
            }
            SelectionTarget::Folder { group, path } => {
                state.selected_group.insert(panel.to_owned(), group.clone());
                state.selected_group_path.insert(panel.to_owned(), path.clone());
            }
        }
    }
    if remaining.targets.is_empty() {
        state.browser_selection_snapshot.remove(panel);
    } else {
        state.browser_selection_snapshot.insert(panel.to_owned(), remaining);
    }
}

fn brush_group_creation_error(app: &mut PhotocraftApp, panel: &str, message: &str) {
    app.ui.status = message.to_owned();
    app.ui.status_error = true;
    app.ui.asset_browser_ui.pending_error_dialogs.insert(panel.to_owned(), format!("There was an error while creating the group. {message}"));
}

fn group_key_for_id(id: &PickerId, identities: &BTreeMap<PickerId, PickerNodeIdentity>) -> Option<String> {
    match identities.get(id)? {
        PickerNodeIdentity::Group(key) => Some(key.clone()),
        _ => None,
    }
}

fn parent_container_key(container: &ContainerId, identities: &BTreeMap<PickerId, PickerNodeIdentity>) -> Option<String> {
    match container {
        ContainerId::Root => None,
        ContainerId::Group(id) => group_key_for_id(id, identities),
    }
}

/// Translate the standard shared hierarchy intent into the main engine's moveGroup command shape.
/// The returned action captures the pre-drop engine coordinates; `commit_hierarchy_move` owns the
/// layout update and the adapter never reconstructs a second brush hierarchy.
pub(crate) fn brush_group_move_actions(
    panel: &str,
    projection: &BrushBrowserProjection<'_>,
    hierarchy: &PickerBrowserHierarchy,
    identities: &BTreeMap<PickerId, PickerNodeIdentity>,
    intent: &DropMoveIntent,
) -> Result<Vec<Action>, String> {
    let sources = if intent.selection.is_empty() { vec![intent.source.clone()] } else { intent.selection.clone() };
    let selected_source_keys = sources.iter().filter_map(|id| group_key_for_id(id, identities)).collect::<BTreeSet<_>>();
    let (destination_key, before_key, destination_parent) = match &intent.position {
        DropPosition::Before { target } => {
            let parent = hierarchy.parent_of(target).ok_or_else(|| "The brush drop target no longer exists.".to_owned())?;
            let key = parent_container_key(&parent, identities);
            (key, group_key_for_id(target, identities), Some(parent))
        }
        DropPosition::After { target } => {
            let parent = hierarchy.parent_of(target).ok_or_else(|| "The brush drop target no longer exists.".to_owned())?;
            let siblings = hierarchy.children_of(&parent).ok_or_else(|| "The brush drop target's parent no longer exists.".to_owned())?;
            let target_index = siblings.iter().position(|node| node.id() == target).ok_or_else(|| "The brush drop target no longer exists.".to_owned())?;
            let next_group = siblings
                .iter()
                .skip(target_index + 1)
                .find_map(|node| group_key_for_id(node.id(), identities).filter(|key| !selected_source_keys.contains(key)));
            (parent_container_key(&parent, identities), next_group, Some(parent))
        }
        DropPosition::PrependTo { group } | DropPosition::AppendTo { container: ContainerId::Group(group) } => {
            let key = group_key_for_id(group, identities).ok_or_else(|| "The brush destination group no longer exists.".to_owned())?;
            (Some(key), None, Some(ContainerId::Group(group.clone())))
        }
        DropPosition::AppendTo { container: ContainerId::Root } => (None, None, Some(ContainerId::Root)),
    };

    let destination = destination_key.as_ref().and_then(|key| projection.containers.get(key)).cloned();
    let before = before_key.as_ref().and_then(|key| projection.containers.get(key)).cloned();
    let mut actions = Vec::new();
    for source_id in sources {
        let source_key = group_key_for_id(&source_id, identities).ok_or_else(|| "The dragged brush group no longer exists.".to_owned())?;
        if before_key.as_deref() == Some(source_key.as_str()) {
            continue;
        }
        let source = projection.containers.get(&source_key).cloned().ok_or_else(|| "The dragged brush group no longer exists.".to_owned())?;
        let source_parent = hierarchy.parent_of(&source_id).ok_or_else(|| "The dragged brush group no longer exists.".to_owned())?;
        let reorder = destination_parent.as_ref().is_some_and(|parent| parent == &source_parent);
        if !reorder {
            let leaf = source.folder.last().cloned().unwrap_or_else(|| source.label.clone());
            if let Some(target) = destination.as_ref() {
                let mut new_folder = target.folder.clone();
                new_folder.push(leaf.clone());
                if projection
                    .containers
                    .values()
                    .any(|container| container.engine_group == target.engine_group && container.folder == new_folder && container.key != source.key)
                {
                    return Err(format!("A brush folder named `{leaf}` already exists in the destination."));
                }
            } else if !source.folder.is_empty()
                && projection.containers.values().any(|container| container.root_group && container.label == leaf && container.key != source.key)
            {
                return Err(format!("A brush group named `{leaf}` already exists at the root."));
            }
        }
        actions.push(Action::MoveGroup { panel: panel.to_owned(), source, destination: destination.clone(), before: before.clone(), reorder });
    }
    Ok(actions)
}

/// Resolve one item drop to an ordinary `brush.presets.move` action. `index` is the canonical
/// destination card index; `before` is preferred because main's engine preserves folder-local order.
pub(crate) fn brush_item_move_action(
    panel: &str,
    projection: &BrushBrowserProjection<'_>,
    groups: &[GroupView],
    source_name: &str,
    destination_key: &str,
    index: usize,
) -> Result<Action, String> {
    let destination = projection.containers.get(destination_key).cloned().ok_or_else(|| "The brush destination no longer exists.".to_owned())?;
    let before = groups
        .iter()
        .find(|group| group.name == destination_key)
        .map(|group| group.items.iter().filter(|item| item.key != source_name).map(|item| item.key.clone()).collect::<Vec<_>>())
        .and_then(|items| items.get(index).cloned());
    Ok(Action::MoveItem { panel: panel.to_owned(), name: source_name.to_owned(), destination, before })
}

/// Expand a new-preset destination and its ancestors in the shared saved layout.
pub(crate) fn expand_brush_destination(app: &mut PhotocraftApp, panel: &str, group: &str, folder: &[String]) {
    let presets = app.session.tools.presets.clone();
    let projection = reconcile_and_project_brush_browser(&presets, &mut app.ui.asset_browser_ui, panel);
    for container in projection
        .containers
        .values()
        .filter(|container| container.engine_group == group && container.folder.len() <= folder.len() && folder.starts_with(&container.folder))
    {
        app.ui.asset_browser_ui.layout.expanded_groups.insert(format!("{panel}/{}", crate::pickers::state::escape_hierarchy_key_part(&container.key)));
    }
}

#[cfg(test)]
mod group_creation_tests {
    use super::{
        apply, browser_actions_to_actions_for_panel, create_brush_group, create_brush_group_with_selection, folder_key, reconcile_and_project_brush_browser,
        root_group_key,
    };
    use crate::pickers::browser::asset_browser::BrowserAction;
    use crate::pickers::browser::path_identity_model::PickerId;
    use crate::pickers::browser::selection::{BrowserSelection, SelectionTarget};
    use crate::pickers::state::HierarchyOrderEntry as Entry;
    use photocraft_engine::paint::BrushPreset;

    fn preset(name: &str, group: &str) -> BrushPreset {
        let mut preset = photocraft_engine::Session::new().tools.presets[0].clone();
        preset.name = name.into();
        preset.group = group.into();
        preset.folder.clear();
        preset
    }

    fn app_with(presets: Vec<BrushPreset>) -> crate::PhotocraftApp {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.tools.presets = presets;
        app
    }

    #[test]
    fn one_selected_brush_creates_a_sibling_after_it_without_moving_it() {
        let mut app = app_with(vec![preset("First", "Pens"), preset("Second", "Pens")]);
        reconcile_and_project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.asset_browser_ui, "brushes");
        let group = root_group_key("Pens");
        let selection = [SelectionTarget::Item { group: group.clone(), path: Vec::new(), key: "First".into() }];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert_eq!(app.session.tools.presets.iter().map(|preset| preset.name.as_str()).collect::<Vec<_>>(), ["First", "Second"]);
        assert_eq!(
            app.ui.asset_browser_ui.layout.hierarchy_order["brushes"][&group],
            [Entry::Item("First".into()), Entry::Group(folder_key("Pens", &["New".into()])), Entry::Item("Second".into())]
        );
    }

    #[test]
    fn one_selected_group_creates_a_root_sibling_after_it_without_moving_its_contents() {
        let mut app = app_with(vec![preset("Pen", "Pens"), preset("Marker", "Markers")]);
        reconcile_and_project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.asset_browser_ui, "brushes");
        let selection = [SelectionTarget::Group(root_group_key("Pens"))];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Pen" && preset.group == "Pens"));
        assert_eq!(
            app.ui.asset_browser_ui.layout.hierarchy_order["brushes"][""],
            [Entry::Group(root_group_key("Pens")), Entry::Group(root_group_key("New")), Entry::Group(root_group_key("Markers"))]
        );
    }

    #[test]
    fn one_selected_nested_folder_creates_a_sibling_after_it_without_moving_its_contents() {
        let mut first = preset("Ink", "Pens");
        first.folder = vec!["Fine".into()];
        let mut second = preset("Marker", "Pens");
        second.folder = vec!["Coarse".into()];
        let mut app = app_with(vec![first, second]);
        reconcile_and_project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.asset_browser_ui, "brushes");
        let selection = [SelectionTarget::Folder { group: "Pens".into(), path: vec!["Fine".into()] }];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Ink" && preset.folder == ["Fine"]));
        let parent = root_group_key("Pens");
        assert_eq!(
            app.ui.asset_browser_ui.layout.hierarchy_order["brushes"][&parent],
            [
                Entry::Group(folder_key("Pens", &["Fine".into()])),
                Entry::Group(folder_key("Pens", &["New".into()])),
                Entry::Group(folder_key("Pens", &["Coarse".into()])),
            ]
        );
    }

    #[test]
    fn creating_a_group_from_a_deep_folder_keeps_the_complete_folder_path() {
        let mut ink = preset("Ink", "Pens");
        ink.folder = vec!["Fine".into(), "Pencil".into()];
        let mut marker = preset("Marker", "Pens");
        marker.folder = vec!["Fine".into(), "Marker".into()];
        let mut app = app_with(vec![ink, marker]);
        reconcile_and_project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.asset_browser_ui, "brushes");
        let selection = [SelectionTarget::Folder { group: "Pens".into(), path: vec!["Fine".into(), "Pencil".into()] }];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Ink" && preset.folder == ["Fine", "Pencil"]));
        assert_eq!(
            app.ui.asset_browser_ui.layout.hierarchy_order["brushes"][&folder_key("Pens", &["Fine".into()])],
            [
                Entry::Group(folder_key("Pens", &["Fine".into(), "Pencil".into()])),
                Entry::Group(folder_key("Pens", &["Fine".into(), "New".into()])),
                Entry::Group(folder_key("Pens", &["Fine".into(), "Marker".into()])),
            ]
        );
    }

    #[test]
    fn moving_multiple_deep_folders_into_a_new_group_preserves_each_folder_leaf() {
        let mut pencil = preset("Ink", "Pens");
        pencil.folder = vec!["Fine".into(), "Pencil".into()];
        let mut marker = preset("Marker Tip", "Pens");
        marker.folder = vec!["Fine".into(), "Marker".into()];
        let mut app = app_with(vec![pencil, marker]);
        reconcile_and_project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.asset_browser_ui, "brushes");
        let selection = [
            SelectionTarget::Folder { group: "Pens".into(), path: vec!["Fine".into(), "Pencil".into()] },
            SelectionTarget::Folder { group: "Pens".into(), path: vec!["Fine".into(), "Marker".into()] },
        ];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Ink" && preset.folder == ["New", "Pencil"]));
        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Marker Tip" && preset.folder == ["New", "Marker"]));
        assert_eq!(
            app.ui.asset_browser_ui.layout.hierarchy_order["brushes"][&folder_key("Pens", &["New".into()])],
            [Entry::Group(folder_key("Pens", &["Fine".into(), "Pencil".into()])), Entry::Group(folder_key("Pens", &["Fine".into(), "Marker".into()])),]
        );
        let current_presets = app.session.tools.presets.clone();
        let projected = reconcile_and_project_brush_browser(&current_presets, &mut app.ui.asset_browser_ui, "brushes");
        assert_eq!(projected.containers[&folder_key("Pens", &["Fine".into(), "Pencil".into()])].folder, ["New", "Pencil"]);
        assert_eq!(projected.containers[&folder_key("Pens", &["Fine".into(), "Marker".into()])].folder, ["New", "Marker"]);
    }

    #[test]
    fn failed_brush_group_move_keeps_the_created_group_and_opens_an_error_dialog() {
        let mut app = app_with(vec![preset("Pen", "Pens")]);
        reconcile_and_project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.asset_browser_ui, "brushes");
        let group = root_group_key("Pens");
        let pen = SelectionTarget::Item { group: group.clone(), path: Vec::new(), key: "Pen".into() };
        let missing = SelectionTarget::Item { group: group.clone(), path: Vec::new(), key: "Missing".into() };
        let pen_id = PickerId::item(group.clone(), "Pen");
        let missing_id = PickerId::item(group, "Missing");
        let selection = BrowserSelection {
            targets: vec![pen.clone(), missing.clone()],
            target_ids: vec![(pen_id.clone(), pen), (missing_id.clone(), missing)],
            ..Default::default()
        };
        app.ui.asset_browser_ui.browser_selection.insert("brushes".into(), std::collections::BTreeSet::from([pen_id, missing_id.clone()]));
        app.ui.asset_browser_ui.browser_selection_anchor.insert("brushes".into(), missing_id.clone());
        app.ui.asset_browser_ui.browser_selection_snapshot.insert("brushes".into(), selection.clone());

        create_brush_group_with_selection(&mut app, "brushes", "New", &selection);

        let created = folder_key("Pens", &["New".into()]);
        assert!(app.ui.asset_browser_ui.layout.hierarchy_order["brushes"][&root_group_key("Pens")].contains(&Entry::Group(created.clone())));
        assert_eq!(app.ui.asset_browser_ui.layout.hierarchy_order["brushes"][&created], [Entry::Item("Pen".into())]);
        assert!(app.ui.status_error);
        assert!(app.ui.asset_browser_ui.pending_error_dialogs["brushes"].contains("There was an error while creating the group"));
        assert_eq!(app.ui.asset_browser_ui.browser_selection["brushes"], std::collections::BTreeSet::from([missing_id.clone()]));
        assert_eq!(app.ui.asset_browser_ui.browser_selection_anchor.get("brushes"), Some(&missing_id));
        assert_eq!(
            app.ui.asset_browser_ui.browser_selection_snapshot["brushes"].targets,
            [SelectionTarget::Item { group: root_group_key("Pens"), path: Vec::new(), key: "Missing".into() }]
        );
        assert!(
            app.session.tools.presets.iter().any(|preset| preset.name == "Pen" && preset.group == "Pens" && preset.folder == ["New"]),
            "the successful move remains committed"
        );
    }

    #[test]
    fn nested_folder_rename_targets_the_requested_engine_folder_only() {
        let mut pencil = preset("Ink", "Pens");
        pencil.folder = vec!["Fine".into(), "Pencil".into()];
        let mut marker = preset("Marker Tip", "Pens");
        marker.folder = vec!["Fine".into(), "Marker".into()];
        let mut app = app_with(vec![pencil, marker]);
        let actions = browser_actions_to_actions_for_panel(
            &app.session.tools.presets,
            "brushes",
            vec![BrowserAction::RenameNestedGroup { group: "Pens".into(), group_path: vec!["Fine".into(), "Pencil".into()], text: "Graphite".into() }],
            None,
        );

        apply(&mut app, actions);

        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Ink" && preset.group == "Pens" && preset.folder == ["Fine", "Graphite"]));
        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Marker Tip" && preset.group == "Pens" && preset.folder == ["Fine", "Marker"]));
    }

    #[test]
    fn nested_folder_delete_targets_the_requested_engine_folder_only() {
        let mut pencil = preset("Ink", "Pens");
        pencil.folder = vec!["Fine".into(), "Pencil".into()];
        let mut marker = preset("Marker Tip", "Pens");
        marker.folder = vec!["Fine".into(), "Marker".into()];
        let mut app = app_with(vec![pencil, marker]);
        let actions = browser_actions_to_actions_for_panel(
            &app.session.tools.presets,
            "brushes",
            vec![BrowserAction::DeleteNestedGroup { group: "Pens".into(), group_path: vec!["Fine".into(), "Pencil".into()] }],
            None,
        );

        apply(&mut app, actions);

        assert!(!app.session.tools.presets.iter().any(|preset| preset.name == "Ink"));
        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Marker Tip" && preset.group == "Pens" && preset.folder == ["Fine", "Marker"]));
    }

    #[test]
    fn multiple_selected_brushes_move_into_a_new_group_at_their_common_parent() {
        let mut app = app_with(vec![preset("Pen", "Pens"), preset("Marker", "Markers")]);
        reconcile_and_project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.asset_browser_ui, "brushes");
        let selection = [
            SelectionTarget::Item { group: root_group_key("Pens"), path: Vec::new(), key: "Pen".into() },
            SelectionTarget::Item { group: root_group_key("Markers"), path: Vec::new(), key: "Marker".into() },
        ];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().all(|preset| preset.group == "New"));
        assert_eq!(
            app.ui.asset_browser_ui.layout.hierarchy_order["brushes"][""],
            [Entry::Group(root_group_key("New")), Entry::Group(root_group_key("Pens")), Entry::Group(root_group_key("Markers"))]
        );
        assert_eq!(
            app.ui.asset_browser_ui.layout.hierarchy_order["brushes"][&root_group_key("New")],
            [Entry::Item("Pen".into()), Entry::Item("Marker".into())]
        );
    }

    #[test]
    fn multiple_selected_groups_move_into_the_new_group_and_keep_their_contents() {
        let mut app = app_with(vec![preset("Pen", "Pens"), preset("Marker", "Markers")]);
        reconcile_and_project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.asset_browser_ui, "brushes");
        let selection = [SelectionTarget::Group(root_group_key("Pens")), SelectionTarget::Group(root_group_key("Markers"))];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().all(|preset| preset.group == "New"));
        assert_eq!(
            app.session.tools.presets.iter().map(|preset| preset.folder.as_slice()).collect::<Vec<_>>(),
            [vec!["Pens".to_owned()], vec!["Markers".to_owned()]]
        );
        assert_eq!(
            app.ui.asset_browser_ui.layout.hierarchy_order["brushes"][&root_group_key("New")],
            [Entry::Group(root_group_key("Pens")), Entry::Group(root_group_key("Markers"))]
        );
    }

    #[test]
    fn mixed_multi_selection_moves_groups_and_cards_into_the_new_group() {
        let mut app = app_with(vec![preset("Pen", "Pens"), preset("Marker", "Markers")]);
        reconcile_and_project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.asset_browser_ui, "brushes");
        let selection = [
            SelectionTarget::Group(root_group_key("Pens")),
            SelectionTarget::Item { group: root_group_key("Markers"), path: Vec::new(), key: "Marker".into() },
        ];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().all(|preset| preset.group == "New"));
        assert_eq!(
            app.ui.asset_browser_ui.layout.hierarchy_order["brushes"][&root_group_key("New")],
            [Entry::Group(root_group_key("Pens")), Entry::Item("Marker".into())]
        );
    }
}
