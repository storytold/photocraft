use std::collections::HashMap;

use photocraft_doc::DocId;

use super::{Map, PhotocraftApp, Show, SnapTo, Value, ViewOptions};
use crate::state::{Extras, UiState};

/// Last-set values of the View › Show flags that a new document inherits (#18534).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShowDefaults {
    pub(crate) grid: bool,
    pub(crate) smart_guides: bool,
    pub(crate) canvas_guides: bool,
    pub(crate) artboard_guides: bool,
    /// See [`PerDocShow::grid_over_extras`].
    pub(crate) grid_over_extras: bool,
}

impl Default for ShowDefaults {
    fn default() -> Self {
        let show = Show::default();
        Self {
            grid: Extras::default().grid,
            smart_guides: show.smart_guides,
            canvas_guides: show.canvas_guides,
            artboard_guides: show.artboard_guides,
            grid_over_extras: false,
        }
    }
}

impl ShowDefaults {
    pub(crate) fn guides(self) -> bool {
        self.canvas_guides || self.artboard_guides
    }
}

/// Per-document View › Show flags (#18534).
///
/// Layer Edges, Selection Edges, Target Path and Slices always start at their fixed defaults on a
/// new document (`false`, `true`, `true`, `false`); Grid, Smart Guides and the guide kinds take
/// their last-set value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PerDocShow {
    pub(crate) layer_edges: bool,
    pub(crate) selection_edges: bool,
    pub(crate) target_path: bool,
    pub(crate) grid: bool,
    pub(crate) guides: bool,
    pub(crate) smart_guides: bool,
    pub(crate) slices: bool,
    pub(crate) canvas_guides: bool,
    pub(crate) artboard_guides: bool,
    /// Grid was turned on while View › Extras was off, so it shows without Extras (#18532) until Extras is next turned
    /// off (#28098).
    pub(crate) grid_over_extras: bool,
    /// A selection was made while View › Extras was off, so its outline shows without Extras until Extras is next
    /// turned off (#5597, #21684).
    pub(crate) selection_over_extras: bool,
}

impl PerDocShow {
    pub(crate) fn for_new(defaults: ShowDefaults) -> Self {
        let fixed = Show::default();
        Self {
            layer_edges: fixed.layer_edges,
            selection_edges: fixed.selection_edges,
            target_path: fixed.target_path,
            grid: defaults.grid,
            guides: defaults.guides(),
            smart_guides: defaults.smart_guides,
            slices: fixed.slices,
            canvas_guides: defaults.canvas_guides,
            artboard_guides: defaults.artboard_guides,
            grid_over_extras: defaults.grid_over_extras,
            selection_over_extras: false,
        }
    }

    pub(crate) fn from_ui(ui: &UiState) -> Self {
        let s = ui.view.show;
        Self {
            layer_edges: s.layer_edges,
            selection_edges: s.selection_edges,
            target_path: s.target_path,
            grid: ui.extras.grid,
            guides: ui.extras.guides,
            smart_guides: s.smart_guides,
            slices: s.slices,
            canvas_guides: s.canvas_guides,
            artboard_guides: s.artboard_guides,
            grid_over_extras: ui.document_show.grid_over_extras,
            selection_over_extras: ui.document_show.selection_over_extras,
        }
    }

    pub(crate) fn apply_to_ui(self, ui: &mut UiState) {
        ui.extras.grid = self.grid;
        ui.extras.guides = self.guides;
        ui.document_show.grid_over_extras = self.grid_over_extras;
        ui.document_show.selection_over_extras = self.selection_over_extras;
        self.apply_to_show(&mut ui.view.show);
    }

    pub(crate) fn apply_to_show(self, show: &mut Show) {
        show.layer_edges = self.layer_edges;
        show.selection_edges = self.selection_edges;
        show.target_path = self.target_path;
        show.smart_guides = self.smart_guides;
        show.slices = self.slices;
        show.canvas_guides = self.canvas_guides;
        show.artboard_guides = self.artboard_guides;
    }
}

