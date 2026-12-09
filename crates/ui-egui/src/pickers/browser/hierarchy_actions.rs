//! Hierarchy planning and ordering helpers used by picker actions.
//!
//! This module owns the translation between selected browser nodes and persisted hierarchy
//! entries. Domain commands remain in `browser_actions`; this module only plans and updates the
//! browser's hierarchy representation.

use crate::PhotocraftApp;
use crate::pickers::adapters::GenericBrowserAdapter;
use crate::pickers::browser::selection::{BrowserSelection, SelectionTarget};
use crate::pickers::state::{HierarchyOrderEntry, PresetUi};

#[derive(Clone, Debug)]
pub(crate) struct FolderNodePath {
    pub(crate) full: Vec<String>,
    pub(crate) parent: Vec<String>,
    pub(crate) entry: HierarchyOrderEntry,
}

#[derive(Clone, Debug)]
pub(crate) struct FolderCreationPlan {
    pub(crate) parent: Vec<String>,
    pub(crate) before: Option<HierarchyOrderEntry>,
    pub(crate) after: bool,
    pub(crate) selected: Vec<(SelectionTarget, FolderNodePath)>,
}

pub(crate) fn folder_node_path(state: &PresetUi, panel: &str, target: &SelectionTarget, root_item_group: Option<&str>) -> Option<FolderNodePath> {
    use HierarchyOrderEntry as Entry;

    let parents = state.layout.group_parents(panel);
    let ancestors = |group: &str| {
        let mut path = Vec::new();
        let mut current = group;
        let mut seen = std::collections::BTreeSet::new();
        while let Some(parent) = parents.get(current) {
            if !seen.insert(parent.clone()) {
                break;
            }
            path.push(parent.clone());
            current = parent;
        }
        path.reverse();
        path
    };

    let (full, entry) = match target {
        SelectionTarget::Group(group) => {
            let mut full = ancestors(group);
            full.push(group.clone());
            (full, Entry::Group(group.clone()))
        }
        SelectionTarget::Folder { group, path } => {
            if path.is_empty() {
                return None;
            }
            let mut full = ancestors(group);
            full.push(group.clone());
            full.extend(path.iter().cloned());
            let name = path.last()?.clone();
            (full, Entry::Group(name))
        }
        SelectionTarget::Item { group, path, key } => {
            let is_root_item =
                path.is_empty() && (group.is_empty() || root_item_group == Some(group.as_str()) && is_lifted_root_item(state, panel, group, key));
            let mut full = if is_root_item { Vec::new() } else { ancestors(group) };
            if !is_root_item {
                full.push(group.clone());
            }
            full.extend(path.iter().cloned());
            full.push(key.clone());
            (full, Entry::Item(key.clone()))
        }
    };
    if let SelectionTarget::Item { key, group, path } = target {
        let is_root_item = path.is_empty() && (group.is_empty() || root_item_group == Some(group.as_str()) && is_lifted_root_item(state, panel, group, key));
        if is_root_item {
            return Some(FolderNodePath { parent: Vec::new(), full: vec![key.clone()], entry: Entry::RootItem { group: group.clone(), key: key.clone() } });
        }
    }
    let parent = full[..full.len().saturating_sub(1)].to_vec();
    Some(FolderNodePath { full, parent, entry })
}

pub(crate) fn is_lifted_root_item(state: &PresetUi, panel: &str, group: &str, key: &str) -> bool {
    state
        .layout
        .hierarchy_order
        .get(panel)
        .and_then(|orders| orders.get(""))
        .is_some_and(|entries| entries.contains(&HierarchyOrderEntry::RootItem { group: group.to_owned(), key: key.to_owned() }))
}

pub(crate) fn folder_creation_plan(state: &PresetUi, panel: &str, selection: &BrowserSelection, root_item_group: Option<&str>) -> Option<FolderCreationPlan> {
    use SelectionTarget;

    let mut nodes = selection
        .targets
        .iter()
        .filter_map(|target| folder_node_path(state, panel, target, root_item_group).map(|path| (target.clone(), path)))
        .collect::<Vec<_>>();
    if nodes.is_empty() {
        return None;
    }
    if nodes.len() == 1 {
        let (_target, node) = nodes.remove(0);
        return Some(FolderCreationPlan { parent: node.parent.clone(), before: Some(node.entry.clone()), after: true, selected: Vec::new() });
    }
    let mut common = nodes[0].1.parent.clone();
    for (_, node) in nodes.iter().skip(1) {
        let shared = common.iter().zip(&node.parent).take_while(|(a, b)| a == b).count();
        common.truncate(shared);
    }
    // The shallowest named common ancestor is the first shared container below the browser root.
    // This intentionally lifts a deeper first selection out of every intervening parent.
    let parent = common.first().cloned().into_iter().collect::<Vec<_>>();
    let first = &nodes[0].1;
    let branch = first.full.get(parent.len()).cloned();
    let before = branch.map(|branch| {
        if !matches!(nodes[0].0, SelectionTarget::Item { .. }) || first.full.len() > parent.len() + 1 {
            HierarchyOrderEntry::Group(branch)
        } else {
            first.entry.clone()
        }
    });

    // A selected ancestor already carries its descendants into the new folder. Avoid trying to
    // move a descendant again after its selected parent has been reparented.
    let selected_paths = nodes.iter().map(|(_, node)| node.full.clone()).collect::<Vec<_>>();
    nodes.retain(|(_, node)| !selected_paths.iter().any(|other| other.len() < node.full.len() && node.full.starts_with(other)));
    Some(FolderCreationPlan { parent, before, after: false, selected: nodes })
}

