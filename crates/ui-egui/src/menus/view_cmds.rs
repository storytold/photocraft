//! Shell-side View, Window and Type menu items: screen modes, Extras and the Show / Snap To
//! toggles, view flipping, document arrangement (tiles, n-up, floating windows,
//! Match Zoom/Location), type UI preferences, and the picker/dialog front ends of the engine's
//! File commands.
//!
//! Everything here is view or window state ([`ViewOptions`], serde, part of `UiState`, so the
//! control channel reads and drives it). Anything that changes a document is an engine command;
//! this module only opens its dialog or file picker first.

use std::collections::{BTreeMap, HashMap};

use craft::ui::shell::ScreenMode;
use photocraft_doc::DocId;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use crate::canvas::rulers::GuideKinds;

mod actual_size;
mod arrange;
pub(crate) mod dialogs;
mod dispatch;
mod options;

pub(crate) use arrange::{BeforeActivation, document_area_laid_out, document_is_floating, limit_activated_tab};
pub(crate) use dialogs::{
    DATA_SETS, nest_artboard_export_options, nest_data_sets_compatibility, nest_layer_comps_export_options, strip_artboard_name_options, write_copy,
    write_copy_with,
};
#[cfg(test)]
use dispatch::is_enabled_with_engine;
pub use dispatch::{active_path_targeted, handles, leave_full_screen_without_document, needs_document, nothing_to_correct, opentype_dashed, show_dashed};
pub(crate) use dispatch::{choose_pixel_aspect, opentype_deferral, opentype_greyed_by_pixel_layer};
pub(crate) use options::{DocumentShow, PerDocShow};
pub use options::{persist, pixel_aspect_ratio, restore};

/// Overlay commands still available to Properties, custom shortcuts and automation.
pub(crate) const OVERLAY_COMMANDS_WITHOUT_MENU_ROWS: &[(&str, &str)] = &[("view.show.pixelGrid", "Pixel Grid"), ("view.show.brushPreview", "Brush Preview")];

/// The kinds of guide the active document holds. While it holds one kind, View › Show › Guides follows that kind's entry
/// alone (#18903, #26787).
pub(super) fn held_guide_kinds(app: &PhotocraftApp) -> GuideKinds {
    app.session.active().map(|st| GuideKinds::among(&st.doc, &st.doc.guides)).unwrap_or_default()
}

/// View › Show flags (Photoshop defaults).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, craft::ui::contract::MemoProps)]
#[serde(default)]
pub struct Show {
    pub layer_edges: bool,
    pub selection_edges: bool,
    pub target_path: bool,
    pub pixel_grid: bool,
    pub smart_guides: bool,
    pub brush_preview: bool,
    pub slices: bool,
    pub notes: bool,
    pub mesh: bool,
    pub edit_pins: bool,
    pub count: bool,
    pub canvas_guides: bool,
    pub artboard_guides: bool,
}

impl Default for Show {
    fn default() -> Self {
        Self {
            layer_edges: false,
            selection_edges: true,
            target_path: true,
            pixel_grid: true,
            smart_guides: true,
            brush_preview: true,
            slices: false,
            notes: true,
            mesh: true,
            edit_pins: true,
            count: true,
            canvas_guides: true,
            artboard_guides: true,
        }
    }
}

/// View › Snap To targets (snapping itself is the `view.snap` master switch).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, craft::ui::contract::MemoProps)]
#[serde(default)]
pub struct SnapTo {
    pub guides: bool,
    pub grid: bool,
    pub layers: bool,
    pub slices: bool,
    pub document_bounds: bool,
}

impl Default for SnapTo {
    fn default() -> Self {
        Self { guides: true, grid: true, layers: true, slices: true, document_bounds: true }
    }
}

/// View › Show › Pattern Preview Tile Bounds: a check item per document, live only while Pattern Preview is on, and not
/// one of the Show flags Show Extras Options lists.
pub(crate) const TILE_BOUNDS: &str = "view.show.patternPreviewTileBounds";

/// An open document as Pattern Preview Tile Bounds keeps its choice: its id and its tracked source. A document opened
/// under a closed one's persisted id is another source, so it doesn't inherit that document's choice.
pub(crate) type DocInstance = (photocraft_doc::DocId, u64);

/// Document `doc` as Pattern Preview Tile Bounds keeps it; `None` when it isn't open.
pub(crate) fn doc_instance(app: &PhotocraftApp, doc: photocraft_doc::DocId) -> Option<DocInstance> {
    Some((doc, app.session.tracked(doc)?.source()))
}

