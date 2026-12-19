//! Persistent, data-only browser state for asset pickers.
//!
//! The ordered mixed-child sequences are the sole structural source of truth: a group's parent
//! is the key of the sequence containing its `Group` entry. This module contains no asset records,
//! preview state, egui types, or rendering data.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::SerializeStruct};
use serde_json::Value;

use super::path_identity_model::MAX_GROUP_DEPTH;

/// Escape one path component in persisted picker expansion keys. `%` is escaped first so the
/// encoding is reversible; `/` can then safely remain the component separator.
pub(crate) fn escape_hierarchy_key_part(part: &str) -> String {
    part.replace('%', "%25").replace('/', "%2F")
}

/// A direct child in one ordered picker-layout sequence. Groups and cards are peers at every
/// parent; the variant identifies which stable key the entry refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HierarchyOrderEntry {
    Item(String),
    /// An item lifted out of its owning group into the root sibling sequence.
    RootItem {
        group: String,
        key: String,
    },
    Group(String),
}

/// Stable on-disk representation. RootItem remains encoded as the historical Item token. New
/// literal root Item keys in either reserved token namespace are escaped so their identity is
/// unambiguous without changing the established wire variants.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "key", rename_all = "camelCase")]
enum HierarchyOrderEntryWire {
    Item(String),
    Group(String),
}

const ROOT_ITEM_TOKEN_PREFIX: &str = "__picker-root-item:v1:";
// Both prefixes are reserved only for root-sequence wire tokens; nested item keys are opaque.
const ROOT_ITEM_LITERAL_TOKEN_PREFIX: &str = "__picker-root-item:literal:v1:";

fn encode_root_item_token(group: &str, key: &str) -> String {
    format!("{ROOT_ITEM_TOKEN_PREFIX}{}:{group}{}:{key}", group.len(), key.len())
}

/// Decode the original length-delimited v1 token and its later variant with an extra separator
/// before the key length. This is called only for root entries; nested Item strings stay opaque.
fn decode_root_item_token(token: &str) -> Option<(&str, &str)> {
    let payload = token.strip_prefix(ROOT_ITEM_TOKEN_PREFIX)?;
    let (group_len, rest) = payload.split_once(':')?;
    let group_len = group_len.parse::<usize>().ok()?;
    let group = rest.get(..group_len)?;
    let after_group = rest.get(group_len..)?;
    let key_length_field = after_group.strip_prefix(':').unwrap_or(after_group);
    let (key_len, key) = key_length_field.split_once(':')?;
    let key_len = key_len.parse::<usize>().ok()?;
    (key.len() == key_len).then_some((group, key))
}

fn encode_root_item_literal_token(key: &str) -> String {
    format!("{ROOT_ITEM_LITERAL_TOKEN_PREFIX}{}:{key}", key.len())
}

fn decode_root_item_literal_token(token: &str) -> Option<&str> {
    let payload = token.strip_prefix(ROOT_ITEM_LITERAL_TOKEN_PREFIX)?;
    let (key_len, key) = payload.split_once(':')?;
    let key_len = key_len.parse::<usize>().ok()?;
    (key.len() == key_len).then_some(key)
}

impl HierarchyOrderEntryWire {
    fn into_entry(self, parent_is_root: bool) -> HierarchyOrderEntry {
        match self {
            Self::Item(token) if parent_is_root => decode_root_item_literal_token(&token)
                .map(|key| HierarchyOrderEntry::Item(key.to_owned()))
                .or_else(|| decode_root_item_token(&token).map(|(group, key)| HierarchyOrderEntry::RootItem { group: group.to_owned(), key: key.to_owned() }))
                .unwrap_or(HierarchyOrderEntry::Item(token)),
            Self::Item(key) => HierarchyOrderEntry::Item(key),
            Self::Group(group) => HierarchyOrderEntry::Group(group),
        }
    }

    fn from_entry(entry: &HierarchyOrderEntry, parent_is_root: bool) -> Self {
        match entry {
            HierarchyOrderEntry::Item(key) if parent_is_root && (decode_root_item_token(key).is_some() || decode_root_item_literal_token(key).is_some()) => {
                Self::Item(encode_root_item_literal_token(key))
            }
            HierarchyOrderEntry::Item(key) => Self::Item(key.clone()),
            HierarchyOrderEntry::RootItem { group, key } => Self::Item(encode_root_item_token(group, key)),
            HierarchyOrderEntry::Group(group) => Self::Group(group.clone()),
        }
    }
}

/// The complete persisted layout slice of `PresetUi`.
///
/// `hierarchy_order` owns both sibling order and parentage. `expanded_groups` stores absolute
/// group-open state; absence means collapsed. `toggled` remains the persisted collapsed-folder set
/// and the legacy group-toggle field used only during migration. Parent maps and split ordering
/// fields exist only in the serde compatibility wire format and are normalized on read. These
/// flattened wire names are a preferences compatibility contract: rename or reshape them only
/// together with an explicit migration.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PickerBrowserData {
    pub expanded_groups: BTreeSet<String>,
    pub group_expansion_version: u8,
    pub toggled: BTreeSet<String>,
    pub(crate) hierarchy_order: BTreeMap<String, BTreeMap<String, Vec<HierarchyOrderEntry>>>,
}

impl PickerBrowserData {
    /// Return the containing group for a group entry. Root groups have no parent.
    #[cfg(all(test, feature = "picker-tests"))]
    pub(crate) fn parent_of(&self, panel: &str, group: &str) -> Option<&str> {
        self.hierarchy_order.get(panel)?.iter().find_map(|(parent, entries)| {
            (!parent.is_empty() && entries.iter().any(|entry| matches!(entry, HierarchyOrderEntry::Group(name) if name == group))).then_some(parent.as_str())
        })
    }

    /// Materialize the derived parent index once for algorithms that visit many groups.
    pub(crate) fn group_parents(&self, panel: &str) -> BTreeMap<String, String> {
        let mut parents = BTreeMap::new();
        if let Some(sequences) = self.hierarchy_order.get(panel) {
            for (parent, entries) in sequences {
                if parent.is_empty() {
                    continue;
                }
                for entry in entries {
                    if let HierarchyOrderEntry::Group(group) = entry {
                        parents.entry(group.clone()).or_insert_with(|| parent.clone());
                    }
                }
            }
        }
        parents
    }

    /// Build the legacy `groupParent` view from canonical membership for serialization and
    /// compatibility callers. It is never retained as mutable state.
    fn parent_projection(&self) -> BTreeMap<String, BTreeMap<String, String>> {
        let mut projection = BTreeMap::new();
        for (panel, parents) in &self.hierarchy_order {
            for (parent, entries) in parents {
                if parent.is_empty() {
                    continue;
                }
                for entry in entries {
                    if let HierarchyOrderEntry::Group(group) = entry {
                        projection.entry(panel.clone()).or_insert_with(BTreeMap::new).entry(group.clone()).or_insert_with(|| parent.clone());
                    }
                }
            }
        }
        projection
    }

