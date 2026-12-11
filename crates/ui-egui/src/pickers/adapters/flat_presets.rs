//! Shared identity helpers for flat preset-library adapters.

use crate::pickers::browser::asset_browser::GroupView;
use crate::pickers::browser::identity::{PickerIdentityKey, PickerNodeIdentity, PickerProjectionKeys, ProjectionNodeRef};
/// Stable adapter-owned tokens for flat preset projections.
pub(super) fn flat_preset_projection_keys(groups: &[GroupView], domain: &str, custom_source_index: Option<usize>) -> PickerProjectionKeys {
    let mut keys = PickerProjectionKeys::default();
    for (group_index, group) in groups.iter().enumerate() {
        let custom_source = custom_source_index == Some(group_index);
        let group_namespace = if custom_source { "custom-source-group" } else { "group" };
        let item_namespace = if custom_source { "custom-source-item" } else { "item" };
        keys.insert(
            ProjectionNodeRef::Group(group_index),
            PickerIdentityKey::from_parts(domain, [group_namespace, group.name.as_str()]),
            PickerNodeIdentity::Group(group.name.clone()),
        );
        for (item_index, item) in group.items.iter().enumerate() {
            keys.insert(
                ProjectionNodeRef::Item { group_index, item_index },
                PickerIdentityKey::from_parts(domain, [item_namespace, item.key.as_str()]),
                PickerNodeIdentity::Item { group: group.name.clone(), key: item.key.clone() },
            );
        }
    }
    keys
}
