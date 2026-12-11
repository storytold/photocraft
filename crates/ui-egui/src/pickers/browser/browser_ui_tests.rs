//! End-to-end egui interaction tests for the adapter-neutral shared asset browser.
//!
//! These tests deliberately exercise the real `browser` widget with pointer events. They do not
//! instantiate brush/gradient/swatches adapters: the shared module's own drag sources, hit regions,
//! arbitration, hierarchy resolver, and transient persistence are the system under test.

use super::*;
use crate::pickers::browser::dragging::DropArea;
use crate::pickers::browser::dragging_model::DropMoveIntent;
use crate::pickers::browser::identity::PickerIdentityKey;
use crate::pickers::browser::path_identity_model::PickerId;
use crate::pickers::state::{HierarchyOrderEntry, PresetUi};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, Vec2, vec2};
use egui_kittest::{Harness, kittest::Queryable};

const PANEL: &str = "shared-browser-ui-tests";
type UiTestState = (PresetUi, Vec<BrowserAction>, Vec<(String, String, String, usize)>);

fn group(name: &str, items: Vec<ItemView>) -> GroupView {
    GroupView { label: String::new(), name: name.into(), root_only: false, items }
}

fn item(key: &str, name: &str, path: &[&str]) -> ItemView {
    ItemView { key: key.into(), name: name.into(), group_path: path.iter().map(|part| (*part).to_owned()).collect() }
}

fn harness(groups: Vec<GroupView>, size: Vec2) -> Harness<'static, UiTestState> {
    harness_with_state(groups, size, PresetUi::default())
}

fn harness_with_state(groups: Vec<GroupView>, size: Vec2, initial_state: PresetUi) -> Harness<'static, UiTestState> {
    harness_with_state_layout(groups, size, initial_state, false)
}

fn harness_with_state_layout(groups: Vec<GroupView>, size: Vec2, mut initial_state: PresetUi, list: bool) -> Harness<'static, UiTestState> {
    if initial_state.layout.group_expansion_version == 0 && initial_state.layout.expanded_groups.is_empty() {
        initial_state
            .layout
            .expanded_groups
            .extend(groups.iter().map(|group| format!("{PANEL}/{}", crate::pickers::state::escape_hierarchy_key_part(&group.name))));
    }
    initial_state.sizes.insert(PANEL.to_owned(), if list { super::MIN_THUMB } else { 40.0 });
    let mut h = Harness::builder().with_size(size).build_ui_state(
        move |ui, state: &mut UiTestState| {
            if !ui.ctx().fonts(|fonts| fonts.definitions().families.contains_key(&egui::FontFamily::Name("semibold".into()))) {
                return;
            }
            let mut paint_item = |_: &egui::Ui, _: Rect, _: usize, _: usize, _: ItemPaintState| {};
            let (preset_ui, actions, item_moves) = state;
            let mut commit_item_move = |source_group: &str, key: &str, target_group: &str, index: usize| {
                item_moves.push((source_group.to_owned(), key.to_owned(), target_group.to_owned(), index));
                Ok(())
            };
            let mut adapter = BrowserAdapter {
                panel: PANEL,
                groups: &groups,
                projection_keys: None,
                options: BrowserOptions {
                    canvas: Rect::NOTHING,
                    flush: false,
                    center_grid: false,
                    compact_context_menus: false,
                    domain_hierarchy_actions: false,
                    root_item_group: None,
                },
                capabilities: BrowserCapabilities {
                    item_drag: true,
                    item_drop: true,
                    group_drag: true,
                    selection: true,
                    activation: true,
                    ..Default::default()
                },
                item_context_menu: None,
                group_context_menu: None,
                nested_group_context_menu: None,
                canonical_hierarchy_move: None,
                rekey_hierarchy_after_move: None,
                hierarchy_item_move: Some(&mut commit_item_move),
                hierarchy_group_move: None,
                paint_group: None,
                paint_item: &mut paint_item,
                paint_list_item: None,
            };
            actions.extend(browser(ui, preset_ui, &mut adapter, 900.0));
        },
        (initial_state, Vec::new(), Vec::new()),
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
    h.run_steps(3);
    h
}

fn harness_with_intent_capture(
    groups: Vec<GroupView>,
    size: Vec2,
    mut initial_state: PresetUi,
    list: bool,
) -> Harness<'static, (PresetUi, Vec<DropMoveIntent>)> {
    if initial_state.layout.group_expansion_version == 0 && initial_state.layout.expanded_groups.is_empty() {
        initial_state
            .layout
            .expanded_groups
            .extend(groups.iter().map(|group| format!("{PANEL}/{}", crate::pickers::state::escape_hierarchy_key_part(&group.name))));
    }
    initial_state.sizes.insert(PANEL.to_owned(), if list { super::MIN_THUMB } else { 40.0 });
    let mut h = Harness::builder().with_size(size).build_ui_state(
        move |ui, state: &mut (PresetUi, Vec<DropMoveIntent>)| {
            if !ui.ctx().fonts(|fonts| fonts.definitions().families.contains_key(&egui::FontFamily::Name("semibold".into()))) {
                return;
            }
            let (preset_ui, intents) = state;
            let mut capture_intent =
                |intent: &DropMoveIntent, _identities: &std::collections::BTreeMap<PickerId, crate::pickers::browser::identity::PickerNodeIdentity>| {
                    intents.push(intent.clone());
                    Ok(())
                };
            let mut paint_item = |_: &egui::Ui, _: Rect, _: usize, _: usize, _: ItemPaintState| {};
            let mut adapter = BrowserAdapter {
                panel: PANEL,
                groups: &groups,
                projection_keys: None,
                options: BrowserOptions {
                    canvas: Rect::NOTHING,
                    flush: false,
                    center_grid: false,
                    compact_context_menus: false,
                    domain_hierarchy_actions: false,
                    root_item_group: None,
                },
                capabilities: BrowserCapabilities {
                    item_drag: true,
                    item_drop: true,
                    group_drag: true,
                    selection: true,
                    activation: true,
                    ..Default::default()
                },
                item_context_menu: None,
                group_context_menu: None,
                nested_group_context_menu: None,
                canonical_hierarchy_move: Some(&mut capture_intent),
                rekey_hierarchy_after_move: None,
                hierarchy_item_move: None,
                hierarchy_group_move: None,
                paint_group: None,
                paint_item: &mut paint_item,
                paint_list_item: None,
            };
            browser(ui, preset_ui, &mut adapter, 900.0);
        },
        (initial_state, Vec::new()),
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::ProMedium);
    h.run_steps(3);
    h
}