pub(crate) fn insert_generic_root_item(state: &mut PresetUi, panel: &str, group_names: &[String], owner: &str, key: &str, after: Option<&str>) {
    use HierarchyOrderEntry as Entry;

    let mut root = state.layout.hierarchy_order.get(panel).and_then(|orders| orders.get("")).cloned().unwrap_or_default();
    let mut represented_groups: std::collections::BTreeSet<String> = root
        .iter()
        .filter_map(|entry| match entry {
            Entry::Group(name) => Some(name.clone()),
            _ => None,
        })
        .collect();
    for (group_index, depth) in state.layout.nested_display_order(panel, group_names) {
        let Some(group_name) = group_names.get(group_index) else { continue };
        if depth == 0 && represented_groups.insert(group_name.clone()) {
            root.push(Entry::Group(group_name.clone()));
        }
    }
    let entry = Entry::RootItem { group: owner.to_owned(), key: key.to_owned() };
    root.retain(|existing| existing != &entry);
    let at = after
        .and_then(|anchor| root.iter().position(|existing| existing == &Entry::RootItem { group: owner.to_owned(), key: anchor.to_owned() }))
        .map(|index| index + 1)
        .unwrap_or(root.len());
    root.insert(at, entry);
    state.layout.set_hierarchy_order(panel, "", root);
}

pub(crate) fn insert_generic_group_item(
    app: &PhotocraftApp,
    state: &mut PresetUi,
    panel: &str,
    action_adapter: &GenericBrowserAdapter,
    group: &str,
    key: &str,
    after: Option<&str>,
) {
    use HierarchyOrderEntry as Entry;

    // Resolve the complete live sibling sequence first. A partial or absent saved order must not
    // make the new card jump ahead of existing cards when the browser next projects the hierarchy.
    let mut entries = sibling_entries(app, state, panel, action_adapter, group);
    let entry = Entry::Item(key.to_owned());
    entries.retain(|existing| existing != &entry);
    let at = after
        .and_then(|anchor| entries.iter().position(|existing| existing == &Entry::Item(anchor.to_owned())))
        .map(|index| index + 1)
        .unwrap_or(entries.len());
    entries.insert(at, entry);
    state.layout.set_hierarchy_order(panel, group, entries);
}

pub(crate) fn sibling_entries(
    app: &PhotocraftApp,
    state: &PresetUi,
    panel: &str,
    action_adapter: &GenericBrowserAdapter,
    parent: &str,
) -> Vec<HierarchyOrderEntry> {
    let names = action_adapter.group_names(app);
    let parents = state.layout.group_parents(panel);
    let child_groups = names.iter().filter(|name| parents.get(*name).map(String::as_str).unwrap_or("") == parent).cloned().collect::<Vec<_>>();
    let item_keys = if parent.is_empty() { Vec::new() } else { action_adapter.group_item_keys(app, parent) };
    let mut entries = state.layout.ordered_hierarchy_entries(panel, parent, &item_keys, &child_groups);
    if parent.is_empty() && action_adapter.has_hidden_root_group() {
        for key in action_adapter.root_item_keys(app) {
            let entry = HierarchyOrderEntry::RootItem { group: "__photocraft_root_items__".into(), key };
            if !entries.contains(&entry) {
                entries.push(entry);
            }
        }
    }
    entries
}

/// Expand the complete hierarchy path containing a newly-created card. Group openness is an
/// explicit persisted set; folder openness is the absence of a collapsed-folder key. Only the
/// destination and its ancestors change, leaving every unrelated disclosure untouched.
pub(crate) fn expand_creation_destination(state: &mut PresetUi, panel: &str, adapter: GenericBrowserAdapter, group: &str, folder: &[String]) {
    if adapter.has_hidden_root_group() && group == "__photocraft_root_items__" {
        return;
    }
    let parents = state.layout.group_parents(panel);
    let mut ancestors = Vec::new();
    let mut current = group.to_owned();
    let mut seen = std::collections::BTreeSet::new();
    while seen.insert(current.clone()) {
        ancestors.push(current.clone());
        let Some(parent) = parents.get(&current) else { break };
        current = parent.clone();
    }
    for ancestor in ancestors.iter().rev() {
        let key = format!("{panel}/{}", crate::pickers::state::escape_hierarchy_key_part(ancestor));
        state.layout.expanded_groups.insert(key);
    }

    let group_key = crate::pickers::state::escape_hierarchy_key_part(group);
    for depth in 1..=folder.len() {
        let path = folder[..depth].iter().map(|part| crate::pickers::state::escape_hierarchy_key_part(part)).collect::<Vec<_>>().join("/");
        state.layout.toggled.remove(&format!("{panel}/{group_key}/{path}"));
    }
}