    fn has_group_membership(&self, panel: &str, group: &str) -> bool {
        self.hierarchy_order.get(panel).is_some_and(|parents| {
            parents.values().any(|entries| entries.iter().any(|entry| matches!(entry, HierarchyOrderEntry::Group(name) if name == group)))
        })
    }

    fn insert_legacy_group(&mut self, panel: &str, parent: &str, group: &str, before_item: Option<&str>) {
        if self.has_group_membership(panel, group) {
            return;
        }
        let entries = self.hierarchy_order.entry(panel.to_string()).or_default().entry(parent.to_string()).or_default();
        let at = before_item
            .and_then(|key| entries.iter().position(|entry| matches!(entry, HierarchyOrderEntry::Item(item) if item == key)))
            .unwrap_or(entries.len());
        entries.insert(at, HierarchyOrderEntry::Group(group.to_string()));
    }

    fn normalize_group_membership(&mut self) {
        for orders in self.hierarchy_order.values_mut() {
            let mut seen = BTreeSet::new();
            let mut seen_root_items = BTreeSet::new();
            for (parent, entries) in orders.iter_mut() {
                entries.retain(|entry| match entry {
                    HierarchyOrderEntry::Group(group) => seen.insert(group.clone()),
                    HierarchyOrderEntry::Item(_) => true,
                    HierarchyOrderEntry::RootItem { group, key } => parent.is_empty() && seen_root_items.insert((group.clone(), key.clone())),
                });
            }
            orders.retain(|_, entries| !entries.is_empty());
        }
        self.hierarchy_order.retain(|_, orders| !orders.is_empty());
    }

