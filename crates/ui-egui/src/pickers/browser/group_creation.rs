//! Preparation of hierarchy changes and domain moves for newly-created groups.

use crate::PhotocraftApp;
use serde_json::Value;

use crate::pickers::adapters::GenericBrowserAdapter;
use crate::pickers::browser::action_plan::{PreparedAction, PreparedCommand};
use crate::pickers::browser::action_transitions;
use crate::pickers::browser::hierarchy_actions::{folder_creation_plan, is_lifted_root_item, sibling_entries};
use crate::pickers::browser::selection::BrowserSelection;
use crate::pickers::state::PresetUi;

pub(super) fn prepare_group_creation_moves(
    app: &PhotocraftApp,
    state: &PresetUi,
    panel: &str,
    prefix: &str,
    adapter: GenericBrowserAdapter,
    new_group: &str,
    selection: &BrowserSelection,
) -> PreparedAction {
    use crate::pickers::browser::selection::SelectionTarget;
    use crate::pickers::state::HierarchyOrderEntry as Entry;

    let root_item_group = adapter.root_item_group(app);
    let Some(plan) = folder_creation_plan(state, panel, selection, root_item_group.as_deref()) else {
        if selection.targets.is_empty() {
            let mut next = state.clone();
            let mut root = sibling_entries(app, &next, panel, &adapter, "");
            let entry = Entry::Group(new_group.to_owned());
            root.retain(|existing| existing != &entry);
            root.push(entry);
            next.layout.set_hierarchy_order(panel, "", root);
            return PreparedAction {
                commands: vec![PreparedCommand {
                    id: None,
                    params: Value::Null,
                    transition: Some(action_transitions::PickerTransition::ReplaceHierarchy(Box::new(next.layout))),
                    after: None,
                    failure_remaining_targets: None,
                }],
                clear_deleted_group_selection: None,
            };
        }
        return PreparedAction { commands: Vec::new(), clear_deleted_group_selection: None };
    };

    let mut working_state = state.clone();
    let parent_name = plan.parent.last().map(String::as_str).unwrap_or("");
    let mut parent_entries = working_state
        .layout
        .hierarchy_order
        .get(panel)
        .and_then(|orders| orders.get(parent_name))
        .cloned()
        .unwrap_or_else(|| sibling_entries(app, &working_state, panel, &adapter, parent_name));
    let mut insertion_at = plan
        .before
        .as_ref()
        .and_then(|before| parent_entries.iter().position(|entry| entry == before))
        .map(|index| index + usize::from(plan.after))
        .unwrap_or(parent_entries.len());
    let group_entry = Entry::Group(new_group.to_owned());
    parent_entries.retain(|existing| existing != &group_entry);
    insertion_at = insertion_at.min(parent_entries.len());
    parent_entries.insert(insertion_at, group_entry);
    let mut new_children = Vec::new();
    working_state.layout.set_hierarchy_order(panel, parent_name, parent_entries.clone());
    working_state.layout.set_hierarchy_order(panel, new_group, Vec::new());
    let mut commands = vec![PreparedCommand {
        id: None,
        params: Value::Null,
        transition: Some(action_transitions::PickerTransition::ReplaceHierarchy(Box::new(working_state.layout.clone()))),
        after: None,
        failure_remaining_targets: None,
    }];

    for (index, (target, node)) in plan.selected.iter().enumerate() {
        let mut command = None;
        match target {
            SelectionTarget::Group(group) => {
                let old_parent = node.parent.last().map(String::as_str).unwrap_or("");
                let mut old_entries = working_state
                    .layout
                    .hierarchy_order
                    .get(panel)
                    .and_then(|orders| orders.get(old_parent))
                    .cloned()
                    .unwrap_or_else(|| sibling_entries(app, &working_state, panel, &adapter, old_parent));
                old_entries.retain(|entry| entry != &Entry::Group(group.clone()));
                working_state.layout.set_hierarchy_order(panel, old_parent, old_entries);
                if old_parent == parent_name
                    && let Some(position) = parent_entries.iter().position(|entry| entry == &Entry::Group(group.clone()))
                {
                    if position < insertion_at {
                        insertion_at -= 1;
                    }
                    parent_entries.remove(position);
                }
                new_children.push(Entry::Group(group.clone()));
            }
            SelectionTarget::Folder { path, .. } => {
                let Some(folder_name) = path.last() else { continue };
                let old_parent = node.parent.last().map(String::as_str).unwrap_or("");
                let entry = Entry::Group(folder_name.clone());
                let mut old_entries = working_state
                    .layout
                    .hierarchy_order
                    .get(panel)
                    .and_then(|parents| parents.get(old_parent))
                    .cloned()
                    .unwrap_or_else(|| sibling_entries(app, &working_state, panel, &adapter, old_parent));
                old_entries.retain(|existing| existing != &entry);
                working_state.layout.set_hierarchy_order(panel, old_parent, old_entries);
                if old_parent == parent_name
                    && let Some(position) = parent_entries.iter().position(|existing| existing == &entry)
                {
                    if position < insertion_at {
                        insertion_at -= 1;
                    }
                    parent_entries.remove(position);
                }
                new_children.push(entry);
            }
            SelectionTarget::Item { group, path, key } => {
                let source_parent = node.parent.last().map(String::as_str).unwrap_or("");
                let item_index = new_children.iter().filter(|entry| matches!(entry, Entry::Item(_))).count();
                let (id, params) = adapter.move_item_command(&format!("{prefix}.edit"), key, Some(group), new_group, Some(item_index));
                command = Some((id, params));
                let old_entry =
                    if root_item_group.as_deref() == Some(group.as_str()) && path.is_empty() && is_lifted_root_item(&working_state, panel, group, key) {
                        Entry::RootItem { group: group.clone(), key: key.clone() }
                    } else {
                        Entry::Item(key.clone())
                    };
                let mut old_entries = working_state
                    .layout
                    .hierarchy_order
                    .get(panel)
                    .and_then(|orders| orders.get(source_parent))
                    .cloned()
                    .unwrap_or_else(|| sibling_entries(app, &working_state, panel, &adapter, source_parent));
                old_entries.retain(|entry| entry != &old_entry);
                working_state.layout.set_hierarchy_order(panel, source_parent, old_entries);
                if source_parent == parent_name
                    && let Some(position) = parent_entries.iter().position(|entry| entry == &old_entry)
                {
                    if position < insertion_at {
                        insertion_at -= 1;
                    }
                    parent_entries.remove(position);
                }
                new_children.push(Entry::Item(key.clone()));
            }
        }
        working_state.layout.set_hierarchy_order(panel, parent_name, parent_entries.clone());
        working_state.layout.set_hierarchy_order(panel, new_group, new_children.clone());
        let remaining =
            selection.targets.iter().filter(|original| plan.selected[index..].iter().any(|(target, _)| target == *original)).cloned().collect::<Vec<_>>();
        commands.push(PreparedCommand {
            id: command.as_ref().map(|(id, _)| id.clone()),
            params: command.map(|(_, params)| params).unwrap_or(Value::Null),
            transition: Some(action_transitions::PickerTransition::ReplaceHierarchy(Box::new(working_state.layout.clone()))),
            after: None,
            failure_remaining_targets: (!remaining.is_empty()).then_some(remaining),
        });
    }
    PreparedAction { commands, clear_deleted_group_selection: None }
}
