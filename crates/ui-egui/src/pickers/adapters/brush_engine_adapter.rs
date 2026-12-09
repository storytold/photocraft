//! Brush-library projection and command translation for the shared picker browser.
//!
//! The engine intentionally keeps its flat, name-addressed brush preset model. This adapter
//! projects that model into ordinary shared-browser groups and stores empty containers/order in
//! `PresetUi.layout`; no brush-specific hierarchy is required in the engine.

use std::collections::{BTreeMap, BTreeSet};

use photocraft_engine::paint::BrushPreset;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::pickers::browser::asset_browser::{BrowserAction, GroupView, ItemView};
use crate::pickers::browser::dragging_model::DropMoveIntent;
use crate::pickers::browser::identity::{PickerIdentityKey, PickerNodeIdentity, PickerProjectionKeys, ProjectionNodeRef};
use crate::pickers::browser::path_identity_model::{ContainerId, DropPosition, PickerBrowserHierarchy, PickerId};
use crate::pickers::state::{HierarchyOrderEntry, PresetUi};

pub const UNGROUPED: &str = "My Brushes";
pub(crate) const ROOT_ITEMS_GROUP: &str = "__photocraft_root_items__";

/// A root group or a nested folder as it exists in the engine's flat preset list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BrushContainer {
    /// Stable key used by the shared browser's in-memory IDs and persisted layout.
    pub(crate) key: String,
    /// Engine group name (empty only for root cards).
    pub(crate) engine_group: String,
    /// Engine folder path, outermost first.
    pub(crate) folder: Vec<String>,
    /// Current user-visible label.
    pub(crate) label: String,
    /// The container is a root engine group rather than a folder.
    pub(crate) root_group: bool,
    /// Root-level cards are projected through the browser's mixed root sequence.
    pub(crate) root_items: bool,
}

#[derive(Clone)]
pub(super) struct BrushGroupView<'a> {
    pub(super) view: GroupView,
    pub(super) presets: Vec<&'a BrushPreset>,
}

pub(crate) struct BrushBrowserProjection<'a> {
    pub(super) group_views: Vec<BrushGroupView<'a>>,
    pub(crate) groups: Vec<GroupView>,
    pub(crate) keys: PickerProjectionKeys,
    pub(crate) containers: BTreeMap<String, BrushContainer>,
}

fn hex(value: &str) -> String {
    value.as_bytes().iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(value: &str) -> Option<String> {
    if !value.len().is_multiple_of(2) {
        return None;
    }
    let bytes = (0..value.len()).step_by(2).map(|index| u8::from_str_radix(&value[index..index + 2], 16).ok()).collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok()
}

pub(crate) fn root_group_key(name: &str) -> String {
    format!("brush-group:{}", hex(name))
}

fn folder_key(group: &str, path: &[String]) -> String {
    format!("brush-folder:{}:{}", hex(group), path.iter().map(|part| hex(part)).collect::<Vec<_>>().join("."))
}

fn key_label(key: &str) -> String {
    if let Some(encoded) = key.strip_prefix("brush-group:") {
        return unhex(encoded).unwrap_or_else(|| key.to_owned());
    }
    if let Some(encoded) = key.strip_prefix("brush-folder:") {
        let (_, path) = encoded.split_once(':').unwrap_or(("", encoded));
        if let Some(last) = path.rsplit('.').next().filter(|part| !part.is_empty()) {
            return unhex(last).unwrap_or_else(|| key.to_owned());
        }
    }
    key.to_owned()
}

fn saved_child_key(state: &PresetUi, panel: &str, parent: &str, label: &str) -> Option<String> {
    state.layout.hierarchy_order.get(panel)?.get(parent)?.iter().find_map(|entry| match entry {
        HierarchyOrderEntry::Group(key) if key_label(key) == label => Some(key.clone()),
        _ => None,
    })
}

fn add_container(containers: &mut BTreeMap<String, BrushContainer>, container: BrushContainer) {
    containers.entry(container.key.clone()).or_insert(container);
}

fn container_for_preset<'a>(containers: &'a BTreeMap<String, BrushContainer>, preset: &BrushPreset) -> Option<&'a BrushContainer> {
    if preset.group.is_empty() && preset.folder.is_empty() {
        return containers.get(ROOT_ITEMS_GROUP);
    }
    containers.values().find(|container| container.engine_group == preset.group && container.folder == preset.folder)
}