/// Per-document View › Show state keyed by document identity, alongside the last-set defaults
/// used by newly created documents and persisted across restarts (#18534).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DocumentShow {
    pub(crate) active: Option<DocId>,
    pub(crate) generation: u64,
    pub(crate) values: HashMap<DocId, PerDocShow>,
    pub(crate) defaults: ShowDefaults,
    /// The active document's [`PerDocShow::grid_over_extras`].
    pub(crate) grid_over_extras: bool,
    /// The active document's [`PerDocShow::selection_over_extras`].
    pub(crate) selection_over_extras: bool,
}

impl DocumentShow {
    /// View › Extras was turned off: it hides the grid and the selection outline of every document, also those shown
    /// while it was off before.
    pub(crate) fn extras_turned_off(&mut self) {
        self.hide_selections_over_extras();
        self.grid_over_extras = false;
        self.defaults.grid_over_extras = false;
        for show in self.values.values_mut() {
            show.grid_over_extras = false;
        }
    }

    /// Hides every selection outline shown while View › Extras is off.
    pub(crate) fn hide_selections_over_extras(&mut self) {
        self.selection_over_extras = false;
        for show in self.values.values_mut() {
            show.selection_over_extras = false;
        }
    }
}

/// Pixel aspect ratio (width / height of a pixel) of a preset id.
pub fn pixel_aspect_ratio(id: &str) -> f32 {
    // View › Pixel Aspect Ratio › Custom: `custom:<ratio>:<name>` (see `workspace_ui`).
    if let Some(r) = id.strip_prefix("custom:").and_then(|r| r.split(':').next()?.parse::<f32>().ok()) {
        return r;
    }
    super::FACTORY_PIXEL_ASPECTS.iter().find(|(factory, _)| *factory == id).map_or(1.0, |&(_, factor)| factor)
}

pub(super) fn show_slot<'a>(s: &'a mut Show, key: &str) -> Option<&'a mut bool> {
    Some(match key {
        "layerEdges" => &mut s.layer_edges,
        "selectionEdges" => &mut s.selection_edges,
        "targetPath" => &mut s.target_path,
        "pixelGrid" => &mut s.pixel_grid,
        "smartGuides" => &mut s.smart_guides,
        "brushPreview" => &mut s.brush_preview,
        "slices" => &mut s.slices,
        "notes" => &mut s.notes,
        "mesh" => &mut s.mesh,
        "editPins" => &mut s.edit_pins,
        "count" => &mut s.count,
        "canvasGuides" => &mut s.canvas_guides,
        "artboardGuides" => &mut s.artboard_guides,
        _ => return None,
    })
}

pub(super) fn snap_slot<'a>(s: &'a mut SnapTo, key: &str) -> Option<&'a mut bool> {
    Some(match key {
        "guides" => &mut s.guides,
        "grid" => &mut s.grid,
        "layers" => &mut s.layers,
        "slices" => &mut s.slices,
        "documentBounds" => &mut s.document_bounds,
        _ => return None,
    })
}

/// The saved flag of Artboard Guides, kept only when it differs from Canvas Guides (#26787).
const BOARD_GUIDES: &str = "boardGuides";

/// Every [`show_slot`] key saved under `show`: all but `artboardGuides`, saved as [`BOARD_GUIDES`].
const SHOW_KEYS: [&str; 12] =
    ["layerEdges", "selectionEdges", "targetPath", "pixelGrid", "smartGuides", "brushPreview", "slices", "notes", "mesh", "editPins", "count", "canvasGuides"];

/// Where Show Extras Options' choices are saved, by [`IN_EXTRAS_KEYS`].
const IN_EXTRAS: &str = "inExtras";

/// The keys of the items Show Extras Options lists (#31969). Any other key is not restored: the dialog could not undo it.
const IN_EXTRAS_KEYS: [&str; 13] = [
    "selectionEdges",
    "targetPath",
    "notes",
    "layerEdges",
    "count",
    "editPins",
    "grid",
    "canvasGuides",
    "artboardGuides",
    "artboardNames",
    "smartGuides",
    "slices",
    "mesh",
];

