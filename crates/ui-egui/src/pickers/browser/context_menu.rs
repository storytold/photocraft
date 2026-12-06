//! Context-menu rendering and policy shared by asset browsers.

#[cfg(test)]
use std::collections::BTreeSet;

use crate::pickers::browser::asset_browser::{BrowserAction, GroupView, ItemContextMenuArgs, ItemView};
use crate::pickers::browser::identity::PickerNodeIdentity;
use crate::pickers::browser::inline_rename::ItemRenameState;
use crate::pickers::browser::path_identity_model::{PickerBrowserHierarchy, PickerId};
use crate::pickers::state::PresetUi;

/// Attach a context menu, using a nested submenu when the browser is inside a compact picker menu.
pub(crate) fn draw_context_menu_target(ui: &mut egui::Ui, response: egui::Response, compact: bool, draw_menu: impl FnOnce(&mut egui::Ui)) {
    if compact {
        compact_context_menu_target(ui, response, draw_menu);
    } else {
        context_menu_target(response, draw_menu);
    }
}

fn compact_context_menu_target(ui: &mut egui::Ui, response: egui::Response, menu: impl FnOnce(&mut egui::Ui)) {
    // Compact pickers live inside an egui menu popup. A separate context popup is treated as
    // outside that parent and dismisses it. Use the same nested-SubMenu mechanism as the gear.
    let submenu_id = egui::containers::menu::SubMenu::id_from_widget_id(response.id);
    // Do not set `open_item` before calling `SubMenu::show`: MenuState validates that item
    // against the previous frame's visible submenu, so a newly requested submenu gets cleared.
    // Showing it on the right-click frame lets SubMenu register itself normally and persist.
    let right_clicked = response.secondary_clicked();
    let open = egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item == Some(submenu_id));
    if right_clicked || open {
        egui::containers::menu::SubMenu::new().show(ui, &response, menu);
    }
}

/// Generic actions returned by shared item and group context menus.
pub(crate) enum ContextMenuAction {
    Rename,
    Delete,
}

/// Selection-dependent labels, enabled states and targets shared by both browser menus.
pub(crate) struct SelectionMenuModel {
    pub(crate) rename_label: String,
    pub(crate) delete_label: String,
    pub(crate) rename_action: Option<BrowserAction>,
    pub(crate) delete_actions: Vec<BrowserAction>,
    pub(crate) export_items: Vec<String>,
}

impl SelectionMenuModel {
    pub(crate) fn new(asset: &str, selection: &crate::pickers::state::BrowserSelectionSnapshot) -> Self {
        let rename_count = selection.targets.len();
        let delete_actions = crate::pickers::browser::selection_operations::delete_selection(selection);
        let has_headers = selection.targets.iter().any(|target| {
            matches!(target, crate::pickers::browser::selection::SelectionTarget::Group(_) | crate::pickers::browser::selection::SelectionTarget::Folder { .. })
        });
        let has_cards = selection.targets.iter().any(|target| matches!(target, crate::pickers::browser::selection::SelectionTarget::Item { .. }));
        // Mixed selections intentionally use the asset plural, matching multiple-card wording.
        // Classify the user's selection rather than reduced delete actions: a selected group can
        // subsume selected descendants in the actual deletion operation.
        let mixed_selection = has_headers && has_cards;
        let plural = rename_count != 1;
        let plural_asset = if asset == "Brush" { "Brushes" } else { "" };
        let rename_label = if mixed_selection || !has_headers {
            format!("Rename {}…", if plural { if plural_asset.is_empty() { format!("{asset}s") } else { plural_asset.to_owned() } } else { asset.to_owned() })
        } else {
            format!("Rename Group{}…", if plural { "s" } else { "" })
        };
        let delete_label = if mixed_selection || !has_headers {
            format!("Delete {}…", if plural { if plural_asset.is_empty() { format!("{asset}s") } else { plural_asset.to_owned() } } else { asset.to_owned() })
        } else {
            format!("Delete Group{}…", if plural { "s" } else { "" })
        };
        let rename_action = crate::pickers::browser::selection_operations::rename_selection(selection);
        let export_items = crate::pickers::browser::selection_operations::export_selection(selection);

        Self { rename_label, delete_label, rename_action, delete_actions, export_items }
    }
}

/// Draw the selection-dependent actions shared by card, group, empty-space and panel menus.
/// Callers add only their surface-specific creation/import/export entries around this block.
pub(crate) fn selection_actions_menu(
    ui: &mut egui::Ui,
    asset: &str,
    selection: &crate::pickers::state::BrowserSelectionSnapshot,
    events: &mut Vec<BrowserAction>,
) {
    let menu = SelectionMenuModel::new(asset, selection);
    if crate::menu_keys::menu_item_button(ui, &menu.rename_label, menu.rename_action.is_some()).clicked() {
        if let Some(action) = menu.rename_action {
            events.push(action);
        }
        ui.close();
    }
    if crate::menu_keys::menu_item_button(ui, &menu.delete_label, !menu.delete_actions.is_empty()).clicked() {
        events.extend(menu.delete_actions);
        ui.close();
    }
}