    /// Display order of the root groups for `panel`, as library indices. Legacy `groupOrder` is
    /// normalized into the canonical root sequence during deserialization.
    pub(crate) fn display_order(&self, panel: &str, names: &[String]) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::with_capacity(names.len());
        // Build this once: saved order and library names can both contain thousands of entries.
        // Repeated `position`/`contains` scans made this path quadratic.
        let mut indices: BTreeMap<&str, usize> = BTreeMap::new();
        for (i, name) in names.iter().enumerate() {
            indices.entry(name.as_str()).or_insert(i);
        }
        let mut included = vec![false; names.len()];
        // Root groups use the same canonical hierarchy sequence as nested group/card siblings.
        for entry in self.hierarchy_order.get(panel).and_then(|parents| parents.get("")).into_iter().flatten() {
            let HierarchyOrderEntry::Group(name) = entry else { continue };
            if let Some(&i) = indices.get(name.as_str())
                && !included[i]
            {
                included[i] = true;
                out.push(i);
            }
        }
        for (i, is_included) in included.iter().enumerate() {
            if !is_included {
                out.push(i);
            }
        }
        out
    }

    /// Resolve one parent's canonical sibling sequence against the current model, discarding
    /// stale/duplicate keys and appending newly-created entries.
    pub(crate) fn ordered_hierarchy_entries(&self, panel: &str, parent: &str, item_keys: &[String], child_groups: &[String]) -> Vec<HierarchyOrderEntry> {
        let mut fallback = Vec::with_capacity(item_keys.len() + child_groups.len());
        fallback.extend(item_keys.iter().cloned().map(HierarchyOrderEntry::Item));
        fallback.extend(child_groups.iter().cloned().map(HierarchyOrderEntry::Group));
        let Some(saved) = self.hierarchy_order.get(panel).and_then(|parents| parents.get(parent)) else { return fallback };
        let valid_items: BTreeSet<String> = item_keys.iter().cloned().collect();
        let valid_groups: BTreeSet<String> = child_groups.iter().cloned().collect();
        let mut seen_items = BTreeSet::new();
        let mut seen_root_items = BTreeSet::new();
        let mut seen_groups = BTreeSet::new();
        let mut out = Vec::with_capacity(fallback.len());
        for entry in saved {
            let valid = match entry {
                HierarchyOrderEntry::Item(key) => valid_items.contains(key) && seen_items.insert(key.clone()),
                HierarchyOrderEntry::RootItem { group, key } if parent.is_empty() => seen_root_items.insert((group.clone(), key.clone())),
                HierarchyOrderEntry::RootItem { .. } => false,
                HierarchyOrderEntry::Group(key) => valid_groups.contains(key) && seen_groups.insert(key.clone()),
            };
            if valid {
                out.push(entry.clone());
            }
        }
        for entry in fallback {
            let missing = match &entry {
                HierarchyOrderEntry::Item(key) => seen_items.insert(key.clone()),
                HierarchyOrderEntry::RootItem { .. } => false,
                HierarchyOrderEntry::Group(key) => seen_groups.insert(key.clone()),
            };
            if missing {
                out.push(entry);
            }
        }
        out
    }

    /// Return a group's descendants followed by the group itself, so domain deletion can remove
    /// child groups before their parent. Parentage is derived from the canonical sibling sequences.
    pub(crate) fn group_deletion_order(&self, panel: &str, root: &str) -> Vec<String> {
        fn visit(group: &str, parents: &BTreeMap<String, String>, seen: &mut BTreeSet<String>, out: &mut Vec<String>) {
            if !seen.insert(group.to_owned()) {
                return;
            }
            let children: Vec<String> = parents.iter().filter(|(_, parent)| *parent == group).map(|(child, _)| child.clone()).collect();
            for child in children {
                visit(&child, parents, seen, out);
            }
            out.push(group.to_owned());
        }

        let mut order = Vec::new();
        visit(root, &self.group_parents(panel), &mut BTreeSet::new(), &mut order);
        order
    }

    /// Depth-first display order. Sibling order follows the saved panel order; malformed cycles
    /// and stale parent references safely fall back to root-level entries.
    pub(crate) fn nested_display_order(&self, panel: &str, names: &[String]) -> Vec<(usize, usize)> {
        let ordered = self.display_order(panel, names);
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        let valid_names: BTreeSet<&str> = names.iter().map(String::as_str).collect();
        let parents = self.group_parents(panel);
        // Bucket children by parent in display order. The old recursive implementation scanned
        // the complete ordered list for every visited group, quadratic for a deep/large hierarchy.
        let mut children: BTreeMap<Option<&str>, Vec<usize>> = BTreeMap::new();
        for &i in &ordered {
            let Some(name) = names.get(i) else { continue };
            let parent = parents.get(name).map(String::as_str).filter(|p| valid_names.contains(p));
            children.entry(parent).or_default().push(i);
        }
        // The unified sibling sequence is authoritative at every depth; library order is only a
        // fallback for groups without saved membership/order.
        if let Some(panel_orders) = self.hierarchy_order.get(panel) {
            for (parent, siblings) in &mut children {
                let Some(entries) = panel_orders.get(parent.unwrap_or("")) else { continue };
                let mut positions = BTreeMap::new();
                for (position, entry) in entries.iter().enumerate() {
                    if let HierarchyOrderEntry::Group(name) = entry {
                        positions.entry(name.as_str()).or_insert(position);
                    }
                }
                siblings.sort_by_key(|index| names.get(*index).and_then(|name| positions.get(name.as_str()).copied()).unwrap_or(usize::MAX));
            }
        }
        fn visit(
            parent: Option<&str>,
            depth: usize,
            names: &[String],
            children: &BTreeMap<Option<&str>, Vec<usize>>,
            seen: &mut BTreeSet<String>,
            out: &mut Vec<(usize, usize)>,
        ) {
            let Some(siblings) = children.get(&parent) else { return };
            for &i in siblings {
                let Some(name) = names.get(i) else { continue };
                if !seen.insert(name.clone()) {
                    continue;
                }
                out.push((i, depth));
                if depth < MAX_GROUP_DEPTH {
                    visit(Some(name), depth + 1, names, children, seen, out);
                }
            }
        }
        visit(None, 0, names, &children, &mut seen, &mut out);
        // Any malformed cycle is detached for display rather than disappearing.
        for &i in &ordered {
            if let Some(name) = names.get(i)
                && !seen.contains(name)
            {
                out.push((i, 0));
            }
        }
        out
    }

    /// Flatten nested group membership for legacy group-only panels while retaining card entries
    /// in their original parent sequences. Descendants are appended to the root in depth-first
    /// sibling order, matching the visible hierarchy order before flattening.
    #[cfg(all(test, feature = "picker-tests"))]
    pub(crate) fn flatten_group_nesting(&mut self, panel: &str) {
        fn collect_descendants(layout: &PickerBrowserData, panel: &str, parent: &str, seen: &mut BTreeSet<String>, out: &mut Vec<HierarchyOrderEntry>) {
            let mut pending: Vec<String> = layout
                .hierarchy_order
                .get(panel)
                .and_then(|orders| orders.get(parent))
                .into_iter()
                .flatten()
                .rev()
                .filter_map(|entry| if let HierarchyOrderEntry::Group(group) = entry { Some(group.clone()) } else { None })
                .collect();
            while let Some(group) = pending.pop() {
                if !seen.insert(group.clone()) {
                    continue;
                }
                out.push(HierarchyOrderEntry::Group(group.clone()));
                if let Some(children) = layout.hierarchy_order.get(panel).and_then(|orders| orders.get(&group)) {
                    pending.extend(children.iter().rev().filter_map(
                        |entry| {
                            if let HierarchyOrderEntry::Group(child) = entry { Some(child.clone()) } else { None }
                        },
                    ));
                }
            }
        }

        let root_groups: Vec<String> = self
            .hierarchy_order
            .get(panel)
            .and_then(|orders| orders.get(""))
            .into_iter()
            .flatten()
            .filter_map(|entry| if let HierarchyOrderEntry::Group(group) = entry { Some(group.clone()) } else { None })
            .collect();
        let mut seen: BTreeSet<String> = root_groups.iter().cloned().collect();
        let child_groups: BTreeSet<String> = self
            .hierarchy_order
            .get(panel)
            .into_iter()
            .flat_map(|orders| orders.values())
            .flatten()
            .filter_map(|entry| if let HierarchyOrderEntry::Group(group) = entry { Some(group.clone()) } else { None })
            .collect();
        let mut root_groups = root_groups;
        let mut root_extras = Vec::new();
        if let Some(orders) = self.hierarchy_order.get(panel) {
            for parent in orders.keys().filter(|parent| !parent.is_empty() && !child_groups.contains(*parent)) {
                if seen.insert(parent.clone()) {
                    root_groups.push(parent.clone());
                    root_extras.push(HierarchyOrderEntry::Group(parent.clone()));
                }
            }
        }
        let mut flattened = Vec::new();
        for group in &root_groups {
            collect_descendants(self, panel, group, &mut seen, &mut flattened);
        }
        // Corrupt/orphaned cycles are still made visible at root, in deterministic key order.
        if let Some(orders) = self.hierarchy_order.get(panel) {
            for (parent, entries) in orders {
                if parent.is_empty() {
                    continue;
                }
                for entry in entries {
                    if let HierarchyOrderEntry::Group(group) = entry
                        && seen.insert(group.clone())
                    {
                        flattened.push(HierarchyOrderEntry::Group(group.clone()));
                        collect_descendants(self, panel, group, &mut seen, &mut flattened);
                    }
                }
            }
        }
        if !root_extras.is_empty() || !flattened.is_empty() {
            let mut root = self.hierarchy_order.get(panel).and_then(|orders| orders.get("")).cloned().unwrap_or_default();
            root.extend(root_extras);
            root.extend(flattened);
            self.hierarchy_order.entry(panel.to_string()).or_default().insert(String::new(), root);
        }
        let remove_panel = if let Some(orders) = self.hierarchy_order.get_mut(panel) {
            for (parent, entries) in orders.iter_mut() {
                if !parent.is_empty() {
                    entries.retain(|entry| matches!(entry, HierarchyOrderEntry::Item(_)));
                }
            }
            orders.retain(|parent, entries| parent.is_empty() || !entries.is_empty());
            orders.is_empty()
        } else {
            false
        };
        if remove_panel {
            self.hierarchy_order.remove(panel);
        }
    }
    /// Rename an item key in every saved panel sequence, including lifted root-item identities.
    pub(crate) fn rename_item_key(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        for sequences in self.hierarchy_order.values_mut() {
            for entries in sequences.values_mut() {
                for entry in entries {
                    match entry {
                        HierarchyOrderEntry::Item(key) if key == from => *key = to.to_owned(),
                        HierarchyOrderEntry::RootItem { key, .. } if key == from => *key = to.to_owned(),
                        _ => {}
                    }
                }
            }
        }
    }

    /// Remove an item key from every saved panel sequence.
    pub(crate) fn delete_item_key(&mut self, key: &str) {
        for sequences in self.hierarchy_order.values_mut() {
            for entries in sequences.values_mut() {
                entries.retain(|entry| match entry {
                    HierarchyOrderEntry::Item(item) => item != key,
                    HierarchyOrderEntry::RootItem { key: item, .. } => item != key,
                    HierarchyOrderEntry::Group(_) => true,
                });
            }
        }
    }

    /// Persist a complete canonical sibling sequence.
    pub(crate) fn set_hierarchy_order(&mut self, panel: &str, parent: &str, entries: Vec<HierarchyOrderEntry>) {
        let entries =
            if parent.is_empty() { entries } else { entries.into_iter().filter(|entry| !matches!(entry, HierarchyOrderEntry::RootItem { .. })).collect() };
        self.hierarchy_order.entry(panel.to_string()).or_default().insert(parent.to_string(), entries);
    }

    /// Remove a child token from a parent's sibling sequence after it changes parent.
    #[cfg(all(test, feature = "picker-tests"))]
    pub(crate) fn remove_hierarchy_entry(&mut self, panel: &str, parent: &str, entry: &HierarchyOrderEntry) {
        if let Some(entries) = self.hierarchy_order.get_mut(panel).and_then(|parents| parents.get_mut(parent)) {
            entries.retain(|candidate| candidate != entry);
            if entries.is_empty()
                && let Some(parents) = self.hierarchy_order.get_mut(panel)
            {
                parents.remove(parent);
                if parents.is_empty() {
                    self.hierarchy_order.remove(panel);
                }
            }
        }
    }

    /// Move one peer before another peer in the same parent, or append it when `before` is None.
    #[cfg(all(test, feature = "picker-tests"))]
    pub(crate) fn move_hierarchy_entry(
        &mut self,
        panel: &str,
        parent: &str,
        mut entries: Vec<HierarchyOrderEntry>,
        moving: HierarchyOrderEntry,
        before: Option<&HierarchyOrderEntry>,
    ) {
        if !parent.is_empty() && matches!(&moving, HierarchyOrderEntry::RootItem { .. }) {
            return;
        }
        if before == Some(&moving) {
            return;
        }
        entries.retain(|entry| entry != &moving);
        let at = before.and_then(|before| entries.iter().position(|entry| entry == before)).unwrap_or(entries.len());
        entries.insert(at, moving);
        self.set_hierarchy_order(panel, parent, entries);
    }

    /// Keep legacy unqualified Item identities attached to their sibling position after a rename.
    /// RootItem identities require the source-group-aware helper below.
    #[cfg(all(test, feature = "picker-tests"))]
    pub(crate) fn rename_hierarchy_item(&mut self, panel: &str, from: &str, to: &str) {
        if from == to {
            return;
        }
        if let Some(orders) = self.hierarchy_order.get_mut(panel) {
            for entries in orders.values_mut() {
                for entry in entries {
                    if let HierarchyOrderEntry::Item(key) = entry
                        && key == from
                    {
                        *key = to.to_string();
                    }
                }
            }
        }
    }

    /// Rename one item identity without touching same-key cards in sibling domain groups.
    #[cfg(all(test, feature = "picker-tests"))]
    pub(crate) fn rename_hierarchy_item_in_group(&mut self, panel: &str, group: &str, from: &str, to: &str) {
        if from == to {
            return;
        }
        let parents = self.group_parents(panel);
        let belongs_to_group = |parent: &str| {
            if parent.is_empty() {
                return false;
            }
            let mut current = parent;
            let mut seen = BTreeSet::new();
            loop {
                if current == group {
                    return true;
                }
                if !seen.insert(current.to_string()) {
                    return false;
                }
                let Some(next) = parents.get(current) else { return false };
                current = next;
            }
        };
        if let Some(orders) = self.hierarchy_order.get_mut(panel) {
            for (parent, entries) in orders.iter_mut() {
                if belongs_to_group(parent) {
                    for entry in entries.iter_mut() {
                        if let HierarchyOrderEntry::Item(key) = entry
                            && key == from
                        {
                            *key = to.to_string();
                        }
                    }
                }
                if parent.is_empty() {
                    for entry in entries.iter_mut() {
                        if let HierarchyOrderEntry::RootItem { group: owner, key } = entry
                            && owner == group
                            && key == from
                        {
                            *key = to.to_string();
                        }
                    }
                }
            }
        }
    }

    /// Rename exactly one item occurrence. Nested item tokens live in the immediate parent
    /// sequence, so compare that parent's complete ancestry with the supplied folder path.
    pub(crate) fn rename_hierarchy_item_at_path(&mut self, panel: &str, group: &str, group_path: &[String], from: &str, to: &str) {
        if from == to {
            return;
        }
        let parents = self.group_parents(panel);
        let parent_matches = |parent: &str| {
            if group_path.is_empty() {
                return parent == group;
            }
            let mut path = Vec::new();
            let mut current = parent;
            let mut seen = BTreeSet::new();
            while current != group {
                if !seen.insert(current.to_string()) {
                    return false;
                }
                path.push(current.to_string());
                let Some(next) = parents.get(current) else {
                    return false;
                };
                current = next;
            }
            path.reverse();
            path.as_slice() == group_path
        };
        if let Some(orders) = self.hierarchy_order.get_mut(panel) {
            for (parent, entries) in orders.iter_mut() {
                if parent_matches(parent) {
                    for entry in entries.iter_mut() {
                        if let HierarchyOrderEntry::Item(key) = entry
                            && key == from
                        {
                            *key = to.to_string();
                        }
                    }
                }
                if group_path.is_empty() && parent.is_empty() {
                    for entry in entries.iter_mut() {
                        if let HierarchyOrderEntry::RootItem { group: owner, key } = entry
                            && owner == group
                            && key == from
                        {
                            *key = to.to_string();
                        }
                    }
                }
            }
        }
    }

    /// Remove a legacy unqualified Item from sibling sequences in the panel. RootItem identities
    /// require the source-group-aware helper below.
    #[cfg(all(test, feature = "picker-tests"))]
    pub(crate) fn delete_hierarchy_item(&mut self, panel: &str, key: &str) {
        if let Some(orders) = self.hierarchy_order.get_mut(panel) {
            for entries in orders.values_mut() {
                entries.retain(|entry| match entry {
                    HierarchyOrderEntry::Item(item) => item != key,
                    // Lifted root cards are qualified by their source group. Only the scoped
                    // mutation below may rename/delete those identities.
                    HierarchyOrderEntry::RootItem { .. } => true,
                    HierarchyOrderEntry::Group(_) => true,
                });
            }
            orders.retain(|_, entries| !entries.is_empty());
            if orders.is_empty() {
                self.hierarchy_order.remove(panel);
            }
        }
    }

    /// Delete one item identity without removing same-key cards from other domain groups.
    pub(crate) fn delete_hierarchy_item_in_group(&mut self, panel: &str, group: &str, key: &str) {
        let parents = self.group_parents(panel);
        let belongs_to_group = |parent: &str| {
            if parent.is_empty() {
                return false;
            }
            let mut current = parent;
            let mut seen = BTreeSet::new();
            loop {
                if current == group {
                    return true;
                }
                if !seen.insert(current.to_string()) {
                    return false;
                }
                let Some(next) = parents.get(current) else { return false };
                current = next;
            }
        };
        if let Some(orders) = self.hierarchy_order.get_mut(panel) {
            for (parent, entries) in orders.iter_mut() {
                if belongs_to_group(parent) {
                    entries.retain(|entry| !matches!(entry, HierarchyOrderEntry::Item(item) if item == key));
                }
                if parent.is_empty() {
                    entries.retain(|entry| !matches!(entry, HierarchyOrderEntry::RootItem { group: owner, key: item } if owner == group && item == key));
                }
            }
            orders.retain(|_, entries| !entries.is_empty());
            if orders.is_empty() {
                self.hierarchy_order.remove(panel);
            }
        }
    }

    /// Delete exactly one item occurrence, leaving same-key items in other folder paths intact.
    pub(crate) fn delete_hierarchy_item_at_path(&mut self, panel: &str, group: &str, group_path: &[String], key: &str) {
        let parents = self.group_parents(panel);
        let parent_matches = |parent: &str| {
            if group_path.is_empty() {
                return parent == group;
            }
            let mut path = Vec::new();
            let mut current = parent;
            let mut seen = BTreeSet::new();
            while current != group {
                if !seen.insert(current.to_string()) {
                    return false;
                }
                path.push(current.to_string());
                let Some(next) = parents.get(current) else {
                    return false;
                };
                current = next;
            }
            path.reverse();
            path.as_slice() == group_path
        };
        if let Some(orders) = self.hierarchy_order.get_mut(panel) {
            for (parent, entries) in orders.iter_mut() {
                if parent_matches(parent) {
                    entries.retain(|entry| !matches!(entry, HierarchyOrderEntry::Item(item) if item == key));
                }
                if group_path.is_empty() && parent.is_empty() {
                    entries.retain(|entry| !matches!(entry, HierarchyOrderEntry::RootItem { group: owner, key: item } if owner == group && item == key));
                }
            }
            orders.retain(|_, entries| !entries.is_empty());
            if orders.is_empty() {
                self.hierarchy_order.remove(panel);
            }
        }
    }

    /// Move a root group before `before` (`None` = last) in the canonical root sibling sequence.
    #[cfg(all(test, feature = "picker-tests"))]
    pub(crate) fn move_group(&mut self, panel: &str, names: &[String], from: &str, before: Option<&str>) {
        if before == Some(from) {
            return;
        }
        let valid_names: BTreeSet<&str> = names.iter().map(String::as_str).collect();
        let parents = self.group_parents(panel);
        let root_names: Vec<String> =
            names.iter().filter(|name| parents.get(*name).is_none_or(|parent| !valid_names.contains(parent.as_str()))).cloned().collect();
        for name in &root_names {
            if let Some(parent) = parents.get(name).filter(|parent| !valid_names.contains(parent.as_str())) {
                self.remove_hierarchy_entry(panel, parent, &HierarchyOrderEntry::Group(name.clone()));
            }
        }
        let mut entries = self.hierarchy_order.get(panel).and_then(|orders| orders.get("")).cloned().unwrap_or_default();
        entries.retain(|entry| match entry {
            HierarchyOrderEntry::Group(name) => root_names.iter().any(|root| root == name),
            HierarchyOrderEntry::Item(_) | HierarchyOrderEntry::RootItem { .. } => true,
        });
        for name in self.display_order(panel, &root_names).into_iter().filter_map(|index| root_names.get(index)) {
            let entry = HierarchyOrderEntry::Group(name.clone());
            if !entries.contains(&entry) {
                entries.push(entry);
            }
        }
        let moving = HierarchyOrderEntry::Group(from.to_string());
        if !entries.contains(&moving) {
            return;
        }
        entries.retain(|entry| entry != &moving);
        let at = before.and_then(|name| entries.iter().position(|entry| entry == &HierarchyOrderEntry::Group(name.to_string()))).unwrap_or(entries.len());
        entries.insert(at, moving);
        let has_root_items = entries.iter().any(|entry| matches!(entry, HierarchyOrderEntry::Item(_) | HierarchyOrderEntry::RootItem { .. }));
        let group_order: Vec<&str> =
            entries.iter().filter_map(|entry| if let HierarchyOrderEntry::Group(name) = entry { Some(name.as_str()) } else { None }).collect();
        if !has_root_items && group_order.iter().copied().eq(root_names.iter().map(String::as_str)) {
            if let Some(orders) = self.hierarchy_order.get_mut(panel) {
                orders.remove("");
                if orders.is_empty() {
                    self.hierarchy_order.remove(panel);
                }
            }
        } else {
            self.set_hierarchy_order(panel, "", entries);
        }
    }

    /// Make `child` a child of `parent`, or a root group when `parent` is `None`. Reject cycles and
    /// stale names; expansion keys intentionally remain unchanged across the move.
    #[cfg(all(test, feature = "picker-tests"))]
    pub(crate) fn nest_group(&mut self, panel: &str, names: &[String], child: &str, parent: Option<&str>) {
        if !names.iter().any(|n| n == child) || parent.is_some_and(|p| !names.iter().any(|n| n == p) || p == child) {
            return;
        }
        let parents = self.group_parents(panel);
        let mut ancestor = parent;
        let mut seen_ancestors = BTreeSet::new();
        while let Some(name) = ancestor {
            if name == child {
                return;
            }
            if !seen_ancestors.insert(name.to_string()) {
                return;
            }
            ancestor = parents.get(name).map(String::as_str);
        }
        let old_parent = parents.get(child).map(String::as_str).unwrap_or("").to_string();
        let new_parent = parent.unwrap_or("");
        if old_parent == new_parent {
            return;
        }
        let moving = HierarchyOrderEntry::Group(child.to_string());
        self.remove_hierarchy_entry(panel, &old_parent, &moving);
        let mut destination = self.hierarchy_order.get(panel).and_then(|orders| orders.get(new_parent)).cloned().unwrap_or_default();
        if !destination.contains(&moving) {
            destination.push(moving);
        }
        self.set_hierarchy_order(panel, new_parent, destination);
    }

    /// Keep view-only hierarchy and expansion state attached to a group when its asset-library
    /// name changes. The caller invokes this only after the asset rename command succeeds.
    pub(crate) fn rename_group(&mut self, panel: &str, from: &str, to: &str) {
        if from == to {
            return;
        }
        if let Some(orders) = self.hierarchy_order.get_mut(panel) {
            if let Some(entries) = orders.remove(from) {
                orders.insert(to.to_string(), entries);
            }
            for entries in orders.values_mut() {
                for entry in entries {
                    if let HierarchyOrderEntry::Group(name) = entry
                        && name == from
                    {
                        *name = to.to_string();
                    }
                    if let HierarchyOrderEntry::RootItem { group, .. } = entry
                        && group == from
                    {
                        *group = to.to_string();
                    }
                }
            }
        }
        let old_prefix = format!("{panel}/{}", escape_hierarchy_key_part(from));
        let new_prefix = format!("{panel}/{}", escape_hierarchy_key_part(to));
        let renamed: Vec<String> = self
            .toggled
            .iter()
            .filter_map(|key| key.strip_prefix(&old_prefix).filter(|tail| tail.is_empty() || tail.starts_with('/')).map(|tail| format!("{new_prefix}{tail}")))
            .collect();
        self.toggled.retain(|key| !key.strip_prefix(&old_prefix).is_some_and(|tail| tail.is_empty() || tail.starts_with('/')));
        self.toggled.extend(renamed);
        let renamed_expanded: Vec<String> = self
            .expanded_groups
            .iter()
            .filter_map(|key| key.strip_prefix(&old_prefix).filter(|tail| tail.is_empty() || tail.starts_with('/')).map(|tail| format!("{new_prefix}{tail}")))
            .collect();
        self.expanded_groups.retain(|key| !key.strip_prefix(&old_prefix).is_some_and(|tail| tail.is_empty() || tail.starts_with('/')));
        self.expanded_groups.extend(renamed_expanded);
    }

    /// Remove a group and its complete nested group subtree from ordering and expansion state.
    pub(crate) fn delete_group(&mut self, panel: &str, name: &str) {
        let removed_groups: BTreeSet<String> = self.group_deletion_order(panel, name).into_iter().collect();
        if let Some(orders) = self.hierarchy_order.get_mut(panel) {
            orders.retain(|parent, _| parent.is_empty() || !removed_groups.contains(parent));
            for entries in orders.values_mut() {
                entries.retain(|entry| match entry {
                    HierarchyOrderEntry::Group(group) => !removed_groups.contains(group),
                    HierarchyOrderEntry::RootItem { group, .. } => !removed_groups.contains(group),
                    HierarchyOrderEntry::Item(_) => true,
                });
            }
            orders.retain(|_, entries| !entries.is_empty());
            if orders.is_empty() {
                self.hierarchy_order.remove(panel);
            }
        }
        let prefixes: Vec<String> = removed_groups.iter().map(|group| format!("{panel}/{}", escape_hierarchy_key_part(group))).collect();
        self.toggled.retain(|key| !prefixes.iter().any(|prefix| key.strip_prefix(prefix).is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))));
        self.expanded_groups.retain(|key| !prefixes.iter().any(|prefix| key.strip_prefix(prefix).is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))));
    }

    /// Apply the Brushes panel's header-drop convention to asset groups: the upper third inserts
    /// before the target at its sibling level; the remainder nests into the target. A root group
    /// dropped onto a nested header's edge becomes a sibling of that nested group, not a root.
    #[cfg(all(test, feature = "picker-tests"))]
    pub(crate) fn drop_group_on_header(&mut self, panel: &str, names: &[String], child: &str, target: &str, edge: bool) {
        if child == target || !names.iter().any(|n| n == child) || !names.iter().any(|n| n == target) {
            return;
        }
        if !edge {
            self.nest_group(panel, names, child, Some(target));
            return;
        }
        let parents = self.group_parents(panel);
        let valid_names: BTreeSet<&str> = names.iter().map(String::as_str).collect();
        let target_parent = parents.get(target).filter(|parent| valid_names.contains(parent.as_str())).cloned();
        let mut ancestor = target_parent.as_deref();
        let mut seen_ancestors = BTreeSet::new();
        while let Some(name) = ancestor {
            if name == child {
                return;
            }
            if !seen_ancestors.insert(name.to_string()) {
                return;
            }
            ancestor = parents.get(name).map(String::as_str);
        }
        let destination_parent = target_parent.clone().unwrap_or_default();
        self.nest_group(panel, names, child, target_parent.as_deref());
        let parents = self.group_parents(panel);
        let siblings: Vec<String> = names
            .iter()
            .filter(|name| parents.get(*name).map(String::as_str).filter(|parent| valid_names.contains(parent)).unwrap_or("") == destination_parent)
            .cloned()
            .collect();
        let item_keys: Vec<String> = self
            .hierarchy_order
            .get(panel)
            .and_then(|parents| parents.get(&destination_parent))
            .into_iter()
            .flatten()
            .filter_map(|entry| if let HierarchyOrderEntry::Item(key) = entry { Some(key.clone()) } else { None })
            .collect();
        let entries = self.ordered_hierarchy_entries(panel, &destination_parent, &item_keys, &siblings);
        self.move_hierarchy_entry(
            panel,
            &destination_parent,
            entries,
            HierarchyOrderEntry::Group(child.to_string()),
            Some(&HierarchyOrderEntry::Group(target.to_string())),
        );
    }
}