/// View-, window- and type-preference state of the shell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft::ui::contract::MemoProps)]
#[serde(default)]
pub struct ViewOptions {
    /// View › Screen Mode (F cycles). Saved as "standard" | "fullScreenWithMenuBar" | "fullScreen".
    #[serde(with = "screen_mode_names")]
    #[memo_props(hash = "craft-shell's screen mode: a fieldless enum")]
    pub screen_mode: ScreenMode,
    /// View › Extras (⌘H): master switch for guides, grid, edges and other overlays.
    pub extras: bool,
    pub show: Show,
    /// The active document's View › Snap To targets; the remembered ones when no document is open.
    pub snap_to: SnapTo,
    /// The document [`Self::snap_to`] belongs to (#19610): the last active one, kept after it closes
    /// so the next new document starts with its targets.
    #[serde(skip)]
    #[memo_props(covered_by = "snap_to", reason = "only names whose targets `snap_to` holds")]
    pub snap_to_doc: Option<DocId>,
    /// Snap To targets of the other open documents, by document (#19610).
    #[serde(skip)]
    #[memo_props(covered_by = "snap_to", reason = "the active document's targets are `snap_to`; the others are drawn only once active")]
    pub snap_to_docs: HashMap<DocId, SnapTo>,
    /// View › Flip Horizontal: mirror the view only (the document is untouched).
    pub flip_horizontal: bool,
    /// View › Pixel Aspect Ratio preset id ("square", "d1DvNtsc", …) and its correction toggle.
    pub pixel_aspect: String,
    pub pixel_aspect_correction: bool,
    /// The active document's View › Pattern Preview; the last one's when no document is open. Like [`Self::snap_to`] it
    /// belongs to the document [`Self::snap_to_doc`] names, and a new document starts with it (#32397).
    pub pattern_preview: bool,
    /// Pattern Preview of the other open documents, by document id, each with the tracked source of the opening it was
    /// set in ([`DocInstance`]): a document reopened under its id doesn't take it.
    #[serde(skip)]
    #[memo_props(covered_by = "pattern_preview", reason = "the active document's mode is `pattern_preview`; the others are drawn only once active")]
    pub pattern_preview_docs: BTreeMap<u64, (u64, bool)>,
    /// The documents whose View › Show › Pattern Preview Tile Bounds is unchecked; every other document shows it
    /// while Pattern Preview is on. Turning Pattern Preview on checks it for that document again (#18315). A closed
    /// document's entry goes in `sync_views`.
    #[memo_props(hash = "plain model ids")]
    pub tile_bounds_hidden: Vec<DocInstance>,
    /// View › Pixel Art Preview: the canvas shows one document pixel per screen pixel at any zoom, sampled instead of
    /// filtered, so zoomed out a black and white picture (a Threshold preview) stays black and white (#9831). View only:
    /// document, export and sampled pixels are unchanged; the Navigator stays filtered.
    pub pixel_art_preview: bool,
    /// Type › Language Options: "defaultFeatures" | "eastAsianFeatures" | "middleEasternFeatures".
    pub language_features: String,
    /// Parameters from the last successfully applied New Guide Layout dialog, restored at launch
    /// from `Preferences::dialogs` (`guide_layout_ui::restore`).
    pub guide_layout: Value,
    /// Developer overlay of the active layer's storage tiles (tile_overlay.rs), set with the
    /// control channel's `ui.set {"tileGrid": true}`.
    pub tile_grid: bool,
}

/// Factory New Guide Layout values (Alt+Reset and a fresh ViewOptions).
pub(crate) fn default_guide_layout() -> Value {
    json!({"columns": 8, "gutter": 20, "rows": 0, "rowGutter": 0, "margin": 0, "centerColumns": false, "clearExisting": false})
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            screen_mode: ScreenMode::Standard,
            extras: true,
            show: Show::default(),
            snap_to: SnapTo::default(),
            snap_to_doc: None,
            snap_to_docs: HashMap::new(),
            flip_horizontal: false,
            pixel_aspect: "square".into(),
            // Photoshop shows non-square pixels corrected until the user turns it off.
            pixel_aspect_correction: true,
            pattern_preview: false,
            pattern_preview_docs: BTreeMap::new(),
            tile_bounds_hidden: Vec::new(),
            pixel_art_preview: false,

            language_features: "defaultFeatures".into(),
            guide_layout: default_guide_layout(),
            tile_grid: false,
        }
    }
}

