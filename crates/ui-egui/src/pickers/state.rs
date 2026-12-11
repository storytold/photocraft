//! Persistent and transient state shared by preset pickers and floating preset panels.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub(crate) use super::browser::data::HierarchyOrderEntry;
use super::browser::data::PickerBrowserData;
pub(crate) use super::browser::data::escape_hierarchy_key_part;
pub(crate) use super::browser::inline_rename::{InlineGroupRenameState, ItemRenameState};
#[cfg(test)]
pub(crate) use super::browser::path_identity_model::MAX_GROUP_DEPTH;

/// Shared asset-picker presentation. Dimensions include the two-pixel card border.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum PickerDisplayMode {
    TextOnly,
    #[default]
    SmallThumbnail,
    TinyThumbnail,
    LargeThumbnail,
    SmallList,
    LargeList,
}

impl PickerDisplayMode {
    pub(crate) const ALL: [Self; 5] = [Self::TextOnly, Self::SmallThumbnail, Self::LargeThumbnail, Self::SmallList, Self::LargeList];

    pub(crate) fn uses_list_layout(self) -> bool {
        matches!(self, Self::TextOnly | Self::SmallList | Self::LargeList)
    }

    pub(crate) fn is_list(self) -> bool {
        matches!(self, Self::TextOnly | Self::SmallList | Self::LargeList)
    }

    pub(crate) fn item_height(self) -> f32 {
        match self {
            Self::TextOnly | Self::SmallList => 20.0,
            Self::SmallThumbnail => 32.0,
            Self::TinyThumbnail => 24.0,
            Self::LargeList => 34.0,
            Self::LargeThumbnail => 64.0,
        }
    }

    pub(crate) fn list_width(self) -> Option<f32> {
        match self {
            Self::SmallList => Some(198.0),
            Self::TextOnly => Some(180.0),
            Self::LargeList => Some(247.0),
            _ => None,
        }
    }
}

/// Compatibility name for the browser-selection projection. Canonical opaque IDs live in
/// `browser_selection`; this cache is rebuilt from the current hierarchy and may temporarily hold
/// a context-menu fallback for an unselected hit target. It is invalidated when item identities
/// change rather than being patched independently.
pub(crate) type BrowserSelectionSnapshot = super::browser::selection::BrowserSelection;

/// Panel state (serde, so the control channel can read and drive it).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetUi {
    /// Floating panels.
    #[serde(default)]
    pub gradients: bool,
    #[serde(default)]
    pub swatches: bool,
    #[serde(default)]
    pub patterns: bool,
    pub styles: bool,
    pub shapes: bool,
    pub tool_presets: bool,
    pub clone_source: bool,
    /// Brush-picker card presentation. Rendering remains brush-adapter-specific; its preferences
    /// live with the common picker state so the browser has one persistence owner.
    #[serde(default, rename = "brushPicker", skip_serializing_if = "BrushPickerView::is_default")]
    pub brush_picker: BrushPickerView,
    /// Thumbnail size per panel (px; the minimum shows a list).
    pub sizes: BTreeMap<String, f32>,
    /// Optional custom grid-cell size for consumers with variable-size card painters.
    /// Transient geometry only; each adapter refreshes its value before drawing.
    #[serde(skip)]
    pub(crate) custom_item_sizes: BTreeMap<String, egui::Vec2>,
    /// Explicit shared display mode per asset picker. Missing values retain legacy sizing.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) display_modes: BTreeMap<String, PickerDisplayMode>,
    /// Whether list modes use fixed-width, column-major wrapping. Missing preferences default to on.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) wrap_list: BTreeMap<String, bool>,
    /// Legacy compact-picker initialization markers, retained only to migrate old disclosure defaults.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) initialized_browsers: BTreeSet<String>,
    /// Selected preset per panel (by name / pattern id).
    pub selected: BTreeMap<String, String>,
    /// Owning root group for selections made by the shared browser. Missing entries preserve
    /// legacy key-only selection behavior for older persisted state and non-browser callers.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub selected_group: BTreeMap<String, String>,
    /// Nested folder path for a browser selection. Missing entries preserve legacy key-only state.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub selected_group_path: BTreeMap<String, Vec<String>>,
    /// Multi-selection owned by the shared browser. Transient because domain adapters still own
    /// the active preset used by commands; these identities describe only the visible UI selection.
    #[serde(skip)]
    pub(crate) browser_selection: BTreeMap<String, std::collections::BTreeSet<crate::pickers::browser::path_identity_model::PickerId>>,
    /// Derived domain-facing view for menus and batch operations. Never persisted; browser IDs
    /// remain the canonical selection and this projection is rebuilt against the live hierarchy.
    #[serde(skip)]
    pub(crate) browser_selection_snapshot: BTreeMap<String, BrowserSelectionSnapshot>,
    #[serde(skip)]
    pub(crate) browser_selection_anchor: BTreeMap<String, crate::pickers::browser::path_identity_model::PickerId>,
    /// Tool Presets: Current Tool Only.
    pub current_tool_only: bool,
    /// Custom Shape tool: the shape it draws.
    pub custom_shape: String,
    /// Ordered group/card membership, parent relationships and group-open state. Flattened to
    /// preserve the pre-existing top-level serialized `PresetUi` fields.
    #[serde(flatten)]
    pub(crate) layout: PickerBrowserData,
    /// Visibility of the search row per picker. Missing entries default to visible.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub search_visible: BTreeMap<String, bool>,
    /// Case-insensitive asset-name filter per picker.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub search: BTreeMap<String, String>,
    /// Recently selected asset identities, newest first, shared by every picker adapter.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) recent_items: BTreeMap<String, Vec<RecentPickerItem>>,
    /// Visibility of the recent-items strip per picker. Missing entries default to visible.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) recents_visible: BTreeMap<String, bool>,
    /// Legacy rename projection retained for compatibility at the control-channel boundary.
    /// Internal picker UI and workflows use the typed rename states below.
    #[serde(skip)]
    pub renaming: Option<(String, String, String)>,
    /// Typed item rename target; the legacy tuple above remains for external/legacy callers.
    #[serde(skip)]
    pub(crate) item_renaming: Option<ItemRenameState>,
    /// Remaining targets for a sequential multi-item rename. The browser edits one target at a time.
    #[serde(skip)]
    pub(crate) item_rename_queue: Vec<ItemRenameState>,
    /// Active inline group rename shared by root and nested group headers.
    #[serde(skip)]
    pub(crate) inline_group_renaming: Option<InlineGroupRenameState>,
    /// One-shot picker operation errors shown in the shared modal layer.
    #[serde(skip)]
    pub(crate) pending_error_dialogs: BTreeMap<String, String>,
}

/// Asset-neutral identity retained by the shared recent-items strip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RecentPickerItem {
    pub(crate) group: String,
    pub(crate) group_path: Vec<String>,
    pub(crate) key: String,
}

pub(crate) const MAX_RECENT_PICKER_ITEMS: usize = 15;

impl PresetUi {
    /// Keep persisted order and selected/recent keys in sync with a name-addressed engine rename.
    /// Browser IDs are transient and are cleared so the next projection assigns the renamed item
    /// a fresh opaque ID without retaining a stale selection token.
    pub(crate) fn rename_item_key(&mut self, from: &str, to: &str) {
        self.layout.rename_item_key(from, to);
        for key in self.selected.values_mut() {
            if key.as_str() == from {
                *key = to.to_owned();
            }
        }
        for recent in self.recent_items.values_mut() {
            for item in recent {
                if item.key == from {
                    item.key = to.to_owned();
                }
            }
        }
        if let Some(rename) = &mut self.item_renaming
            && rename.key == from
        {
            rename.key = to.to_owned();
        }
        if let Some((_, key, _)) = &mut self.renaming
            && key == from
        {
            *key = to.to_owned();
        }
        for rename in &mut self.item_rename_queue {
            if rename.key == from {
                rename.key = to.to_owned();
            }
        }
        let panels = self.browser_selection.keys().chain(self.browser_selection_snapshot.keys()).cloned().collect::<BTreeSet<_>>();
        for panel in panels {
            self.clear_browser_selection(&panel);
        }
    }