/// Draw the picker-level menu on empty browser space. Selection actions are the same resolved
/// targets used by the docking panel menu, so right-click and panel-menu operations stay aligned.
pub(crate) fn picker_context_menu(
    ui: &mut egui::Ui,
    panel: &str,
    groups: &[GroupView],
    state: &PresetUi,
    selection: &crate::pickers::state::BrowserSelectionSnapshot,
    events: &mut Vec<BrowserAction>,
) {
    let Some(asset) = picker_context_menu_actions(ui, panel, selection, events) else {
        return;
    };
    ui.separator();
    picker_creation_actions_menu(ui, panel, asset, groups, selection, last_selected_swatch_target(state, panel), events);
    let move_targets = selection.selected_items.clone();
    if !move_targets.is_empty() {
        ui.separator();
        ui.menu_button(tl!("Move to"), |ui| {
            for destination in groups {
                if move_targets.iter().all(|(source, _)| source == &destination.name) {
                    continue;
                }
                if ui.button(destination.display_label()).clicked() {
                    events.extend(move_item_actions(&move_targets, &destination.name));
                    ui.close();
                }
            }
        });
    }
}

/// Render the leading action block shared by item, group and empty-space context menus.
fn picker_context_menu_actions(
    ui: &mut egui::Ui,
    panel: &str,
    selection: &crate::pickers::state::BrowserSelectionSnapshot,
    events: &mut Vec<BrowserAction>,
) -> Option<&'static str> {
    let Some((asset, plural, supports_append, supports_import, supports_export)) = (match panel {
        "gradients" => Some((tl!("Gradient"), tl!("Gradients"), true, true, true)),
        "patterns" => Some((tl!("Pattern"), tl!("Patterns"), true, true, true)),
        "swatches" => Some((tl!("Swatch"), tl!("Swatches"), true, true, true)),
        "brushes" | "brush-picker" => Some((tl!("Brush"), tl!("Brushes"), true, true, true)),
        "styles" => Some((tl!("Style"), tl!("Styles"), true, false, false)),
        "shapes" => Some((tl!("Shape"), tl!("Shapes"), true, false, false)),
        "toolPresets" => Some((tl!("Tool Preset"), tl!("Tool Presets"), false, false, false)),
        "cloneSource" => Some((tl!("Clone Source"), tl!("Clone Sources"), false, false, false)),
        _ => None,
    }) else {
        return None;
    };
    let menu = SelectionMenuModel::new(asset, selection);
    if crate::menu_keys::menu_item_button(ui, &format!("Append Default {plural}…"), supports_append).clicked() {
        events.push(BrowserAction::AppendDefault);
        ui.close();
    }
    if crate::menu_keys::menu_item_button(ui, &format!("Import {plural}…"), supports_import).clicked() {
        events.push(BrowserAction::Import);
        ui.close();
    }
    if crate::menu_keys::menu_item_button(ui, &format!("Export Selected {plural}…"), supports_export && !menu.export_items.is_empty()).clicked() {
        events.push(BrowserAction::ExportSelected(menu.export_items.clone()));
        ui.close();
    }
    if panel == "swatches" {
        if crate::menu_keys::menu_item_button(ui, tl!("Export Swatches for Exchange…"), true).clicked() {
            events.push(BrowserAction::ExportAll("ase".into()));
            ui.close();
        }
    }
    selection_actions_menu(ui, asset, selection, events);
    Some(asset)
}

/// Keep preset creation together after the selection-dependent actions on every context surface.
fn picker_creation_actions_menu(
    ui: &mut egui::Ui,
    panel: &str,
    asset: &str,
    _groups: &[GroupView],
    _selection: &crate::pickers::state::BrowserSelectionSnapshot,
    _fallback: Option<super::selection::SelectionTarget>,
    events: &mut Vec<BrowserAction>,
) {
    let enabled = !matches!(panel, "patterns" | "cloneSource");
    if !matches!(panel, "shapes" | "styles") && crate::menu_keys::menu_item_button(ui, &format!("New {asset} Preset…"), enabled).clicked() {
        if panel == "swatches" {
            crate::pickers::browser::popup_dialogs::request_new_preset(ui.ctx(), panel, asset);
        } else {
            events.push(BrowserAction::New);
        }
        ui.close();
    }
    if crate::menu_keys::menu_item_button(ui, &format!("New {asset} Group…"), true).clicked() {
        events.push(BrowserAction::NewGroup);
        ui.close();
    }
}

/// Draw a configurable item menu and return a request for the consumer to handle.
pub(crate) fn draw_item_context_menu(ui: &mut egui::Ui, rename_label: &str, delete_label: &str) -> Option<ContextMenuAction> {
    if ui.button(rename_label).clicked() {
        ui.close();
        return Some(ContextMenuAction::Rename);
    }
    if ui.button(delete_label).clicked() {
        ui.close();
        return Some(ContextMenuAction::Delete);
    }
    None
}

/// Draw a group's rename/delete menu.
pub(crate) fn draw_group_context_menu(ui: &mut egui::Ui, rename_label: &str, delete_label: &str) -> Option<ContextMenuAction> {
    if ui.button(rename_label).clicked() {
        ui.close();
        Some(ContextMenuAction::Rename)
    } else if ui.button(delete_label).clicked() {
        ui.close();
        Some(ContextMenuAction::Delete)
    } else {
        None
    }
}