impl Serialize for PickerBrowserData {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Keep the existing public PresetUi keys. `groupParent` is emitted as a derived projection;
        // legacy split ordering keys are intentionally not written by new versions.
        // RootItem identity is `(group, key)`: collapse duplicate representations of that exact
        // identity, but never collapse same-key cards owned by different groups. Normalize a clone
        // so even directly-mutated in-memory state cannot persist duplicate root-item tokens.
        let mut normalized = self.clone();
        normalized.normalize_group_membership();
        let parents = normalized.parent_projection();
        let has_order = !normalized.hierarchy_order.is_empty();
        let has_parents = !parents.is_empty();
        let field_count = 3 + (if has_order { 1 } else { 0 }) + (if has_parents { 1 } else { 0 });
        let mut state = serializer.serialize_struct("PickerBrowserData", field_count)?;
        state.serialize_field("toggled", &self.toggled)?;
        state.serialize_field("expandedGroups", &self.expanded_groups)?;
        state.serialize_field("groupExpansionVersion", &self.group_expansion_version)?;
        if has_order {
            let wire: BTreeMap<String, BTreeMap<String, Vec<HierarchyOrderEntryWire>>> = normalized
                .hierarchy_order
                .iter()
                .map(|(panel, parents)| {
                    (
                        panel.clone(),
                        parents
                            .iter()
                            .map(|(parent, entries)| {
                                (parent.clone(), entries.iter().map(|entry| HierarchyOrderEntryWire::from_entry(entry, parent.is_empty())).collect())
                            })
                            .collect(),
                    )
                })
                .collect();
            state.serialize_field("hierarchyOrder", &wire)?;
        }
        if has_parents {
            state.serialize_field("groupParent", &parents)?;
        }
        state.end()
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PickerBrowserDataWire {
    toggled: BTreeSet<String>,
    #[serde(rename = "expandedGroups", alias = "expanded_groups")]
    expanded_groups: BTreeSet<String>,
    #[serde(rename = "groupExpansionVersion", alias = "group_expansion_version")]
    group_expansion_version: u8,
    #[serde(rename = "hierarchyOrder", alias = "hierarchy_order")]
    hierarchy_order: BTreeMap<String, BTreeMap<String, Vec<HierarchyOrderEntryWire>>>,
    #[serde(rename = "groupParent", alias = "group_parent", deserialize_with = "lenient_group_parent")]
    group_parent: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(rename = "groupOrder", alias = "group_order", deserialize_with = "lenient_group_order")]
    group_order: BTreeMap<String, Vec<String>>,
    #[serde(rename = "groupItemAnchors", alias = "group_item_anchors", deserialize_with = "lenient_group_item_anchors")]
    group_item_anchors: BTreeMap<String, BTreeMap<String, (String, Option<String>)>>,
}