    /// Remove deleted item keys from every panel's saved order and transient selection state.
    pub(crate) fn delete_item_key(&mut self, key: &str) {
        self.layout.delete_item_key(key);
        self.selected.retain(|_, selected| selected.as_str() != key);
        for recent in self.recent_items.values_mut() {
            recent.retain(|item| item.key != key);
        }
        if self.item_renaming.as_ref().is_some_and(|rename| rename.key == key) {
            self.item_renaming = None;
        }
        self.item_rename_queue.retain(|rename| rename.key != key);
        if self.renaming.as_ref().is_some_and(|(_, selected, _)| selected == key) {
            self.renaming = None;
        }
        let panels = self.browser_selection.keys().chain(self.browser_selection_snapshot.keys()).cloned().collect::<BTreeSet<_>>();
        for panel in panels {
            self.clear_browser_selection(&panel);
        }
    }

    pub(crate) fn recents_visible(&self, panel: &str) -> bool {
        self.recents_visible.get(panel).copied().unwrap_or(true)
    }

    pub(crate) fn record_recent_item(&mut self, panel: &str, group: &str, group_path: &[String], key: &str) {
        let items = self.recent_items.entry(panel.to_owned()).or_default();
        items.retain(|item| item.group != group || item.group_path != group_path || item.key != key);
        items.insert(0, RecentPickerItem { group: group.to_owned(), group_path: group_path.to_vec(), key: key.to_owned() });
        items.truncate(MAX_RECENT_PICKER_ITEMS);
    }

    pub(crate) fn reorder_recent_items(&mut self, panel: &str, from: usize, to: usize) {
        let Some(items) = self.recent_items.get_mut(panel) else { return };
        if from >= items.len() || to >= items.len() || from == to {
            return;
        }
        let item = items.remove(from);
        items.insert(to, item);
    }
}

/// Brush adapter presentation options stored alongside the shared asset-browser state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BrushPickerView {
    pub show_name: bool,
    pub show_stroke: bool,
    pub show_tip: bool,
    pub scale: f32,
}

impl Default for BrushPickerView {
    fn default() -> Self {
        Self { show_name: true, show_stroke: false, show_tip: true, scale: 1.0 }
    }
}

impl BrushPickerView {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

/// Preferences key for the shared picker-browser state. The browser hierarchy lives in `UiState`
/// for the control channel, but that state is not itself part of the preferences file.
const PERSISTED_PICKER_UI: &str = "pickerBrowserUi";

/// Save the serializable picker-browser state after pointer gestures finish. This covers every
/// adapter using the shared browser, including reorder and nesting operations.
pub(crate) fn persist(app: &mut crate::PhotocraftApp, ctx: &egui::Context) {
    if ctx.input(|input| input.pointer.any_down()) {
        return;
    }
    let Ok(now) = serde_json::to_value(&app.ui.presets_ui) else { return };
    if app.session.prefs().dialogs.get(PERSISTED_PICKER_UI) != Some(&now) {
        app.session.prefs.edit(|prefs| {
            prefs.dialogs.insert(PERSISTED_PICKER_UI.into(), now);
        });
    }
}

/// Restore the shared picker-browser state from preferences. Transient rename editors remain
/// excluded by `PresetUi`'s serde contract.
pub(crate) fn restore(app: &mut crate::PhotocraftApp) {
    let mut has_saved_brush_view = false;
    let mut has_saved_picker_state = false;
    if let Some(saved) = app.session.prefs().dialogs.get(PERSISTED_PICKER_UI)
        && let Ok(state) = serde_json::from_value(saved.clone())
    {
        has_saved_picker_state = true;
        has_saved_brush_view = saved.get("brushPicker").is_some();
        app.ui.presets_ui = state;
    }

    migrate_group_expansion(app, has_saved_picker_state);

    // Migrate the former standalone brush-picker preference into the common picker state once.
    let legacy = app.session.prefs().brush_picker.clone();
    if legacy.is_object() {
        if !has_saved_brush_view {
            let mut view = BrushPickerView::default();
            if let Some(value) = legacy.get("showName").and_then(serde_json::Value::as_bool) {
                view.show_name = value;
            }
            if let Some(value) = legacy.get("showStroke").and_then(serde_json::Value::as_bool) {
                view.show_stroke = value;
            }
            if let Some(value) = legacy.get("showTip").and_then(serde_json::Value::as_bool) {
                view.show_tip = value;
            }
            if let Some(value) = legacy.get("scale").and_then(serde_json::Value::as_f64)
                && value.is_finite()
            {
                view.scale = value as f32;
            }
            app.ui.presets_ui.brush_picker = view;
        }
        app.session.prefs.edit(|prefs| prefs.brush_picker = serde_json::Value::Null);
    }
    let view = &mut app.ui.presets_ui.brush_picker;
    view.scale = if view.scale.is_finite() { view.scale.clamp(0.15, 2.0) } else { 1.0 };
    if ![view.show_name, view.show_stroke, view.show_tip].into_iter().any(|shown| shown) {
        view.show_tip = true;
    }
}

/// Convert the old picker-specific toggle defaults into absolute expanded-group identities once.
/// The legacy policy is used only to interpret preferences written by older versions; all current
/// browser rendering and interactions use `expanded_groups` directly, with no picker defaults.
fn migrate_group_expansion(app: &mut crate::PhotocraftApp, has_saved_picker_state: bool) {
    const CURRENT_VERSION: u8 = 2;
    let state = &mut app.ui.presets_ui;
    if state.layout.group_expansion_version >= CURRENT_VERSION {
        return;
    }

    migrate_legacy_brush_picker_panel(state);

    if has_saved_picker_state {
        let groups = vec![
            ("gradients".to_owned(), app.session.presets.gradients.iter().map(|group| group.name.clone()).collect::<Vec<_>>(), false),
            (
                "patterns".to_owned(),
                crate::pickers::adapters::patterns::pattern_group_views(&app.session.patterns.items, &app.session.presets.pattern_groups)
                    .into_iter()
                    .map(|group| group.name)
                    .collect(),
                true,
            ),
            ("styles".to_owned(), app.session.presets.styles.iter().map(|group| group.name.clone()).collect(), false),
            ("shapes".to_owned(), app.session.presets.shapes.iter().map(|group| group.name.clone()).collect(), false),
            ("swatches".to_owned(), app.session.presets.swatches.iter().map(|group| group.name.clone()).collect(), true),
            ("brushes".to_owned(), Vec::new(), false),
        ];

        for (panel, names, legacy_all_open) in groups {
            if panel == "brushes" {
                migrate_brush_group_expansion(&app.session.tools.presets, state, &panel, legacy_all_open);
            } else {
                migrate_panel_group_expansion(state, &panel, &names, legacy_all_open);
            }
        }

        // Compact pattern browsers shared the old first-group-open policy and persisted their
        // collapsed overrides under their own panel identity.
        let compact_panels: Vec<String> = state.initialized_browsers.iter().filter(|panel| panel.as_str() != "patterns").cloned().collect();
        let pattern_names: Vec<String> =
            crate::pickers::adapters::patterns::pattern_group_views(&app.session.patterns.items, &app.session.presets.pattern_groups)
                .into_iter()
                .map(|group| group.name)
                .collect();
        for panel in compact_panels {
            migrate_panel_group_expansion(state, &panel, &pattern_names, false);
        }
    }

    state.layout.group_expansion_version = CURRENT_VERSION;
}

fn migrate_panel_group_expansion(state: &mut PresetUi, panel: &str, group_names: &[String], legacy_all_open: bool) {
    for (index, group) in group_names.iter().enumerate() {
        let key = format!("{panel}/{}", escape_hierarchy_key_part(group));
        let legacy_toggle = state.layout.toggled.remove(&key);
        if (index == 0 || legacy_all_open) != legacy_toggle {
            state.layout.expanded_groups.insert(key);
        } else {
            state.layout.expanded_groups.remove(&key);
        }
    }
}

/// Merge the old right-click brush picker state into the single shared Brushes browser panel.
/// This removes the old cross-panel synchronization model while preserving any saved order,
/// expansion, selection and search preference the user had in the floating picker.
fn migrate_legacy_brush_picker_panel(state: &mut PresetUi) {
    if let Some(old_orders) = state.layout.hierarchy_order.remove("brush-picker") {
        let new_orders = state.layout.hierarchy_order.entry("brushes".into()).or_default();
        for (parent, entries) in old_orders {
            let sequence = new_orders.entry(parent).or_default();
            for entry in entries {
                if !sequence.contains(&entry) {
                    sequence.push(entry);
                }
            }
        }
    }
    for key in state.layout.expanded_groups.iter().filter(|key| key.starts_with("brush-picker/")).cloned().collect::<Vec<_>>() {
        state.layout.expanded_groups.remove(&key);
        state.layout.expanded_groups.insert(key.replacen("brush-picker/", "brushes/", 1));
    }
    for key in state.layout.toggled.iter().filter(|key| key.starts_with("brush-picker/")).cloned().collect::<Vec<_>>() {
        state.layout.toggled.remove(&key);
        state.layout.toggled.insert(key.replacen("brush-picker/", "brushes/", 1));
    }
    if !state.selected.contains_key("brushes") {
        if let Some(value) = state.selected.remove("brush-picker") {
            state.selected.insert("brushes".into(), value);
        }
    } else {
        state.selected.remove("brush-picker");
    }
    if !state.selected_group.contains_key("brushes") {
        if let Some(value) = state.selected_group.remove("brush-picker") {
            state.selected_group.insert("brushes".into(), value);
        }
    } else {
        state.selected_group.remove("brush-picker");
    }
    if !state.selected_group_path.contains_key("brushes") {
        if let Some(value) = state.selected_group_path.remove("brush-picker") {
            state.selected_group_path.insert("brushes".into(), value);
        }
    } else {
        state.selected_group_path.remove("brush-picker");
    }
    if !state.search.contains_key("brushes") {
        if let Some(value) = state.search.remove("brush-picker") {
            state.search.insert("brushes".into(), value);
        }
    } else {
        state.search.remove("brush-picker");
    }
    if !state.search_visible.contains_key("brushes") {
        if let Some(value) = state.search_visible.remove("brush-picker") {
            state.search_visible.insert("brushes".into(), value);
        }
    } else {
        state.search_visible.remove("brush-picker");
    }
    state.initialized_browsers.remove("brush-picker");
}

/// Brush groups/folders now use the shared browser's stable group keys rather than engine group
/// names or folder paths. Translate both the old group toggles and path-based folder collapses
/// into the new per-node expanded state once.
fn migrate_brush_group_expansion(presets: &[photocraft_engine::paint::BrushPreset], state: &mut PresetUi, panel: &str, legacy_all_open: bool) {
    let projection = crate::pickers::adapters::brush_engine_adapter::reconcile_and_project_brush_browser(presets, state, panel);
    let groups = projection.groups.iter().filter(|group| !group.root_only).collect::<Vec<_>>();
    for (index, group) in groups.into_iter().enumerate() {
        let Some(container) = projection.containers.get(&group.name) else { continue };
        let old_path = if container.folder.is_empty() {
            format!("{panel}/{}", escape_hierarchy_key_part(&container.label))
        } else {
            format!("{panel}/{}", escape_hierarchy_key_part(&container.engine_group)) + &format!("/{}", container.folder.join("/"))
        };
        let new_key = format!("{panel}/{}", escape_hierarchy_key_part(&group.name));
        let old_expanded = state.layout.expanded_groups.remove(&old_path);
        let old_toggle = state.layout.toggled.remove(&old_path);
        let default_open = index == 0 || legacy_all_open;
        let open = if old_expanded { true } else { default_open != old_toggle };
        if open {
            state.layout.expanded_groups.insert(new_key);
        } else {
            state.layout.expanded_groups.remove(&new_key);
        }
        let old_folder_prefix = format!("{old_path}/");
        state.layout.toggled.retain(|key| !key.starts_with(&old_folder_prefix));
    }
}

impl PresetUi {
    pub(crate) fn display_mode(&self, panel: &str) -> PickerDisplayMode {
        self.display_modes.get(panel).copied().unwrap_or_else(|| match self.sizes.get(panel).copied() {
            Some(size) if size <= 20.5 => PickerDisplayMode::SmallList,
            Some(size) if size >= 48.0 => PickerDisplayMode::LargeThumbnail,
            _ => PickerDisplayMode::SmallThumbnail,
        })
    }
    pub(crate) fn wrap_list_enabled(&self, panel: &str) -> bool {
        self.display_mode(panel).is_list() && self.wrap_list.get(panel).copied().unwrap_or(true)
    }

