//! Picker-state transitions applied after successful browser commands.
//!
//! This module owns selection reconciliation and the mutation of picker hierarchy/selection
//! state. `browser_actions` remains responsible for command preparation and execution.

use crate::PhotocraftApp;
use crate::pickers::browser::hierarchy_actions::{expand_creation_destination, insert_generic_group_item, insert_generic_root_item};

pub(super) enum PickerTransition {
    RenameItem { adapter: crate::pickers::adapters::GenericBrowserAdapter, group: String, group_path: Vec<String>, key: String, new_name: String },
    DeleteItem { adapter: crate::pickers::adapters::GenericBrowserAdapter, group: String, group_path: Vec<String>, key: String },
    RenameGroup { old_name: String, new_name: String },
    DeleteGroup { group: String },
    ReplaceHierarchy(Box<crate::pickers::browser::data::PickerBrowserData>),
}

pub(super) struct CreatedItemTransition<'a> {
    pub(super) app: &'a PhotocraftApp,
    pub(super) panel: &'a str,
    pub(super) adapter: crate::pickers::adapters::GenericBrowserAdapter,
    pub(super) name: &'a str,
    pub(super) group: Option<&'a str>,
    pub(super) destination_folder: &'a [String],
    pub(super) destination_item: Option<&'a (String, String, Vec<String>)>,
    pub(super) root_destination: bool,
    pub(super) selected_root_item: bool,
}

pub(super) fn clear_deleted_group_selection(state: &mut crate::pickers::state::PresetUi, panel: &str, deleted_groups: &[String]) {
    if deleted_groups.is_empty() {
        return;
    }
    if state.selected_group.get(panel).is_some_and(|selected| deleted_groups.contains(selected)) {
        state.clear_selected(panel);
    }
    // Opaque IDs are projection-scoped and may identify descendants of any successfully deleted
    // container. Invalidate the whole multi-selection and anchor after the first committed delete.
    state.clear_browser_selection(panel);
}

pub(super) fn apply_picker_transition(state: &mut crate::pickers::state::PresetUi, panel: &str, transition: PickerTransition) {
    match transition {
        PickerTransition::RenameItem { adapter, group, group_path, key, new_name } => {
            apply_item_rename_transition(state, panel, adapter, &group, &group_path, &key, &new_name);
        }
        PickerTransition::DeleteItem { adapter, group, group_path, key } => {
            apply_item_delete_transition(state, panel, adapter, &group, &group_path, &key);
        }
        PickerTransition::RenameGroup { old_name, new_name } => {
            apply_group_rename_transition(state, panel, &old_name, &new_name);
        }
        PickerTransition::DeleteGroup { group } => apply_group_delete_transition(state, panel, &group),
        PickerTransition::ReplaceHierarchy(layout) => state.layout = *layout,
    }
}