impl ViewOptions {
    /// The View › Snap To targets of `doc` (#19610): its own once it has been active, else those of
    /// the last active document, which a new document starts with.
    pub(crate) fn snap_to_of(&self, doc: Option<DocId>) -> SnapTo {
        match doc {
            Some(doc) if self.snap_to_doc != Some(doc) => self.snap_to_docs.get(&doc).copied().unwrap_or(self.snap_to),
            _ => self.snap_to,
        }
    }
    /// View › Pattern Preview of `doc` (#32397): its own once it has been active, else that of the last active document,
    /// which a new document starts with.
    pub(crate) fn pattern_preview_of(&self, doc: Option<DocId>) -> bool {
        match doc {
            Some(doc) if self.snap_to_doc != Some(doc) => self.pattern_preview_docs.get(&doc.0).map_or(self.pattern_preview, |(_, on)| *on),
            _ => self.pattern_preview,
        }
    }
    /// Is an overlay with this Show flag visible (Extras on and the flag on)?
    pub fn shows(&self, flag: bool) -> bool {
        self.extras && flag
    }
    /// Whether document `doc` outlines its original tile among the Pattern Preview copies: Pattern Preview on, View ›
    /// Show › Pattern Preview Tile Bounds checked for it, and Extras on.
    pub(crate) fn shows_tile_bounds(&self, doc: DocInstance) -> bool {
        self.pattern_preview_of(Some(doc.0)) && self.shows(!self.tile_bounds_hidden.contains(&doc))
    }
    /// Whether the screen mode shows the body only.
    pub fn hides_chrome(&self) -> bool {
        self.screen_mode.body_only()
    }
    /// Whether the screen mode hides the document tabs.
    pub fn hides_tabs(&self) -> bool {
        !self.screen_mode.tabs_visible()
    }
    /// Horizontal display scale of a document pixel: the pixel aspect ratio while View › Pixel
    /// Aspect Ratio Correction is on, else 1 (square). The document's pixels never change.
    pub fn display_aspect(&self) -> f32 {
        let r = pixel_aspect_ratio(&self.pixel_aspect);
        // `ui.set` can store any string; only the dialog's 0.1–10 range is drawn.
        if self.pixel_aspect_correction && r.is_finite() { r.clamp(0.1, 10.0) } else { 1.0 }
    }
    /// Whether the screen mode shows the canvas's scroll bars: only Standard Screen Mode does (#31565).
    pub fn shows_scrollbars(&self) -> bool {
        self.screen_mode.tabs_visible()
    }
    /// Whether the screen mode shows the documents' status bar, where Window › Status Bar has it on: only Standard
    /// Screen Mode does (#31565).
    pub fn shows_status_bar(&self) -> bool {
        self.screen_mode.tabs_visible()
    }
}

/// The active document's id.
fn active_doc(app: &PhotocraftApp) -> Option<DocId> {
    app.session.active().map(|st| st.doc.id)
}

/// Whether View › Pattern Preview is on for the active document, also before [`sync_snap_to`] has run for it.
pub(crate) fn pattern_preview_on(app: &PhotocraftApp) -> bool {
    app.ui.view.pattern_preview_of(active_doc(app))
}

/// Make [`ViewOptions::snap_to`] the active document's Snap To targets (#19610), and
/// [`ViewOptions::pattern_preview`] its Pattern Preview (#32397): the targets of the
/// document it held go back to that document, if it is still open. A document open but not yet
/// active is given the targets held now. With no document open it keeps the last ones; only the Pattern Preview of
/// documents no longer open goes, so a document reopened under a closed one's id doesn't take it.
pub(crate) fn sync_snap_to(app: &mut PhotocraftApp) {
    let sources: BTreeMap<u64, u64> = app.session.documents().iter().map(|st| (st.doc.id.0, st.source())).collect();
    app.ui.view.pattern_preview_docs.retain(|d, (source, _)| sources.get(d) == Some(source));
    let Some(doc) = active_doc(app) else { return };
    let open: Vec<DocId> = app.session.documents().iter().map(|st| st.doc.id).collect();
    let v = &mut app.ui.view;
    // A document opened but not yet active (several files opened together) takes the targets held
    // now, so a later change to the active document's targets does not reach it.
    for d in &open {
        if v.snap_to_doc != Some(*d) {
            v.snap_to_docs.entry(*d).or_insert(v.snap_to);
        }
    }
    for (d, source) in &sources {
        if v.snap_to_doc != Some(DocId(*d)) {
            v.pattern_preview_docs.entry(*d).or_insert((*source, v.pattern_preview));
        }
    }
    if v.snap_to_doc != Some(doc) {
        let now = v.snap_to_of(Some(doc));
        let pattern_now = v.pattern_preview_of(Some(doc));
        if let Some(prev) = v.snap_to_doc {
            v.snap_to_docs.insert(prev, v.snap_to);
            if let Some(source) = sources.get(&prev.0) {
                v.pattern_preview_docs.insert(prev.0, (*source, v.pattern_preview));
            }
        }
        v.snap_to = now;
        v.pattern_preview = pattern_now;
        v.snap_to_doc = Some(doc);
    }
    v.snap_to_docs.retain(|d, _| *d != doc && open.contains(d));
    v.pattern_preview_docs.remove(&doc.0);
}

