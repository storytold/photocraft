//! Canonical browser-selection projection shared by every menu and batch operation.
//!
//! `PresetUi::browser_selection` remains the sole source of truth: it contains the selected opaque
//! picker IDs used by the renderer. This module resolves those IDs against the current hierarchy
//! into domain-facing targets. The result is a disposable view, never an independently maintained
//! selection state.

use std::collections::BTreeSet;

use super::asset_browser::{GroupView, ItemView};
use super::identity::PickerNodeIdentity;
use super::path_identity_model::{PickerBrowserHierarchy, PickerId};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BrowserSelection {
    /// Explicitly selected card occurrences, in browser order.
    pub(crate) selected_items: Vec<(String, ItemView)>,
    /// Explicitly selected top-level groups, in browser order.
    pub(crate) groups: Vec<String>,
    /// All cards selected directly or covered by an explicitly selected container.
    pub(crate) cards: Vec<(String, String)>,
    /// Full occurrence coordinates used when a partial operation retains folder selections.
    pub(crate) card_paths: Vec<(String, String, Vec<String>)>,
    /// Explicitly selected cards, retained as lightweight keys for older adapter consumers.
    pub(crate) selected_cards: Vec<(String, String)>,
    /// Exactly the nodes explicitly selected by the user, in browser order.
    pub(crate) targets: Vec<SelectionTarget>,
    /// Opaque IDs paired with their domain targets, retained so partial operations can reconcile
    /// the canonical selection without guessing or reallocating picker identities.
    pub(crate) target_ids: Vec<(PickerId, SelectionTarget)>,
    pub(crate) contains_selected_card: bool,
    pub(crate) contains_card: bool,
    pub(crate) contains_group: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SelectionTarget {
    Group(String),
    Folder { group: String, path: Vec<String> },
    Item { group: String, path: Vec<String>, key: String },
}

/// Resolve canonical selected IDs into one ordered snapshot for all browser consumers.
pub(crate) fn resolve(
    selected: &BTreeSet<PickerId>,
    hierarchy: &PickerBrowserHierarchy,
    identities: &std::collections::BTreeMap<PickerId, PickerNodeIdentity>,
    groups: &[GroupView],
) -> BrowserSelection {
    let mut result = BrowserSelection::default();
    let mut selected_item_ids = BTreeSet::new();
    result.target_ids = resolve_target_ids(selected, hierarchy, identities);
    result.targets = result.target_ids.iter().map(|(_, target)| target.clone()).collect();
    for target in &result.targets {
        match target {
            SelectionTarget::Group(group) => result.groups.push(group.clone()),
            SelectionTarget::Folder { .. } => {}
            SelectionTarget::Item { group, path, key } => {
                if let Some(item) =
                    groups.iter().find(|view| &view.name == group).and_then(|view| view.items.iter().find(|item| item.key == *key && item.group_path == *path))
                {
                    result.selected_items.push((group.clone(), item.clone()));
                    selected_item_ids.insert((group.clone(), key.clone(), path.clone()));
                }
            }
        }
    }
    result.selected_cards = result.selected_items.iter().map(|(group, item)| (group.clone(), item.key.clone())).collect();
    result.contains_selected_card = !result.selected_items.is_empty();
    result.contains_group = result.targets.iter().any(|target| matches!(target, SelectionTarget::Group(_) | SelectionTarget::Folder { .. }));
    result.cards = groups
        .iter()
        .flat_map(|group| {
            group.items.iter().filter_map(|item| {
                let explicitly_selected = selected_item_ids.contains(&(group.name.clone(), item.key.clone(), item.group_path.clone()));
                let covered_by_group = result.targets.iter().any(|target| match target {
                    SelectionTarget::Group(owner) => owner == &group.name,
                    SelectionTarget::Folder { group: owner, path } => owner == &group.name && item.group_path.starts_with(path),
                    SelectionTarget::Item { .. } => false,
                });
                (explicitly_selected || covered_by_group).then(|| (group.name.clone(), item.key.clone()))
            })
        })
        .collect();
    result.card_paths = groups
        .iter()
        .flat_map(|group| {
            group
                .items
                .iter()
                .filter(|item| result.cards.contains(&(group.name.clone(), item.key.clone())))
                .map(|item| (group.name.clone(), item.key.clone(), item.group_path.clone()))
        })
        .collect();
    result.contains_card = !result.cards.is_empty();

    result
}

impl BrowserSelection {
    /// Keep the canonical selection projection in sync with a subset of targets that remain live.
    pub(crate) fn retain_targets(&mut self, remaining: &[SelectionTarget]) {
        self.targets.retain(|target| remaining.contains(target));
        self.target_ids.retain(|(_, target)| remaining.contains(target));
        self.groups.retain(|group| remaining.contains(&SelectionTarget::Group(group.clone())));
        self.selected_items
            .retain(|(group, item)| remaining.contains(&SelectionTarget::Item { group: group.clone(), path: item.group_path.clone(), key: item.key.clone() }));
        self.selected_cards = self.selected_items.iter().map(|(group, item)| (group.clone(), item.key.clone())).collect();
        self.card_paths.retain(|(group, key, path)| {
            self.targets.iter().any(|target| match target {
                SelectionTarget::Group(owner) => owner == group,
                SelectionTarget::Folder { group: owner, path: folder } => owner == group && path.starts_with(folder),
                SelectionTarget::Item { group: owner, path: item_path, key: item_key } => owner == group && path == item_path && key == item_key,
            })
        });
        self.cards = self.card_paths.iter().map(|(group, key, _)| (group.clone(), key.clone())).collect();
        self.contains_selected_card = !self.selected_items.is_empty();
        self.contains_card = !self.cards.is_empty();
        self.contains_group = self.targets.iter().any(|target| matches!(target, SelectionTarget::Group(_) | SelectionTarget::Folder { .. }));
    }
}

/// Resolve every explicitly selected browser node without interpreting its operation semantics.
#[cfg(all(test, feature = "picker-tests"))]
pub(crate) fn resolve_targets(
    selected: &BTreeSet<PickerId>,
    hierarchy: &PickerBrowserHierarchy,
    identities: &std::collections::BTreeMap<PickerId, PickerNodeIdentity>,
) -> Vec<SelectionTarget> {
    resolve_target_ids(selected, hierarchy, identities).into_iter().map(|(_, target)| target).collect()
}

pub(crate) fn resolve_target_ids(
    selected: &BTreeSet<PickerId>,
    hierarchy: &PickerBrowserHierarchy,
    identities: &std::collections::BTreeMap<PickerId, PickerNodeIdentity>,
) -> Vec<(PickerId, SelectionTarget)> {
    fn visit(node: &super::path_identity_model::HierarchyNode, ids: &mut Vec<PickerId>) {
        ids.push(node.id().clone());
        for child in node.children() {
            visit(child, ids);
        }
    }
    let mut order = Vec::new();
    for root in hierarchy.roots() {
        visit(root, &mut order);
    }
    let mut targets = Vec::new();
    for id in order.iter().filter(|id| selected.contains(*id)) {
        let target = match identities.get(id) {
            Some(PickerNodeIdentity::Group(group)) => Some(SelectionTarget::Group(group.clone())),
            Some(PickerNodeIdentity::Folder { group, path }) => Some(SelectionTarget::Folder { group: group.clone(), path: path.clone() }),
            Some(PickerNodeIdentity::Item { group, key }) => Some(SelectionTarget::Item { group: group.clone(), path: Vec::new(), key: key.clone() }),
            Some(PickerNodeIdentity::FolderItem { group, path, key }) => {
                Some(SelectionTarget::Item { group: group.clone(), path: path.clone(), key: key.clone() })
            }
            None => None,
        };
        if let Some(target) = target {
            targets.push((id.clone(), target));
        }
    }
    targets
}