    pub(crate) fn browser_node_selected(&self, panel: &str, id: &crate::pickers::browser::path_identity_model::PickerId) -> bool {
        self.browser_selection.get(panel).is_some_and(|selection| selection.contains(id))
    }

    pub(crate) fn clear_browser_selection(&mut self, panel: &str) {
        self.browser_selection.entry(panel.to_owned()).or_default().clear();
        self.browser_selection_anchor.remove(panel);
        self.browser_selection_snapshot.remove(panel);
    }

    pub(crate) fn select_browser_node(&mut self, panel: &str, id: crate::pickers::browser::path_identity_model::PickerId, additive: bool) {
        let selection = self.browser_selection.entry(panel.to_owned()).or_default();
        if !additive {
            selection.clear();
        }
        if additive && !selection.insert(id.clone()) {
            selection.remove(&id);
        } else if !additive {
            selection.insert(id.clone());
        }
        if !additive {
            self.browser_selection_anchor.insert(panel.to_owned(), id);
        }
    }

    pub(crate) fn select_browser_range(
        &mut self,
        panel: &str,
        visible: &[crate::pickers::browser::path_identity_model::PickerId],
        target: &crate::pickers::browser::path_identity_model::PickerId,
    ) {
        let Some(anchor) = self.browser_selection_anchor.get(panel) else {
            self.select_browser_node(panel, target.clone(), false);
            return;
        };
        let (Some(start), Some(end)) = (visible.iter().position(|id| id == anchor), visible.iter().position(|id| id == target)) else {
            self.select_browser_node(panel, target.clone(), false);
            return;
        };
        let selection = self.browser_selection.entry(panel.to_owned()).or_default();
        selection.clear();
        selection.extend(visible[start.min(end)..=start.max(end)].iter().cloned());
    }

    pub(crate) fn set_selected(&mut self, panel: &str, key: &str) {
        self.selected.insert(panel.to_string(), key.to_string());
        self.selected_group.remove(panel);
        self.selected_group_path.remove(panel);
    }

    pub(crate) fn set_selected_item(&mut self, panel: &str, group: &str, group_path: &[String], key: &str) {
        self.selected.insert(panel.to_string(), key.to_string());
        self.selected_group.insert(panel.to_string(), group.to_string());
        self.selected_group_path.insert(panel.to_string(), group_path.to_vec());
    }

    pub(crate) fn is_selected_item(&self, panel: &str, group: &str, group_path: &[String], key: &str) -> bool {
        self.selected.get(panel).is_some_and(|selected| selected == key)
            && match (self.selected_group.get(panel), self.selected_group_path.get(panel)) {
                (Some(selected_group), Some(selected_path)) => selected_group == group && selected_path == group_path,
                (None, None) => true,
                // A legacy group-only selection does not identify a nested folder safely.
                _ => false,
            }
    }

    pub(crate) fn clear_selected(&mut self, panel: &str) {
        self.selected.remove(panel);
        self.selected_group.remove(panel);
        self.selected_group_path.remove(panel);
    }

    pub fn shape(&self) -> &str {
        if self.custom_shape.is_empty() { tl!("Heart") } else { &self.custom_shape }
    }
}

#[cfg(test)]
mod tests {
    use super::{HierarchyOrderEntry, ItemRenameState, PresetUi, escape_hierarchy_key_part};

    #[test]
    fn picker_hierarchy_order_survives_preferences_restart() {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.ui.presets_ui.layout.set_hierarchy_order(
            "swatches",
            "",
            vec![HierarchyOrderEntry::Group("Second".into()), HierarchyOrderEntry::Group("First".into())],
        );
        app.ui.presets_ui.layout.set_hierarchy_order(
            "swatches",
            "Second",
            vec![HierarchyOrderEntry::Item("Blue".into()), HierarchyOrderEntry::Item("Red".into())],
        );

        super::persist(&mut app, &egui::Context::default());
        let saved = app.session.prefs_to_json();
        let mut restarted = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        restarted.session.load_prefs_json(&saved).unwrap();
        super::restore(&mut restarted);

        assert_eq!(restarted.ui.presets_ui.layout.hierarchy_order, app.ui.presets_ui.layout.hierarchy_order);
    }