impl<'de> Deserialize<'de> for PickerBrowserData {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = PickerBrowserDataWire::deserialize(deserializer)?;
        let hierarchy_order = wire
            .hierarchy_order
            .into_iter()
            .map(|(panel, parents)| {
                (
                    panel,
                    parents
                        .into_iter()
                        .map(|(parent, entries)| {
                            let parent_is_root = parent.is_empty();
                            (parent, entries.into_iter().map(|entry| entry.into_entry(parent_is_root)).collect())
                        })
                        .collect(),
                )
            })
            .collect();
        let mut layout =
            Self { expanded_groups: wire.expanded_groups, group_expansion_version: wire.group_expansion_version, toggled: wire.toggled, hierarchy_order };

        // Migrate old group/item anchors first so they retain their intended position before a
        // card. Explicit hierarchyOrder membership always wins over legacy representations.
        let mut anchored_groups: BTreeMap<(String, String, Option<String>), Vec<String>> = BTreeMap::new();
        for (panel, anchors) in wire.group_item_anchors {
            for (group, (parent, before_item)) in anchors {
                anchored_groups.entry((panel.clone(), parent, before_item)).or_default().push(group);
            }
        }
        for ((panel, parent, before_item), groups) in anchored_groups {
            let missing: Vec<String> = groups.into_iter().filter(|group| !layout.has_group_membership(&panel, group)).collect();
            if missing.is_empty() {
                continue;
            }
            let entries = layout.hierarchy_order.entry(panel).or_default().entry(parent).or_default();
            // Legacy item anchors can name a card that was never serialized into the split
            // hierarchy fields (card order was otherwise implicit in the asset library). Keep a
            // placeholder token after the migrated group so the relative position survives until
            // the browser projects the actual available card identities and filters stale keys.
            let at = before_item.as_deref().map_or(entries.len(), |key| {
                entries.iter().position(|entry| matches!(entry, HierarchyOrderEntry::Item(item) if item == key)).unwrap_or_else(|| {
                    let at = entries.len();
                    entries.push(HierarchyOrderEntry::Item(key.to_owned()));
                    at
                })
            });
            entries.splice(at..at, missing.into_iter().map(HierarchyOrderEntry::Group));
        }