/// Run a View, Window or Type item ([`dispatch::invoke`]) on the active document's Snap To targets.
pub fn invoke(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if handles(id) {
        sync_snap_to(app);
    }
    dispatch::invoke(app, ctx, id, params)
}

/// Whether a View item is available ([`dispatch::is_enabled`]). Snap To › None reads the active
/// document's targets, also before [`sync_snap_to`] has run for it.
pub fn is_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    if id == "view.snapTo.none" {
        let s = app.ui.view.snap_to_of(active_doc(app));
        return Some(s.guides || s.grid || s.layers || s.slices || s.document_bounds);
    }
    dispatch::is_enabled(app, id)
}

/// Whether a View item is checked ([`dispatch::checked`]), a Snap To target by the active document's targets.
pub fn checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    if let Some(k) = id.strip_prefix("view.snapTo.") {
        let mut s = app.ui.view.snap_to_of(active_doc(app));
        return options::snap_slot(&mut s, k).map(|b| *b);
    }
    dispatch::checked(app, id)
}

/// Whether the contextual task bars, which the canvas body draws, hide with the shell: the user hid the editor's
/// chrome with Tab in Standard Screen Mode (#16841) or only the dock with Shift+Tab (#19903), or Full Screen Mode
/// shows the canvas alone (#31620). The shell keeps that state, hides its own bars by it, and hides the panel dock and its
/// toolbar through `ShellCx`.
pub(crate) fn chrome_hiding(app: &crate::PhotocraftApp) -> bool {
    let chrome = craft::ui::shell::chrome_state(app.ctx(), egui::ViewportId::ROOT);
    chrome.chrome_hidden || chrome.panels_hidden || full_screen_hiding(app)
}

/// Whether Full Screen Mode hides the bars: it does until Tab shows them. A panel revealed at a window edge, or the
/// dock alone with Shift+Tab, does not bring them back.
fn full_screen_hiding(app: &crate::PhotocraftApp) -> bool {
    app.ui.view.screen_mode == craft::ui::shell::ScreenMode::FullScreen && !app.full_screen_bars
}

/// Whether Tab shows the bars and panels in a body-only window. The toolbar's dock shows there by Tab or by its edge's
/// reveal; Shift+Tab alone shows every dock without the toolbar (#28305).
pub(crate) fn tab_shows_bars(shell: &craft::ui::runtime::env::ShellCx) -> bool {
    use craft::ui::contract::PaneEdge;
    use craft::ui::runtime::env::{BodyMode, RevealEdge};
    // Under the bars Tab shows, Shift+Tab hides the end dock instead.
    let docks_alone = shell.dock_flipped() && shell.dock_visible(PaneEdge::End);
    shell.body_mode() == BodyMode::Only && shell.dock_visible(PaneEdge::Start) && !docks_alone && !shell.edge_revealed(RevealEdge::Start)
}

/// [`chrome_hiding`] while drawing in `ui`: the shell publishes its stored state after the body, so a bar drawn in
/// the body reads the same pass as the dock.
pub(crate) fn chrome_hiding_in(app: &crate::PhotocraftApp, ui: &egui::Ui) -> bool {
    use craft::ui::runtime::env::{Env, ShellEntry};
    let shell = Env::of(ui).get::<ShellEntry>().0;
    shell.map_or_else(|| chrome_hiding(app), |shell| shell.chrome_hidden() || shell.panels_hidden() || full_screen_hiding(app))
}

/// The saved and command names of the screen modes, in [`ScreenMode`]'s cycle order.
const SCREEN_MODES: [&str; 3] = ["standard", "fullScreenWithMenuBar", "fullScreen"];

/// The one mapping between [`ScreenMode`] and its names (the saved form and the `view.screenMode.<name>` ids).
mod screen_mode_names {
    use craft::ui::shell::ScreenMode;
    use serde::{Deserialize, Deserializer, Serializer};

    use super::SCREEN_MODES;

