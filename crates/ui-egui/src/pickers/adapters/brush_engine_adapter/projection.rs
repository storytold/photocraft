//! Brush browser projection and persisted-layout reconciliation.
//!
//! The engine intentionally keeps its flat, name-addressed brush preset model. This adapter
//! projects that model into shared-browser groups and reconciles empty containers/order in
//! `PresetUi.layout`; engine commands remain in the parent adapter module.

use std::collections::BTreeMap;

use photocraft_engine::paint::BrushPreset;

use crate::pickers::browser::asset_browser::{GroupView, ItemView};
use crate::pickers::browser::identity::{PickerIdentityKey, PickerNodeIdentity, PickerProjectionKeys, ProjectionNodeRef};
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
pub(in crate::pickers::adapters) struct BrushGroupView<'a> {
    pub(in crate::pickers::adapters) view: GroupView,
    pub(in crate::pickers::adapters) presets: Vec<&'a BrushPreset>,
}

pub(crate) struct BrushBrowserProjection<'a> {
    pub(in crate::pickers::adapters) group_views: Vec<BrushGroupView<'a>>,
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

pub(super) fn folder_key(group: &str, path: &[String]) -> String {
    format!("brush-folder:{}:{}", hex(group), path.iter().map(|part| hex(part)).collect::<Vec<_>>().join("."))
}

pub(super) fn key_label(key: &str) -> String {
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

pub(super) fn saved_child_key(state: &PresetUi, panel: &str, parent: &str, label: &str) -> Option<String> {
    state.layout.hierarchy_order.get(panel)?.get(parent)?.iter().find_map(|entry| match entry {
        HierarchyOrderEntry::Group(key) if key_label(key) == label => Some(key.clone()),
        _ => None,
    })
}

fn add_container(containers: &mut BTreeMap<String, BrushContainer>, container: BrushContainer) {
    containers.entry(container.key.clone()).or_insert(container);
}

pub(super) fn container_for_preset<'a>(containers: &'a BTreeMap<String, BrushContainer>, preset: &BrushPreset) -> Option<&'a BrushContainer> {
    if preset.group.is_empty() && preset.folder.is_empty() {
        return containers.get(ROOT_ITEMS_GROUP);
    }
    containers.values().find(|container| container.engine_group == preset.group && container.folder == preset.folder)
}

struct BrushLayoutSource<'a> {
    containers: BTreeMap<String, BrushContainer>,
    engine_groups: Vec<String>,
    root_presets: Vec<&'a BrushPreset>,
    folder_paths: Vec<(String, Vec<String>)>,
    root_group_keys: BTreeMap<String, String>,
}

/// Build the browser's structural source from engine presets and the saved layout. This reads
/// layout state only; it does not repair or persist anything.
fn brush_layout_source<'a>(presets: &'a [BrushPreset], state: &PresetUi, panel: &str) -> BrushLayoutSource<'a> {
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
        add_container(
            &mut containers,
            BrushContainer { key, engine_group: group.clone(), folder: path.clone(), label: leaf, root_group: false, root_items: false },
        );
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

    // Keep layout-only containers from saved group entries even when the engine has no presets
    // beneath them. This is what preserves empty groups/folders across projection.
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

    BrushLayoutSource { containers, engine_groups, root_presets, folder_paths, root_group_keys }
}

/// Reconcile live engine containers with the persisted browser hierarchy. This is the only
/// projection-stage operation allowed to mutate `PresetUi.layout`.
pub(crate) fn reconcile_brush_layout(presets: &[BrushPreset], state: &mut PresetUi, panel: &str) {
    let source = brush_layout_source(presets, state, panel);
    let containers = &source.containers;

    // Infer missing parent links for folders created from engine presets before using the shared
    // layout's parent map. Otherwise a first-run folder would be appended to the root sequence.
    // Preserve first-seen engine order for new folder siblings. `containers` is a BTreeMap,
    // whose key order is unrelated to the flat preset order and can reorder folders by ID.
    for (group, path) in &source.folder_paths {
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
            source.root_group_keys.get(&container.engine_group).cloned().unwrap_or_else(|| root_group_key(&container.engine_group))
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

    // Ensure every live root group and root card is represented in the persisted mixed sequence.
    let mut root_order = state.layout.hierarchy_order.get(panel).and_then(|orders| orders.get("")).cloned().unwrap_or_default();
    if !source.engine_groups.iter().any(|group| group == UNGROUPED) && !source.root_presets.is_empty() {
        root_order.retain(|entry| !matches!(entry, HierarchyOrderEntry::Group(key) if key_label(key) == UNGROUPED));
    }
    let parents = state.layout.group_parents(panel);
    if root_order.is_empty() {
        for preset in presets {
            if preset.group.is_empty() && preset.folder.is_empty() {
                root_order.push(HierarchyOrderEntry::RootItem { group: ROOT_ITEMS_GROUP.into(), key: preset.name.clone() });
            } else if preset.folder.is_empty() {
                let key = source.root_group_keys.get(&preset.group).cloned().unwrap_or_else(|| root_group_key(&preset.group));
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
    for preset in &source.root_presets {
        let entry = HierarchyOrderEntry::RootItem { group: ROOT_ITEMS_GROUP.into(), key: preset.name.clone() };
        if !root_order.iter().any(|existing| matches!(existing, HierarchyOrderEntry::RootItem { key, .. } if key == &preset.name)) {
            root_order.push(entry);
        }
    }
    // A card moved back to the root is normalized to the reserved root-item owner, regardless of
    // the owner key captured by the previous in-memory hierarchy commit.
    for entry in &mut root_order {
        if let HierarchyOrderEntry::RootItem { group, key } = entry
            && source.root_presets.iter().any(|preset| preset.name == *key)
        {
            *group = ROOT_ITEMS_GROUP.into();
        }
    }
    state.layout.set_hierarchy_order(panel, "", root_order);

    // Seed first-time child sequences from engine order. Once written, the saved mixed item/group
    // order is authoritative and projection never repairs it as a side effect.
    let parents = state.layout.group_parents(panel);
    let mut children_by_parent = BTreeMap::<String, Vec<String>>::new();
    for container in containers.values().filter(|container| !container.root_items) {
        let parent = parents.get(&container.key).cloned().unwrap_or_default();
        children_by_parent.entry(parent).or_default().push(container.key.clone());
    }
    for container in containers.values() {
        if container.root_items || state.layout.hierarchy_order.get(panel).is_some_and(|orders| orders.contains_key(&container.key)) {
            continue;
        }
        let child_groups = children_by_parent.get(&container.key).cloned().unwrap_or_default();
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

/// Purely project an already-reconciled brush layout into the shared browser model.
pub(crate) fn project_brush_browser<'a>(presets: &'a [BrushPreset], state: &PresetUi, panel: &str) -> BrushBrowserProjection<'a> {
    let source = brush_layout_source(presets, state, panel);
    let containers = source.containers;
    let mut group_views = Vec::<BrushGroupView<'_>>::new();
    for container in containers.values() {
        let group_presets: Vec<&BrushPreset> = if container.root_items {
            source.root_presets.clone()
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

    // Child sequences have already been seeded by `reconcile_brush_layout`; this phase only reads
    // their parent relationships to build the ordered browser projection.
    let parents = state.layout.group_parents(panel);
    let mut children_by_parent = BTreeMap::<String, Vec<String>>::new();
    for container in containers.values().filter(|container| !container.root_items) {
        let parent = parents.get(&container.key).cloned().unwrap_or_default();
        children_by_parent.entry(parent).or_default().push(container.key.clone());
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
