//! Private, bounded UI checkpoint. Native settings serde is supplemented only
//! where it intentionally omits session meaning. An export reconstructs and
//! compares the full native state, refusing any unsupported skipped meaning.
//! The enclosing app still owns live dialogs, pointer gestures and session refs.

use std::hash::Hash;

use craft::automation::ui::actions::ActionSelection;
use craft::behavior::Selection;
use craft::color_ui::ui::SwatchKey;
use craft::draw::ui::brush_presets::BrushCardParts;
use craft::draw::ui::{BrushPickerState, GradientRef};
use craft::font_manager::picker::{FontClass, FontFilters, FontScript};
use craft::imaging::ui::histogram::LevelRange;
use craft::imaging::ui::scopes::ScopeSettings;
use craft::layers::ui::options::LayersSettings;
use craft::ui::canvas::{ViewCommands, ViewRequest};
use craft::ui::contract::{CommandSet, Tracked};
use craft::ui::patterns::panels::HistoryKey;
use craft::ui::patterns::presets::{PresetState, PresetView};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::panels::brush_panel::brushes::BrushKey;
use crate::state::{Tool, UiState, View};
use crate::theme::AppTheme;

const VERSION: u32 = 1;
const MAX_VIEWS: usize = 256;
const MAX_NODES: usize = 200_000;
const MAX_ITEMS: usize = 16_384;
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_STRING: usize = 65_536;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UiHandoff {
    pub version: u32,
    pub native: Value,
    pub tool: String,
    pub brush_tool: String,
    pub group_tools: Vec<String>,
    pub tool_brushes: Vec<String>,
    pub theme_id: String,
    pub theme_dark: bool,
    pub views: Vec<ViewSidecar>,
    pub windows: Vec<(u64, ViewSidecar)>,
    pub window_views: Vec<(u64, ViewSidecar)>,
    pub brush_picker: BrushPickerSidecar,
    pub paint_folders: PresetSidecar<SwatchRef>,
    pub shape_gradients: PresetSidecar<GradientKey>,
    pub arrow_default: Option<(u64, u64)>,
    pub path_align_to: usize,
    pub layers_settings: LayersSettings,
    pub font_filters: FontSidecar,
    pub flyout: Option<String>,
    pub color_panel_synced: Option<Value>,
    pub swatches: SwatchesSidecar,
    pub histogram: ScopeSettings,
    pub histogram_range: Option<[f32; 2]>,
    pub history_reveal: Option<HistoryRow>,
    pub toolbar_drawer: bool,
    pub properties_linked: bool,
    pub adjustment_brush_followed: Option<u64>,
    pub clone_cursor: Option<(photocraft_doc::DocId, [f64; 2])>,
    pub actions_selected: Option<ActionRow>,
    pub actions_expanded: Vec<String>,
    pub actions_selected_sets: Vec<String>,
    pub palette_recents: Vec<craft::keymap::CommandRef>,
    pub type_style_selection: [SelectionSidecar; 2],
    pub analysis_selected: SelectionSidecar,
    pub analysis_focus_note: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ViewSidecar {
    /// Native CommandSet ids, paired with whether this is placement or a command.
    pending: Vec<(bool, String)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PresetSidecar<K> {
    view: PresetView,
    zoom: f64,
    toggled: Vec<K>,
    filter: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BrushPickerSidecar {
    browser: PresetState<BrushKey>,
    parts: BrushCardParts,
    search: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum SwatchRef {
    Group(String),
    Swatch(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum GradientKey {
    Recent(usize),
    Item(usize, usize),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FontSidecar {
    class: Option<FontClass>,
    favorites: bool,
    variable: bool,
    similar: Option<String>,
    script: Option<String>,
    sets: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SwatchesSidecar {
    browser: PresetSidecar<SwatchRef>,
    selected: Vec<SwatchRef>,
    lead: Option<SwatchRef>,
    anchor: Option<SwatchRef>,
    rename: Option<SwatchRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum HistoryRow {
    Snapshot(u64),
    State(u64),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ActionRow {
    Set(String),
    Action(usize),
    Step(usize, usize),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SelectionSidecar {
    items: Vec<u64>,
    lead: Option<u64>,
    anchor: Option<u64>,
}

impl SelectionSidecar {
    fn of(selection: &Selection<u64>) -> Self {
        Self { items: selection.items.clone(), lead: selection.lead, anchor: selection.anchor }
    }
    fn selection(self) -> Selection<u64> {
        Selection::new(self.items, self.lead, self.anchor)
    }
}

fn preset_export<K, T>(state: &PresetState<K>, map: impl Fn(&K) -> Result<T, String>) -> Result<PresetSidecar<T>, String> {
    Ok(PresetSidecar { view: state.view, zoom: state.zoom, toggled: state.toggled.iter().map(map).collect::<Result<_, _>>()?, filter: state.filter.clone() })
}

fn preset_import<T, K: Eq + Hash>(state: PresetSidecar<T>, map: impl Fn(T) -> K) -> Result<PresetState<K>, String> {
    if !state.zoom.is_finite() || state.zoom <= 0.0 {
        return Err("invalid preset zoom".into());
    }
    let mut out = PresetState::new();
    out.view = state.view;
    out.zoom = state.zoom;
    out.filter = state.filter;
    let len = state.toggled.len();
    out.toggled = state.toggled.into_iter().map(map).collect();
    if out.toggled.len() != len {
        return Err("duplicate preset group key".into());
    }
    Ok(out)
}

fn swatch_export(key: &SwatchKey) -> Result<SwatchRef, String> {
    match key {
        SwatchKey::Group(name) => Ok(SwatchRef::Group(name.clone())),
        SwatchKey::Swatch(name) => Ok(SwatchRef::Swatch(name.clone())),
        _ => Err("unsupported swatch key".into()),
    }
}
fn swatch_import(key: SwatchRef) -> SwatchKey {
    match key {
        SwatchRef::Group(name) => SwatchKey::Group(name),
        SwatchRef::Swatch(name) => SwatchKey::Swatch(name),
    }
}
fn gradient_export(key: &GradientRef) -> Result<GradientKey, String> {
    match *key {
        GradientRef::Recent(i) => Ok(GradientKey::Recent(i)),
        GradientRef::Item { group, item, .. } => Ok(GradientKey::Item(group, item)),
        _ => Err("unsupported gradient key".into()),
    }
}
fn gradient_import(key: GradientKey) -> GradientRef {
    match key {
        GradientKey::Recent(i) => GradientRef::Recent(i),
        GradientKey::Item(group, item) => GradientRef::item(group, item),
    }
}

fn view_export(view: &View) -> Result<ViewSidecar, String> {
    if view.zoom_animating || view.zoom_anchor.is_some() || view.zoom_from.is_some() {
        return Err("active camera transition is unsupported".into());
    }
    if !view.zoom.is_finite() || view.zoom <= 0.0 || !view.rotation.is_finite() || view.center.iter().any(|n| !n.is_finite()) {
        return Err("invalid camera coordinates".into());
    }
    let pending = view
        .pending
        .iter()
        .map(|request| match *request {
            ViewRequest::Command(command) => Ok((false, command.id().into())),
            ViewRequest::Place(command) => Ok((true, command.id().into())),
            _ => Err("unsupported pending canvas request".into()),
        })
        .collect::<Result<_, String>>()?;
    Ok(ViewSidecar { pending })
}
fn view_import(view: &mut View, sidecar: ViewSidecar) -> Result<(), String> {
    view.pending = sidecar
        .pending
        .into_iter()
        .map(|(place, id)| {
            let command = ViewCommands::ALL.into_iter().find(|c| c.id() == id).ok_or_else(|| format!("unknown canvas command {id}"))?;
            Ok(if place { ViewRequest::Place(command) } else { ViewRequest::Command(command) })
        })
        .collect::<Result<_, String>>()?;
    view_export(view)?;
    Ok(())
}

/// Check semantic state that cannot survive this finite checkpoint, before serde
/// has an opportunity to omit it. Nested omitted meaning is also caught by the
/// full native equality check at the end of export.
fn supported(ui: &UiState) -> Result<(), String> {
    if ui.spring.is_some()
        || ui.text_edit.is_some()
        || ui.type_transform.is_some()
        || ui.type_transform_pivot.is_some()
        || ui.text_edit_return_tool.is_some()
        || ui.type_box_overflow
        || ui.cam_transform.is_some()
        || ui.transform.is_some()
        || ui.symmetry_transform.is_some()
        || ui.layer_picker.is_some()
        || ui.pen.is_some()
        || ui.pen_doc.is_some()
    {
        return Err("active text, transform, spring, pen or layer-picker session is unsupported".into());
    }
    if ui.history_snapshot.is_some() {
        return Err("selected snapshot has process-local history identity; session rebinding required".into());
    }
    if !ui.brush_curves_open.is_empty()
        || ui.web_table != Default::default()
        || ui.slices.options.is_some()
        || ui.slices.divide.is_some()
        || ui.slices.preview.is_some()
        || ui.timeline.playing()
        || ui.color_hud.is_some()
        || ui.palette.open
        || ui.type_panels.options.is_some()
        || ui.type_panels.spell.is_some()
        || ui.type_panels.color_target.is_some()
        || ui.frame_tool.auto_transform
    {
        return Err("active dialog, curve editor, slice gesture, playback or color HUD is unsupported".into());
    }
    if ui.direct_selection.editing.is_some()
        || ui.direct_selection.owner.is_some()
        || ui.direct_selection.signature.is_some()
        || ui.direct_selection.escape_hidden.is_some()
        || ui.direct_selection.editing_overlay.is_some()
    {
        return Err("path selection ownership or active path gesture requires session rebinding".into());
    }
    if AppTheme::palette(ui.theme.id(), ui.theme.is_dark()).as_ref() != Some(&ui.theme) {
        return Err("custom library theme requires receiver preference reconstruction".into());
    }
    if ui.views.len() > MAX_VIEWS || ui.windows.len() > MAX_VIEWS || ui.window_views.len() > MAX_VIEWS || ui.next_id == u64::MAX {
        return Err("UI views or allocator exceed bounds".into());
    }
    if !ui.brush_picker_state.browser.zoom.is_finite()
        || ui.brush_picker_state.browser.zoom <= 0.0
        || ui.presets_ui.clone_cursor.is_some_and(|(_, point)| point.iter().any(|n| !n.is_finite()))
    {
        return Err("invalid picker scale or clone cursor".into());
    }
    let mut ids = std::collections::HashSet::new();
    if ui.windows.iter().any(|window| window.id >= ui.next_id || window.document >= ui.views.len() || !ids.insert(window.id)) {
        return Err("duplicate or unreserved document-window id".into());
    }
    let groups = ui.document_windows.docked.iter().chain(ui.document_windows.floating.iter().map(|(group, _)| group));
    let mut groups_seen = std::collections::HashSet::new();
    for group in groups {
        if group.id == u64::MAX || !groups_seen.insert(group.id) || group.shown.is_some_and(|doc| !group.documents.contains(&doc)) {
            return Err("invalid document group id or shown tab".into());
        }
        let mut documents = std::collections::HashSet::new();
        if group.documents.iter().any(|id| !documents.insert(*id)) {
            return Err("duplicate document tab within group".into());
        }
    }
    if ui.selection_mode > 3 || usize::from(ui.mask_target) + usize::from(ui.vector_mask_target) + usize::from(ui.filter_mask_target.is_some()) > 1 {
        return Err("invalid selection or mask target context".into());
    }
    Ok(())
}

fn reconstructed_caches(ui: &mut UiState) {
    // Cached geometry is a pure function of the type path; its native equality
    // explicitly ignores the cache. Reset it without inspecting a poisoned lock.
    ui.type_path_geometry_cache = Default::default();
    // These are the last frame's drawn bounds and OS focus edge, regenerated by
    // drawing/focusing receiver windows; neither is an edit or selection context.
    ui.task_bar_shown = None;
    for window in &mut ui.windows {
        window.focused = false;
    }
}

fn native_value(ui: &UiState) -> Result<Value, String> {
    serde_json::to_value(ui).map_err(|e| e.to_string())
}

pub(crate) fn canonical(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                canonical(value);
                // PresetState stores toggled folders in a native HashSet; order has
                // no meaning. No other sequence (tabs, tools, views) is reordered.
                if key == "toggled"
                    && let Value::Array(values) = value
                {
                    values.sort_unstable_by_key(Value::to_string);
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                canonical(value);
            }
        }
        _ => {}
    }
}

fn bounded(value: &Value) -> Result<(), String> {
    fn walk(value: &Value, depth: usize, nodes: &mut usize, bytes: &mut usize) -> Result<(), String> {
        *nodes = nodes.saturating_add(1);
        if depth > 64 || *nodes > MAX_NODES {
            return Err("UI payload depth or node budget exceeded".into());
        }
        match value {
            Value::String(text) => {
                if text.len() > MAX_STRING {
                    return Err("UI string exceeds bound".into());
                }
                *bytes = bytes.saturating_add(text.len());
            }
            Value::Array(values) => {
                if values.len() > MAX_ITEMS {
                    return Err("UI collection exceeds bound".into());
                }
                for value in values {
                    walk(value, depth + 1, nodes, bytes)?;
                }
            }
            Value::Object(fields) => {
                if fields.len() > MAX_ITEMS {
                    return Err("UI map exceeds bound".into());
                }
                for (key, value) in fields {
                    if key.len() > MAX_STRING {
                        return Err("UI key exceeds bound".into());
                    }
                    *bytes = bytes.saturating_add(key.len());
                    walk(value, depth + 1, nodes, bytes)?;
                }
            }
            _ => *bytes = bytes.saturating_add(32),
        }
        if *bytes > MAX_BYTES {
            return Err("UI payload byte budget exceeded".into());
        }
        Ok(())
    }
    walk(value, 0, &mut 0, &mut 0)
}

fn capture(ui: &UiState) -> Result<UiHandoff, String> {
    supported(ui)?;
    let script = ui
        .font_filters
        .script
        .map(|script| match script {
            FontScript::Latin => Ok("latin".to_string()),
            FontScript::Japanese => Ok("japanese".to_string()),
            FontScript::Thai => Ok("thai".to_string()),
            _ => Err("unsupported font script".to_string()),
        })
        .transpose()?;
    let history_reveal = ui
        .history_reveal
        .map(|key| match key {
            HistoryKey::Snapshot(id) => Ok(HistoryRow::Snapshot(id)),
            HistoryKey::State(id) => Ok(HistoryRow::State(id)),
            _ => Err("unsupported history row".to_string()),
        })
        .transpose()?;
    let actions_selected = ui
        .actions
        .panel
        .selected
        .as_ref()
        .map(|row| match row {
            ActionSelection::Set(name) => Ok(ActionRow::Set(name.clone())),
            ActionSelection::Action(i) => Ok(ActionRow::Action(*i)),
            ActionSelection::Step(i, step) => Ok(ActionRow::Step(*i, *step)),
            _ => Err("unsupported action row".to_string()),
        })
        .transpose()?;
    let mut window_views = ui.window_views.iter().map(|(id, view)| Ok((*id, view_export(view)?))).collect::<Result<Vec<_>, String>>()?;
    window_views.sort_unstable_by_key(|(id, _)| *id);
    let dto = UiHandoff {
        version: VERSION,
        native: native_value(ui)?,
        tool: ui.tool.id().into(),
        brush_tool: ui.brush_tool.id().into(),
        group_tools: ui.group_tools.iter().map(|tool| tool.id().into()).collect(),
        tool_brushes: ui.tool_brushes.iter().map(|(tool, _)| tool.id().into()).collect(),
        theme_id: ui.theme.id().to_string(),
        theme_dark: ui.theme.is_dark(),
        views: ui.views.iter().map(view_export).collect::<Result<_, _>>()?,
        windows: ui.windows.iter().map(|window| Ok((window.id, view_export(&window.view)?))).collect::<Result<_, String>>()?,
        window_views,
        brush_picker: BrushPickerSidecar {
            browser: ui.brush_picker_state.browser.clone(),
            parts: ui.brush_picker_state.parts,
            search: ui.brush_picker_state.search,
        },
        paint_folders: preset_export(&ui.paint_folders, swatch_export)?,
        shape_gradients: preset_export(&ui.shape_gradient_state, gradient_export)?,
        arrow_default: ui.arrow_default,
        path_align_to: ui.path_align_to,
        layers_settings: ui.layers_settings.clone(),
        font_filters: FontSidecar {
            class: ui.font_filters.class,
            favorites: ui.font_filters.favorites,
            variable: ui.font_filters.variable,
            similar: ui.font_filters.similar.clone(),
            script,
            sets: ui.font_filters.sets.clone(),
        },
        flyout: ui.flyout.clone(),
        color_panel_synced: ui.color_panel_synced.clone(),
        swatches: SwatchesSidecar {
            browser: preset_export(&ui.swatches.browser, swatch_export)?,
            selected: ui.swatches.selection.items.iter().map(swatch_export).collect::<Result<_, _>>()?,
            lead: ui.swatches.selection.lead.as_ref().map(swatch_export).transpose()?,
            anchor: ui.swatches.selection.anchor.as_ref().map(swatch_export).transpose()?,
            rename: ui.swatches.rename.as_ref().map(swatch_export).transpose()?,
        },
        histogram: ui.histogram.settings.clone(),
        histogram_range: ui.histogram.range.map(|range| [range.start, range.end]),
        history_reveal,
        toolbar_drawer: ui.toolbar_drawer,
        properties_linked: ui.properties_linked,
        adjustment_brush_followed: ui.tool_options.adjustment_brush_followed,
        clone_cursor: ui.presets_ui.clone_cursor,
        actions_selected,
        actions_expanded: ui.actions.panel.expanded.iter().cloned().collect(),
        actions_selected_sets: ui.actions.panel.selected_sets.clone(),
        palette_recents: ui.palette.recents.clone(),
        type_style_selection: ui.type_panels.style_selection.each_ref().map(SelectionSidecar::of),
        analysis_selected: SelectionSidecar::of(&ui.analysis.log_selected),
        analysis_focus_note: ui.analysis.focus_note_text,
    };
    bounded(&serde_json::to_value(&dto).map_err(|e| e.to_string())?)?;
    Ok(dto)
}

pub(crate) fn export(ui: &UiState) -> Result<UiHandoff, String> {
    let dto = capture(ui)?;
    let restored = import(dto.clone())?;
    let mut expected = ui.clone();
    reconstructed_caches(&mut expected);
    if restored != expected {
        return Err("native UI checkpoint omits unsupported session meaning; no UI state was accepted".into());
    }
    Ok(dto)
}

pub(crate) fn import(dto: UiHandoff) -> Result<UiState, String> {
    if dto.version != VERSION {
        return Err("unsupported UI handoff version".into());
    }
    let mut original = serde_json::to_value(&dto).map_err(|e| e.to_string())?;
    bounded(&original)?;
    let mut ui: UiState = serde_json::from_value(dto.native.clone()).map_err(|e| e.to_string())?;
    if dto.native.get("document_windows").and_then(|windows| windows.get("next_id")).and_then(Value::as_u64) == Some(u64::MAX) {
        return Err("document group allocator exhausted".into());
    }
    let mut given = dto.native;
    let mut native = native_value(&ui)?;
    canonical(&mut given);
    canonical(&mut native);
    if given != native {
        return Err("native UI fields were ignored, defaulted or changed during decoding".into());
    }
    let tool = |id: &str| Tool::from_id(id).ok_or_else(|| format!("unknown stable tool id {id}"));
    if ui.tool != tool(&dto.tool)?
        || ui.brush_tool != tool(&dto.brush_tool)?
        || ui.group_tools != dto.group_tools.iter().map(|id| tool(id)).collect::<Result<Vec<_>, _>>()?
        || ui.tool_brushes.iter().map(|(tool, _)| *tool).collect::<Vec<_>>() != dto.tool_brushes.iter().map(|id| tool(id)).collect::<Result<Vec<_>, _>>()?
    {
        return Err("native tool context differs from stable tool ids".into());
    }
    let theme = craft::theme::ThemeId::parse(&dto.theme_id).map_err(|e| e.to_string())?;
    ui.theme = AppTheme::palette(&theme, dto.theme_dark).ok_or_else(|| "receiver cannot reconstruct native palette".to_string())?;
    if dto.views.len() != ui.views.len() || dto.windows.len() != ui.windows.len() || dto.window_views.len() != ui.window_views.len() {
        return Err("camera sidecars differ from native view sets".into());
    }
    for (view, sidecar) in ui.views.iter_mut().zip(dto.views) {
        view_import(view, sidecar)?;
    }
    for (window, (id, sidecar)) in ui.windows.iter_mut().zip(dto.windows) {
        if window.id != id {
            return Err("window sidecar order differs".into());
        }
        view_import(&mut window.view, sidecar)?;
    }
    let mut seen = std::collections::HashSet::new();
    for (id, sidecar) in dto.window_views {
        if !seen.insert(id) {
            return Err("duplicate window camera sidecar".into());
        }
        view_import(ui.window_views.get_mut(&id).ok_or_else(|| "unknown window camera key".to_string())?, sidecar)?;
    }
    let mut picker = BrushPickerState::new();
    picker.browser = dto.brush_picker.browser;
    picker.parts = dto.brush_picker.parts;
    picker.search = dto.brush_picker.search;
    ui.brush_picker_state = Tracked::new(picker);
    ui.paint_folders = preset_import(dto.paint_folders, swatch_import)?;
    ui.shape_gradient_state = preset_import(dto.shape_gradients, gradient_import)?;
    ui.arrow_default = dto.arrow_default;
    ui.path_align_to = dto.path_align_to;
    ui.layers_settings = dto.layers_settings;
    let mut filters = FontFilters::default();
    filters.class = dto.font_filters.class;
    filters.favorites = dto.font_filters.favorites;
    filters.variable = dto.font_filters.variable;
    filters.similar = dto.font_filters.similar;
    filters.sets = dto.font_filters.sets;
    filters.script = match dto.font_filters.script.as_deref() {
        None => None,
        Some("latin") => Some(FontScript::Latin),
        Some("japanese") => Some(FontScript::Japanese),
        Some("thai") => Some(FontScript::Thai),
        Some(_) => return Err("unknown font filter script".into()),
    };
    ui.font_filters = filters;
    ui.flyout = dto.flyout;
    ui.color_panel_synced = dto.color_panel_synced;
    ui.swatches.browser = preset_import(dto.swatches.browser, swatch_import)?;
    ui.swatches.selection = Selection::new(
        dto.swatches.selected.into_iter().map(swatch_import).collect(),
        dto.swatches.lead.map(swatch_import),
        dto.swatches.anchor.map(swatch_import),
    );
    ui.swatches.rename = dto.swatches.rename.map(swatch_import);
    ui.histogram.settings = dto.histogram;
    ui.histogram.range = dto
        .histogram_range
        .map(|[start, end]| {
            if !start.is_finite() || !end.is_finite() || start > end {
                return Err("invalid histogram range".to_string());
            }
            Ok(LevelRange::new(start, end))
        })
        .transpose()?;
    ui.history_reveal = dto.history_reveal.map(|row| match row {
        HistoryRow::Snapshot(id) => HistoryKey::Snapshot(id),
        HistoryRow::State(id) => HistoryKey::State(id),
    });
    ui.toolbar_drawer = dto.toolbar_drawer;
    ui.properties_linked = dto.properties_linked;
    ui.tool_options.adjustment_brush_followed = dto.adjustment_brush_followed;
    ui.presets_ui.clone_cursor = dto.clone_cursor;
    ui.actions.panel.selected = dto.actions_selected.map(|row| match row {
        ActionRow::Set(name) => ActionSelection::Set(name),
        ActionRow::Action(i) => ActionSelection::Action(i),
        ActionRow::Step(i, step) => ActionSelection::Step(i, step),
    });
    ui.actions.panel.expanded = dto.actions_expanded.into_iter().collect();
    ui.actions.panel.selected_sets = dto.actions_selected_sets;
    ui.palette.recents = dto.palette_recents;
    ui.type_panels.style_selection = dto.type_style_selection.map(SelectionSidecar::selection);
    ui.analysis.log_selected = dto.analysis_selected.selection();
    ui.analysis.focus_note_text = dto.analysis_focus_note;
    reconstructed_caches(&mut ui);
    supported(&ui)?;
    let mut encoded = serde_json::to_value(capture(&ui)?).map_err(|e| e.to_string())?;
    canonical(&mut original);
    canonical(&mut encoded);
    if original != encoded {
        return Err("UI sidecar meaning changed during reconstruction".into());
    }
    Ok(ui)
}

/// Global document/layer identities retained by the UI, including deliberately
/// stale aliases. The app must reserve this maximum with ensure_ids_above before
/// permitting receiver edits, in addition to identities in engine documents.
pub(crate) fn max_session_reference_id(ui: &UiState) -> u64 {
    let mut max = ui
        .filter_mask_target
        .into_iter()
        .chain(ui.properties_layer)
        .chain(ui.tool_options.adjustment_brush_followed)
        .chain(ui.frame_tool.selected)
        .chain(ui.slow_refresh_noticed.iter().copied())
        .max()
        .unwrap_or(0);
    if let Some((doc, layer)) = ui.arrow_default {
        max = max.max(doc).max(layer);
    }
    if let Some((doc, _)) = &ui.hidden_work_path {
        max = max.max(*doc);
    }
    if let Some((doc, _)) = ui.presets_ui.clone_cursor {
        max = max.max(doc.0);
    }
    if let Some(style) = &ui.type_insertion_style {
        max = max.max(style.document).max(style.layer);
    }
    if let Some(crate::direct_select::PathRef::Layer(id) | crate::direct_select::PathRef::TypePath(id)) = ui.direct_selection.target {
        max = max.max(id);
    }
    max
}

/// Bind decoded UI state to the *restored* engine session without changing either.
/// This finite protocol refuses unresolved actionable targets. Native dead hints
/// are retained where their native lookup explicitly ignores a missing target.
pub(crate) fn validate_session(ui: &UiState, session: &photocraft_engine::CoreSession) -> Result<(), String> {
    use photocraft_doc::{DocId, LayerContent, LayerId};
    use photocraft_engine::actions_cmds::ActionsExt;

    supported(ui)?;
    if max_session_reference_id(ui) > 10_000_000 {
        return Err("UI document/layer identity exceeds handoff bound".into());
    }
    let documents = session.documents();
    if documents.len() != ui.views.len() || documents.len() > MAX_VIEWS {
        return Err("UI cameras are not index-aligned with restored documents".into());
    }
    let ids: std::collections::HashSet<_> = documents.iter().map(|st| st.doc.id).collect();
    if ids.len() != documents.len() || ids.iter().any(|id| id.0 == 0) {
        return Err("duplicate or zero restored document identity".into());
    }
    if session.active_index().is_some_and(|i| i >= documents.len()) || (!documents.is_empty() && session.active().is_none()) {
        return Err("restored active document is invalid".into());
    }
    if ui.windows.iter().any(|window| window.document >= documents.len()) {
        return Err("UI window references missing document index".into());
    }
    let mut represented = std::collections::HashSet::new();
    let mut groups = std::collections::HashSet::new();
    for group in ui.document_windows.docked.iter().chain(ui.document_windows.floating.iter().map(|(group, _)| group)) {
        groups.insert(group.id);
        if group.documents.is_empty() || group.documents.iter().any(|id| !ids.contains(id)) {
            return Err("UI tab group references missing document".into());
        }
        represented.extend(group.documents.iter().copied());
    }
    if represented != ids {
        return Err("restored documents are absent from UI tab groups".into());
    }
    if ui.window_views.keys().any(|id| !groups.contains(id)) {
        return Err("UI window camera references missing tab group".into());
    }
    for view in ui.views.iter().chain(ui.windows.iter().map(|w| &w.view)).chain(ui.window_views.values()) {
        view_export(view)?;
    }
    if ui.canvas_tool_menu.is_some() {
        return Err("open canvas context menu requires runtime target rebinding".into());
    }
    // guide_select::selected deliberately lapses by position after a guide is
    // moved, deleted or undone. Preserve that inactive selection verbatim.
    if let Some(guide) = ui.selected_guide
        && (guide.doc >= documents.len() || !guide.position.is_finite())
    {
        return Err("guide selection has invalid document index or position".into());
    }
    for id in ui
        .filter_mask_target
        .into_iter()
        .chain(ui.properties_layer)
        .chain(ui.tool_options.adjustment_brush_followed)
        .chain(ui.frame_tool.selected)
        .chain(ui.slow_refresh_noticed.iter().copied())
    {
        if id == 0 {
            return Err("zero UI document/layer reference".into());
        }
    }
    if ui.arrow_default.is_some_and(|(doc, layer)| doc == 0 || layer == 0)
        || ui.hidden_work_path.as_ref().is_some_and(|(doc, _)| *doc == 0)
        || ui.presets_ui.clone_cursor.is_some_and(|(doc, point)| doc.0 == 0 || point.iter().any(|v| !v.is_finite()))
    {
        return Err("invalid retained UI source alias".into());
    }
    // arrow_default links only a matching (document, layer) tuple; clone_cursor,
    // hidden_work_path and slow_refresh_noticed are document-identity hints.
    // All can outlive a close/delete. Native lookups ignore absent identities;
    // reserving max_session_reference_id keeps them from naming a future object.
    let active = session.active();
    let active_layer = active.and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id)));
    if ui.mask_target && active_layer.is_none_or(|layer| layer.mask.is_none()) {
        return Err("UI pixel-mask target is absent from active layer".into());
    }
    if ui.vector_mask_target && active_layer.is_none_or(|layer| layer.vector_mask.is_none()) {
        return Err("UI vector-mask target is absent from active layer".into());
    }
    if let Some(id) = ui.filter_mask_target {
        let valid = active.and_then(|st| st.doc.layer(LayerId(id))).is_some_and(|layer| match &layer.content {
            LayerContent::Smart(smart) => smart.filter_mask.is_some(),
            _ => false,
        });
        if !valid {
            return Err("UI filter-mask target is absent".into());
        }
    }
    if ui.properties_layer.is_some_and(|id| active.is_none_or(|st| st.doc.layer(LayerId(id)).is_none())) {
        return Err("Properties target layer is absent".into());
    }
    if ui.frame_tool.selected.is_some_and(|id| active.is_none_or(|st| st.doc.layer(LayerId(id)).is_none())) {
        return Err("Frame tool target layer is absent".into());
    }
    if let Some(style) = &ui.type_insertion_style {
        let target = documents.iter().find(|st| st.doc.id == DocId(style.document));
        if target.is_none_or(|st| !matches!(st.doc.layer(LayerId(style.layer)).map(|l| &l.content), Some(LayerContent::Text(_)))) {
            return Err("type insertion style references missing document/text layer".into());
        }
        // Its session/revision/caret guard may intentionally be stale; the Type
        // tool then ignores it. The existing guard is not rewritten or rearmed.
    }
    if let Some(key) = ui.history_reveal {
        let valid = active.is_some_and(|st| match key {
            HistoryKey::Snapshot(id) => st.snapshots().iter().any(|snap| snap.id == id),
            HistoryKey::State(id) => st.history.row_of(id).is_some(),
            _ => false,
        });
        if !valid {
            return Err("History reveal target is absent".into());
        }
    }
    if let Some(target) = ui.direct_selection.target {
        let doc = active.map(|st| &*st.doc).ok_or_else(|| "path target has no active document".to_string())?;
        let path = match target {
            crate::direct_select::PathRef::Work => doc.work_path.as_ref(),
            crate::direct_select::PathRef::Saved(i) => doc.paths.get(i).map(|p| &p.path),
            crate::direct_select::PathRef::Layer(id) => doc.layer(LayerId(id)).and_then(|layer| match &layer.content {
                LayerContent::Shape(shape) => Some(&shape.path),
                _ => layer.vector_mask.as_ref().map(|mask| &mask.path),
            }),
            // Type Path conversion also depends on its generated path ownership,
            // which the finite idle protocol already refuses to reconstruct.
            crate::direct_select::PathRef::TypePath(_) | crate::direct_select::PathRef::Pen => {
                return Err("Type Path or pen selection requires ownership rebinding".into());
            }
        }
        .ok_or_else(|| "selected path target is absent".to_string())?;
        if ui
            .direct_selection
            .anchors
            .iter()
            .chain(ui.direct_selection.segment.iter())
            .any(|[subpath, knot]| path.subpaths.get(*subpath).is_none_or(|sub| *knot >= sub.knots.len()))
            || ui.direct_selection.shown.as_ref().is_some_and(|shown| shown.iter().any(|i| *i >= path.subpaths.len()))
        {
            return Err("selected path anchor, segment or component is absent".into());
        }
    } else if !ui.direct_selection.anchors.is_empty() || ui.direct_selection.segment.is_some() || ui.direct_selection.shown.is_some() {
        return Err("path component selection has no target".into());
    }
    // selected_path and layer_comp_selected intentionally retain a missing name/id:
    // vector_ui::active_path_name and comps_ui::target filter it before fallback.
    if let Some(index) = ui.analysis.note_selected
        && active.is_none_or(|st| index >= st.doc.notes.len())
    {
        return Err("Notes panel target is absent".into());
    }
    if let Some(number) = ui.slices.selected
        && active.is_none_or(|st| st.doc.slices.list.len() > 256 || !photocraft_doc::slices::resolve(&st.doc).iter().any(|slice| slice.number == number))
    {
        return Err("Slice tool target number is absent".into());
    }
    for (index, selection) in ui.type_panels.style_selection.iter().enumerate() {
        if selection.items.iter().chain(selection.lead.iter()).chain(selection.anchor.iter()).any(|id| {
            u32::try_from(*id).ok().is_none_or(|id| {
                active.is_none_or(|st| if index == 0 { st.doc.text_styles.char_style(id).is_none() } else { st.doc.text_styles.para_style(id).is_none() })
            })
        }) {
            return Err("type style panel selection is absent".into());
        }
    }
    if ui
        .analysis
        .log_selected
        .items
        .iter()
        .chain(ui.analysis.log_selected.lead.iter())
        .chain(ui.analysis.log_selected.anchor.iter())
        .any(|id| !session.analysis.log.iter().any(|row| row.id == *id))
    {
        return Err("Measurement Log selection is absent".into());
    }
    let actions = &session.actions().list;
    if let Some(row) = &ui.actions.panel.selected {
        let valid = match row {
            ActionSelection::Set(name) => actions.sets().contains(&name.as_str()),
            ActionSelection::Action(i) => actions.action(*i).is_some(),
            ActionSelection::Step(i, step) => actions.action(*i).is_some_and(|action| *step < action.steps.len()),
            _ => false,
        };
        if !valid {
            return Err("Actions panel selection is absent".into());
        }
    }
    if ui.actions.panel.selected_sets.iter().any(|name| !actions.sets().contains(&name.as_str())) {
        return Err("Actions selected set is absent".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::DocWindow;

    #[test]
    fn restored_session_binding_refuses_actionable_refs_and_keeps_native_dead_hints() {
        use photocraft_doc::{Color, ColorMode, DocId, Document, SampleType, Size};
        let mut session = photocraft_engine::Session::new();
        session.add_document(Document::with_background("fixture", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
        let st = session.active().unwrap();
        let doc = st.doc.id;
        let layer = st.active_layer.unwrap();
        let mut ui = UiState::default();
        ui.views.push(View::default());
        let mut group = craft::behavior::dock::DocumentGroup::new(0, vec![doc]);
        group.shown = Some(doc);
        ui.document_windows.docked.push(group);
        ui.arrow_default = Some((doc.0, layer.0 + 100)); // native tuple link may outlive deletion
        ui.slow_refresh_noticed.push(doc.0 + 200);
        ui.selected_guide = Some(crate::guide_select::SelectedGuide { doc: 0, vertical: false, position: 123.0 });
        assert!(validate_session(&ui, &session).is_ok());
        assert!(max_session_reference_id(&ui) >= layer.0 + 100);
        let mut bad = ui.clone();
        bad.document_windows.docked[0].documents = vec![DocId(doc.0 + 1)];
        assert!(validate_session(&bad, &session).is_err());
        bad = ui.clone();
        bad.filter_mask_target = Some(layer.0);
        assert!(validate_session(&bad, &session).is_err());
        bad = ui.clone();
        bad.history_reveal = Some(HistoryKey::State(u64::MAX));
        assert!(validate_session(&bad, &session).is_err());
        bad = ui;
        bad.direct_selection.target = Some(crate::direct_select::PathRef::Work);
        assert!(validate_session(&bad, &session).is_err());
    }

    #[test]
    fn cameras_tab_order_and_skipped_semantic_context_roundtrip() {
        let mut ui = UiState { tool: Tool::Brush, group_tools: vec![Tool::Brush, Tool::RectMarquee, Tool::Move], ..Default::default() };
        let mut view = View { zoom: 2.5, center: [12.0, 19.0], rotation: 30.0, ..Default::default() };
        view.clear_pending();
        ui.views = vec![view.clone(), View::default()];
        ui.next_id = 2;
        ui.windows.push(DocWindow { id: 1, document: 0, view: view.clone(), open: true, floating: false, focused: true, position: Some([50.0, 60.0]) });
        ui.window_views.insert(7, view);
        let mut group = craft::behavior::dock::DocumentGroup::new(7, vec![photocraft_doc::DocId(9), photocraft_doc::DocId(3)]);
        group.shown = Some(photocraft_doc::DocId(3));
        ui.document_windows.docked.push(group);
        ui.paint_folders.filter = "saved swatches".into();
        ui.paint_folders.toggled.insert(SwatchKey::Group("Custom".into()));
        ui.brush_picker_state.browser.filter = "soft".into();
        ui.swatches.selection = Selection::single(SwatchKey::Swatch("Ink".into()));
        ui.font_filters.script = Some(FontScript::Japanese);
        ui.histogram.range = Some(LevelRange::new(15.0, 200.0));
        ui.properties_linked = false;
        ui.arrow_default = Some((9, 42));
        ui.palette.recents.push(craft::keymap::CommandRef::new("layer.new.layer"));
        ui.type_panels.style_selection[0] = Selection::single(4);
        ui.analysis.log_selected = Selection::single(2);
        ui.task_bar_shown = Some([0.0, 1.0, 2.0, 3.0]);
        let dto = export(&ui).unwrap();
        let dto: UiHandoff = serde_json::from_slice(&serde_json::to_vec(&dto).unwrap()).unwrap();
        let restored = import(dto).unwrap();
        reconstructed_caches(&mut ui);
        assert_eq!(restored, ui);
        assert!(restored.views[0].pending.is_empty());
        assert_eq!(restored.views[1].pending, View::default().pending);
        assert_eq!(restored.document_windows.docked[0].documents, vec![photocraft_doc::DocId(9), photocraft_doc::DocId(3)]);
    }

    #[test]
    fn lost_session_meaning_and_unknown_tool_or_camera_request_are_refused() {
        let ui = UiState::default();
        let dto = export(&ui).unwrap();
        let mut unknown_tool = dto.clone();
        unknown_tool.tool = "unsupported-tool".into();
        assert!(import(unknown_tool).is_err());
        let mut duplicate_sidecar = dto.clone();
        duplicate_sidecar.actions_expanded = vec!["Action".into(), "Action".into()];
        assert!(import(duplicate_sidecar).is_err());
        let mut unknown_native = dto;
        unknown_native.native["unrecognized_session_field"] = Value::Bool(true);
        assert!(import(unknown_native).is_err());
        let mut editing = ui.clone();
        editing.text_edit_return_tool = Some(Tool::Move);
        assert!(export(&editing).is_err());
        let mut camera = ui;
        camera.views.push(View::default());
        let mut dto = export(&camera).unwrap();
        dto.views[0].pending.push((false, "not-a-native-view-command".into()));
        assert!(import(dto).is_err());
    }
}