        // Older layouts represented nesting separately. Add only groups not already represented
        // in hierarchyOrder (or migrated from anchors), so a newer canonical move wins conflicts.
        for (panel, parents) in wire.group_parent {
            for (group, parent) in parents {
                layout.insert_legacy_group(&panel, &parent, &group, None);
            }
        }

        // groupOrder is the final fallback for root order. Groups with canonical/legacy parentage
        // are already present and therefore cannot be accidentally lifted to the root.
        for (panel, groups) in wire.group_order {
            for group in groups {
                layout.insert_legacy_group(&panel, "", &group, None);
            }
        }
        // Corrupt duplicate memberships have no meaningful single parent. Keep the first
        // occurrence in deterministic parent-key order; normal saved layouts are unchanged.
        layout.normalize_group_membership();
        Ok(layout)
    }
}

/// Read `groupOrder` leniently so malformed legacy values do not invalidate all saved UI state.
const MAX_GROUP_ORDER: usize = 10_000;
const MAX_LEGACY_GROUP_ENTRIES: usize = 10_000;

fn lenient_group_order<'de, D: Deserializer<'de>>(deserializer: D) -> Result<BTreeMap<String, Vec<String>>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let mut out = BTreeMap::new();
    for (panel, names) in value.as_object().into_iter().flatten() {
        let Some(names) = names.as_array() else { continue };
        out.insert(panel.clone(), names.iter().filter_map(Value::as_str).take(MAX_GROUP_ORDER).map(str::to_owned).collect());
    }
    Ok(out)
}

