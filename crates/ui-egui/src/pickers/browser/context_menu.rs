//! Context-menu integration is intentionally deferred during the gradients browser port.
//!
//! These inert callbacks preserve the browser adapter seam without bringing the separate
//! context-menu implementation into this change.

use crate::pickers::browser::asset_browser::{BrowserAction, GroupView, ItemContextMenuArgs, ItemView};
use crate::pickers::state::PresetUi;

pub(crate) fn draw_context_menu_target(_ui: &mut egui::Ui, _response: egui::Response, _compact: bool, _draw_menu: impl FnOnce(&mut egui::Ui)) {}

pub(crate) fn item_context_targets(item: &ItemView, group: &GroupView, _selected: &[(String, ItemView)]) -> Vec<(String, ItemView)> {
    vec![(group.name.clone(), item.clone())]
}

pub(crate) fn delete_item_actions(_targets: &[(String, ItemView)]) -> Vec<BrowserAction> {
    Vec::new()
}

pub(crate) fn move_item_actions(_targets: &[(String, ItemView)], _destination: &str) -> Vec<BrowserAction> {
    Vec::new()
}

pub(crate) fn begin_item_rename(_state: &mut PresetUi, _panel: &str, _targets: &[(String, ItemView)]) {}

pub(crate) fn standard_item_context_menu(_ui: &mut egui::Ui, _state: &mut PresetUi, _args: ItemContextMenuArgs<'_>, _events: &mut Vec<BrowserAction>) {}

pub(crate) fn standard_group_context_menu(_ui: &mut egui::Ui, _state: &mut PresetUi, _panel: &str, _group: &GroupView, _events: &mut Vec<BrowserAction>) {}

pub(crate) fn standard_nested_group_context_menu(
    _ui: &mut egui::Ui,
    _state: &mut PresetUi,
    _panel: &str,
    _group: &GroupView,
    _path: &[String],
    _events: &mut Vec<BrowserAction>,
) {
}

pub(crate) fn picker_context_menu(
    _ui: &mut egui::Ui,
    _panel: &str,
    _groups: &[GroupView],
    _selection: &crate::pickers::state::BrowserSelectionSnapshot,
    _events: &mut Vec<BrowserAction>,
) {
}