    /// The name of `mode`.
    pub(in super::super) fn name(mode: ScreenMode) -> &'static str {
        match mode {
            ScreenMode::Standard => SCREEN_MODES[0],
            ScreenMode::FullScreenWithMenuBar => SCREEN_MODES[1],
            ScreenMode::FullScreen => SCREEN_MODES[2],
            // `ScreenMode` is non-exhaustive; a mode added later has no saved name yet and saves as Standard.
            _ => SCREEN_MODES[0],
        }
    }

    /// The mode named `name`, if it is one.
    pub(in super::super) fn parse(name: &str) -> Option<ScreenMode> {
        [ScreenMode::Standard, ScreenMode::FullScreenWithMenuBar, ScreenMode::FullScreen].into_iter().find(|mode| self::name(*mode) == name)
    }

    pub(super) fn serialize<S: Serializer>(mode: &ScreenMode, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(name(*mode))
    }

    /// An unknown name is Standard.
    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<ScreenMode, D::Error> {
        let saved = String::deserialize(deserializer)?;
        Ok(parse(&saved).unwrap_or_default())
    }
}
/// View › Pixel Aspect Ratio's factory entries as (id, factor), in submenu order. Square comes first and is never
/// deleted; the user can delete the others (`workspace_ui`), but each id keeps its factor, so a view that uses a
/// deleted entry keeps its look.
pub(crate) const FACTORY_PIXEL_ASPECTS: [(&str, f32); 8] = [
    ("square", 1.0),
    ("d1DvNtsc", 0.9091),
    ("d1DvPal", 1.094),
    ("d1DvNtscWidescreen", 1.2121),
    ("hdv1080", 1.333),
    ("d1DvPalWidescreen", 1.4587),
    ("anamorphic2To1", 2.0),
    ("dvcproHd1080", 1.5),
];

/// Whether `id` is a factory pixel aspect ratio's id.
pub(crate) fn is_factory_pixel_aspect(id: &str) -> bool {
    FACTORY_PIXEL_ASPECTS.iter().any(|(factory, _)| *factory == id)
}

const LANGUAGE: [&str; 3] = ["defaultFeatures", "eastAsianFeatures", "middleEasternFeatures"];
#[cfg(test)]
#[path = "view_cmds/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "view_cmds/calculations_remember_tests.rs"]
mod calculations_remember_tests;

#[cfg(test)]
#[path = "view_cmds/fit_image_sticky_tests.rs"]
mod fit_image_sticky_tests;

#[cfg(test)]
#[path = "view_cmds/clut_grid_field_tests.rs"]
mod clut_grid_field_tests;
#[cfg(test)]
#[path = "view_cmds/fit_image_layout_tests.rs"]
mod fit_image_layout_tests;

#[cfg(test)]
#[path = "view_cmds/save_a_copy_name_tests.rs"]
mod save_a_copy_name_tests;

#[cfg(test)]
#[path = "view_cmds/arrange_enabled_tests.rs"]
mod arrange_enabled_tests;

#[cfg(test)]
#[path = "view_cmds/arrange_float_keeps_panes_tests.rs"]
mod arrange_float_keeps_panes_tests;

#[cfg(test)]
#[path = "view_cmds/arrange_match_rotation_enabled_tests.rs"]
mod arrange_match_rotation_enabled_tests;

#[cfg(test)]
#[path = "view_cmds/arrange_n_up_placement_tests.rs"]
mod arrange_n_up_placement_tests;

#[cfg(test)]
#[path = "view_cmds/arrange_tile_order_tests.rs"]
mod arrange_tile_order_tests;

#[cfg(test)]
#[path = "view_cmds/batch_source_options_tests.rs"]
mod batch_source_options_tests;

#[cfg(test)]
#[path = "view_cmds/file_info_title_labels_tests.rs"]
mod file_info_title_labels_tests;

#[cfg(test)]
#[path = "view_show_slices_default_tests.rs"]
mod view_show_slices_default_tests;

#[cfg(test)]
#[path = "view_cmds/actual_size_tests.rs"]
mod actual_size_tests;

#[cfg(test)]
#[path = "view_show_artboard_names_tests.rs"]
mod view_show_artboard_names_tests;

#[cfg(test)]
#[path = "view_show_submenu_entries_tests.rs"]
mod view_show_submenu_entries_tests;

#[cfg(test)]
#[path = "view_snap_to_per_document_tests.rs"]
mod view_snap_to_per_document_tests;

#[cfg(test)]
#[path = "view_cmds/arrange_n_up_window_count_tests.rs"]
mod arrange_n_up_window_count_tests;

#[cfg(test)]
#[path = "view_show_none_tests.rs"]
mod view_show_none_tests;

#[cfg(test)]
#[path = "view_cmds/type_anti_alias_check_tests.rs"]
mod type_anti_alias_check_tests;

#[cfg(test)]
#[path = "view_pattern_preview_document_tests.rs"]
mod view_pattern_preview_document_tests;