/// Project the flat engine library and layout-declared empty containers into the shared browser.
pub(crate) fn project_brush_browser<'a>(presets: &'a [BrushPreset], state: &mut PresetUi, panel: &str) -> BrushBrowserProjection<'a> {
    let mut containers = BTreeMap::<String, BrushContainer>::new();
    let mut engine_groups = Vec::<String>::new();
    for preset in presets.iter().filter(|preset| !preset.group.is_empty()) {
        if !engine_groups.contains(&preset.group) {
            engine_groups.push(preset.group.clone());
        }
    }
    let root_presets: Vec<&BrushPreset> = presets.iter().filter(|preset| preset.group.is_empty() && preset.folder.is_empty()).collect();

    // Existing layout keys are authoritative. Reusing the key by sibling label keeps a folder's
    // picker ID stable when the shared hierarchy moves it to another parent.
    let mut root_group_keys = BTreeMap::<String, String>::new();
    for group in &engine_groups {
        let key = saved_child_key(state, panel, "", group).unwrap_or_else(|| root_group_key(group));
        root_group_keys.insert(group.clone(), key.clone());
        add_container(
            &mut containers,
            BrushContainer { key, engine_group: group.clone(), folder: Vec::new(), label: group.clone(), root_group: true, root_items: false },
        );
    }

    // Seed live folder paths from the flat preset list. A saved child Group entry wins over a
    // location-derived fallback key, so reparented folders retain their in-memory identity.
    let mut folder_paths = Vec::<(String, Vec<String>)>::new();
    for preset in presets.iter().filter(|preset| !preset.group.is_empty()) {
        for depth in 1..=preset.folder.len().min(crate::pickers::browser::hierarchy::MAX_HIERARCHY_DEPTH) {
            let path = preset.folder[..depth].to_vec();
            if !folder_paths.contains(&(preset.group.clone(), path.clone())) {
                folder_paths.push((preset.group.clone(), path));
            }
        }
    }
    for (group, path) in &folder_paths {
        let parent_path = path[..path.len() - 1].to_vec();
        let parent_key = if parent_path.is_empty() {
            root_group_keys.get(group).cloned().unwrap_or_else(|| root_group_key(group))
        } else {
            containers
                .values()
                .find(|container| container.engine_group == *group && container.folder == parent_path)
                .map(|container| container.key.clone())
                .unwrap_or_else(|| folder_key(group, &parent_path))
        };
        let leaf = path.last().cloned().unwrap_or_default();
        let key = saved_child_key(state, panel, &parent_key, &leaf).unwrap_or_else(|| folder_key(group, path));
        add_container(&mut containers, BrushContainer { key, engine_group: group.clone(), folder: path.clone(), label: leaf, root_group: false, root_items: false });
    }

    // Materialize layout-only groups/folders recursively. These entries are the durable source of
    // truth for empty containers because main's engine model deliberately has no empty groups.
    let legacy_root_items_alias = !engine_groups.iter().any(|group| group == UNGROUPED) && !root_presets.is_empty();
    let mut pending = state
        .layout
        .hierarchy_order
        .get(panel)
        .map(|orders| {
            orders
                .iter()
                .flat_map(|(parent, entries)| {
                    entries.iter().filter_map(move |entry| match entry {
                        HierarchyOrderEntry::Group(key) if !(parent.is_empty() && key_label(key) == UNGROUPED && legacy_root_items_alias) => {
                            Some((parent.clone(), key.clone()))
                        }
                        _ => None,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for _ in 0..pending.len().saturating_add(1) {
        let mut changed = false;
        let mut remaining = Vec::new();
        for (parent_key, key) in pending {
            if containers.contains_key(&key) {
                continue;
            }
            if parent_key.is_empty() {
                let label = key_label(&key);
                let group = label.clone();
                add_container(&mut containers, BrushContainer { key, engine_group: group, folder: Vec::new(), label, root_group: true, root_items: false });
                changed = true;
            } else if let Some(parent) = containers.get(&parent_key).cloned() {
                let label = key_label(&key);
                let mut folder = parent.folder.clone();
                folder.push(label.clone());
                add_container(&mut containers, BrushContainer { key, engine_group: parent.engine_group, folder, label, root_group: false, root_items: false });
                changed = true;
            } else {
                remaining.push((parent_key, key));
            }
        }
        pending = remaining;
        if !changed || pending.is_empty() {
            break;
        }
    }

    // Infer missing parent links for folders created from engine presets before using the shared
    // layout's parent map. Otherwise a first-run folder would be appended to the root sequence.
    // Preserve first-seen engine order for new folder siblings. `containers` is a BTreeMap,
    // whose key order is unrelated to the flat preset order and can reorder folders by ID.
    for (group, path) in &folder_paths {
        let Some(container) = containers.values().find(|container| container.engine_group == *group && container.folder == *path) else {
            continue;
        };
        if container.root_items || container.folder.is_empty() {
            continue;
        }
        if state.layout.group_parents(panel).contains_key(&container.key) {
            continue;
        }
        let parent_folder = &container.folder[..container.folder.len() - 1];
        let parent_key = if parent_folder.is_empty() {
            root_group_keys.get(&container.engine_group).cloned().unwrap_or_else(|| root_group_key(&container.engine_group))
        } else {
            containers
                .values()
                .find(|candidate| candidate.engine_group == container.engine_group && candidate.folder == parent_folder)
                .map(|candidate| candidate.key.clone())
                .unwrap_or_else(|| folder_key(&container.engine_group, parent_folder))
        };
        let mut entries = state.layout.hierarchy_order.get(panel).and_then(|orders| orders.get(&parent_key)).cloned().unwrap_or_default();
        let entry = HierarchyOrderEntry::Group(container.key.clone());
        if !entries.contains(&entry) {
            entries.push(entry);
        }
        state.layout.set_hierarchy_order(panel, &parent_key, entries);
    }

    // Root cards use one reserved backing group; the label is not an engine group name.
    add_container(
        &mut containers,
        BrushContainer {
            key: ROOT_ITEMS_GROUP.into(),
            engine_group: String::new(),
            folder: Vec::new(),
            label: UNGROUPED.into(),
            root_group: false,
            root_items: true,
        },
    );

    // Ensure every live root group and root card is represented in the persisted mixed sequence.
    let mut root_order = state.layout.hierarchy_order.get(panel).and_then(|orders| orders.get("")).cloned().unwrap_or_default();
    if !engine_groups.iter().any(|group| group == UNGROUPED) && !root_presets.is_empty() {
        root_order.retain(|entry| !matches!(entry, HierarchyOrderEntry::Group(key) if key_label(key) == UNGROUPED));
    }
    let parents = state.layout.group_parents(panel);
    if root_order.is_empty() {
        for preset in presets {
            if preset.group.is_empty() && preset.folder.is_empty() {
                root_order.push(HierarchyOrderEntry::RootItem { group: ROOT_ITEMS_GROUP.into(), key: preset.name.clone() });
            } else if preset.folder.is_empty() {
                let key = root_group_keys.get(&preset.group).cloned().unwrap_or_else(|| root_group_key(&preset.group));
                let entry = HierarchyOrderEntry::Group(key);
                if !root_order.contains(&entry) {
                    root_order.push(entry);
                }
            }
        }
    }
    for container in containers.values().filter(|container| container.root_group && !parents.contains_key(&container.key)) {
        let key = container.key.clone();
        if !root_order.contains(&HierarchyOrderEntry::Group(key.clone())) {
            root_order.push(HierarchyOrderEntry::Group(key));
        }
    }
    for preset in &root_presets {
        let entry = HierarchyOrderEntry::RootItem { group: ROOT_ITEMS_GROUP.into(), key: preset.name.clone() };
        if !root_order.iter().any(|existing| matches!(existing, HierarchyOrderEntry::RootItem { key, .. } if key == &preset.name)) {
            root_order.push(entry);
        }
    }
    // A card moved back to the root is normalized to the reserved root-item owner, regardless of
    // the owner key captured by the previous in-memory hierarchy commit.
    for entry in &mut root_order {
        if let HierarchyOrderEntry::RootItem { group, key } = entry
            && root_presets.iter().any(|preset| preset.name == *key)
        {
            *group = ROOT_ITEMS_GROUP.into();
        }
    }
    state.layout.set_hierarchy_order(panel, "", root_order);

    let mut group_views = Vec::<BrushGroupView<'_>>::new();
    for container in containers.values() {
        let group_presets: Vec<&BrushPreset> = if container.root_items {
            root_presets.clone()
        } else {
            presets.iter().filter(|preset| preset.group == container.engine_group && preset.folder == container.folder).collect()
        };
        let items =
            group_presets.iter().map(|preset| ItemView { key: preset.name.clone(), name: preset.name.clone(), group_path: Vec::new() }).collect::<Vec<_>>();
        group_views.push(BrushGroupView {
            view: GroupView { name: container.key.clone(), label: container.label.clone(), root_only: container.root_items, items },
            presets: group_presets,
        });
    }

    // First-time child sequences follow the engine's flat order; later frames keep the user's
    // canonical mixed item/group sequence unchanged.
    let parents = state.layout.group_parents(panel);
    let mut children_by_parent = BTreeMap::<String, Vec<String>>::new();
    for container in containers.values().filter(|container| !container.root_items) {
        let parent = parents.get(&container.key).cloned().unwrap_or_default();
        children_by_parent.entry(parent).or_default().push(container.key.clone());
    }
    for container in containers.values() {
        if container.root_items {
            continue;
        }
        let child_groups = children_by_parent.get(&container.key).cloned().unwrap_or_default();
        if !state.layout.hierarchy_order.get(panel).is_some_and(|orders| orders.contains_key(&container.key)) {
            let mut entries = Vec::new();
            for preset in presets.iter().filter(|preset| preset.group == container.engine_group && preset.folder.starts_with(&container.folder)) {
                if preset.folder.len() == container.folder.len() {
                    let entry = HierarchyOrderEntry::Item(preset.name.clone());
                    if !entries.contains(&entry) {
                        entries.push(entry);
                    }
                } else {
                    let child_path = preset.folder[..container.folder.len() + 1].to_vec();
                    if let Some(child) = containers.values().find(|child| child.engine_group == container.engine_group && child.folder == child_path) {
                        let entry = HierarchyOrderEntry::Group(child.key.clone());
                        if !entries.contains(&entry) {
                            entries.push(entry);
                        }
                    }
                }
            }
            for child in child_groups {
                let entry = HierarchyOrderEntry::Group(child);
                if !entries.contains(&entry) {
                    entries.push(entry);
                }
            }
            state.layout.set_hierarchy_order(panel, &container.key, entries);
        }
    }

    for group in &mut group_views {
        let item_keys = group.view.items.iter().map(|item| item.key.clone()).collect::<Vec<_>>();
        let ranks = if group.view.root_only {
            state
                .layout
                .hierarchy_order
                .get(panel)
                .and_then(|orders| orders.get(""))
                .map(|entries| {
                    entries
                        .iter()
                        .enumerate()
                        .filter_map(|(index, entry)| match entry {
                            HierarchyOrderEntry::RootItem { group: owner, key } if owner == ROOT_ITEMS_GROUP => Some((key.clone(), index)),
                            _ => None,
                        })
                        .collect::<BTreeMap<_, _>>()
                })
                .unwrap_or_default()
        } else {
            let child_groups = children_by_parent.get(&group.view.name).cloned().unwrap_or_default();
            let entries = state.layout.ordered_hierarchy_entries(panel, &group.view.name, &item_keys, &child_groups);
            entries
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| match entry {
                    HierarchyOrderEntry::Item(name) => Some((name.clone(), index)),
                    _ => None,
                })
                .collect::<BTreeMap<_, _>>()
        };
        let mut paired = group.view.items.drain(..).zip(group.presets.drain(..)).collect::<Vec<_>>();
        paired.sort_by_key(|(item, _)| ranks.get(&item.key).copied().unwrap_or(usize::MAX));
        group.view.items = paired.iter().map(|(item, _)| item.clone()).collect();
        group.presets = paired.into_iter().map(|(_, preset)| preset).collect();
    }

    let names = group_views.iter().map(|group| group.view.name.clone()).collect::<Vec<_>>();
    let order = state.layout.nested_display_order(panel, &names);
    let mut ordered = Vec::with_capacity(group_views.len());
    for (index, _) in order {
        if let Some(group) = group_views.get(index) {
            ordered.push(group.clone());
        }
    }
    for group in group_views {
        if !ordered.iter().any(|existing| existing.view.name == group.view.name) {
            ordered.push(group);
        }
    }
    let groups = ordered.iter().map(|group| group.view.clone()).collect::<Vec<_>>();
    let keys = brush_projection_keys(&groups);
    BrushBrowserProjection { group_views: ordered, groups, keys, containers }
}

pub(crate) fn brush_projection_keys(groups: &[GroupView]) -> PickerProjectionKeys {
    let mut keys = PickerProjectionKeys::default();
    for (group_index, group) in groups.iter().enumerate() {
        keys.insert(
            ProjectionNodeRef::Group(group_index),
            PickerIdentityKey::from_parts("brush-container", [group.name.as_str()]),
            PickerNodeIdentity::Group(group.name.clone()),
        );
        for (item_index, item) in group.items.iter().enumerate() {
            keys.insert(
                ProjectionNodeRef::Item { group_index, item_index },
                PickerIdentityKey::from_parts("brush-item", [item.key.as_str()]),
                PickerNodeIdentity::Item { group: group.name.clone(), key: item.key.clone() },
            );
        }
    }
    keys
}

pub(crate) fn browser_groups(presets: &[BrushPreset], state: &mut PresetUi, panel: &str) -> Vec<GroupView> {
    project_brush_browser(presets, state, panel).groups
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

pub(crate) fn group_label_for_key(_presets: &[BrushPreset], key: &str) -> Option<String> {
    Some(key_label(key))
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
        app.ui.presets_ui.rename_item_key(name, text);
    }
}

pub(crate) fn container_key_for_preset(projection: &BrushBrowserProjection<'_>, preset: &BrushPreset) -> String {
    container_for_preset(&projection.containers, preset)
        .map(|container| container.key.clone())
        .unwrap_or_else(|| if preset.group.is_empty() { ROOT_ITEMS_GROUP.into() } else { root_group_key(&preset.group) })
}

pub(crate) fn active_brush_selection(state: &PresetUi, panel: &str) -> Option<crate::pickers::state::BrowserSelectionSnapshot> {
    use crate::pickers::browser::selection::{BrowserSelection, SelectionTarget};

    if let Some(key) = state.selected.get(panel) {
        let group = state.selected_group.get(panel).cloned().unwrap_or_else(|| ROOT_ITEMS_GROUP.into());
        return Some(BrowserSelection { targets: vec![SelectionTarget::Item { group, path: Vec::new(), key: key.clone() }], ..Default::default() });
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

    let projection = project_brush_browser(presets, state, panel);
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
            BrowserAction::RenameNestedGroup { group, group_path, text } => Some(Action::RenameNestedGroup { panel: panel.to_owned(), group, folder: group_path, text }),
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
            BrowserAction::CreateGroup(group) => Some(Action::CreateGroupInPanel {
                panel: panel.to_owned(),
                group,
                selection: selection.cloned().unwrap_or_default(),
            }),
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
            | BrowserAction::BeginRenameSelection { .. }
            | BrowserAction::CreateStyle { .. } => None,
        })
        .collect()
}

fn set_current_preset(app: &mut PhotocraftApp, name: &str) {
    run_or_status(app, "tools.setBrush", json!({ "preset": name }));
    app.ui.presets_ui.selected.remove("brush-texture-patterns");
}

fn rename_container(app: &mut PhotocraftApp, panel: &str, key: &str, text: &str) {
    let presets = app.session.tools.presets.clone();
    let projection = project_brush_browser(&presets, &mut app.ui.presets_ui, panel);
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
    app.ui.presets_ui.layout.rename_group(panel, key, &new_key);
    app.ui.status_error = false;
}

fn delete_container(app: &mut PhotocraftApp, panel: &str, key: &str) {
    let presets = app.session.tools.presets.clone();
    let projection = project_brush_browser(&presets, &mut app.ui.presets_ui, panel);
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
    app.ui.presets_ui.layout.delete_group(panel, key);
    app.ui.presets_ui.clear_browser_selection(panel);
    app.ui.status_error = false;
}

fn rename_nested_container(app: &mut PhotocraftApp, panel: &str, group: &str, folder: &[String], text: &str) {
    let presets = app.session.tools.presets.clone();
    let projection = project_brush_browser(&presets, &mut app.ui.presets_ui, panel);
    let key = projection.containers.values().find(|container| container.engine_group == group && container.folder == folder).map(|container| container.key.clone());
    if let Some(key) = key {
        rename_container(app, panel, &key, text);
    } else {
        app.ui.status = "The brush folder no longer exists.".into();
        app.ui.status_error = true;
    }
}

fn delete_nested_container(app: &mut PhotocraftApp, panel: &str, group: &str, folder: &[String]) {
    let presets = app.session.tools.presets.clone();
    let projection = project_brush_browser(&presets, &mut app.ui.presets_ui, panel);
    let key = projection.containers.values().find(|container| container.engine_group == group && container.folder == folder).map(|container| container.key.clone());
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
                    app.ui.presets_ui.delete_item_key(&name);
                }
            }
            Action::DeleteOccurrence { name, .. } => {
                if run_or_status(app, "brush.presets.delete", json!({ "name": name })) {
                    app.ui.presets_ui.delete_item_key(&name);
                }
            }
            Action::DeleteGroup { panel, group } => delete_container(app, &panel, &group),
            Action::DeleteNestedGroup { panel, group, folder } => delete_nested_container(app, &panel, &group, &folder),
            Action::MoveItem { name, destination, before, .. } => move_item(app, &name, &destination, before.as_deref()),
            Action::MoveItemToKey { panel, name, destination, before } => {
                let presets = app.session.tools.presets.clone();
                let projection = project_brush_browser(&presets, &mut app.ui.presets_ui, &panel);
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
                let destination = new_preset_destination(&app.session.tools.presets, &mut app.ui.presets_ui, &panel, selection.as_ref());
                crate::brush_preset_dialog::open_at_panel(app, &panel, None, Some(destination));
            }
            Action::NewNamed { panel, name, selection } => {
                let destination = new_preset_destination(&app.session.tools.presets, &mut app.ui.presets_ui, &panel, selection.as_ref());
                crate::brush_preset_dialog::open_at_panel_named(app, &panel, None, Some(destination), Some(&name));
            }
            Action::AppendDefault => {
                let mut state = std::mem::take(&mut app.ui.presets_ui);
                crate::brush_panel::append_default_brush_library(app, &mut state, "brushes");
                app.ui.presets_ui = state;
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

fn create_brush_group_with_selection(
    app: &mut PhotocraftApp,
    panel: &str,
    name: &str,
    selection: &crate::pickers::browser::selection::BrowserSelection,
) {
    let presets = app.session.tools.presets.clone();
    let projection = project_brush_browser(&presets, &mut app.ui.presets_ui, panel);
    let name = name.trim();
    if name.is_empty() || name == UNGROUPED {
        brush_group_creation_error(app, panel, "Enter a valid brush group name.");
        return;
    }
    use crate::pickers::browser::selection::BrowserSelection;
    use crate::pickers::state::HierarchyOrderEntry as Entry;

    // The shared creation planner works with hierarchy-node identities. Brush folder targets
    // arrive in engine coordinates, so normalize them to the projected folder keys first.
    let normalized_targets = selection.targets
        .iter()
        .map(|target| match target {
            crate::pickers::browser::selection::SelectionTarget::Folder { group, path } => {
                crate::pickers::browser::selection::SelectionTarget::Group(folder_key(group, path))
            }
            other => (*other).clone(),
        })
        .collect::<Vec<_>>();
    let normalized_selection = BrowserSelection { targets: normalized_targets, ..Default::default() };
    let plan = crate::pickers::browser::browser_actions::folder_creation_plan(&app.ui.presets_ui, panel, &normalized_selection, Some(ROOT_ITEMS_GROUP));
    let parent_key = plan.as_ref().and_then(|plan| plan.parent.last()).cloned();
    let parent = parent_key.as_ref().and_then(|key| projection.containers.get(key)).cloned();
    let nested = parent.as_ref().is_some_and(|parent| !parent.root_items);
    if nested && parent.as_ref().is_some_and(|parent| saved_child_key(&app.ui.presets_ui, panel, &parent.key, name).is_some()) {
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
        brush_group_creation_error(app, panel, &format!("Brush folders can be nested at most {} levels deep.", crate::pickers::browser::hierarchy::MAX_HIERARCHY_DEPTH));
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
    let mut parent_entries = app.ui.presets_ui.layout.hierarchy_order.get(panel).and_then(|orders| orders.get(parent_sequence)).cloned().unwrap_or_default();
    let mut insertion_at = plan
        .as_ref()
        .and_then(|plan| plan.before.as_ref())
        .and_then(|before| parent_entries.iter().position(|entry| entry == before))
        .map(|index| index + usize::from(plan.as_ref().is_some_and(|plan| plan.after)))
        .unwrap_or(parent_entries.len());
    let group_entry = Entry::Group(key.clone());
    parent_entries.retain(|entry| entry != &group_entry);
    parent_entries.insert(insertion_at.min(parent_entries.len()), group_entry);
    app.ui.presets_ui.layout.set_hierarchy_order(panel, parent_sequence, parent_entries.clone());
    app.ui.presets_ui.layout.set_hierarchy_order(panel, &key, Vec::new());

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
                    retain_failed_brush_group_targets(&mut app.ui.presets_ui, panel, selection, selected, index);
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
                        project_brush_browser(&current_presets, &mut app.ui.presets_ui, panel);
                        brush_group_creation_error(app, panel, &error);
                        retain_failed_brush_group_targets(&mut app.ui.presets_ui, panel, selection, selected, index);
                        return;
                    }
                }
                // The old key is the stable picker identity. Projection will associate it with
                // the new engine path through the destination's saved child entry.
                new_children.push(Entry::Group(source_key));
            }
        }
        let mut old_entries = app.ui.presets_ui.layout.hierarchy_order.get(panel).and_then(|orders| orders.get(old_parent)).cloned().unwrap_or_default();
        old_entries.retain(|entry| entry != &old_entry);
        app.ui.presets_ui.layout.set_hierarchy_order(panel, old_parent, old_entries);
        if old_parent == parent_sequence
            && let Some(position) = parent_entries.iter().position(|entry| entry == &old_entry)
        {
            if position < insertion_at {
                insertion_at -= 1;
            }
            parent_entries.remove(position);
        }
        app.ui.presets_ui.layout.set_hierarchy_order(panel, parent_sequence, parent_entries.clone());
        app.ui.presets_ui.layout.set_hierarchy_order(panel, &key, new_children.clone());
    }
    app.ui.presets_ui.selected.remove(panel);
    app.ui.presets_ui.selected_group.insert(panel.to_owned(), key);
    app.ui.presets_ui.selected_group_path.insert(panel.to_owned(), Vec::new());
    app.ui.presets_ui.clear_browser_selection(panel);
    app.ui.status_error = false;
}