/// Resolve the context-menu target set. Right-clicking one of the selected cards acts on the whole
/// selection; right-clicking an unselected card preserves the conventional single-card operation.
pub(crate) fn item_context_targets(item: &ItemView, group: &GroupView, selected: &[(String, ItemView)]) -> Vec<(String, ItemView)> {
    if selected
        .iter()
        .any(|(source_group, selected_item)| source_group == &group.name && selected_item.key == item.key && selected_item.group_path == item.group_path)
    {
        selected.to_vec()
    } else {
        vec![(group.name.clone(), item.clone())]
    }
}

pub(crate) fn delete_item_actions(targets: &[(String, ItemView)]) -> Vec<BrowserAction> {
    targets.iter().map(|(group, item)| BrowserAction::DeleteItem { group: group.clone(), group_path: item.group_path.clone(), key: item.key.clone() }).collect()
}

/// Projection data needed to expand a context-menu deletion to the active browser selection.
pub(super) struct BrowserDeleteContext<'a> {
    pub(super) hierarchy: &'a PickerBrowserHierarchy,
    pub(super) identities: &'a std::collections::BTreeMap<PickerId, PickerNodeIdentity>,
}

/// Resolve selected nodes to independent domain deletions, omitting descendants covered by a selected group.
#[cfg(test)]
pub(super) fn selected_delete_actions(selection: &BTreeSet<PickerId>, clicked: &PickerId, context: &BrowserDeleteContext<'_>) -> Option<Vec<BrowserAction>> {
    if !selection.contains(clicked) {
        return None;
    }
    let targets = crate::pickers::browser::selection::resolve_targets(selection, context.hierarchy, context.identities);
    let actions = crate::pickers::browser::selection_operations::delete_targets_actions(&targets);
    (!actions.is_empty()).then_some(actions)
}

pub(super) fn replace_selected_delete_actions(
    events: &mut Vec<BrowserAction>,
    start: usize,
    state: &PresetUi,
    panel: &str,
    clicked: &PickerId,
    context: &BrowserDeleteContext<'_>,
) {
    if !events.get(start..).is_some_and(|new_events| {
        new_events
            .iter()
            .any(|action| matches!(action, BrowserAction::DeleteItem { .. } | BrowserAction::DeleteGroup(_) | BrowserAction::DeleteNestedGroup { .. }))
    }) {
        return;
    }
    let Some(selection) = state.browser_selection.get(panel) else { return };
    if selection.contains(clicked) {
        let targets = crate::pickers::browser::selection::resolve_targets(selection, context.hierarchy, context.identities);
        let actions = crate::pickers::browser::selection_operations::delete_targets_actions(&targets);
        events.truncate(start);
        events.extend(actions);
    }
}

pub(crate) fn move_item_actions(targets: &[(String, ItemView)], destination: &str) -> Vec<BrowserAction> {
    targets.iter().filter(|(group, _)| group != destination).map(|(_, item)| BrowserAction::Move(item.key.clone(), destination.to_owned())).collect()
}

pub(crate) fn begin_item_rename(state: &mut PresetUi, panel: &str, targets: &[(String, ItemView)]) {
    let mut renames = targets.iter().map(|(group, item)| ItemRenameState {
        panel: panel.to_owned(),
        group: group.clone(),
        group_path: item.group_path.clone(),
        key: item.key.clone(),
        text: item.name.clone(),
        focused: false,
    });
    state.item_renaming = renames.next();
    state.item_rename_queue = renames.collect();
    state.renaming = state.item_renaming.as_ref().map(|rename| (panel.to_owned(), rename.key.clone(), rename.text.clone()));
}

/// Standard item-menu policy shared by preset panels and specialised adapters.
pub(crate) fn standard_item_context_menu(ui: &mut egui::Ui, state: &mut PresetUi, args: ItemContextMenuArgs<'_>, events: &mut Vec<BrowserAction>) {
    let ItemContextMenuArgs { panel, item, group, selected_items, .. } = args;
    let mut selection = state.browser_selection_snapshot.get(panel).cloned().unwrap_or_default();
    if selection.targets.is_empty() {
        for (group, item) in item_context_targets(item, group, selected_items) {
            selection.cards.push((group.clone(), item.key.clone()));
            selection.targets.push(super::selection::SelectionTarget::Item { group, path: item.group_path, key: item.key });
        }
    }
    if let Some(asset) = picker_context_menu_actions(ui, panel, &selection, events) {
        ui.separator();
        let event_count = events.len();
        picker_creation_actions_menu(ui, panel, asset, std::slice::from_ref(group), &selection, last_selected_swatch_target(state, panel), events);
        if events.len() > event_count && matches!(events.last(), Some(BrowserAction::New)) {
            state.browser_selection_snapshot.insert(panel.to_owned(), selection);
        }
    } else {
        let targets = item_context_targets(item, group, selected_items);
        let delete_label = if targets.len() > 1 { format!("{} ({})", tl!("Delete"), targets.len()) } else { tl!("Delete").to_string() };
        match draw_item_context_menu(ui, tl!("Rename…"), &delete_label) {
            Some(ContextMenuAction::Rename) => begin_item_rename(state, panel, &targets),
            Some(ContextMenuAction::Delete) => events.extend(delete_item_actions(&targets)),
            None => {}
        }
    }
}