    #[test]
    fn explicit_group_and_folder_disclosure_state_survives_preferences_restart() {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        // Version 2 represents an explicit saved expansion set. Version 1 is the legacy
        // all-open migration path and intentionally expands every default group on restore.
        app.ui.presets_ui.layout.group_expansion_version = 2;
        app.ui.presets_ui.layout.expanded_groups.extend(["patterns/Open group".into(), "brushes/Pens".into(), "brush-picker/Pens".into()]);
        app.ui.presets_ui.layout.toggled.extend(["patterns/Open group/Closed folder".into(), "brushes/Pens/Fine".into()]);

        super::persist(&mut app, &egui::Context::default());
        let saved = app.session.prefs_to_json();
        let mut restarted = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        restarted.session.load_prefs_json(&saved).unwrap();
        super::restore(&mut restarted);

        assert_eq!(restarted.ui.presets_ui.layout.expanded_groups, app.ui.presets_ui.layout.expanded_groups);
        assert_eq!(restarted.ui.presets_ui.layout.toggled, app.ui.presets_ui.layout.toggled);
        assert!(crate::pickers::browser::groups::group_open(&restarted.ui.presets_ui, "patterns", "Open group"));
        assert!(!crate::pickers::browser::groups::group_open(&restarted.ui.presets_ui, "patterns", "Closed group"));
    }

    #[test]
    fn new_picker_state_uses_no_picker_specific_group_expansion_defaults() {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        super::restore(&mut app);

        assert_eq!(app.ui.presets_ui.layout.group_expansion_version, 2);
        assert!(app.ui.presets_ui.layout.expanded_groups.is_empty());
        for (panel, names) in [
            ("gradients", app.session.presets.gradients.iter().map(|group| group.name.clone()).collect::<Vec<_>>()),
            ("patterns", app.session.presets.pattern_groups.iter().map(|group| group.name.clone()).collect()),
            ("styles", app.session.presets.styles.iter().map(|group| group.name.clone()).collect()),
            ("shapes", app.session.presets.shapes.iter().map(|group| group.name.clone()).collect()),
            ("swatches", app.session.presets.swatches.iter().map(|group| group.name.clone()).collect()),
            (
                "brushes",
                crate::pickers::adapters::brush_engine_adapter::reconcile_and_project_brush_browser(
                    &app.session.tools.presets,
                    &mut app.ui.presets_ui,
                    "brushes",
                )
                .groups
                .into_iter()
                .map(|group| group.name)
                .collect(),
            ),
        ] {
            for group in names {
                assert!(
                    !crate::pickers::browser::groups::group_open(&app.ui.presets_ui, panel, &group),
                    "{panel}/{group} must use the persisted collapsed state"
                );
            }
        }
    }

    #[test]
    fn legacy_picker_defaults_migrate_to_explicit_state_once_and_keep_folder_collapses() {
        use serde_json::json;

        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        for group in app.session.presets.gradients.clone() {
            app.run("gradient.presets.edit", json!({"action":"deleteGroup", "group":group.name})).unwrap();
        }
        for name in ["First", "Second"] {
            app.run("gradient.presets.edit", json!({"action":"newGroup", "name":name})).unwrap();
        }
        let first_pattern = app.session.presets.pattern_groups.first().expect("built-in pattern group").name.clone();
        let first_swatch = app.session.presets.swatches.first().expect("built-in swatch group").name.clone();
        let first_brush_group =
            crate::pickers::adapters::brush_engine_adapter::reconcile_and_project_brush_browser(&app.session.tools.presets, &mut app.ui.presets_ui, "brushes")
                .groups
                .into_iter()
                .find(|group| !group.root_only)
                .expect("built-in brush group");
        let first_brush_label = first_brush_group.display_label().to_owned();
        let first_brush_key = first_brush_group.name.clone();
        let legacy_toggles = [
            "gradients/First".to_owned(),
            "gradients/Second".to_owned(),
            "gradients/Second/Closed folder".to_owned(),
            format!("patterns/{}", escape_hierarchy_key_part(&first_pattern)),
            format!("swatches/{}", escape_hierarchy_key_part(&first_swatch)),
            format!("brushes/{}", escape_hierarchy_key_part(&first_brush_label)),
            format!("brush-picker/{}", escape_hierarchy_key_part(&first_brush_label)),
        ];
        app.session.prefs.edit(|prefs| {
            prefs.dialogs.insert("pickerBrowserUi".into(), json!({"toggled":legacy_toggles}));
        });

        super::restore(&mut app);

        assert_eq!(app.ui.presets_ui.layout.group_expansion_version, 2);
        assert!(!app.ui.presets_ui.layout.expanded_groups.contains("gradients/First"), "the old first-group default plus toggle meant closed");
        assert!(app.ui.presets_ui.layout.expanded_groups.contains("gradients/Second"), "the old later-group toggle meant open");
        assert_eq!(
            app.ui.presets_ui.layout.toggled.iter().cloned().collect::<Vec<_>>(),
            ["gradients/Second/Closed folder".to_owned()],
            "folder collapse state is not reinterpreted as a group toggle"
        );
        for (panel, group) in [("patterns", first_pattern), ("swatches", first_swatch)] {
            assert!(
                !app.ui.presets_ui.layout.expanded_groups.contains(&format!("{panel}/{}", escape_hierarchy_key_part(&group))),
                "legacy all-open/first-open toggles migrate closed for {panel}"
            );
        }
        if let Some(group) = app.session.presets.pattern_groups.get(1) {
            assert!(app.ui.presets_ui.layout.expanded_groups.contains(&format!("patterns/{}", escape_hierarchy_key_part(&group.name))));
        }
        if let Some(group) = app.session.presets.swatches.get(1) {
            assert!(app.ui.presets_ui.layout.expanded_groups.contains(&format!("swatches/{}", escape_hierarchy_key_part(&group.name))));
        }
        let key = escape_hierarchy_key_part(&first_brush_key);
        assert!(!app.ui.presets_ui.layout.expanded_groups.contains(&format!("brushes/{key}")), "the docked Brushes panel used first-group-open defaults");

        super::persist(&mut app, &egui::Context::default());
        let saved = app.session.prefs_to_json();
        let mut restarted = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        restarted.session.load_prefs_json(&saved).unwrap();
        super::restore(&mut restarted);
        assert_eq!(restarted.ui.presets_ui.layout.expanded_groups, app.ui.presets_ui.layout.expanded_groups);
        assert_eq!(restarted.ui.presets_ui.layout.toggled, app.ui.presets_ui.layout.toggled);
    }

    fn names(values: &[&str]) -> Vec<String> {
        values.iter().map(|name| (*name).to_string()).collect()
    }

    #[test]
    fn brush_item_rename_preserves_saved_positions_and_selection_keys() {
        let mut state = PresetUi::default();
        state.browser_selection_snapshot.insert(
            "brushes".into(),
            super::BrowserSelectionSnapshot {
                targets: vec![super::super::browser::selection::SelectionTarget::Item { group: "Pens".into(), path: Vec::new(), key: "Old".into() }],
                ..Default::default()
            },
        );
        state.layout.set_hierarchy_order("brushes", "", vec![HierarchyOrderEntry::RootItem { group: "__photocraft_root_items__".into(), key: "Old".into() }]);
        state.layout.set_hierarchy_order("brushes", "Pens", vec![HierarchyOrderEntry::Item("Old".into())]);
        state.selected.insert("brushes".into(), "Old".into());
        state.record_recent_item("brushes", "Pens", &[], "Old");
        state.item_renaming = Some(ItemRenameState {
            panel: "brushes".into(),
            group: "Pens".into(),
            group_path: vec!["Fine".into()],
            key: "Old".into(),
            text: "Old".into(),
            focused: false,
        });
        state.renaming = Some(("brushes".into(), "Old".into(), "Old".into()));

        state.rename_item_key("Old", "Renamed");

        assert_eq!(
            state.layout.hierarchy_order["brushes"][""],
            vec![HierarchyOrderEntry::RootItem { group: "__photocraft_root_items__".into(), key: "Renamed".into() }]
        );
        assert_eq!(state.layout.hierarchy_order["brushes"]["Pens"], vec![HierarchyOrderEntry::Item("Renamed".into())]);
        assert_eq!(state.selected["brushes"], "Renamed");
        assert_eq!(state.recent_items["brushes"][0].key, "Renamed");
        assert_eq!(state.item_renaming.as_ref().map(|rename| rename.key.as_str()), Some("Renamed"));
        assert_eq!(state.renaming.as_ref().map(|(_, key, _)| key.as_str()), Some("Renamed"), "legacy compatibility projection remains coherent");
        assert!(!state.browser_selection_snapshot.contains_key("brushes"), "the derived projection is invalidated instead of patched independently");
    }