/// Whether View › Extras hides the item `key`; `None` for an item the dialog doesn't list.
fn in_extras(view: &ViewOptions, key: &str) -> Option<bool> {
    match key {
        "grid" => Some(view.grid_in_extras),
        "artboardNames" => Some(view.artboard_names_in_extras),
        _ if IN_EXTRAS_KEYS.contains(&key) => show_slot(&mut { view.in_extras }, key).copied(),
        _ => None,
    }
}

/// Where [`in_extras`] reads the item `key`; `None` for an item the dialog doesn't list.
fn in_extras_slot<'a>(view: &'a mut ViewOptions, key: &str) -> Option<&'a mut bool> {
    match key {
        "grid" => Some(&mut view.grid_in_extras),
        "artboardNames" => Some(&mut view.artboard_names_in_extras),
        _ if IN_EXTRAS_KEYS.contains(&key) => show_slot(&mut view.in_extras, key),
        _ => None,
    }
}

/// Every [`snap_slot`] key.
const SNAP_KEYS: [&str; 5] = ["guides", "grid", "layers", "slices", "documentBounds"];

/// The flags of `now` that differ from `def`, by key (`None` when none do).
fn changed_flags<T: Copy>(now: T, def: T, keys: &[&str], slot: impl for<'a> Fn(&'a mut T, &str) -> Option<&'a mut bool>) -> Option<Value> {
    let (mut now, mut def) = (now, def);
    let diff: Map<String, Value> = keys
        .iter()
        .filter_map(|k| {
            let v = *slot(&mut now, k)?;
            (Some(v) != slot(&mut def, k).copied()).then(|| ((*k).to_string(), Value::Bool(v)))
        })
        .collect();
    (!diff.is_empty()).then_some(Value::Object(diff))
}

/// View › Extras, Show and Snap To as remembered across restarts (`Preferences::view_extras`):
/// only what differs from the defaults, so a default changed in a later release still reaches
/// users who never touched that item. `Null` when nothing differs.
fn remembered(app: &PhotocraftApp) -> Value {
    let (v, def) = (&app.ui.view, crate::state::Extras::default());
    let defaults = app.ui.document_show.defaults;
    let mut m = Map::new();
    if v.extras != ViewOptions::default().extras {
        m.insert("extras".into(), Value::Bool(v.extras));
    }
    // View › Show › Grid and Guides live in `UiState::extras` beside the rulers and snapping;
    // persist the last-set defaults rather than whichever document tab happens to be active (#18534).
    if defaults.grid != def.grid {
        m.insert("grid".into(), Value::Bool(defaults.grid));
    }
    if defaults.grid && defaults.grid_over_extras && !v.extras {
        m.insert("gridOverExtras".into(), Value::Bool(true));
    }
    if defaults.guides() != def.guides {
        m.insert("guides".into(), Value::Bool(defaults.guides()));
    }
    if defaults.artboard_guides != defaults.canvas_guides {
        m.insert(BOARD_GUIDES.into(), Value::Bool(defaults.artboard_guides));
    }
    let last_snap = app.ui.document_snap.last_toggle;
    if last_snap != def.snap {
        m.insert("snap".into(), Value::Bool(last_snap));
    }
    let def_show = Show::default();
    let mut persisted_show = v.show;
    // Fixed new-document defaults never persist across restarts; inherited ones persist last-set.
    persisted_show.layer_edges = def_show.layer_edges;
    persisted_show.selection_edges = def_show.selection_edges;
    persisted_show.target_path = def_show.target_path;
    persisted_show.slices = def_show.slices;
    persisted_show.smart_guides = defaults.smart_guides;
    persisted_show.canvas_guides = defaults.canvas_guides;
    if let Some(show) = changed_flags(persisted_show, def_show, &SHOW_KEYS, show_slot) {
        m.insert("show".into(), show);
    }
    // Every item follows Extras by default, so only those left out are saved.
    let left_out: Map<String, Value> =
        IN_EXTRAS_KEYS.iter().filter(|k| in_extras(v, k) == Some(false)).map(|k| ((*k).to_string(), Value::Bool(false))).collect();
    if !left_out.is_empty() {
        m.insert(IN_EXTRAS.into(), Value::Object(left_out));
    }
    if let Some(snap) = changed_flags(v.snap_to, SnapTo::default(), &SNAP_KEYS, snap_slot) {
        m.insert("snapTo".into(), snap);
    }
    if m.is_empty() { Value::Null } else { Value::Object(m) }
}