/// Standard rename/delete policy for a nested folder header.
pub(crate) fn standard_nested_group_context_menu(
    ui: &mut egui::Ui,
    state: &mut PresetUi,
    panel: &str,
    group: &GroupView,
    group_path: &[String],
    events: &mut Vec<BrowserAction>,
) {
    match draw_group_context_menu(ui, tl!("Rename Group…"), tl!("Delete Group")) {
        Some(ContextMenuAction::Rename) => {
            let target = super::selection::SelectionTarget::Folder { group: group.name.clone(), path: group_path.to_vec() };
            let targets = state
                .browser_selection_snapshot
                .get(panel)
                .filter(|selection| selection.targets.contains(&target))
                .map(|selection| selection.targets.clone())
                .unwrap_or_else(|| vec![target]);
            events.push(BrowserAction::BeginRenameSelection { targets });
        }
        Some(ContextMenuAction::Delete) => events.push(BrowserAction::DeleteNestedGroup { group: group.name.clone(), group_path: group_path.to_vec() }),
        None => {}
    }
}

/// Standard group-menu policy shared by preset panels and specialised adapters.
pub(crate) fn standard_group_context_menu(ui: &mut egui::Ui, state: &mut PresetUi, panel: &str, group: &GroupView, events: &mut Vec<BrowserAction>) {
    let mut selection = state.browser_selection_snapshot.get(panel).cloned().unwrap_or_default();
    if selection.targets.is_empty() {
        selection.targets.push(super::selection::SelectionTarget::Group(group.name.clone()));
    }
    if let Some(asset) = picker_context_menu_actions(ui, panel, &selection, events) {
        ui.separator();
        let event_count = events.len();
        picker_creation_actions_menu(ui, panel, asset, std::slice::from_ref(group), &selection, last_selected_swatch_target(state, panel), events);
        if events.len() > event_count && matches!(events.last(), Some(BrowserAction::New)) {
            state.browser_selection_snapshot.insert(panel.to_owned(), selection);
        }
    } else {
        match draw_group_context_menu(ui, tl!("Rename Group…"), tl!("Delete Group")) {
            Some(ContextMenuAction::Rename) => {
                let target = super::selection::SelectionTarget::Group(group.name.clone());
                let targets = state
                    .browser_selection_snapshot
                    .get(panel)
                    .filter(|selection| selection.targets.contains(&target))
                    .map(|selection| selection.targets.clone())
                    .unwrap_or_else(|| vec![target]);
                events.push(BrowserAction::BeginRenameSelection { targets });
            }
            Some(ContextMenuAction::Delete) => events.push(BrowserAction::DeleteGroup(group.name.clone())),
            None => {}
        }
    }
}

fn last_selected_swatch_target(state: &PresetUi, panel: &str) -> Option<super::selection::SelectionTarget> {
    if panel != "swatches" {
        return None;
    }
    state.selected.get(panel).and_then(|key| {
        state.selected_group.get(panel).map(|group| super::selection::SelectionTarget::Item {
            group: group.clone(),
            path: state.selected_group_path.get(panel).cloned().unwrap_or_default(),
            key: key.clone(),
        })
    })
}