/// Legacy compatibility fields are advisory fallbacks. Ignore malformed entries rather than
/// allowing one stale value to prevent the rest of `PresetUi` (including canonical order) loading.
/// Bound each panel independently so corrupt settings cannot cause unbounded migration work.
fn lenient_group_parent<'de, D: Deserializer<'de>>(deserializer: D) -> Result<BTreeMap<String, BTreeMap<String, String>>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let mut out = BTreeMap::new();
    for (panel, groups) in value.as_object().into_iter().flatten() {
        let Some(groups) = groups.as_object() else { continue };
        let parents: BTreeMap<String, String> = groups
            .iter()
            .filter_map(|(group, parent)| parent.as_str().map(|parent| (group.clone(), parent.to_owned())))
            .take(MAX_LEGACY_GROUP_ENTRIES)
            .collect();
        if !parents.is_empty() {
            out.insert(panel.clone(), parents);
        }
    }
    Ok(out)
}

type LegacyGroupItemAnchors = BTreeMap<String, BTreeMap<String, (String, Option<String>)>>;

fn lenient_group_item_anchors<'de, D: Deserializer<'de>>(deserializer: D) -> Result<LegacyGroupItemAnchors, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let mut out = BTreeMap::new();
    for (panel, groups) in value.as_object().into_iter().flatten() {
        let Some(groups) = groups.as_object() else { continue };
        let anchors: BTreeMap<String, (String, Option<String>)> = groups
            .iter()
            .filter_map(|(group, anchor)| {
                let anchor = anchor.as_array()?;
                if anchor.len() != 2 {
                    return None;
                }
                let parent = anchor.first()?.as_str()?.to_owned();
                let before_item = match anchor.get(1)? {
                    Value::Null => None,
                    Value::String(key) => Some(key.clone()),
                    _ => return None,
                };
                Some((group.clone(), (parent, before_item)))
            })
            .take(MAX_LEGACY_GROUP_ENTRIES)
            .collect();
        if !anchors.is_empty() {
            out.insert(panel.clone(), anchors);
        }
    }
    Ok(out)
}

#[cfg(all(test, feature = "picker-tests"))]
mod tests {
    use super::{HierarchyOrderEntry as Entry, PickerBrowserData};

    #[test]
    fn legacy_split_fields_migrate_and_parent_map_is_derived_on_write() {
        let saved = serde_json::json!({
            "toggled": ["panel/Parent"],
            "groupOrder": {"panel": ["Parent", "Root sibling", "Child"]},
            "groupParent": {"panel": {"Child": "Parent", "Grandchild": "Child"}},
            "groupItemAnchors": {"panel": {
                "Child": ["Parent", "card-a"],
                "Grandchild": ["Child", null]
            }}
        });
        let layout: PickerBrowserData = serde_json::from_value(saved).unwrap();

        assert_eq!(layout.parent_of("panel", "Child"), Some("Parent"));
        assert_eq!(layout.parent_of("panel", "Grandchild"), Some("Child"));
        assert_eq!(layout.hierarchy_order["panel"]["Parent"], [Entry::Group("Child".into()), Entry::Item("card-a".into())]);
        assert_eq!(layout.hierarchy_order["panel"][""], [Entry::Group("Parent".into()), Entry::Group("Root sibling".into())]);

        let written = serde_json::to_value(layout).unwrap();
        assert_eq!(written["groupParent"]["panel"]["Child"], "Parent");
        assert_eq!(written["groupParent"]["panel"]["Grandchild"], "Child");
        assert!(written.get("groupOrder").is_none());
        assert!(written.get("groupItemAnchors").is_none());
        assert!(written.get("hierarchyOrder").is_some());
    }

    #[test]
    fn hierarchy_order_wins_legacy_parent_conflicts_and_anchor_ties_are_stable() {
        let saved = serde_json::json!({
            "hierarchyOrder": {"panel": {
                "Current parent": [{"type":"group", "key":"Child"}, {"type":"item", "key":"card"}]
            }},
            "groupParent": {"panel": {"Child": "Stale parent"}},
            "groupItemAnchors": {"panel": {
                "Z group": ["Current parent", "card"],
                "A group": ["Current parent", "card"]
            }}
        });
        let layout: PickerBrowserData = serde_json::from_value(saved).unwrap();
        assert_eq!(layout.parent_of("panel", "Child"), Some("Current parent"));
        assert_eq!(
            layout.hierarchy_order["panel"]["Current parent"],
            [Entry::Group("Child".into()), Entry::Group("A group".into()), Entry::Group("Z group".into()), Entry::Item("card".into())]
        );
    }