    #[test]
    fn brush_item_delete_removes_saved_positions_and_recents() {
        let mut state = PresetUi::default();
        state.browser_selection_snapshot.insert(
            "brushes".into(),
            super::BrowserSelectionSnapshot {
                targets: vec![super::super::browser::selection::SelectionTarget::Item { group: "Pens".into(), path: Vec::new(), key: "Gone".into() }],
                ..Default::default()
            },
        );
        state.layout.set_hierarchy_order("brushes", "Pens", vec![HierarchyOrderEntry::Item("Gone".into())]);
        state.record_recent_item("brushes", "Pens", &[], "Gone");
        state.delete_item_key("Gone");
        assert!(state.layout.hierarchy_order["brushes"]["Pens"].is_empty());
        assert!(state.recent_items["brushes"].is_empty());
        assert!(!state.browser_selection_snapshot.contains_key("brushes"), "the derived projection is invalidated instead of patched independently");
    }

    #[test]
    fn browser_selection_is_qualified_by_root_group_and_legacy_selection_is_supported() {
        let mut state = PresetUi::default();
        state.set_selected_item("panel", "Group A", &[], "Shared key");
        assert!(state.is_selected_item("panel", "Group A", &[], "Shared key"));
        assert!(!state.is_selected_item("panel", "Group B", &[], "Shared key"));

        state.set_selected("panel", "Shared key");
        assert!(state.is_selected_item("panel", "Group A", &[], "Shared key"));
        assert!(state.is_selected_item("panel", "Group B", &[], "Shared key"));
        state.clear_selected("panel");
        assert!(!state.is_selected_item("panel", "Group A", &[], "Shared key"));
    }

    #[test]
    fn browser_selection_distinguishes_same_key_in_nested_paths() {
        let mut state = PresetUi::default();
        state.set_selected_item("panel", "Root", &["Folder A".into()], "same");
        assert!(state.is_selected_item("panel", "Root", &["Folder A".into()], "same"));
        assert!(!state.is_selected_item("panel", "Root", &["Folder B".into()], "same"));
        state.set_selected("panel", "same");
        assert!(!state.selected_group_path.contains_key("panel"));
    }

    #[test]
    fn clearing_browser_selection_removes_nodes_anchor_and_snapshot_without_changing_active_item() {
        use crate::pickers::browser::{
            path_identity_model::PickerId,
            selection::{BrowserSelection, SelectionTarget},
        };

        let mut state = PresetUi::default();
        state.set_selected_item("panel", "Group", &["Nested".into()], "Active");
        state.select_browser_node("panel", PickerId::from("first"), false);
        state.select_browser_node("panel", PickerId::from("second"), true);
        state
            .browser_selection_snapshot
            .insert("panel".into(), BrowserSelection { targets: vec![SelectionTarget::Group("Group".into())], ..Default::default() });

        state.clear_browser_selection("panel");

        assert!(state.browser_selection.get("panel").is_some_and(|selection| selection.is_empty()));
        assert!(!state.browser_selection_anchor.contains_key("panel"));
        assert!(!state.browser_selection_snapshot.contains_key("panel"));
        assert!(state.is_selected_item("panel", "Group", &["Nested".into()], "Active"));
    }

    #[test]
    fn shared_picker_display_modes_use_the_exact_outer_dimensions_and_widths() {
        use super::PickerDisplayMode as Mode;

        assert_eq!(Mode::ALL.len(), 5);
        assert!(!Mode::ALL.contains(&Mode::TinyThumbnail), "Tiny Thumbnail is a Swatches-only mode");
        assert_eq!(Mode::TextOnly.item_height(), 20.0);
        assert_eq!(Mode::SmallThumbnail.item_height(), 32.0);
        assert_eq!(Mode::TinyThumbnail.item_height(), 24.0);
        assert!(Mode::TinyThumbnail.item_height() < Mode::SmallThumbnail.item_height());
        assert_eq!(Mode::LargeThumbnail.item_height(), 64.0);
        assert_eq!(Mode::SmallList.item_height(), 20.0);
        assert_eq!(Mode::LargeList.item_height(), 34.0);
        assert_eq!(Mode::SmallList.list_width(), Some(198.0));
        assert_eq!(Mode::LargeList.list_width(), Some(247.0));
        assert_eq!(Mode::TextOnly.list_width(), Some(180.0));
    }

    #[test]
    fn display_mode_migrates_legacy_size_preferences_without_losing_list_state() {
        use super::PickerDisplayMode as Mode;

        let mut state = super::PresetUi::default();
        assert_eq!(state.display_mode("panel"), Mode::SmallThumbnail);
        state.sizes.insert("panel".into(), 40.0);
        assert_eq!(state.display_mode("panel"), Mode::SmallThumbnail);
        state.sizes.insert("panel".into(), 64.0);
        assert_eq!(state.display_mode("panel"), Mode::LargeThumbnail);
        state.sizes.insert("panel".into(), 20.0);
        assert_eq!(state.display_mode("panel"), Mode::SmallList);
        state.display_modes.insert("panel".into(), Mode::LargeList);
        assert_eq!(state.display_mode("panel"), Mode::LargeList);
    }

    #[test]
    fn display_mode_and_wrap_preferences_round_trip_and_legacy_state_still_deserializes() {
        use super::PickerDisplayMode as Mode;

        let mut state = super::PresetUi::default();
        state.display_modes.insert("panel".into(), Mode::LargeList);
        state.wrap_list.insert("panel".into(), true);
        state.initialized_browsers.insert("compact-panel".into());
        let encoded = serde_json::to_value(&state).expect("picker preferences serialize");
        let restored: super::PresetUi = serde_json::from_value(encoded).expect("picker preferences deserialize");
        assert_eq!(restored.display_mode("panel"), Mode::LargeList);
        assert!(restored.wrap_list_enabled("panel"));
        assert!(restored.initialized_browsers.contains("compact-panel"));

        let legacy: super::PresetUi = serde_json::from_value(serde_json::json!({"sizes": {"panel": 20.0}})).expect("older saved picker state remains readable");
        assert_eq!(legacy.display_mode("panel"), Mode::SmallList);
        assert!(legacy.wrap_list_enabled("panel"), "legacy list preferences inherit the enabled-by-default wrapping behaviour");
    }

    #[test]
    fn tiny_thumbnail_mode_uses_the_stable_serde_name_and_round_trips_in_picker_state() {
        use super::PickerDisplayMode as Mode;

        assert_eq!(serde_json::to_string(&Mode::TinyThumbnail).unwrap(), "\"tiny-thumbnail\"");
        let mut state = super::PresetUi::default();
        state.display_modes.insert("swatches".into(), Mode::TinyThumbnail);
        let encoded = serde_json::to_string(&state).expect("picker preferences serialize");
        assert!(encoded.contains("tiny-thumbnail"));
        let restored: super::PresetUi = serde_json::from_str(&encoded).expect("picker preferences deserialize");
        assert_eq!(restored.display_mode("swatches"), Mode::TinyThumbnail);
    }

    #[test]
    fn wrap_list_is_available_for_every_list_mode_but_inactive_for_thumbnails() {
        use super::PickerDisplayMode as Mode;

        assert!(Mode::SmallList.is_list());
        assert!(Mode::LargeList.is_list());
        assert!(Mode::TextOnly.is_list());
        assert!(!Mode::SmallThumbnail.is_list());
        assert!(!Mode::TinyThumbnail.is_list());
        assert!(!Mode::LargeThumbnail.is_list());
        let mut state = super::PresetUi::default();
        state.wrap_list.insert("panel".into(), true);
        state.display_modes.insert("panel".into(), Mode::SmallThumbnail);
        assert!(!state.wrap_list_enabled("panel"), "stored wrapping has no effect outside list modes");
        state.display_modes.insert("panel".into(), Mode::SmallList);
        assert!(state.wrap_list_enabled("panel"));
        state.display_modes.insert("panel".into(), Mode::TextOnly);
        assert!(state.wrap_list_enabled("panel"));
    }
    #[test]
    fn browser_multi_selection_toggles_nodes_and_shift_selects_the_visible_interval() {
        use crate::pickers::browser::path_identity_model::PickerId;

        let first = PickerId::group("First");
        let card_a = PickerId::item("First", "a");
        let collapsed = PickerId::group("Collapsed");
        let hidden_card = PickerId::item("Collapsed", "hidden");
        let card_b = PickerId::item("Last", "b");
        let visible = vec![first.clone(), card_a.clone(), collapsed.clone(), card_b.clone()];
        let mut state = PresetUi::default();

        state.select_browser_node("panel", first.clone(), false);
        state.select_browser_node("panel", card_a.clone(), true);
        assert!(state.browser_node_selected("panel", &first));
        assert!(state.browser_node_selected("panel", &card_a));

        state.select_browser_range("panel", &visible, &card_b);
        assert!(visible.iter().all(|id| state.browser_node_selected("panel", id)));
        assert!(!state.browser_node_selected("panel", &hidden_card));

        state.select_browser_node("panel", card_a.clone(), true);
        assert!(!state.browser_node_selected("panel", &card_a));
        assert!(state.browser_node_selected("panel", &first));
    }