/// Attach a consumer-provided context menu to an egui response.
pub(crate) fn context_menu_target(resp: egui::Response, menu: impl FnOnce(&mut egui::Ui)) {
    let _ = resp.context_menu(menu);
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use egui::vec2;
    use egui_kittest::{
        Harness,
        kittest::{NodeT, Queryable},
    };

    use super::picker_context_menu;
    use crate::pickers::browser::asset_browser::{BrowserAction, GroupView, ItemView};
    use crate::pickers::state::PresetUi;

    fn assert_standard_context_menu_template(harness: &Harness<'_>) {
        let labels = [
            "Append Default Gradients…",
            "Import Gradients…",
            "Export Selected Gradients…",
            "Rename Gradients…",
            "Delete Gradients…",
            "New Gradient Preset…",
            "New Gradient Group…",
        ];
        let mut previous_bottom = None;
        for label in labels {
            let rect = harness.get_by_label(label).rect();
            if let Some(bottom) = previous_bottom {
                assert!(rect.top() >= bottom, "{label} must follow the previous context-menu entry");
            }
            previous_bottom = Some(rect.bottom());
        }
        let row_gap = harness.get_by_label("Import Gradients…").rect().top() - harness.get_by_label("Append Default Gradients…").rect().bottom();
        let section_gap = harness.get_by_label("New Gradient Preset…").rect().top() - harness.get_by_label("Delete Gradients…").rect().bottom();
        assert!(section_gap > row_gap, "creation actions must follow a separator");
        assert!(harness.query_by_label("Move to").is_none(), "card and group menus do not include the empty-space Move to action");
    }

    #[test]
    fn patterns_context_menu_renders_pattern_import_and_export_actions() {
        let groups = Vec::new();
        let selection = crate::pickers::state::BrowserSelectionSnapshot::default();
        let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
            ui.menu_button("Picker", |ui| {
                picker_context_menu(ui, "patterns", &groups, &PresetUi::default(), &selection, &mut Vec::new());
            });
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        harness.get_by_label("Picker").click();
        harness.run_steps(2);

        for label in [
            "Append Default Patterns…",
            "Import Patterns…",
            "Export Selected Patterns…",
            "Rename Patterns…",
            "Delete Patterns…",
            "New Pattern Preset…",
            "New Pattern Group…",
        ] {
            assert!(harness.query_by_label(label).is_some(), "missing Patterns context-menu entry: {label}");
        }
        assert!(!harness.get_by_label("Append Default Patterns…").accesskit_node().is_disabled());
        assert!(harness.get_by_label("Export Selected Patterns…").accesskit_node().is_disabled());
        assert!(harness.get_by_label("New Pattern Preset…").accesskit_node().is_disabled());
    }

    #[test]
    fn styles_and_shapes_context_menus_share_the_patterns_action_structure() {
        for (panel, singular, plural) in [("styles", "Style", "Styles"), ("shapes", "Shape", "Shapes")] {
            let groups = Vec::new();
            let selection = crate::pickers::state::BrowserSelectionSnapshot::default();
            let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
                ui.menu_button("Picker", |ui| {
                    picker_context_menu(ui, panel, &groups, &PresetUi::default(), &selection, &mut Vec::new());
                });
            });
            crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
            harness.run_steps(2);
            harness.get_by_label("Picker").click();
            harness.run_steps(2);

            for label in [
                format!("Append Default {plural}…"),
                format!("Import {plural}…"),
                format!("Export Selected {plural}…"),
                format!("Rename {plural}…"),
                format!("Delete {plural}…"),
                format!("New {singular} Group…"),
            ] {
                assert!(harness.query_by_label(&label).is_some(), "missing {panel} context-menu entry: {label}");
            }
            if panel == "shapes" {
                assert!(harness.query_by_label("New Shape Preset…").is_none(), "Shapes does not offer preset creation in its context menu");
            } else {
                assert!(harness.query_by_label("New Style Preset…").is_none(), "Styles does not offer preset creation in its context menu");
            }
            assert!(!harness.get_by_label(&format!("Append Default {plural}…")).accesskit_node().is_disabled());
            assert!(harness.get_by_label(&format!("Import {plural}…")).accesskit_node().is_disabled());
            assert!(harness.get_by_label(&format!("Export Selected {plural}…")).accesskit_node().is_disabled());
        }
    }

    #[test]
    fn swatches_context_menu_has_append_selected_export_and_exchange_actions() {
        let groups = vec![GroupView {
            label: String::new(),
            name: "Basics".into(),
            root_only: false,
            items: vec![ItemView { key: "Black".into(), name: "Black".into(), group_path: Vec::new() }],
        }];
        let selected = ItemView { key: "Black".into(), name: "Black".into(), group_path: Vec::new() };
        let selection = crate::pickers::state::BrowserSelectionSnapshot {
            contains_selected_card: true,
            contains_card: true,
            selected_items: vec![("Basics".into(), selected)],
            selected_cards: vec![("Basics".into(), "Black".into())],
            cards: vec![("Basics".into(), "Black".into())],
            targets: vec![crate::pickers::browser::selection::SelectionTarget::Item { group: "Basics".into(), path: Vec::new(), key: "Black".into() }],
            ..Default::default()
        };
        let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
            ui.menu_button("Picker", |ui| {
                picker_context_menu(ui, "swatches", &groups, &PresetUi::default(), &selection, &mut Vec::new());
            });
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        harness.get_by_label("Picker").click();
        harness.run_steps(2);

        let append = harness.get_by_label("Append Default Swatches…").rect();
        let selected = harness.get_by_label("Export Selected Swatches…").rect();
        let exchange = harness.get_by_label("Export Swatches for Exchange…").rect();
        assert!(selected.top() >= append.bottom(), "selected export follows append");
        assert!(exchange.top() >= selected.bottom(), "Exchange export follows selected export");
        assert!(!harness.get_by_label("Append Default Swatches…").accesskit_node().is_disabled());
        assert!(!harness.get_by_label("Export Selected Swatches…").accesskit_node().is_disabled());
        assert!(!harness.get_by_label("Export Swatches for Exchange…").accesskit_node().is_disabled());
        assert!(!harness.get_by_label("New Swatch Preset…").accesskit_node().is_disabled());
        assert!(harness.query_by_label("Export Swatches…").is_none());
    }

    #[test]
    fn selection_menu_labels_follow_selected_target_composition() {
        use super::SelectionMenuModel;
        use crate::pickers::browser::selection::SelectionTarget as Target;
        use crate::pickers::state::BrowserSelectionSnapshot;

        let item = |key: &str| Target::Item { group: "Basics".into(), path: Vec::new(), key: key.into() };
        let group = |name: &str| Target::Group(name.into());
        let cases = [
            (vec![item("one")], "Rename Gradient\u{2026}", "Delete Gradient\u{2026}"),
            (vec![item("one"), item("two")], "Rename Gradients\u{2026}", "Delete Gradients\u{2026}"),
            (vec![item("one")], "Rename Brush\u{2026}", "Delete Brush\u{2026}"),
            (vec![item("one"), item("two")], "Rename Brushes\u{2026}", "Delete Brushes\u{2026}"),
            (vec![group("Basics")], "Rename Group\u{2026}", "Delete Group\u{2026}"),
            (vec![group("Basics"), group("Grays")], "Rename Groups\u{2026}", "Delete Groups\u{2026}"),
            (vec![item("one"), group("Grays")], "Rename Gradients\u{2026}", "Delete Gradients\u{2026}"),
        ];

        for (targets, rename, delete) in cases {
            let selection = BrowserSelectionSnapshot { targets, ..Default::default() };
            let asset = if rename.contains("Brush") { "Brush" } else { "Gradient" };
            let menu = SelectionMenuModel::new(asset, &selection);
            assert_eq!(menu.rename_label, rename);
            assert_eq!(menu.delete_label, delete);
        }
    }

    #[test]
    fn standard_item_context_menu_renders_the_complete_context_template() {
        use super::standard_item_context_menu;
        use crate::pickers::browser::asset_browser::ItemContextMenuArgs;
        use crate::pickers::state::PresetUi;

        let item = ItemView { key: "one".into(), name: "One".into(), group_path: Vec::new() };
        let group = GroupView {
            label: String::new(), name: "Basics".into(), root_only: false, items: vec![item.clone()] };
        let group_names = vec!["Basics".into(), "Grays".into()];
        let selected_items = vec![("Basics".into(), item.clone())];
        let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
            ui.menu_button("Picker", |ui| {
                standard_item_context_menu(
                    ui,
                    &mut PresetUi::default(),
                    ItemContextMenuArgs { panel: "gradients", item: &item, group: &group, group_names: &group_names, selected_items: &selected_items },
                    &mut Vec::new(),
                );
            });
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        harness.get_by_label("Picker").click();
        harness.run_steps(2);

        assert_standard_context_menu_template(&harness);
    }

    #[test]
    fn brush_item_context_menu_uses_shared_import_export_and_selection_labels() {
        use super::standard_item_context_menu;
        use crate::pickers::browser::asset_browser::ItemContextMenuArgs;
        use crate::pickers::state::PresetUi;

        let item = ItemView { key: "one".into(), name: "One".into(), group_path: Vec::new() };
        let group = GroupView {
            label: String::new(), name: "Basics".into(), root_only: false, items: vec![item.clone()] };
        let selected_items = vec![("Basics".into(), item.clone())];
        let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
            ui.menu_button("Picker", |ui| {
                standard_item_context_menu(
                    ui,
                    &mut PresetUi::default(),
                    ItemContextMenuArgs { panel: "brushes", item: &item, group: &group, group_names: &["Basics".into()], selected_items: &selected_items },
                    &mut Vec::new(),
                );
            });
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        harness.get_by_label("Picker").click();
        harness.run_steps(2);

        for label in [
            "Append Default Brushes…",
            "Import Brushes…",
            "Export Selected Brushes…",
            "Rename Brush…",
            "Delete Brush…",
            "New Brush Preset…",
            "New Brush Group…",
        ] {
            assert!(harness.query_by_label(label).is_some(), "missing brush context-menu entry: {label}");
        }
        assert!(!harness.get_by_label("Append Default Brushes…").accesskit_node().is_disabled());
        assert!(!harness.get_by_label("Import Brushes…").accesskit_node().is_disabled());
        assert!(!harness.get_by_label("Export Selected Brushes…").accesskit_node().is_disabled());
        assert!(!harness.get_by_label("Rename Brush…").accesskit_node().is_disabled());
    }

    #[test]
    fn standard_group_context_menu_renders_the_complete_context_template() {
        use super::standard_group_context_menu;
        use crate::pickers::state::PresetUi;

        let group = GroupView {
            label: String::new(), name: "Basics".into(), root_only: false, items: Vec::new() };
        let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
            ui.menu_button("Picker", |ui| {
                standard_group_context_menu(ui, &mut PresetUi::default(), "gradients", &group, &mut Vec::new());
            });
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        harness.get_by_label("Picker").click();
        harness.run_steps(2);

        assert_standard_context_menu_template(&harness);
    }

    #[test]
    fn brush_group_context_menu_queues_the_shared_rename_dialog_action() {
        let group = GroupView {
            label: String::new(), name: "Basics".into(), root_only: false, items: Vec::new() };
        let events = Rc::new(RefCell::new(Vec::new()));
        let captured = Rc::clone(&events);
        let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
            ui.menu_button("Picker", |ui| {
                super::standard_group_context_menu(ui, &mut PresetUi::default(), "brushes", &group, &mut captured.borrow_mut());
            });
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        harness.get_by_label("Picker").click();
        harness.run_steps(2);
        harness.get_by_label("Rename Group…").click();
        harness.run_steps(2);

        assert!(
            matches!(events.borrow().as_slice(), [BrowserAction::BeginRenameSelection { targets }] if targets == &[super::super::selection::SelectionTarget::Group("Basics".into())])
        );
    }

    #[test]
    fn brush_group_context_menu_opens_the_shared_rename_dialog_with_the_existing_name() {
        let group = GroupView {
            label: String::new(), name: "Basics".into(), root_only: false, items: Vec::new() };
        let events = Rc::new(RefCell::new(Vec::new()));
        let captured = Rc::clone(&events);
        let mut state = PresetUi::default();
        let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
            ui.menu_button("Picker", |ui| {
                super::standard_group_context_menu(ui, &mut state, "brushes", &group, &mut captured.borrow_mut());
            });
            let mut paint = |_: &egui::Ui, _: egui::Rect, _: usize, _: usize, _: crate::pickers::browser::asset_browser::ItemPaintState| {};
            super::super::popup_dialogs::show_rename_selection_dialog(ui, "brushes", std::slice::from_ref(&group), &mut captured.borrow_mut(), &mut paint);
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        harness.get_by_label("Picker").click();
        harness.run_steps(2);
        harness.get_by_label("Rename Group…").click();
        harness.run_steps(4);

        assert!(harness.query_by_label("Name").is_some(), "the context-menu action opens the shared group editor");
        harness.get_by_label("OK").click();
        harness.run_steps(3);
        assert!(matches!(events.borrow().last(), Some(BrowserAction::RenameGroup(group, name)) if group == "Basics" && name == "Basics"));
    }

    #[test]
    fn gradient_context_menu_orders_all_actions_and_dispatches_import() {
        let groups = vec![
            GroupView {
            label: String::new(), name: "Basics".into(), root_only: false, items: Vec::new() },
            GroupView {
            label: String::new(), name: "Grays".into(), root_only: false, items: Vec::new() },
        ];
        let items = vec![
            ("Basics".into(), ItemView { key: "one".into(), name: "One".into(), group_path: Vec::new() }),
            ("Basics".into(), ItemView { key: "two".into(), name: "Two".into(), group_path: Vec::new() }),
        ];
        let selection = crate::pickers::browser::selection::BrowserSelection {
            contains_card: true,
            contains_selected_card: true,
            selected_cards: vec![("Basics".into(), "one".into()), ("Basics".into(), "two".into())],
            cards: vec![("Basics".into(), "one".into()), ("Basics".into(), "two".into())],
            selected_items: items,
            targets: vec![
                crate::pickers::browser::selection::SelectionTarget::Item { group: "Basics".into(), path: Vec::new(), key: "one".into() },
                crate::pickers::browser::selection::SelectionTarget::Item { group: "Basics".into(), path: Vec::new(), key: "two".into() },
            ],
            ..Default::default()
        };
        let events = Rc::new(RefCell::new(Vec::new()));
        let captured = Rc::clone(&events);
        let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
            ui.menu_button("Picker", |ui| {
                picker_context_menu(ui, "gradients", &groups, &PresetUi::default(), &selection, &mut captured.borrow_mut());
            });
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        harness.get_by_label("Picker").click();
        harness.run_steps(2);

        let labels = [
            "Append Default Gradients…",
            "Import Gradients…",
            "Export Selected Gradients…",
            "Rename Gradients…",
            "Delete Gradients…",
            "New Gradient Preset…",
            "New Gradient Group…",
        ];
        let mut previous_bottom = None;
        for label in labels {
            let rect = harness.get_by_label(label).rect();
            if let Some(bottom) = previous_bottom {
                assert!(rect.top() >= bottom, "{label} is out of order");
            }
            previous_bottom = Some(rect.bottom());
        }
        let move_rect = harness.get_by_label("Move to ⏵").rect();
        assert!(move_rect.top() >= previous_bottom.unwrap(), "Move to must be the final action");
        let row_gap = harness.get_by_label("Import Gradients…").rect().top() - harness.get_by_label("Append Default Gradients…").rect().bottom();
        let section_gap = harness.get_by_label("New Gradient Preset…").rect().top() - harness.get_by_label("Delete Gradients…").rect().bottom();
        assert!(section_gap > row_gap, "creation actions must follow a separator");
        let move_gap = move_rect.top() - harness.get_by_label("New Gradient Group…").rect().bottom();
        assert!(move_gap > row_gap, "Move to must follow a separator");

        harness.get_by_label("Import Gradients…").click();
        harness.run_steps(2);
        assert!(matches!(events.borrow().as_slice(), [BrowserAction::Import]));

        harness.get_by_label("Picker").click();
        harness.run_steps(2);
        harness.get_by_label("Export Selected Gradients…").click();
        harness.run_steps(2);
        assert!(matches!(events.borrow().as_slice(), [BrowserAction::Import, BrowserAction::ExportSelected(names)] if names == &["one", "two"]));

        harness.get_by_label("Picker").click();
        harness.run_steps(2);
        harness.get_by_label("Move to ⏵").click();
        harness.run_steps(2);
        harness.get_by_label("Grays").click();
        harness.run_steps(2);
        assert!(matches!(events.borrow().as_slice(), [
            BrowserAction::Import,
            BrowserAction::ExportSelected(_),
            BrowserAction::Move(one, destination),
            BrowserAction::Move(two, destination_again),
        ] if one == "one" && two == "two" && destination == "Grays" && destination_again == "Grays"));
    }

    #[test]
    fn group_context_menu_uses_group_singular_plural_labels() {
        let groups = vec![GroupView {
            label: String::new(), name: "Basics".into(), root_only: false, items: Vec::new() }];
        let selection = crate::pickers::browser::selection::BrowserSelection {
            groups: vec!["Basics".into(), "Grays".into()],
            contains_group: true,
            targets: vec![
                crate::pickers::browser::selection::SelectionTarget::Group("Basics".into()),
                crate::pickers::browser::selection::SelectionTarget::Group("Grays".into()),
            ],
            ..Default::default()
        };
        let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
            ui.menu_button("Picker", |ui| {
                picker_context_menu(ui, "gradients", &groups, &PresetUi::default(), &selection, &mut Vec::new());
            });
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        harness.get_by_label("Picker").click();
        harness.run_steps(2);
        assert!(harness.query_by_label("Rename Groups…").is_some());
        assert!(harness.query_by_label("Delete Groups…").is_some());
        assert!(harness.query_by_label("Rename Group…").is_none());
    }

    #[test]
    fn single_group_context_menu_uses_singular_labels() {
        let groups = vec![GroupView {
            label: String::new(), name: "Basics".into(), root_only: false, items: Vec::new() }];
        let selection = crate::pickers::browser::selection::BrowserSelection {
            groups: vec!["Basics".into()],
            contains_group: true,
            targets: vec![crate::pickers::browser::selection::SelectionTarget::Group("Basics".into())],
            ..Default::default()
        };
        let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
            ui.menu_button("Picker", |ui| {
                picker_context_menu(ui, "gradients", &groups, &PresetUi::default(), &selection, &mut Vec::new());
            });
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        harness.get_by_label("Picker").click();
        harness.run_steps(2);
        assert!(harness.query_by_label("Rename Group…").is_some());
        assert!(harness.query_by_label("Delete Group…").is_some());
    }

    #[test]
    fn mixed_card_and_group_selection_keeps_group_and_card_actions() {
        let groups =
            vec![GroupView {
            label: String::new(), name: "A".into(), root_only: false, items: Vec::new() }, GroupView {
            label: String::new(), name: "B".into(), root_only: false, items: Vec::new() }];
        let summary = crate::pickers::browser::selection::BrowserSelection {
            contains_selected_card: true,
            contains_card: true,
            contains_group: true,
            selected_cards: vec![("A".into(), "one".into())],
            cards: vec![("A".into(), "one".into())],
            groups: vec!["B".into()],
            selected_items: vec![("A".into(), ItemView { key: "one".into(), name: "One".into(), group_path: Vec::new() })],
            targets: vec![
                crate::pickers::browser::selection::SelectionTarget::Group("B".into()),
                crate::pickers::browser::selection::SelectionTarget::Item { group: "A".into(), path: Vec::new(), key: "one".into() },
            ],
            ..Default::default()
        };
        let mut harness = Harness::builder().with_size(vec2(520.0, 420.0)).build_ui(|ui| {
            ui.menu_button("Picker", |ui| {
                picker_context_menu(ui, "gradients", &groups, &PresetUi::default(), &summary, &mut Vec::new());
            });
        });
        crate::PhotocraftApp::setup_context(&harness.ctx, crate::theme::ThemeKind::ProMedium);
        harness.run_steps(2);
        harness.get_by_label("Picker").click();
        harness.run_steps(2);

        assert!(harness.query_by_label("Rename Gradients…").is_some());
        assert!(harness.query_by_label("Delete Gradients…").is_some());
        assert!(harness.query_by_label("Rename Groups…").is_none());
    }

    #[test]
    fn mixed_gradient_selection_deletes_selected_group_and_uncovered_card() {
        use std::collections::{BTreeMap, BTreeSet};

        use super::{BrowserDeleteContext, selected_delete_actions};
        use crate::pickers::browser::identity::PickerNodeIdentity;
        use crate::pickers::browser::path_identity_model::{HierarchyNode, PickerBrowserHierarchy, PickerId};

        let group_a = PickerId::group("A");
        let card_a = PickerId::item("A", "gradient-a");
        let group_b = PickerId::group("B");
        let card_b = PickerId::item("B", "gradient-b");
        let hierarchy = PickerBrowserHierarchy::new(vec![
            HierarchyNode::group(group_a.clone(), vec![HierarchyNode::item(card_a.clone())]),
            HierarchyNode::group(group_b.clone(), vec![HierarchyNode::item(card_b.clone())]),
        ])
        .unwrap();
        let identities = BTreeMap::from([
            (group_a.clone(), PickerNodeIdentity::Group("A".into())),
            (card_a.clone(), PickerNodeIdentity::Item { group: "A".into(), key: "gradient-a".into() }),
            (group_b.clone(), PickerNodeIdentity::Group("B".into())),
            (card_b.clone(), PickerNodeIdentity::Item { group: "B".into(), key: "gradient-b".into() }),
        ]);
        let selection = BTreeSet::from([card_b, group_b, card_a.clone()]);
        let context = BrowserDeleteContext { hierarchy: &hierarchy, identities: &identities };

        let actions = selected_delete_actions(&selection, &card_a, &context).unwrap();

        assert!(matches!(actions.as_slice(), [
            BrowserAction::DeleteItem { group, key, .. },
            BrowserAction::DeleteGroup(group_b),
        ] if group == "A" && key == "gradient-a" && group_b == "B"));
    }
}