fn retain_failed_brush_group_targets(
    state: &mut PresetUi,
    panel: &str,
    selection: &crate::pickers::browser::selection::BrowserSelection,
    selected: &[(crate::pickers::browser::selection::SelectionTarget, crate::pickers::browser::browser_actions::FolderNodePath)],
    failed_index: usize,
) {
    use crate::pickers::browser::selection::SelectionTarget;

    let previous_anchor = state.browser_selection_anchor.get(panel).cloned();
    let failed_normalized = selected[failed_index..].iter().map(|(target, _)| target).collect::<Vec<_>>();
    let failed_targets = selection.targets.iter().filter(|target| {
        let normalized = match target {
            SelectionTarget::Folder { group, path } => SelectionTarget::Group(folder_key(group, path)),
            other => (*other).clone(),
        };
        failed_normalized.iter().any(|failed| **failed == normalized)
    }).cloned().collect::<Vec<_>>();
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
    if ids.is_empty() && let Some(target) = remaining.targets.first() {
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
    app.ui.presets_ui.pending_error_dialogs.insert(panel.to_owned(), format!("There was an error while creating the group. {message}"));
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
    let projection = project_brush_browser(&presets, &mut app.ui.presets_ui, panel);
    for container in projection
        .containers
        .values()
        .filter(|container| container.engine_group == group && container.folder.len() <= folder.len() && folder.starts_with(&container.folder))
    {
        app.ui.presets_ui.layout.expanded_groups.insert(format!("{panel}/{}", crate::pickers::state::escape_hierarchy_key_part(&container.key)));
    }
}

#[cfg(test)]
mod group_creation_tests {
    use super::{apply, browser_actions_to_actions_for_panel, create_brush_group, create_brush_group_with_selection, folder_key, project_brush_browser, root_group_key};
    use crate::pickers::browser::asset_browser::BrowserAction;
    use crate::pickers::browser::selection::{BrowserSelection, SelectionTarget};
    use crate::pickers::browser::path_identity_model::PickerId;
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
        project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.presets_ui, "brushes");
        let group = root_group_key("Pens");
        let selection = [SelectionTarget::Item { group: group.clone(), path: Vec::new(), key: "First".into() }];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert_eq!(app.session.tools.presets.iter().map(|preset| preset.name.as_str()).collect::<Vec<_>>(), ["First", "Second"]);
        assert_eq!(
            app.ui.presets_ui.layout.hierarchy_order["brushes"][&group],
            [Entry::Item("First".into()), Entry::Group(folder_key("Pens", &["New".into()])), Entry::Item("Second".into())]
        );
    }

    #[test]
    fn one_selected_group_creates_a_root_sibling_after_it_without_moving_its_contents() {
        let mut app = app_with(vec![preset("Pen", "Pens"), preset("Marker", "Markers")]);
        project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.presets_ui, "brushes");
        let selection = [SelectionTarget::Group(root_group_key("Pens"))];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Pen" && preset.group == "Pens"));
        assert_eq!(
            app.ui.presets_ui.layout.hierarchy_order["brushes"][""],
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
        project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.presets_ui, "brushes");
        let selection = [SelectionTarget::Folder { group: "Pens".into(), path: vec!["Fine".into()] }];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Ink" && preset.folder == ["Fine"]));
        let parent = root_group_key("Pens");
        assert_eq!(
            app.ui.presets_ui.layout.hierarchy_order["brushes"][&parent],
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
        project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.presets_ui, "brushes");
        let selection = [SelectionTarget::Folder { group: "Pens".into(), path: vec!["Fine".into(), "Pencil".into()] }];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Ink" && preset.folder == ["Fine", "Pencil"]));
        assert_eq!(
            app.ui.presets_ui.layout.hierarchy_order["brushes"][&folder_key("Pens", &["Fine".into()])],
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
        project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.presets_ui, "brushes");
        let selection = [
            SelectionTarget::Folder { group: "Pens".into(), path: vec!["Fine".into(), "Pencil".into()] },
            SelectionTarget::Folder { group: "Pens".into(), path: vec!["Fine".into(), "Marker".into()] },
        ];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Ink" && preset.folder == ["New", "Pencil"]));
        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Marker Tip" && preset.folder == ["New", "Marker"]));
        assert_eq!(
            app.ui.presets_ui.layout.hierarchy_order["brushes"][&folder_key("Pens", &["New".into()])],
            [
                Entry::Group(folder_key("Pens", &["Fine".into(), "Pencil".into()])),
                Entry::Group(folder_key("Pens", &["Fine".into(), "Marker".into()])),
            ]
        );
        let current_presets = app.session.tools.presets.clone();
        let projected = project_brush_browser(&current_presets, &mut app.ui.presets_ui, "brushes");
        assert_eq!(projected.containers[&folder_key("Pens", &["Fine".into(), "Pencil".into()])].folder, ["New", "Pencil"]);
        assert_eq!(projected.containers[&folder_key("Pens", &["Fine".into(), "Marker".into()])].folder, ["New", "Marker"]);
    }

    #[test]
    fn failed_brush_group_move_keeps_the_created_group_and_opens_an_error_dialog() {
        let mut app = app_with(vec![preset("Pen", "Pens")]);
        project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.presets_ui, "brushes");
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
        app.ui.presets_ui.browser_selection.insert("brushes".into(), std::collections::BTreeSet::from([pen_id, missing_id.clone()]));
        app.ui.presets_ui.browser_selection_anchor.insert("brushes".into(), missing_id.clone());
        app.ui.presets_ui.browser_selection_snapshot.insert("brushes".into(), selection.clone());

        create_brush_group_with_selection(&mut app, "brushes", "New", &selection);

        let created = folder_key("Pens", &["New".into()]);
        assert!(app.ui.presets_ui.layout.hierarchy_order["brushes"][&root_group_key("Pens")].contains(&Entry::Group(created.clone())));
        assert_eq!(app.ui.presets_ui.layout.hierarchy_order["brushes"][&created], [Entry::Item("Pen".into())]);
        assert!(app.ui.status_error);
        assert!(app.ui.presets_ui.pending_error_dialogs["brushes"].contains("There was an error while creating the group"));
        assert_eq!(app.ui.presets_ui.browser_selection["brushes"], std::collections::BTreeSet::from([missing_id.clone()]));
        assert_eq!(app.ui.presets_ui.browser_selection_anchor.get("brushes"), Some(&missing_id));
        assert_eq!(app.ui.presets_ui.browser_selection_snapshot["brushes"].targets, [SelectionTarget::Item {
            group: root_group_key("Pens"), path: Vec::new(), key: "Missing".into()
        }]);
        assert!(app.session.tools.presets.iter().any(|preset| preset.name == "Pen" && preset.group == "Pens" && preset.folder == ["New"]), "the successful move remains committed");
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
            vec![BrowserAction::RenameNestedGroup {
                group: "Pens".into(),
                group_path: vec!["Fine".into(), "Pencil".into()],
                text: "Graphite".into(),
            }],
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
        project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.presets_ui, "brushes");
        let selection = [
            SelectionTarget::Item { group: root_group_key("Pens"), path: Vec::new(), key: "Pen".into() },
            SelectionTarget::Item { group: root_group_key("Markers"), path: Vec::new(), key: "Marker".into() },
        ];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().all(|preset| preset.group == "New"));
        assert_eq!(
            app.ui.presets_ui.layout.hierarchy_order["brushes"][""],
            [Entry::Group(root_group_key("New")), Entry::Group(root_group_key("Pens")), Entry::Group(root_group_key("Markers"))]
        );
        assert_eq!(app.ui.presets_ui.layout.hierarchy_order["brushes"][&root_group_key("New")], [Entry::Item("Pen".into()), Entry::Item("Marker".into())]);
    }

    #[test]
    fn multiple_selected_groups_move_into_the_new_group_and_keep_their_contents() {
        let mut app = app_with(vec![preset("Pen", "Pens"), preset("Marker", "Markers")]);
        project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.presets_ui, "brushes");
        let selection = [SelectionTarget::Group(root_group_key("Pens")), SelectionTarget::Group(root_group_key("Markers"))];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().all(|preset| preset.group == "New"));
        assert_eq!(
            app.session.tools.presets.iter().map(|preset| preset.folder.as_slice()).collect::<Vec<_>>(),
            [vec!["Pens".to_owned()], vec!["Markers".to_owned()]]
        );
        assert_eq!(
            app.ui.presets_ui.layout.hierarchy_order["brushes"][&root_group_key("New")],
            [Entry::Group(root_group_key("Pens")), Entry::Group(root_group_key("Markers"))]
        );
    }

    #[test]
    fn mixed_multi_selection_moves_groups_and_cards_into_the_new_group() {
        let mut app = app_with(vec![preset("Pen", "Pens"), preset("Marker", "Markers")]);
        project_brush_browser(&app.session.tools.presets.clone(), &mut app.ui.presets_ui, "brushes");
        let selection = [
            SelectionTarget::Group(root_group_key("Pens")),
            SelectionTarget::Item { group: root_group_key("Markers"), path: Vec::new(), key: "Marker".into() },
        ];

        create_brush_group(&mut app, "brushes", "New", &selection);

        assert!(app.session.tools.presets.iter().all(|preset| preset.group == "New"));
        assert_eq!(
            app.ui.presets_ui.layout.hierarchy_order["brushes"][&root_group_key("New")],
            [Entry::Group(root_group_key("Pens")), Entry::Item("Marker".into())]
        );
    }
}