    #[test]
    fn exact_path_item_tokens_do_not_mutate_same_key_in_other_groups_or_folders() {
        let mut state = PresetUi::default();
        state.layout.set_hierarchy_order(
            "panel",
            "",
            vec![
                HierarchyOrderEntry::Group("Root".into()),
                HierarchyOrderEntry::RootItem { group: "Root".into(), key: "same".into() },
                HierarchyOrderEntry::RootItem { group: "Other".into(), key: "same".into() },
            ],
        );
        state.layout.set_hierarchy_order(
            "panel",
            "Root",
            vec![HierarchyOrderEntry::Group("Folder A".into()), HierarchyOrderEntry::Group("Folder B".into()), HierarchyOrderEntry::Item("same".into())],
        );
        state.layout.set_hierarchy_order("panel", "Folder A", vec![HierarchyOrderEntry::Item("same".into())]);
        state.layout.set_hierarchy_order("panel", "Folder B", vec![HierarchyOrderEntry::Item("same".into())]);

        state.layout.rename_hierarchy_item_at_path("panel", "Root", &["Folder A".into()], "same", "renamed");
        assert_eq!(state.layout.hierarchy_order["panel"]["Folder A"], [HierarchyOrderEntry::Item("renamed".into())]);
        assert_eq!(state.layout.hierarchy_order["panel"]["Folder B"], [HierarchyOrderEntry::Item("same".into())]);
        assert!(state.layout.hierarchy_order["panel"][""].contains(&HierarchyOrderEntry::RootItem { group: "Root".into(), key: "same".into() }));
        assert!(state.layout.hierarchy_order["panel"][""].contains(&HierarchyOrderEntry::RootItem { group: "Other".into(), key: "same".into() }));

        state.layout.delete_hierarchy_item_at_path("panel", "Root", &["Folder B".into()], "same");
        assert!(!state.layout.hierarchy_order["panel"].contains_key("Folder B"));
        assert_eq!(state.layout.hierarchy_order["panel"]["Folder A"], [HierarchyOrderEntry::Item("renamed".into())]);

        state.layout.rename_hierarchy_item_at_path("panel", "Root", &[], "same", "root-renamed");
        assert!(state.layout.hierarchy_order["panel"][""].contains(&HierarchyOrderEntry::RootItem { group: "Root".into(), key: "root-renamed".into() }));
        assert!(state.layout.hierarchy_order["panel"][""].contains(&HierarchyOrderEntry::RootItem { group: "Other".into(), key: "same".into() }));
    }

    #[test]
    fn display_order_keeps_saved_order_and_appends_unlisted_names() {
        let state: PresetUi = serde_json::from_value(serde_json::json!({
            "groupOrder": {"panel": ["gone", "third", "third", "first"]}
        }))
        .unwrap();

        assert_eq!(state.layout.display_order("panel", &names(&["first", "second", "third"])), vec![2, 0, 1]);
    }

    #[test]
    fn preset_ui_flatten_keeps_legacy_layout_keys_compatible() {
        let restored: PresetUi = serde_json::from_value(serde_json::json!({
            "sizes": {"panel": 42.0},
            "toggled": ["panel/Parent"],
            "groupOrder": {"panel": ["Parent", "Child"]},
            "groupParent": {"panel": {"Child": "Parent"}}
        }))
        .unwrap();
        assert_eq!(restored.layout.parent_of("panel", "Child"), Some("Parent"));
        assert_eq!(restored.sizes["panel"], 42.0);

        let saved = serde_json::to_value(restored).unwrap();
        assert_eq!(saved["groupParent"]["panel"]["Child"], "Parent");
        assert!(saved["hierarchyOrder"]["panel"][""].is_array());
        assert!(saved.get("groupOrder").is_none());
        assert_eq!(saved["toggled"][0], "panel/Parent");
        assert_eq!(saved["sizes"]["panel"], 42.0);
    }

    #[test]
    fn nested_display_order_keeps_sibling_order_and_detaches_cycles() {
        let state: PresetUi = serde_json::from_value(serde_json::json!({
            "groupOrder": {"panel": ["root-b", "child", "root-a", "cycle-a", "cycle-b"]},
            "groupParent": {"panel": {"child": "root-a", "cycle-a": "cycle-b", "cycle-b": "cycle-a"}}
        }))
        .unwrap();
        let names = names(&["root-b", "child", "root-a", "cycle-a", "cycle-b"]);

        assert_eq!(state.layout.nested_display_order("panel", &names), vec![(0, 0), (2, 0), (1, 1), (3, 0), (4, 0)]);
    }

    #[test]
    fn legacy_group_item_anchors_migrate_to_unified_order_and_rename_with_groups() {
        let legacy = serde_json::json!({
            "groupParent": {"panel": {"Child": "Parent", "Grandchild": "Child"}},
            "groupItemAnchors": {"panel": {
                "Child": ["Parent", "stable-item-key"],
                "Grandchild": ["Child", null]
            }}
        });
        let mut restored: PresetUi = serde_json::from_value(legacy).unwrap();
        let parent_order = restored.layout.ordered_hierarchy_entries("panel", "Parent", &names(&["stable-item-key"]), &names(&["Child"]));
        let child_order = restored.layout.ordered_hierarchy_entries("panel", "Child", &[], &names(&["Grandchild"]));
        assert_eq!(parent_order, [HierarchyOrderEntry::Group("Child".into()), HierarchyOrderEntry::Item("stable-item-key".into())]);
        assert_eq!(child_order, [HierarchyOrderEntry::Group("Grandchild".into())]);

        restored.layout.set_hierarchy_order("panel", "Parent", parent_order);
        restored.layout.set_hierarchy_order("panel", "Child", child_order);
        let saved = serde_json::to_value(&restored).unwrap();
        assert!(saved.get("groupItemAnchors").is_none(), "migrated parents no longer save the split anchor representation");
        assert!(saved["hierarchyOrder"]["panel"]["Parent"].is_array());

        restored.layout.rename_group("panel", "Parent", "Renamed parent");
        restored.layout.rename_group("panel", "Child", "Renamed child");
        assert_eq!(restored.layout.hierarchy_order["panel"]["Renamed parent"][0], HierarchyOrderEntry::Group("Renamed child".into()));
        assert_eq!(restored.layout.hierarchy_order["panel"]["Renamed child"][0], HierarchyOrderEntry::Group("Grandchild".into()));

        restored.layout.delete_group("panel", "Renamed child");
        assert!(!restored.layout.hierarchy_order["panel"].contains_key("Renamed child"));
        assert!(!restored.layout.hierarchy_order["panel"]["Renamed parent"].contains(&HierarchyOrderEntry::Group("Renamed child".into())));
    }

    #[test]
    fn unified_order_repositions_cards_and_groups_and_discards_stale_tokens() {
        let mut state = PresetUi::default();
        state.layout.hierarchy_order.insert(
            "panel".into(),
            [(
                "Parent".into(),
                vec![
                    HierarchyOrderEntry::Group("Stale".into()),
                    HierarchyOrderEntry::Item("b".into()),
                    HierarchyOrderEntry::Group("Child".into()),
                    HierarchyOrderEntry::Item("gone".into()),
                    HierarchyOrderEntry::Item("a".into()),
                ],
            )]
            .into(),
        );
        let current = state.layout.ordered_hierarchy_entries("panel", "Parent", &names(&["a", "b"]), &names(&["Child"]));
        assert_eq!(current, [HierarchyOrderEntry::Item("b".into()), HierarchyOrderEntry::Group("Child".into()), HierarchyOrderEntry::Item("a".into())]);

        state.layout.move_hierarchy_entry("panel", "Parent", current, HierarchyOrderEntry::Group("Child".into()), Some(&HierarchyOrderEntry::Item("b".into())));
        assert_eq!(
            state.layout.hierarchy_order["panel"]["Parent"],
            [HierarchyOrderEntry::Group("Child".into()), HierarchyOrderEntry::Item("b".into()), HierarchyOrderEntry::Item("a".into())]
        );
    }