    #[test]
    fn flatten_group_nesting_preserves_card_membership_and_depth_first_group_order() {
        let mut layout: PickerBrowserData = serde_json::from_value(serde_json::json!({
            "hierarchyOrder": {"panel": {
                "": [{"type":"group", "key":"A"}, {"type":"item", "key":"__picker-root-item:v1:8:Original9:root-card"}],
                "A": [{"type":"item", "key":"a-card"}, {"type":"group", "key":"B"}],
                "B": [{"type":"item", "key":"b-card"}, {"type":"group", "key":"C"}],
                "C": [{"type":"item", "key":"c-card"}]
            }}
        }))
        .unwrap();

        layout.flatten_group_nesting("panel");
        assert_eq!(
            layout.hierarchy_order["panel"][""],
            [
                Entry::Group("A".into()),
                Entry::RootItem { group: "Original".into(), key: "root-card".into() },
                Entry::Group("B".into()),
                Entry::Group("C".into())
            ]
        );
        assert_eq!(layout.hierarchy_order["panel"]["A"], [Entry::Item("a-card".into())]);
        assert_eq!(layout.hierarchy_order["panel"]["B"], [Entry::Item("b-card".into())]);
        assert_eq!(layout.hierarchy_order["panel"]["C"], [Entry::Item("c-card".into())]);
        assert_eq!(layout.parent_of("panel", "B"), None);
        assert_eq!(layout.parent_of("panel", "C"), None);
    }

    #[test]
    fn root_item_tokens_migrate_both_v1_spellings_and_dedupe_same_identity() {
        let length_delimited = "__picker-root-item:v1:8:Original9:root-card";
        let separator_variant = "__picker-root-item:v1:8:Original:9:root-card";
        let saved = serde_json::json!({"hierarchyOrder": {"panel": {
            "": [
                {"type":"item", "key": length_delimited},
                {"type":"item", "key": separator_variant}
            ]
        }}});
        let layout: PickerBrowserData = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(layout.hierarchy_order["panel"][""], [Entry::RootItem { group: "Original".into(), key: "root-card".into() }]);
        let written = serde_json::to_value(layout).unwrap();
        let serialized = written["hierarchyOrder"]["panel"][""].as_array().unwrap();
        assert_eq!(serialized.len(), 1);
        assert_eq!(serialized[0], serde_json::json!({"type":"item", "key":length_delimited}));
    }

    #[test]
    fn root_item_persistence_preserves_same_key_in_distinct_source_groups() {
        let mut layout = PickerBrowserData::default();
        layout.hierarchy_order.insert(
            "panel".into(),
            [(
                String::new(),
                vec![
                    Entry::RootItem { group: "First".into(), key: "same".into() },
                    Entry::RootItem { group: "First".into(), key: "same".into() },
                    Entry::RootItem { group: "Second".into(), key: "same".into() },
                ],
            )]
            .into(),
        );

        let written = serde_json::to_value(&layout).unwrap();
        let serialized = written["hierarchyOrder"]["panel"][""].as_array().unwrap();
        assert_eq!(serialized.len(), 2, "duplicate identity is collapsed, distinct owners remain");

        let restored: PickerBrowserData = serde_json::from_value(written).unwrap();
        assert_eq!(
            restored.hierarchy_order["panel"][""],
            [Entry::RootItem { group: "First".into(), key: "same".into() }, Entry::RootItem { group: "Second".into(), key: "same".into() },]
        );
    }

    #[test]
    fn root_item_wire_tokens_round_trip_unicode_group_and_item_keys() {
        let mut layout = PickerBrowserData::default();
        layout
            .hierarchy_order
            .insert("panel".into(), [(String::new(), vec![Entry::RootItem { group: "素材/暖色🎨".into(), key: "夕焼け🌅:soft".into() }])].into());

        let written = serde_json::to_value(&layout).unwrap();
        let restored: PickerBrowserData = serde_json::from_value(written).unwrap();

        assert_eq!(restored.hierarchy_order["panel"][""], [Entry::RootItem { group: "素材/暖色🎨".into(), key: "夕焼け🌅:soft".into() },]);
    }

    #[test]
    fn token_looking_nested_item_keys_remain_literal() {
        let token = "__picker-root-item:v1:8:Original9:root-card";
        let layout: PickerBrowserData = serde_json::from_value(serde_json::json!({"hierarchyOrder": {"panel": {
            "Original": [{"type":"item", "key": token}],
            "": [{"type":"item", "key":"__picker-root-item:v1:8:Original9:root-card"}]
        }}}))
        .unwrap();
        assert_eq!(layout.hierarchy_order["panel"]["Original"], [Entry::Item(token.into())]);
        assert_eq!(layout.hierarchy_order["panel"][""], [Entry::RootItem { group: "Original".into(), key: "root-card".into() }]);
    }

    #[test]
    fn token_looking_root_item_keys_round_trip_without_becoming_root_items() {
        let root_item_token = "__picker-root-item:v1:8:Original9:root-card";
        let literal_marker_token = "__picker-root-item:literal:v1:4:card";
        let mut layout = PickerBrowserData::default();
        layout.hierarchy_order.insert(
            "panel".into(),
            [(
                String::new(),
                vec![
                    Entry::Item(root_item_token.into()),
                    Entry::Item(literal_marker_token.into()),
                    Entry::RootItem { group: "Original".into(), key: "root-card".into() },
                ],
            )]
            .into(),
        );

        let written = serde_json::to_value(&layout).unwrap();
        let restored: PickerBrowserData = serde_json::from_value(written).unwrap();
        assert_eq!(
            restored.hierarchy_order["panel"][""],
            [
                Entry::Item(root_item_token.into()),
                Entry::Item(literal_marker_token.into()),
                Entry::RootItem { group: "Original".into(), key: "root-card".into() },
            ]
        );
    }

    #[test]
    fn malformed_legacy_hierarchy_entries_are_skipped_without_losing_canonical_data() {
        let layout: PickerBrowserData = serde_json::from_value(serde_json::json!({
            "hierarchyOrder": {"panel": {
                "": [{"type":"group", "key":"Canonical"}]
            }},
            "groupParent": {"panel": {
                "Valid child": "Canonical",
                "Malformed child": 42,
                "Also malformed": null
            }, "wrong panel shape": []},
            "groupItemAnchors": {"panel": {
                "Valid anchored": ["Canonical", null],
                "Wrong parent": [42, "card"],
                "Wrong item": ["Canonical", false],
                "Wrong length": ["Canonical"]
            }, "wrong panel shape": "not an object"}
        }))
        .unwrap();

        assert_eq!(layout.parent_of("panel", "Canonical"), None);
        assert_eq!(layout.parent_of("panel", "Valid child"), Some("Canonical"));
        assert_eq!(layout.hierarchy_order["panel"]["Canonical"], [Entry::Group("Valid anchored".into()), Entry::Group("Valid child".into()),]);
        let written = serde_json::to_value(layout).unwrap();
        assert!(written.get("groupOrder").is_none());
        assert!(written.get("groupItemAnchors").is_none());
    }
}