pub(super) fn retain_browser_selection_targets(
    state: &mut crate::pickers::state::PresetUi,
    panel: &str,
    remaining_targets: &[crate::pickers::browser::selection::SelectionTarget],
) {
    let previous_anchor = state.browser_selection_anchor.get(panel).cloned();
    let mut remaining = state.browser_selection_snapshot.get(panel).cloned().unwrap_or_default();
    remaining.retain_targets(remaining_targets);
    let ids = remaining.target_ids.iter().map(|(id, _)| id.clone()).collect::<std::collections::BTreeSet<_>>();
    if ids.is_empty() {
        state.browser_selection.remove(panel);
        state.browser_selection_anchor.remove(panel);
    } else {
        state.browser_selection.insert(panel.to_owned(), ids.clone());
        if let Some(anchor) = previous_anchor.filter(|anchor| ids.contains(anchor)) {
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
        use crate::pickers::browser::selection::SelectionTarget;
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

fn apply_item_rename_transition(
    state: &mut crate::pickers::state::PresetUi,
    panel: &str,
    adapter: crate::pickers::adapters::GenericBrowserAdapter,
    group: &str,
    group_path: &[String],
    key: &str,
    new_name: &str,
) {
    if adapter.renames_item_identity() {
        if state.is_selected_item(panel, group, group_path, key) {
            state.set_selected_item(panel, group, group_path, new_name);
        }
        state.layout.rename_hierarchy_item_at_path(panel, group, group_path, key, new_name);
    }
    state.clear_browser_selection(panel);
}

fn apply_item_delete_transition(
    state: &mut crate::pickers::state::PresetUi,
    panel: &str,
    adapter: crate::pickers::adapters::GenericBrowserAdapter,
    group: &str,
    group_path: &[String],
    key: &str,
) {
    if state.is_selected_item(panel, group, group_path, key) {
        state.clear_selected(panel);
    }
    if adapter.deletes_item_by_group() {
        state.layout.delete_hierarchy_item_in_group(panel, group, key);
    } else {
        state.layout.delete_hierarchy_item_at_path(panel, group, group_path, key);
    }
    state.clear_browser_selection(panel);
}

fn apply_group_rename_transition(state: &mut crate::pickers::state::PresetUi, panel: &str, old_name: &str, new_name: &str) {
    state.layout.rename_group(panel, old_name, new_name);
    state.clear_browser_selection(panel);
}

fn apply_group_delete_transition(state: &mut crate::pickers::state::PresetUi, panel: &str, group: &str) {
    state.layout.delete_group(panel, group);
    // Picker IDs are opaque and the state does not retain an ID-to-domain mapping. Once a
    // group is deleted, invalidate the panel's derived selection as a unit so neither the
    // live ID set nor its snapshot can retain references to nodes in the removed subtree.
    state.clear_browser_selection(panel);
    if state.selected_group.get(panel).is_some_and(|selected| selected == group) {
        state.clear_selected(panel);
    }
}

pub(super) fn apply_created_item_transition(state: &mut crate::pickers::state::PresetUi, transition: CreatedItemTransition<'_>) {
    let CreatedItemTransition { app, panel, adapter, name, group, destination_folder, destination_item, root_destination, selected_root_item } = transition;
    use crate::pickers::state::HierarchyOrderEntry as Entry;

    // A successful create replaces the previous selection and establishes the new hierarchy entry.
    state.clear_browser_selection(panel);
    state.clear_selected(panel);
    if let Some(group) = group {
        state.set_selected_item(panel, group, destination_folder, name);
        if root_destination || selected_root_item {
            let after = if selected_root_item { destination_item.map(|(_, key, _)| key.as_str()) } else { None };
            insert_generic_root_item(state, panel, &adapter.group_names(app), group, name, after);
        } else if destination_folder.is_empty() {
            let after = destination_item
                .and_then(|(anchor_group, anchor_key, anchor_path)| (anchor_group == group && anchor_path.is_empty()).then_some(anchor_key.as_str()));
            insert_generic_group_item(app, state, panel, &adapter, group, name, after);
        } else if let Some(folder) = destination_folder.last() {
            let mut entries = state.layout.hierarchy_order.get(panel).and_then(|orders| orders.get(folder)).cloned().unwrap_or_default();
            let entry = Entry::Item(name.to_owned());
            entries.retain(|existing| existing != &entry);
            let after = destination_item
                .and_then(|(anchor_group, anchor_key, anchor_path)| (anchor_group == group && anchor_path == destination_folder).then_some(anchor_key));
            let at =
                after.and_then(|key| entries.iter().position(|existing| existing == &Entry::Item(key.clone()))).map(|index| index + 1).unwrap_or(entries.len());
            entries.insert(at, entry);
            state.layout.set_hierarchy_order(panel, folder, entries);
        }
    } else {
        state.set_selected(panel, name);
    }
    if adapter.renames_created_item() {
        state.item_renaming = Some(crate::pickers::state::ItemRenameState {
            panel: panel.to_owned(),
            group: group.unwrap_or_default().to_owned(),
            group_path: destination_folder.to_vec(),
            key: name.to_owned(),
            text: name.to_owned(),
            focused: false,
        });
    }
    if let Some(group) = group
        && !root_destination
        && !selected_root_item
    {
        expand_creation_destination(state, panel, adapter, group, destination_folder);
    }
}

pub(super) fn generic_active_selection(
    app: &PhotocraftApp,
    state: &crate::pickers::state::PresetUi,
    panel: &str,
    action_adapter: crate::pickers::adapters::GenericBrowserAdapter,
) -> crate::pickers::browser::selection::BrowserSelection {
    use crate::pickers::browser::selection::{BrowserSelection, SelectionTarget};

    if let Some(key) = state.selected.get(panel)
        && let Some(group) = state.selected_group.get(panel).cloned().or_else(|| action_adapter.item_group(app, key))
    {
        return BrowserSelection {
            targets: vec![SelectionTarget::Item { group, path: state.selected_group_path.get(panel).cloned().unwrap_or_default(), key: key.clone() }],
            ..Default::default()
        };
    }
    match state.selected_group.get(panel) {
        Some(group) => {
            let path = state.selected_group_path.get(panel).cloned().unwrap_or_default();
            BrowserSelection {
                targets: vec![if path.is_empty() { SelectionTarget::Group(group.clone()) } else { SelectionTarget::Folder { group: group.clone(), path } }],
                ..Default::default()
            }
        }
        None => BrowserSelection::default(),
    }
}