#[path = "browser_ui_tests/interaction_tests.rs"]
mod interaction_tests;

#[path = "browser_ui_tests/hierarchy_drop_tests.rs"]
mod hierarchy_drop_tests;
// Unit and projection tests for private asset-browser behavior.
// Kept in this sibling test module so asset_browser.rs contains production code only.
/// Test helper for the shared browser's root-group/nested-group/item query contract.
#[cfg(test)]
pub(crate) fn filter_groups(groups: &[GroupView], query: &str) -> Vec<GroupView> {
    let query = query.trim().to_lowercase();
    groups
        .iter()
        .filter_map(|group| {
            let group_matches = crate::pickers::search::group_matches_query(group, &query);
            let items: Vec<ItemView> = group
                .items
                .iter()
                .filter(|item| crate::pickers::search::item_visible_for_query(item, &query, group_matches))
                .map(|item| ItemView { key: item.key.clone(), name: item.name.clone(), group_path: item.group_path.clone() })
                .collect();
            (query.is_empty() || group_matches || !items.is_empty()).then(|| GroupView {
                label: String::new(),
                name: group.name.clone(),
                root_only: group.root_only,
                items,
            })
        })
        .collect()
}

fn group_render_segments(
    groups: &[GroupView],
    display: &[(usize, usize)],
    parents: &std::collections::BTreeMap<String, String>,
    orders: &std::collections::BTreeMap<String, Vec<HierarchyOrderEntry>>,
) -> Vec<crate::pickers::browser::projection::GroupRenderSegment> {
    let keys = test_projection_keys(groups);
    build_hierarchy_projection(groups, display, parents, orders, &keys, &mut PickerIdRegistry::default()).map(|(segments, _, _)| segments).unwrap_or_default()
}
pub(super) fn test_projection_keys(groups: &[GroupView]) -> PickerProjectionKeys {
    let mut keys = PickerProjectionKeys::default();
    for (group_index, group) in groups.iter().enumerate() {
        keys.insert(
            ProjectionNodeRef::Group(group_index),
            PickerIdentityKey::from_parts("test-group", [group.name.as_str()]),
            PickerNodeIdentity::Group(group.name.clone()),
        );
        for (item_index, item) in group.items.iter().enumerate() {
            let folder_path = &item.group_path[..item.group_path.len().min(crate::pickers::browser::hierarchy::MAX_HIERARCHY_DEPTH)];
            keys.insert(
                ProjectionNodeRef::Item { group_index, item_index },
                PickerIdentityKey::from_parts("test-item", [group.name.as_str(), item.key.as_str()]),
                if folder_path.is_empty() {
                    PickerNodeIdentity::Item { group: group.name.clone(), key: item.key.clone() }
                } else {
                    PickerNodeIdentity::FolderItem { group: group.name.clone(), path: folder_path.to_vec(), key: item.key.clone() }
                },
            );
            for depth in 1..=folder_path.len() {
                keys.insert(
                    ProjectionNodeRef::Folder { group_index, path: folder_path[..depth].to_vec() },
                    PickerIdentityKey::from_parts("test-folder", std::iter::once(group.name.as_str()).chain(folder_path[..depth].iter().map(String::as_str))),
                    PickerNodeIdentity::Folder { group: group.name.clone(), path: folder_path[..depth].to_vec() },
                );
            }
        }
    }
    keys
}

/// Group header rects drawn last frame (name ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¾Ãƒâ€šÃ‚Â¢ rect), in display order; for tests and automation.
pub(crate) fn test_last_group_headers(ctx: &egui::Context, panel: &str) -> Vec<(String, Rect)> {
    ctx.data(|d| d.get_temp(egui::Id::new(("preset-group-headers", panel)))).unwrap_or_default()
}
/// The allocated viewport from the last frame; useful to verify the shared browser's layout.
pub(crate) fn test_last_browser_rect(ctx: &egui::Context, panel: &str) -> Option<Rect> {
    ctx.data(|d| d.get_temp(egui::Id::new(("preset-browser-rect", panel))))
}

fn test_drop_geometry(h: &Harness<'static, UiTestState>) -> super::BrowserDropGeometrySnapshot {
    h.ctx.data(|data| data.get_temp(egui::Id::new(("preset-browser-drop-geometry", PANEL)))).expect("browser drop geometry should be captured after layout")
}

#[path = "browser_ui_tests/browser_model_tests.rs"]
mod browser_model_tests;