/// Remember View › Extras, Show, Show Extras Options and Snap To in the preferences once the user lets go of the
/// pointer (#3762). Cheap: a small JSON compare per frame. Run every frame, so items set by the
/// control channel or the Show Extras Options dialog are remembered too.
pub fn persist(app: &mut PhotocraftApp, ctx: &egui::Context) {
    // The remembered Snap To targets are the active document's (#19610).
    super::sync_snap_to(app);
    if ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    let now = remembered(app);
    if app.session.prefs().view_extras != now {
        app.session.prefs.edit(|p| p.view_extras = now);
    }
}

/// Restore the remembered View › Extras, Show and Snap To items at launch. A hand-edited file
/// can't break them: an unknown key or a value that isn't a boolean keeps its default.
pub fn restore(app: &mut PhotocraftApp) {
    let saved = app.session.prefs().view_extras.clone();
    if !saved.is_null() && !saved.is_object() {
        log::warn!("Preferences: the remembered View › Show items are not an object; using the defaults");
        return;
    }
    let flag = |k: &str| saved.get(k).and_then(Value::as_bool);
    if let Some(on) = flag("extras") {
        app.ui.view.extras = on;
    }
    if let Some(on) = flag("grid") {
        app.ui.extras.grid = on;
        app.ui.document_show.defaults.grid = on;
    }
    if let Some(on) = flag("gridOverExtras") {
        app.ui.document_show.grid_over_extras = on;
        app.ui.document_show.defaults.grid_over_extras = on;
    }
    if let Some(on) = flag("snap") {
        app.ui.extras.snap = on;
        app.ui.document_snap.last_toggle = on;
    }
    let show = &mut app.ui.view.show;
    for (k, v) in saved.get("show").and_then(Value::as_object).into_iter().flatten() {
        // Fixed new-document Show defaults ignore any stale persisted values (#18534).
        if matches!(k.as_str(), "layerEdges" | "selectionEdges" | "targetPath" | "slices") {
            continue;
        }
        if let (Some(slot), Some(on)) = (show_slot(show, k), v.as_bool()) {
            *slot = on;
        }
    }
    // Older preferences kept Canvas Guides on even when the separate master hid the guides.
    if flag("guides") == Some(false) {
        show.canvas_guides = false;
    }
    // Before #26787 a board's guides followed Canvas Guides, whatever `artboardGuides` said.
    show.artboard_guides = flag(BOARD_GUIDES).unwrap_or(show.canvas_guides);
    app.ui.extras.guides = show.canvas_guides || show.artboard_guides;
    app.ui.document_show.defaults.smart_guides = show.smart_guides;
    app.ui.document_show.defaults.canvas_guides = show.canvas_guides;
    app.ui.document_show.defaults.artboard_guides = show.artboard_guides;
    for (k, v) in saved.get(IN_EXTRAS).and_then(Value::as_object).into_iter().flatten() {
        if let (Some(slot), Some(on)) = (in_extras_slot(&mut app.ui.view, k), v.as_bool()) {
            *slot = on;
        }
    }
    for (k, v) in saved.get("snapTo").and_then(Value::as_object).into_iter().flatten() {
        if let (Some(slot), Some(on)) = (snap_slot(&mut app.ui.view.snap_to, k), v.as_bool()) {
            *slot = on;
        }
    }
}