    #[test]
    fn moving_root_groups_preserves_root_card_tokens_in_the_mixed_sequence() {
        let mut state = PresetUi::default();
        state.layout.set_hierarchy_order(
            "panel",
            "",
            vec![
                HierarchyOrderEntry::Group("A".into()),
                HierarchyOrderEntry::RootItem { group: "Original".into(), key: "root-card".into() },
                HierarchyOrderEntry::Group("B".into()),
            ],
        );

        state.layout.move_group("panel", &names(&["A", "B"]), "B", Some("A"));
        assert_eq!(
            state.layout.hierarchy_order["panel"][""],
            [
                HierarchyOrderEntry::Group("B".into()),
                HierarchyOrderEntry::Group("A".into()),
                HierarchyOrderEntry::RootItem { group: "Original".into(), key: "root-card".into() }
            ]
        );
    }

    #[test]
    fn moving_back_to_default_root_order_elides_only_group_only_sequences() {
        let mut groups_only = PresetUi::default();
        groups_only.layout.set_hierarchy_order("panel", "", vec![HierarchyOrderEntry::Group("B".into()), HierarchyOrderEntry::Group("A".into())]);
        groups_only.layout.move_group("panel", &names(&["A", "B"]), "B", None);
        assert!(!groups_only.layout.hierarchy_order.get("panel").is_some_and(|orders| orders.contains_key("")));

        let mut mixed = PresetUi::default();
        mixed.layout.set_hierarchy_order(
            "panel",
            "",
            vec![
                HierarchyOrderEntry::Group("B".into()),
                HierarchyOrderEntry::RootItem { group: "Original".into(), key: "root-card".into() },
                HierarchyOrderEntry::Group("A".into()),
            ],
        );
        mixed.layout.move_group("panel", &names(&["A", "B"]), "B", None);
        assert_eq!(
            mixed.layout.hierarchy_order["panel"][""],
            [
                HierarchyOrderEntry::RootItem { group: "Original".into(), key: "root-card".into() },
                HierarchyOrderEntry::Group("A".into()),
                HierarchyOrderEntry::Group("B".into())
            ]
        );
    }

    #[test]
    fn root_edge_group_drop_inserts_before_target_and_preserves_root_cards() {
        let mut state = PresetUi::default();
        let names = names(&["A", "B", "C"]);
        state.layout.set_hierarchy_order(
            "panel",
            "",
            vec![
                HierarchyOrderEntry::Group("A".into()),
                HierarchyOrderEntry::RootItem { group: "Original".into(), key: "root-card".into() },
                HierarchyOrderEntry::Group("B".into()),
            ],
        );
        state.layout.nest_group("panel", &names, "C", Some("A"));
        state.layout.drop_group_on_header("panel", &names, "C", "B", true);

        assert_eq!(state.layout.parent_of("panel", "C"), None);
        assert_eq!(
            state.layout.hierarchy_order["panel"][""],
            [
                HierarchyOrderEntry::Group("A".into()),
                HierarchyOrderEntry::RootItem { group: "Original".into(), key: "root-card".into() },
                HierarchyOrderEntry::Group("C".into()),
                HierarchyOrderEntry::Group("B".into())
            ]
        );
    }

    #[test]
    fn malformed_legacy_parent_cycle_rejects_nest_and_header_drop() {
        let names = names(&["A", "B", "C"]);
        let mut state: PresetUi = serde_json::from_value(serde_json::json!({
            "groupOrder": {"panel": ["A", "B", "C"]},
            "groupParent": {"panel": {"A": "B", "B": "A"}}
        }))
        .unwrap();

        state.layout.nest_group("panel", &names, "C", Some("A"));
        state.layout.drop_group_on_header("panel", &names, "C", "A", true);
        assert_eq!(state.layout.parent_of("panel", "C"), None);
    }

    #[test]
    fn deleting_group_removes_its_complete_nested_group_subtree() {
        let mut state = PresetUi::default();
        state.layout.set_hierarchy_order("panel", "", vec![HierarchyOrderEntry::Group("A".into()), HierarchyOrderEntry::Group("Sibling".into())]);
        state.layout.set_hierarchy_order(
            "panel",
            "A",
            vec![HierarchyOrderEntry::Group("Child C".into()), HierarchyOrderEntry::Item("card-a".into()), HierarchyOrderEntry::Group("Child B".into())],
        );
        state.layout.set_hierarchy_order("panel", "Child C", vec![HierarchyOrderEntry::Group("Grandchild".into())]);
        state.layout.set_hierarchy_order("panel", "Grandchild", vec![HierarchyOrderEntry::Item("deep-card".into())]);
        state.layout.set_hierarchy_order("panel", "Child B", vec![HierarchyOrderEntry::Item("other-card".into())]);
        state.layout.toggled.extend(["panel/A".into(), "panel/A-child".into(), "panel/Child C".into(), "panel/Grandchild".into()]);

        assert_eq!(state.layout.group_deletion_order("panel", "A"), ["Child B", "Grandchild", "Child C", "A"]);
        state.layout.delete_group("panel", "A");
        assert_eq!(state.layout.hierarchy_order["panel"][""], [HierarchyOrderEntry::Group("Sibling".into())]);
        assert!(state.layout.hierarchy_order["panel"].keys().all(|parent| !["A", "Child C", "Child B", "Grandchild"].contains(&parent.as_str())));
        assert!(state.layout.toggled.contains("panel/A-child"), "deleting A must not clear a separate group whose name shares its prefix");
        assert!(!state.layout.toggled.iter().any(|key| ["panel/A", "panel/Child C", "panel/Grandchild"].contains(&key.as_str())));
    }

    #[test]
    fn root_items_survive_root_order_repair_but_never_enter_nested_sequences() {
        let mut state = PresetUi::default();
        let root_item = HierarchyOrderEntry::RootItem { group: "Original".into(), key: "lifted".into() };
        state.layout.set_hierarchy_order("panel", "", vec![root_item.clone(), HierarchyOrderEntry::Group("A".into())]);
        state.layout.hierarchy_order.entry("panel".into()).or_default().insert("A".into(), vec![root_item.clone(), HierarchyOrderEntry::Item("nested".into())]);

        let root = state.layout.ordered_hierarchy_entries("panel", "", &[], &names(&["A"]));
        let nested = state.layout.ordered_hierarchy_entries("panel", "A", &names(&["nested"]), &[]);
        assert_eq!(root, [root_item, HierarchyOrderEntry::Group("A".into())]);
        assert_eq!(nested, [HierarchyOrderEntry::Item("nested".into())]);
    }

    #[test]
    fn item_and_source_group_renames_and_deletes_update_lifted_root_identity() {
        let mut state = PresetUi::default();
        state.layout.set_hierarchy_order("panel", "", vec![HierarchyOrderEntry::RootItem { group: "Original".into(), key: "before".into() }]);

        state.layout.rename_hierarchy_item_in_group("panel", "Original", "before", "after");
        state.layout.rename_group("panel", "Original", "Renamed");
        assert_eq!(state.layout.hierarchy_order["panel"][""], [HierarchyOrderEntry::RootItem { group: "Renamed".into(), key: "after".into() }]);

        state.layout.delete_hierarchy_item_in_group("panel", "Renamed", "after");
        assert!(
            !state.layout.hierarchy_order.get("panel").is_some_and(|parents| parents
                .get("")
                .is_some_and(|entries| entries.iter().any(|entry| matches!(entry, HierarchyOrderEntry::RootItem { .. }))))
        );

        state.layout.set_hierarchy_order(
            "panel",
            "",
            vec![
                HierarchyOrderEntry::RootItem { group: "Renamed".into(), key: "another".into() },
                HierarchyOrderEntry::RootItem { group: "Keep".into(), key: "keep".into() },
            ],
        );
        state.layout.delete_group("panel", "Renamed");
        assert_eq!(state.layout.hierarchy_order["panel"][""], [HierarchyOrderEntry::RootItem { group: "Keep".into(), key: "keep".into() }]);
    }

    #[test]
    fn rejected_group_cycle_does_not_create_or_persist_an_empty_hierarchy() {
        let names = names(&["A", "B"]);
        let mut state = PresetUi::default();
        state.layout.nest_group("panel", &names, "A", Some("B"));
        state.layout.nest_group("panel", &names, "B", Some("A"));

        assert_eq!(state.layout.parent_of("panel", "A"), Some("B"));
        assert_eq!(state.layout.parent_of("panel", "B"), None);
    }

    #[test]
    fn group_scoped_item_rename_and_delete_preserve_duplicate_keys_in_other_groups() {
        let mut state = PresetUi::default();
        state.layout.set_hierarchy_order(
            "panel",
            "",
            vec![
                HierarchyOrderEntry::RootItem { group: "A".into(), key: "same".into() },
                HierarchyOrderEntry::RootItem { group: "B".into(), key: "same".into() },
                HierarchyOrderEntry::Group("A".into()),
                HierarchyOrderEntry::Group("B".into()),
            ],
        );
        state.layout.set_hierarchy_order("panel", "A", vec![HierarchyOrderEntry::Group("A nested".into())]);
        state.layout.set_hierarchy_order("panel", "A nested", vec![HierarchyOrderEntry::Item("same".into())]);
        state.layout.set_hierarchy_order("panel", "B", vec![HierarchyOrderEntry::Item("same".into())]);

        state.layout.rename_hierarchy_item_in_group("panel", "A", "same", "renamed");
        assert_eq!(state.layout.hierarchy_order["panel"]["A nested"], [HierarchyOrderEntry::Item("renamed".into())]);
        assert_eq!(state.layout.hierarchy_order["panel"]["B"], [HierarchyOrderEntry::Item("same".into())]);
        assert!(state.layout.hierarchy_order["panel"][""].contains(&HierarchyOrderEntry::RootItem { group: "A".into(), key: "renamed".into() }));
        assert!(state.layout.hierarchy_order["panel"][""].contains(&HierarchyOrderEntry::RootItem { group: "B".into(), key: "same".into() }));

        state.layout.delete_hierarchy_item_in_group("panel", "A", "renamed");
        assert!(state.layout.hierarchy_order["panel"].get("A nested").is_none_or(Vec::is_empty));
        assert_eq!(state.layout.hierarchy_order["panel"]["B"], [HierarchyOrderEntry::Item("same".into())]);
        assert!(!state.layout.hierarchy_order["panel"][""].contains(&HierarchyOrderEntry::RootItem { group: "A".into(), key: "renamed".into() }));
        assert!(state.layout.hierarchy_order["panel"][""].contains(&HierarchyOrderEntry::RootItem { group: "B".into(), key: "same".into() }));
    }

    #[test]
    fn legacy_key_only_item_mutations_leave_lifted_root_items_untouched() {
        let mut state = PresetUi::default();
        state.layout.set_hierarchy_order(
            "panel",
            "",
            vec![
                HierarchyOrderEntry::RootItem { group: "A".into(), key: "same".into() },
                HierarchyOrderEntry::RootItem { group: "B".into(), key: "same".into() },
            ],
        );

        state.layout.rename_hierarchy_item("panel", "same", "renamed");
        state.layout.delete_hierarchy_item("panel", "same");
        assert_eq!(
            state.layout.hierarchy_order["panel"][""],
            [HierarchyOrderEntry::RootItem { group: "A".into(), key: "same".into() }, HierarchyOrderEntry::RootItem { group: "B".into(), key: "same".into() },]
        );
    }

    #[test]
    fn moving_a_root_card_reorders_the_mixed_root_sequence_without_losing_groups() {
        let mut state = PresetUi::default();
        let first = HierarchyOrderEntry::RootItem { group: "A".into(), key: "first".into() };
        let second = HierarchyOrderEntry::RootItem { group: "B".into(), key: "second".into() };
        let entries = vec![HierarchyOrderEntry::Group("Before".into()), first.clone(), HierarchyOrderEntry::Group("After".into()), second.clone()];

        state.layout.move_hierarchy_entry("panel", "", entries.clone(), second.clone(), Some(&first));
        assert_eq!(
            state.layout.hierarchy_order["panel"][""],
            [HierarchyOrderEntry::Group("Before".into()), second.clone(), first.clone(), HierarchyOrderEntry::Group("After".into()),]
        );

        let current = state.layout.hierarchy_order["panel"][""].clone();
        state.layout.move_hierarchy_entry("panel", "", current, first.clone(), None);
        assert_eq!(
            state.layout.hierarchy_order["panel"][""],
            [HierarchyOrderEntry::Group("Before".into()), second, HierarchyOrderEntry::Group("After".into()), first,]
        );
    }

    #[test]
    fn root_cards_cannot_be_inserted_into_a_nested_group_sequence() {
        let mut state = PresetUi::default();
        let root = HierarchyOrderEntry::RootItem { group: "Owner".into(), key: "card".into() };
        state.layout.set_hierarchy_order("panel", "", vec![root.clone(), HierarchyOrderEntry::Group("Folder".into())]);

        state.layout.move_hierarchy_entry("panel", "Folder", vec![HierarchyOrderEntry::Item("nested".into())], root.clone(), None);
        state.layout.set_hierarchy_order("panel", "Folder", vec![root.clone(), HierarchyOrderEntry::Item("nested".into())]);

        assert_eq!(state.layout.hierarchy_order["panel"][""], [root.clone(), HierarchyOrderEntry::Group("Folder".into())]);
        assert_eq!(state.layout.hierarchy_order["panel"]["Folder"], [HierarchyOrderEntry::Item("nested".into())]);
    }

    #[test]
    fn root_card_selection_is_qualified_by_owner_even_when_keys_match() {
        let mut state = PresetUi::default();
        state.set_selected_item("panel", "First", &[], "shared");

        assert!(state.is_selected_item("panel", "First", &[], "shared"));
        assert!(!state.is_selected_item("panel", "Second", &[], "shared"));
        state.set_selected_item("panel", "Second", &[], "shared");
        assert!(!state.is_selected_item("panel", "First", &[], "shared"));
        assert!(state.is_selected_item("panel", "Second", &[], "shared"));
    }

    #[test]
    fn deleting_a_root_card_removes_only_the_matching_owner_and_key() {
        let mut state = PresetUi::default();
        state.layout.set_hierarchy_order(
            "panel",
            "",
            vec![
                HierarchyOrderEntry::RootItem { group: "First".into(), key: "shared".into() },
                HierarchyOrderEntry::RootItem { group: "Second".into(), key: "shared".into() },
            ],
        );

        state.layout.delete_hierarchy_item_in_group("panel", "First", "shared");

        assert_eq!(state.layout.hierarchy_order["panel"][""], [HierarchyOrderEntry::RootItem { group: "Second".into(), key: "shared".into() }]);
    }

    #[test]
    fn root_card_identity_and_mixed_order_survive_the_preferences_round_trip() {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.ui.presets_ui.layout.set_hierarchy_order(
            "gradients",
            "",
            vec![
                HierarchyOrderEntry::Group("First group".into()),
                HierarchyOrderEntry::RootItem { group: "Root owner".into(), key: "same:key".into() },
                HierarchyOrderEntry::RootItem { group: "Other owner".into(), key: "same:key".into() },
                HierarchyOrderEntry::Group("Second group".into()),
            ],
        );

        super::persist(&mut app, &egui::Context::default());
        let saved = app.session.prefs_to_json();
        let mut restarted = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        restarted.session.load_prefs_json(&saved).unwrap();
        super::restore(&mut restarted);

        assert_eq!(restarted.ui.presets_ui.layout.hierarchy_order["gradients"][""], app.ui.presets_ui.layout.hierarchy_order["gradients"][""]);
    }

    #[test]
    fn persist_does_not_save_picker_state_until_the_pointer_is_released() {
        let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        app.ui.presets_ui.layout.set_hierarchy_order("panel", "", vec![HierarchyOrderEntry::Group("A".into())]);

        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::PointerButton {
                    pos: egui::Pos2::new(10.0, 10.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |_| {},
        );
        output.textures_delta.clear();
        super::persist(&mut app, &ctx);
        assert!(!app.session.prefs().dialogs.contains_key("pickerBrowserUi"), "an in-progress drag must not persist an intermediate hierarchy");

        let mut output = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::PointerButton {
                    pos: egui::Pos2::new(10.0, 10.0),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |_| {},
        );
        output.textures_delta.clear();
        super::persist(&mut app, &ctx);
        assert!(app.session.prefs().dialogs.contains_key("pickerBrowserUi"), "the completed hierarchy is persisted after release");
    }
}
