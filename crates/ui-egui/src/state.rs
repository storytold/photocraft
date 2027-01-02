//! UI state as plain data, so the control channel (and later MCP) can read and drive every
//! aspect of the interface: tools, zoom, panels, dialogs and windows.

use serde::{Deserialize, Serialize};

mod color_panel;
mod panel_state;
mod text_edit;
mod tool;
mod tool_options;
mod transform;

use std::collections::{BTreeSet, HashMap};

use craft::behavior::dock::DocumentWindows;
use craft::color_ui::ui::{SwatchKey, SwatchesState};
use craft::draw::ui::{BrushPickerState, GradientRef};
use craft::imaging::ui::scopes::ScopePanelState;
use craft::layers::ui::filter::LayerFilter;
use craft::layers::ui::options::LayersSettings;
use craft::ui::canvas::{SplitAt, ViewCommands, ViewRequest};
use craft::ui::contract::Tracked;
use craft::ui::patterns::presets::{DefaultOpen, PresetRow, PresetState, PresetView};
use photocraft_doc::DocId;

use crate::panels::brush_panel::brushes::BrushKey;

pub use color_panel::ColorPanelState;
pub use panel_state::{CurvesEditorState, PointCurveDrag, PointCurveState};
pub use text_edit::{MaskSelectionMode, StyledTextClipboard, TextEdit, TypeInsertionStyle, TypeTransform};
pub use tool::Tool;
pub use tool_options::{
    GenerativeMode, GenerativeProcessing, MarqueeOptions, ObjectFinderMode, OverlayShow, QuickSelectionMode, REMOVE_OVERLAY_COLOR, REMOVE_OVERLAY_OPACITY,
    RemoveGenerative, SampleAllLayers, SelectionOverlayColor, ToneOptions, ToolOptions, TypeColor, WarpGuideColor, WarpGuideOptions, WarpGuideShow,
};
use tool_options::{default_brush_tool, yes};
pub(crate) use transform::TransformHint;
pub use transform::{CamTransform, ContentAwareOptions, DocMap, Extras, FreeTransform, MadeLayer, Placed, SessionWarp, cylinder_moved, placed_state};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Panels {
    /// A save without this flag shows the bar, as one that holds only the task bar's fields does (#20163).
    #[serde(default = "yes")]
    pub options_bar: bool,
    #[serde(default = "yes")]
    pub status_bar: bool,
    /// The title bar with the in-window menus. An app that embeds PhotoCraft's UI and draws its own
    /// bar can hide it; the caption buttons of a custom title bar go with it.
    #[serde(default = "yes")]
    pub menu_bar: bool,
    /// Window › Contextual Task Bar (#10890): the small floating bar under the Crop tool's frame
    /// (`crop_task_bar`). Its ⋯ menu's Hide bar clears it too.
    #[serde(default = "yes")]
    pub context_task_bar: bool,
    /// Where that bar sits: following its frame, or dragged or pinned (the framework `TaskBar`).
    #[serde(default)]
    pub task_bar: TaskBarPlace,
}

pub use craft::ui::canvas_controls::TaskBarPlace;

/// What the contextual task bar was last shown for (#16758). A bar shown for another context puts an unpinned
/// place back to automatic placement; a pinned one keeps it. Not saved: it lives for the session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TaskBarContext {
    /// No bar shown yet.
    #[default]
    None,
    /// Free Transform's bar for one transform session.
    Transform { doc: u64, session: u64 },
    /// The bar of the box Transform On Drop puts on a dropped patch: each drop's box is a new context (#33101).
    DroppedPatch { doc: u64, session: u64 },
    /// The Crop tool's bar for one crop frame: `frame` counts the frames applied or discarded so far.
    Crop { doc: u64, frame: u64 },
    /// The Frame tool's bar for one frame layer.
    Frame { doc: u64, layer: u64 },
    /// A shape layer's bar for that layer.
    Shape { doc: u64, layer: u64 },
    /// A gradient fill layer's bar for that layer.
    GradientFill { doc: u64, layer: u64 },
    /// The Type tool's bar for one text layer being edited.
    Text { doc: u64, layer: u64 },
    /// The image layer Quick Actions bar for one pixel layer or smart object.
    Image { doc: u64, layer: u64 },
    /// The Adjustment Brush's bar for one document (#17621).
    AdjustmentBrush { doc: u64 },
    /// The bar of View › Compare with Original for the compared document (#28255).
    Compare { doc: u64 },
    /// A targeted layer mask's bar for that layer (#16753).
    Mask { doc: u64, layer: u64 },
    /// The bar for the layer Remove Background has just masked (#19674).
    Cutout { doc: u64, layer: u64 },
    /// The selection's bar for one selection, by its bounds on the canvas `[x0, y0, x1, y1]`: a changed selection is
    /// a new context (#16752).
    Selection { doc: u64, bounds: [i32; 4] },
}

/// The contextual task bar's context bookkeeping (#16758), kept out of saved state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskBarTrack {
    /// The context the bar was last shown for.
    pub context: TaskBarContext,
    /// The crop frames applied or discarded so far: the next frame is a new context.
    pub crop_frame: u64,
    /// A crop was pending when the crop bar last showed.
    pub crop_pending: bool,
}

impl UiState {
    /// The contextual task bar is about to show for `context` (#16758): on a context change an unpinned bar goes back
    /// to automatic placement (its dragged offset and place are cleared); a pinned bar keeps its place.
    pub fn enter_task_bar_context(&mut self, context: TaskBarContext) {
        if self.task_bar_track.context == context {
            return;
        }
        self.task_bar_track.context = context;
        if !self.panels.task_bar.pinned {
            self.panels.task_bar.at = None;
            self.panels.task_bar.offset = None;
        }
    }
}

impl Default for Panels {
    fn default() -> Self {
        Self { options_bar: true, status_bar: true, menu_bar: true, context_task_bar: true, task_bar: TaskBarPlace::default() }
    }
}

/// Per-document view (camera) state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// Screen (device) pixels per document pixel: the user-facing zoom (`100%` is `1.0`).
    /// Canvas geometry works in egui points and divides by `ctx.pixels_per_point`
    /// (`PhotocraftApp::point_zoom`), so neither the display scale nor Interface › UI Scale
    /// magnifies the image (#1943, #2121).
    pub zoom: f32,
    /// Document-space point shown at the canvas centre.
    pub center: [f32; 2],
    /// The view commands asked of this view's canvas (Fit on Screen placing a new view, a menu row, an action step),
    /// which its next pass runs in order (`craft::ui::canvas::Canvas::queued`); never persisted.
    #[serde(skip, default = "View::first_fit")]
    pub pending: Vec<ViewRequest>,
    /// Document size this view last showed; a change (Image/Canvas Size, crop) re-centres it.
    #[serde(default)]
    pub doc_size: [u32; 2],
    /// Canvas camera rotation in degrees, wrapped to (−180, 180]. Turns the view, not the pixels.
    #[serde(default)]
    pub rotation: f32,
    /// View › Flip Horizontal: this view is drawn mirrored; the document and its other views are untouched (#8461).
    #[serde(default)]
    pub flip_horizontal: bool,
    /// A discrete zoom command asks the canvas to ease to the camera above; never persisted.
    #[serde(skip)]
    pub(crate) zoom_animating: bool,
    /// A Navigator gesture moved the camera directly, or froze it, and takes over from any ease in progress.
    #[serde(skip)]
    pub(crate) zoom_jumping: bool,
    /// Optional document/screen anchor for a pointer-centred Zoom-tool transition.
    #[serde(skip)]
    pub(crate) zoom_anchor: Option<([f64; 2], [f32; 2])>,
    /// The zoom and centre of the view when the discrete zoom above was asked for: the ease starts there.
    #[serde(skip)]
    pub(crate) zoom_from: Option<(f32, [f32; 2])>,
}

impl View {
    /// A new view's queue: its first pass opens it on the greatest zoom stop not above its fit, at most 100 %.
    fn first_fit() -> Vec<ViewRequest> {
        vec![ViewRequest::Open]
    }

    /// Asks this view's canvas to run `command`, a command the user gave, on its next pass, after the commands already
    /// asked: it eases under Animated Zoom.
    pub fn request(&mut self, command: ViewCommands) {
        self.pending.push(ViewRequest::Command(command));
    }

    /// Asks this view's canvas to place the view with `command` (a new or cropped document's fit) on its next pass: the
    /// view jumps there.
    pub fn place(&mut self, command: ViewCommands) {
        self.pending.push(ViewRequest::Place(command));
    }

    /// Drops the commands asked of this view's canvas: the view set now stands.
    pub fn clear_pending(&mut self) {
        self.pending.clear();
    }

    /// Whether `command` waits for this view's canvas.
    pub fn asks(&self, command: ViewCommands) -> bool {
        self.pending.iter().any(|request| request.command() == command)
    }

    /// Asks the canvas to ease the discrete zoom about to be made, from the zoom and centre the view has now, when
    /// Animated Zoom is enabled; otherwise the zoom jumps. Called before the zoom or centre changes.
    pub(crate) fn request_zoom_animation(&mut self, enabled: bool) {
        self.zoom_animating = enabled;
        self.zoom_jumping = false;
        self.zoom_anchor = None;
        self.zoom_from = enabled.then_some((self.zoom, self.center));
    }

    /// Asks the next canvas pass to stop its ease and show the direct zoom.
    pub(crate) fn request_zoom_jump(&mut self) {
        self.request_zoom_animation(false);
        self.zoom_jumping = true;
    }
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            center: [0.0, 0.0],
            pending: View::first_fit(),
            doc_size: [0, 0],
            rotation: 0.0,
            flip_horizontal: false,
            zoom_animating: false,
            zoom_jumping: false,
            zoom_anchor: None,
            zoom_from: None,
        }
    }
}

/// One view of a document: a tab, a pane or a floating window of `app.ui.document_windows`. View 0 is the document's
/// first view; Window › Arrange › New Window opens the next (#16893). Two views of one document scroll and zoom apart
/// and show the same pixels. View 0 serialises as the bare document id, as the groups held before views had keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ViewKey {
    pub doc: DocId,
    pub view: u32,
}

impl ViewKey {
    /// Document `doc`'s first view.
    pub fn first(doc: DocId) -> Self {
        Self { doc, view: 0 }
    }
}

/// `ViewKey`'s serialised forms: a bare document id for view 0, else both fields.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum ViewKeyRepr {
    First(DocId),
    Other { doc: DocId, view: u32 },
}

impl Serialize for ViewKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.view == 0 { ViewKeyRepr::First(self.doc) } else { ViewKeyRepr::Other { doc: self.doc, view: self.view } }.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ViewKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match ViewKeyRepr::deserialize(deserializer)? {
            ViewKeyRepr::First(doc) => Self::first(doc),
            ViewKeyRepr::Other { doc, view } => Self { doc, view },
        })
    }
}

/// The documents' views besides `UiState::views`. `views[i]` holds document `i`'s front view, the one of the tab or
/// window last made active, so the Navigator, the status bar, the View menu and the tools follow the active tab; the
/// document's other views wait here under their keys. Activating another view of a document swaps the two.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "ExtraViewsRepr")]
pub struct ExtraViews {
    /// The views that are not their document's front view.
    #[serde(default)]
    others: Vec<(ViewKey, View)>,
    /// The documents whose front view is not view 0, with the front view's number.
    #[serde(default)]
    fronts: Vec<(DocId, u32)>,
    /// The number the next new view takes: numbers are not given out again, so a canvas id never names two views.
    #[serde(default)]
    next: u32,
}

/// `ExtraViews` as saved: a `next` written before it was kept, or edited by hand, may not be past every view it holds.
#[derive(Deserialize)]
struct ExtraViewsRepr {
    #[serde(default)]
    others: Vec<(ViewKey, View)>,
    #[serde(default)]
    fronts: Vec<(DocId, u32)>,
    #[serde(default)]
    next: u32,
}

impl From<ExtraViewsRepr> for ExtraViews {
    fn from(repr: ExtraViewsRepr) -> Self {
        let mut views = Self { others: repr.others, fronts: repr.fronts, next: repr.next };
        let held: Vec<u32> = views.others.iter().map(|(key, _)| key.view).chain(views.fronts.iter().map(|(_, view)| *view)).collect();
        views.reserve(held);
        views
    }
}

impl ExtraViews {
    /// Numbers the next new view after each of `views`, so [`Self::mint`] never gives out a number a view holds.
    pub(crate) fn reserve(&mut self, views: impl IntoIterator<Item = u32>) {
        for view in views {
            self.next = self.next.max(view.saturating_add(1));
        }
    }

    /// The key of document `doc`'s front view.
    pub fn front(&self, doc: DocId) -> ViewKey {
        let view = self.fronts.iter().find(|(d, _)| *d == doc).map_or(0, |(_, v)| *v);
        ViewKey { doc, view }
    }

    /// Makes `key` its document's front view. The views themselves are the caller's to swap.
    pub(crate) fn set_front(&mut self, key: ViewKey) {
        self.fronts.retain(|(d, _)| *d != key.doc);
        if key.view != 0 {
            self.fronts.push((key.doc, key.view));
        }
    }

    /// The view kept for `key`, which is not its document's front view.
    pub fn get(&self, key: ViewKey) -> Option<&View> {
        self.others.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, key: ViewKey) -> Option<&mut View> {
        self.others.iter_mut().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    /// Keeps `view` for `key`, replacing any view kept for it.
    pub fn insert(&mut self, key: ViewKey, view: View) {
        match self.get_mut(key) {
            Some(slot) => *slot = view,
            None => self.others.push((key, view)),
        }
    }

    /// Drops and returns the view kept for `key`.
    pub fn remove(&mut self, key: ViewKey) -> Option<View> {
        let at = self.others.iter().position(|(k, _)| *k == key)?;
        Some(self.others.remove(at).1)
    }

    /// A key for a new view of `doc`, numbered after every view given out before.
    pub(crate) fn mint(&mut self, doc: DocId) -> ViewKey {
        let view = self.next.max(1);
        self.next = view.saturating_add(1);
        ViewKey { doc, view }
    }

    /// Forgets the views of the documents not in `ids` (closed documents).
    pub(crate) fn retain_documents(&mut self, ids: &[DocId]) {
        self.others.retain(|(k, _)| ids.contains(&k.doc));
        self.fronts.retain(|(d, _)| ids.contains(d));
    }

    /// Every kept view with its key.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &(ViewKey, View)> + Clone {
        self.others.iter()
    }

    /// Every kept view with its key, to edit.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut (ViewKey, View)> {
        self.others.iter_mut()
    }
}

/// An extra OS window showing a document ("Window → Arrange → New Window for Document").
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DocWindow {
    pub id: u64,
    pub document: usize,
    pub view: View,
    pub open: bool,
    /// This window owns the document's view; the document is removed from the main canvas.
    #[serde(default)]
    pub floating: bool,
    /// Transient focus edge used to activate the document once when this viewport gains focus.
    #[serde(skip)]
    pub focused: bool,
    /// Where the window opens on screen (outer top-left, in points); `None` lets the OS place it.
    /// A tab dragged off the tab strip opens its window where it was dropped (#3733).
    #[serde(default)]
    pub position: Option<[f32; 2]>,
}

/// The Snap master is shared by every window of an open document. The last
/// actual toggle supplies the initial value when no document is active.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DocumentSnap {
    pub(crate) active: Option<DocId>,
    pub(crate) generation: u64,
    pub(crate) values: HashMap<DocId, bool>,
    pub(crate) last_toggle: bool,
}

impl Default for DocumentSnap {
    fn default() -> Self {
        Self { active: None, generation: 0, values: HashMap::new(), last_toggle: Extras::default().snap }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiState {
    pub tool: Tool,
    /// Lens Correction batch settings from the last successful menu OK, for this session only.
    #[serde(skip)]
    pub lens_batch_kept: craft::ui::patterns::form_dialogs::DialogFields,
    /// Session-only Import Data Set settings and the current opening.
    #[serde(skip)]
    pub import_data_set_dialog: crate::import_data_set_dialog::State,
    /// The tools used so far, most recent first and each one once. The first tool of a shortcut
    /// group (the tools sharing a key, [`Tool::key`]) is the one its key brings back, and the first
    /// tool of a toolbar slot is the one the slot shows, as in Photoshop (#2608, #3569). One list
    /// answers both because they don't line up: the Marquee slot holds tools with and without a
    /// key, the Hand slot two keys. Kept between launches in `Preferences::group_tools`.
    #[serde(default)]
    pub group_tools: Vec<Tool>,
    /// A tool letter still held (spring-loaded tool, #2672): the tool to give back on release.
    /// Exposed to automation, never restored from settings.
    #[serde(default, skip_deserializing)]
    pub spring: Option<crate::spring_tools::Spring>,
    /// View › Compare with Original while it is on. Never saved.
    #[serde(skip)]
    pub compare_split: Option<crate::canvas::compare_split::CompareSplit>,
    /// The comparison said in this session that a converted document has no split view. Never saved.
    #[serde(skip)]
    pub compare_converted_told: bool,
    /// Recently opened file paths, most-recent first (File › Open Recent). Capped; de-duplicated.
    #[serde(default)]
    pub recent_files: craft::ui::contract::Tracked<Vec<String>>,
    /// Recently picked type families, most-recent first (the font menu's Recent group). Capped by
    /// Preferences ▸ Type ▸ Recent Fonts; de-duplicated.
    #[serde(default)]
    pub recent_fonts: Vec<String>,
    /// Inline type editing session, if any.
    #[serde(default)]
    pub text_edit: Option<TextEdit>,
    /// Character runs of the last type-edit Copy or Cut, so a paste of the same text keeps its styles (#18251).
    /// Per app, never written to settings.
    #[serde(skip)]
    pub styled_text_clipboard: Option<StyledTextClipboard>,
    /// Whether the text being edited overflows its paragraph box (the box's lower-right handle
    /// shows the overflow "+").
    /// Read by automation while a session edits that box; never written to settings.
    #[serde(skip)]
    pub type_box_overflow: bool,
    /// Enter with the Selection Brush and no stroke (#20341): the options bar's Opacity field takes
    /// the keyboard, its value selected, the next time the bar shows. Never saved.
    #[serde(skip)]
    pub focus_selection_brush_opacity: bool,
    /// Enter with the Brush and no stroke (#17611): the options bar's Opacity field takes the
    /// keyboard, its value selected, the next time the bar shows. Never saved.
    #[serde(skip)]
    pub focus_brush_opacity: bool,
    /// Font for subsequent typing at this caret, separate from existing character runs.
    #[serde(default)]
    pub type_insertion_style: Option<TypeInsertionStyle>,
    /// Explicit horizontal new-type sizes, keyed by each open tracked document source (not its saved ID).
    #[serde(skip)]
    pub type_size_overrides: HashMap<u64, f32>,
    /// Last explicit writer of the shared Type size, separate from the currently active tab.
    #[serde(skip)]
    pub type_size_default_choice: Option<(u64, f32)>,
    /// The text layer whose anti-aliasing the Type tool took last (document source, layer id) and that method.
    #[serde(skip)]
    pub type_aa_followed: Option<(u64, u64, &'static str)>,
    /// The layer-selection marker (`Session::active_layer_changes`) taken when the new text went away under its open edit.
    #[serde(skip)]
    pub type_aa_gone_changes: Option<u64>,
    /// The type tool preset chosen with type layers selected, which the type controls show instead of the layers (#31404).
    #[serde(skip)]
    pub chosen_type_preset: Option<crate::type_tool::chosen_preset::ChosenTypePreset>,
    /// Tool to restore when an inline type edit session commits or cancels (e.g. Move tool, #1132).
    #[serde(skip)]
    pub text_edit_return_tool: Option<Tool>,
    /// The layer-change marker after a Type Mask gave the original layer selection back.
    /// A later explicit layer choice must still end the edit (#12078).
    #[serde(skip)]
    pub type_mask_layer_changes: Option<u64>,
    /// The document the open Type Mask started from. History may list another state before the mask's
    /// first (non-linear History moves later states in between), so Cancel and Undo of the mask compare
    /// with this one (#33252).
    #[serde(skip)]
    pub type_mask_start: Option<std::sync::Arc<photocraft_doc::Document>>,
    /// Ctrl/Cmd Type-tool gesture; never saved or restored.
    #[serde(skip)]
    pub type_transform: Option<TypeTransform>,
    /// Reference point for the current type editing session (document coordinates).
    #[serde(skip)]
    pub type_transform_pivot: Option<[f64; 2]>,
    /// The coalesce key of the last typed Layers panel Opacity/Fill commit and the document
    /// revision right after it: the next commit joins that History state only while the revision
    /// is unchanged (#19891).
    #[serde(skip)]
    pub layer_field_commit: Option<(String, u64)>,
    /// Content-Aware Move's Transform On Drop box, waiting for ↩ / Esc.
    #[serde(default, skip_deserializing)]
    pub cam_transform: Option<CamTransform>,
    /// Free Transform session, if any. Written as its record (`FreeTransform::record`) for
    /// automation; never restored.
    #[serde(default, skip_deserializing)]
    pub transform: Option<FreeTransform>,
    /// Temporary symmetry-axis editing, exposed to automation but never restored from settings.
    #[serde(default, skip_deserializing)]
    pub symmetry_transform: Option<crate::symmetry_ui::Transform>,
    /// The symmetry alert of a tool that paints without it showed this session (#17385); never saved.
    #[serde(skip)]
    pub symmetry_unsupported_warned: bool,
    /// The Properties panel's armed Levels/Curves eyedropper on an adjustment layer (`layer_picker`),
    /// exposed to automation but never restored from settings.
    #[serde(default, skip_deserializing)]
    pub layer_picker: Option<crate::layer_picker::LayerPicker>,
    /// Clone Stamp / Healing source point (⌥-click) and the aligned offset once a stroke started.
    #[serde(default)]
    pub clone_source: Option<[f64; 2]>,
    #[serde(default)]
    pub clone_offset: Option<[f64; 2]>,
    /// The desktop took an ⌥-click since the last one that reached the canvas (`alt_grab`): the
    /// Clone Stamp's no-source alert then says how to get ⌥-click back.
    #[serde(skip)]
    pub alt_click_grabbed: bool,
    /// Pattern Stamp aligned origin in document pixels, kept across strokes.
    #[serde(default)]
    pub pattern_stamp_phase: Option<[f32; 2]>,
    /// Painting targets the active layer's mask instead of its pixels.
    #[serde(default)]
    pub mask_target: bool,
    /// The active layer's vector mask is targeted (its Layers thumbnail is bracketed): the path
    /// tools edit it (#196). Never set together with `mask_target`.
    #[serde(default)]
    pub vector_mask_target: bool,
    /// The smart object (layer id) whose filter mask is targeted (its thumbnail on the Smart
    /// Filters row clicked): painting, fills, filters and adjustments edit that mask
    /// (FILE-215-3). Never set together with `mask_target` or `vector_mask_target`.
    #[serde(default)]
    pub filter_mask_target: Option<u64>,
    /// The adjustment or fill layer (id) whose own settings Properties shows although its mask
    /// is targeted: set when that layer is created, as in Photoshop (#3369). Targeting the mask
    /// thumbnail, the layer's pixels or another layer clears it.
    #[serde(default)]
    pub properties_layer: Option<u64>,
    /// Brush Preset picker opened by a right-click on the canvas or the options-bar brush chip:
    /// its screen position (points).
    #[serde(default)]
    pub brush_picker: Option<[f32; 2]>,
    /// The gradient preset picker a right-click on the canvas opens with the Gradient tool (#12013): its screen
    /// position (points) while it is open. Not restored at launch.
    #[serde(skip)]
    pub gradient_picker: Option<[f32; 2]>,
    /// The gradient fill task bar's colour/opacity stop toggle (#19546): on, the bar's stop circle and the canvas's
    /// gradient line edit the opacity stops. It stays on across tools and layers; not restored at launch.
    #[serde(skip)]
    pub gradient_opacity_stops: bool,
    /// The Brushes panel's own selection, and the current preset it was made beside; without one the current preset is
    /// the selected row.
    #[serde(skip)]
    pub(crate) brushes_selection: Option<(Option<BrushKey>, craft::behavior::Selection<BrushKey>)>,
    /// The group and folder rows of that selection that a Shift range ending on a header held (that header and those it
    /// crossed): the user did not pick them as such, so the next range from a preset to a preset takes them out again.
    #[serde(skip)]
    pub(crate) brushes_ranged: Vec<BrushKey>,
    /// The Brushes panel's browser keeps its own outline while the current preset's key stays the same. Set, the panel
    /// runs one pass with no current preset, so the browser drops that outline and takes the current preset's again.
    #[serde(skip)]
    pub(crate) brushes_reselect: bool,
    /// The Brush Preset picker's list: search, collapsed groups, view, size and the parts shown.
    #[serde(skip, default = "brush_picker_start")]
    pub(crate) brush_picker_state: Tracked<BrushPickerState<BrushKey>>,
    /// The brush presets that share a name, by name and occurrence, and the library's revision they were listed at.
    #[serde(skip)]
    pub(crate) brush_namesakes: Option<(craft::tracked::Revision, Vec<(String, usize)>)>,
    /// The tool preset picker under the options bar's tool icon is open (#16796). Never restored into another session.
    #[serde(skip)]
    pub tool_preset_picker: bool,
    /// The tool preset picker's size, in points, the last time it was shown (#19786), for `ui.inspect`. The picker
    /// saves the size the user leaves it at itself; this is only its report.
    #[serde(skip)]
    pub tool_preset_picker_size: Option<egui::Vec2>,
    /// Photoshop's HUD Color Picker (#6098), open while Shift+Alt+right-click is held on the
    /// canvas with a painting tool (`crate::color_hud`).
    #[serde(default)]
    pub color_hud: Option<crate::color_hud::Hud>,
    /// The hue the HUD Color Picker showed last: a grey, black or white foreground keeps it for the next opening.
    #[serde(skip)]
    pub color_hud_hue: f32,
    /// Selection-tool context menu opened by a plain canvas right-click.
    #[serde(default)]
    pub canvas_tool_menu: Option<crate::canvas_tool_menu::CanvasToolMenu>,
    /// The guide a Move-tool click selected (`guide_select`): drawn blue, Delete removes it.
    #[serde(default)]
    pub selected_guide: Option<crate::guide_select::SelectedGuide>,
    /// What a Path Selection click on another layer's shape (Select: Active Layers) left active with its path not
    /// selected (#27735); read it through `vector_ui::shape_path_unselected`.
    #[serde(skip)]
    pub(crate) unselected_shape_path: Option<crate::direct_select::Owner>,
    /// The brush is a per-tool option (the Brush, the Eraser and every retouching tool each keep
    /// their own size, hardness, tip and dynamics, as in Photoshop): the tool whose brush the
    /// session brush holds, and the other tools' saved brushes.
    #[serde(default = "default_brush_tool")]
    pub brush_tool: Tool,
    #[serde(default)]
    pub tool_brushes: Vec<(Tool, photocraft_engine::paint::BrushSettings)>,
    /// The library pattern Reset Tool gave the Brush's texture, while that reset is the last thing that set the
    /// Brush's texture pattern: a Brush never reset (or reset with an empty library, or by Reset All Tools) has
    /// none, even when its texture names the library's first pattern. A replacement is seen at the next frame, control
    /// request or brush switch, so not one that an action or script takes back within a single run. Remembered across
    /// restarts with the tool brushes (`tool_memory`), not with the UI state.
    #[serde(skip)]
    pub brush_reset_pattern: Option<String>,
    /// Pen path under construction. Not saved: its `EditSubpath` has no serde.
    #[serde(skip)]
    pub pen: Option<crate::vector_ui::PenPath>,
    /// The document the pen path is drawn on; switching away commits it to that Work Path.
    #[serde(default)]
    pub pen_doc: Option<photocraft_doc::DocId>,
    /// The shape options' Stroke Options popover is open.
    #[serde(default)]
    pub shape_stroke_open: bool,
    /// The folders open in the shape Fill / Stroke swatch lists; kept for the session.
    #[serde(skip)]
    pub paint_folders: PresetState<SwatchKey>,
    /// The shape Fill / Stroke gradient lists' view and open groups, by their place in this
    /// session's lists; kept for the session.
    #[serde(skip)]
    pub shape_gradient_state: PresetState<GradientRef>,
    /// The arrow line (document id, layer id) whose arrowheads are the Line tool's default
    /// (Properties › Set as default): later edits to it are copied to the tool defaults too.
    #[serde(skip)]
    pub arrow_default: Option<(u64, u64)>,
    /// The path alignment popover's Align To choice (an index into its list).
    #[serde(skip)]
    pub path_align_to: usize,
    /// Direct Selection tool: selected anchors and the drag in progress (#790).
    #[serde(default)]
    pub direct_selection: crate::direct_select::DirectSelection,
    /// The component a shape tool's drag added last to a shape layer: the scale box goes round it (#34018).
    #[serde(skip)]
    pub(crate) added_component: Option<crate::shape_controls::AddedComponent>,
    #[serde(skip)]
    pub type_path_geometry_cache: crate::type_path_placement::GeometryCache,
    /// Selected row in the Paths panel ("work" or a saved path name).
    #[serde(default)]
    pub selected_path: Option<String>,
    /// Whether `selected_path` "layer" is a saved path called that and not the active layer's own path (#23869).
    #[serde(default)]
    pub selected_path_saved: bool,
    /// Per open document (by its source, so a document closed and opened again under its id takes
    /// nothing), its Work Path right after a shape tool drew into it, and the index of that shape's
    /// first subpath (#33967): while the path is still that one, Fill Subpath… and Stroke Subpath… act
    /// on that shape.
    #[serde(skip)]
    pub(crate) drawn_work_paths: HashMap<u64, (photocraft_doc::vector::Path, usize)>,
    /// The document and Work Path deselected by making a selection from it with the Pen or Path
    /// Selection tool (#6079): the canvas hides that path until a path is selected again or the
    /// Work Path changes.
    #[serde(default)]
    pub hidden_work_path: Option<(u64, photocraft_doc::Path)>,
    /// What a shape tool's last drag in Path mode left: the document, its Work Path and the first subpath the drag
    /// added. ⌫ / Delete removes the drawn shape while the Work Path is still that one (#33236).
    #[serde(skip)]
    pub(crate) drawn_work_path: Option<(u64, photocraft_doc::Path, usize)>,
    /// The document, shape layer, tool and path of the shape that Escape put away with Add Anchor Point (#33102) or
    /// Convert Point (#12745): see [`crate::direct_select::escape_put_away_shape`]. The shape's path changing ends it.
    #[serde(skip)]
    pub(crate) put_away_shape: Option<(photocraft_doc::DocId, u64, Tool, photocraft_doc::Path)>,
    /// The document and Work Path that Convert Point's Escape put away (#12745), for that tool only.
    #[serde(skip)]
    pub(crate) put_away_work: Option<(photocraft_doc::DocId, photocraft_doc::Path)>,
    /// The document and its revision right after a Freeform Pen stroke changed its Work Path,
    /// until ↩ deselects it (#12833). Another document's ↩, or one after any later change
    /// (Undo, Redo, another edit), leaves it alone.
    #[serde(skip)]
    pub freeform_enter_ready: Option<(photocraft_doc::DocId, u64)>,
    /// The active document's Layers panel filter: what it filters by (kind, name, effect, mode,
    /// attribute, colour, smart object) and each type's value (#5048, #5898, #10880, #10881). Each open
    /// document has its own, kept in `layer_filters` while another is active (#10877); not saved.
    #[serde(skip)]
    pub layer_filter: LayerFilter,
    /// The active document's filter switch is off (#18186): the panel lists every layer and the filter keeps its
    /// criteria. Kept per document with `layer_filter`; not saved.
    #[serde(skip)]
    pub layer_filter_off: bool,
    /// The other open documents' Layers panel filters (`crate::layer_filter_ui::per_document`).
    #[serde(skip)]
    pub layer_filters: crate::layer_filter_ui::per_document::DocumentFilters,
    /// The Layers panel options: thumbnail size and contents, the filter row and the other
    /// Panel Options. Kept with the preferences, not here.
    #[serde(skip)]
    pub layers_settings: LayersSettings,
    /// The Actions panel state, of which only Button Mode and the collapsed sets are saved. The
    /// list lives on the session.
    #[serde(default)]
    pub actions: crate::actions::ActionsUi,
    /// Layer Comps panel: the selected comp (by comp id).
    #[serde(default)]
    pub layer_comp_selected: Option<u32>,
    /// The document `layer_comp_selected` was made on: comp ids are numbered per document, so the selection means nothing on another one.
    #[serde(skip)]
    pub layer_comp_selected_doc: Option<photocraft_doc::DocId>,
    /// Preset panels (Gradients, Patterns, Styles, Shapes, Tool Presets, Clone Source).
    #[serde(default)]
    pub presets_ui: crate::preset_panels::PresetUi,
    /// The Libraries panel: the library shown, its form and selection; kept for the session.
    #[serde(skip)]
    pub libraries: crate::panels::libraries_panel::LibrariesUi,
    /// Character/Paragraph Styles, Glyphs and Check Spelling (see `type_panels_ui`).
    #[serde(default)]
    pub type_panels: crate::type_panels_ui::TypePanelsUi,
    #[serde(skip)]
    pub(crate) find_replace: crate::dialogs::find_replace_ui::FindReplaceUi,
    /// The font menus' filter bar (classes, favourites, variable, similar); kept for the session.
    #[serde(skip)]
    pub(crate) font_filters: craft::font_manager::picker::FontFilters,
    /// Ruler/Count/Note tools, Measurement Log and Notes panels (see `analysis`).
    #[serde(default)]
    pub analysis: crate::analysis::AnalysisUi,
    pub timeline: crate::timeline_ui::TimelineUi,
    /// Slice and Slice Select tools (see `slice_ui`).
    #[serde(default)]
    pub slices: crate::slice_ui::SliceUi,
    /// The open Save for Web dialog's colour table shifts (see `file_ui::web`).
    #[serde(skip)]
    pub web_table: crate::dialogs::file_ui::WebTable,
    /// Frame tool (see `frame_tool`).
    #[serde(default)]
    pub frame_tool: crate::frame_tool::FrameToolUi,
    /// The contextual crop task bar as the last canvas run drew it: its screen rect `[x0, y0, x1, y1]`
    /// in points, `None` while no bar shows (`ui.inspect` › `taskBar`).
    #[serde(skip)]
    pub task_bar_shown: Option<[f32; 4]>,
    /// What the contextual task bar was last shown for (#16758).
    #[serde(skip)]
    pub task_bar_track: TaskBarTrack,
    /// Artboard tool (see `artboard_tool`).
    pub artboard_tool: crate::artboard_tool::ArtboardToolUi,
    /// Modifier Keys panel, custom pixel aspect ratios, workspace dialogs (see `workspace_ui`).
    #[serde(default)]
    pub shell: crate::workspace_ui::ShellUi,
    /// View extras: rulers (⌘R), grid (⌘'), guides (⌘;), snapping (⇧⌘;), locked guides (⌥⌘;).
    #[serde(default)]
    pub extras: Extras,
    #[serde(skip)]
    pub(crate) document_snap: DocumentSnap,
    #[serde(skip)]
    pub(crate) document_show: crate::view_cmds::DocumentShow,
    /// View / Window / Type preferences: screen mode, Extras, Show and Snap To, flip, arrangement.
    #[serde(default)]
    pub view: crate::view_cmds::ViewOptions,
    pub panels: Panels,
    /// Views per open document (index-aligned with the session's documents): each document's front view, the one of
    /// its active tab or window ([`ExtraViews::front`]).
    pub views: Vec<View>,
    pub windows: Vec<DocWindow>,
    /// The document groups: the docked ones the document area tiles and the floating windows,
    /// each with its tabs and the view of a document it shows. A document's second view (Window › Arrange › New
    /// Window) is a tab or window of its own.
    #[serde(default)]
    pub document_windows: DocumentWindows<ViewKey>,
    /// The divider positions of the document area's tiled groups.
    #[serde(default)]
    pub split_at: SplitAt,
    /// The documents' views other than their front ones, and which view is in front.
    #[serde(default)]
    pub extra_views: ExtraViews,
    /// The theme on screen, taken from the preferences and the suite each frame.
    #[serde(skip)]
    pub theme: crate::theme::AppTheme,
    /// The command palette: whether it is open and its recent picks.
    #[serde(default)]
    pub palette: crate::palette::PaletteState,
    /// The panel layout: every panel's place, the docks, the floating panels and where each one
    /// docks back to.
    /// One `Arc` across frames: the dock keys what it derives on the workspace's revision.
    #[serde(default = "default_docking")]
    pub docking: std::sync::Arc<craft::behavior::dock::Workspace<String>>,
    /// The panel open in the flyout of a column collapsed to icons (`Layout::opens_in_flyout`); the dock area shows it.
    /// Not saved: a flyout is closed at launch.
    #[serde(skip)]
    pub flyout: Option<String>,
    /// Which chip the Color panel edits, and how it shows the colour.
    #[serde(default)]
    pub color_panel: ColorPanelState,
    /// The Color panel options as last synced with the preferences: a stored value that differs
    /// from it was changed outside the panel (`prefs.set`, a reset) and is taken, not overwritten.
    #[serde(skip)]
    pub color_panel_synced: Option<serde_json::Value>,
    /// The Swatches panel's selection, open folders and view; kept for the session.
    #[serde(skip)]
    pub swatches: SwatchesState,
    /// Histogram panel options (view, channel, statistics, colours, source) and the tonal range
    /// dragged across its graph. The options are kept with the preferences
    /// (`histogram_panel::persist_options`), not here.
    #[serde(skip)]
    pub histogram: ScopePanelState,
    /// The History panel's selected snapshot: its document, the snapshot id and where the history
    /// stood when it was clicked (`history::selected_snapshot`).
    #[serde(skip)]
    pub history_snapshot: Option<(DocId, u64, crate::panels::history::HistorySpot)>,
    /// The History row to scroll into view on the next pass (`history::reveal`).
    #[serde(skip)]
    pub history_reveal: Option<craft::ui::patterns::panels::HistoryKey>,
    /// The Properties panel's Transform link: W and H change together. On at start; not saved.
    #[serde(skip, default = "yes")]
    pub properties_linked: bool,
    /// The units picked for the Properties panel's Transform fields. Not saved.
    #[serde(skip)]
    pub properties_field_units: crate::layer_props_ui::FieldUnits,
    /// Brush Settings: selected section (0 = Brush Tip Shape).
    #[serde(default)]
    pub brush_section: usize,
    /// The current Brushes row last seen by `brush_sections::note_preset_change` with the tool whose brush held it,
    /// another tool since seen with no preset, and the row the Brush Tip Shape grid has yet to scroll to (#28355).
    /// Not saved.
    #[serde(skip)]
    pub(crate) brush_tip_seen: Option<(Tool, BrushKey)>,
    #[serde(skip)]
    pub(crate) brush_tip_bare: Option<Tool>,
    #[serde(skip)]
    pub(crate) brush_tip_reveal: Option<BrushKey>,
    /// The Brush Settings dynamic controls whose curve editor is open.
    #[serde(skip)]
    pub brush_curves_open: BTreeSet<&'static str>,
    /// Brushes panel: list or grid, zoom, collapsed groups and the search filter. Starts as a list.
    #[serde(default = "brushes_list", deserialize_with = "brushes_saved")]
    pub(crate) brushes_panel: Tracked<PresetState<BrushKey>>,
    #[serde(default)]
    pub tool_options: Tracked<ToolOptions>,
    /// The shape Fill / Stroke swatches' recently used gradients, newest first (the Gradient
    /// tab's Recent row).
    #[serde(default)]
    pub recent_gradients: Vec<photocraft_doc::Fill>,
    pub next_id: u64,
    /// Last status message (errors from commands, hints).
    pub status: String,
    /// The status message is an error (shown in the warning colour).
    #[serde(default)]
    pub status_error: bool,
    /// Notices (import/export warnings, files that couldn't open) posted since the last pass and
    /// not yet in the window's toast queue, newest last.
    #[serde(default)]
    pub notices: Vec<crate::notices::Notice>,
    /// Non-modal release-check window; readable and controllable through `ui.inspect`/`ui.set`.
    #[serde(default)]
    pub updates_open: bool,
    /// Pending GPU fallback warning, visible to automation.
    #[serde(default)]
    pub gpu_fallback_notice: Option<String>,
    /// Documents (ids) whose slow full refresh on the CPU compositor has had its notice.
    #[serde(default)]
    pub slow_refresh_noticed: Vec<u64>,
    /// Status bar info field, Home screen (see `chrome_ui`).
    #[serde(default)]
    pub chrome: crate::chrome_ui::ChromeState,
}

/// The panel layout at start and for a saved state without one.
fn default_docking() -> std::sync::Arc<craft::behavior::dock::Workspace<String>> {
    std::sync::Arc::new(crate::panels::registry::default_workspace())
}

/// The groups the Brushes panel opens when its state names none: the framework's `BrushesPanel` keeps
/// the browser's default, every group (and the panel's reorder reads `toggled` as the closed groups).
const BRUSHES_DEFAULT_OPEN: DefaultOpen = DefaultOpen::All;

/// The Brushes panel's state at start and for a saved state without one: the list view, with the
/// four built-in groups collapsed (#17654). Existing saved settings keep their own toggled set.
fn brushes_list() -> Tracked<PresetState<BrushKey>> {
    let mut state = PresetState::new();
    state.view = PresetView::List;
    close_builtin_groups(&mut state);
    Tracked::new(state)
}

/// The Brush Preset picker's state at start: the four built-in groups collapsed, as in the Brushes panel (#27093).
pub(crate) fn brush_picker_start() -> Tracked<BrushPickerState<BrushKey>> {
    let mut state = BrushPickerState::new();
    close_builtin_groups(&mut state.browser);
    Tracked::new(state)
}

/// Collapses the four built-in brush groups of a list that opens every group by default.
fn close_builtin_groups(state: &mut PresetState<BrushKey>) {
    // `toggled` holds the groups whose state differs from the panel's default, so close each group
    // through the library rather than by inserting keys.
    let rows: Vec<PresetRow<BrushKey>> =
        photocraft_paint::presets::GROUPS.iter().map(|g| PresetRow::group(BrushKey::Folder { group: (*g).to_string(), folder: Vec::new() }, *g, 0)).collect();
    for at in 0..rows.len() {
        state.set_open(&rows, at, BRUSHES_DEFAULT_OPEN, false);
    }
}

/// A saved Brushes panel state: groups opened or closed under a built-in group's old name keep
/// that state under its new name (#17654).
pub(crate) fn brushes_saved<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Tracked<PresetState<BrushKey>>, D::Error> {
    let mut state = <PresetState<BrushKey> as serde::Deserialize>::deserialize(d)?;
    state.toggled = std::mem::take(&mut state.toggled)
        .into_iter()
        .map(|key| match key {
            BrushKey::Folder { group, folder } => BrushKey::Folder { group: photocraft_paint::presets::current_group(&group).to_string(), folder },
            key => key,
        })
        .collect();
    Ok(Tracked::new(state))
}

impl Default for UiState {
    /// Creates the default UI state with default tools and empty drag state.
    fn default() -> Self {
        Self {
            tool: Tool::Move,
            lens_batch_kept: Default::default(),
            import_data_set_dialog: Default::default(),
            group_tools: Vec::new(),
            spring: None,
            compare_split: None,
            compare_converted_told: false,
            recent_files: Default::default(),
            recent_fonts: Vec::new(),
            text_edit: None,
            type_box_overflow: false,
            focus_selection_brush_opacity: false,
            focus_brush_opacity: false,
            type_insertion_style: None,
            styled_text_clipboard: None,
            type_size_overrides: HashMap::new(),
            type_size_default_choice: None,
            type_aa_followed: None,
            type_aa_gone_changes: None,
            chosen_type_preset: None,
            text_edit_return_tool: None,
            type_mask_layer_changes: None,
            type_mask_start: None,
            type_transform: None,
            type_transform_pivot: None,
            layer_field_commit: None,
            cam_transform: None,
            transform: None,
            symmetry_transform: None,
            symmetry_unsupported_warned: false,
            layer_picker: None,
            mask_target: false,
            vector_mask_target: false,
            filter_mask_target: None,
            properties_layer: None,
            brush_picker: None,
            brush_picker_state: brush_picker_start(),
            brushes_selection: None,
            brushes_ranged: Vec::new(),
            brushes_reselect: false,
            brush_namesakes: None,
            tool_preset_picker: false,
            gradient_picker: None,
            gradient_opacity_stops: false,
            tool_preset_picker_size: None,
            color_hud: None,
            color_hud_hue: 0.0,
            canvas_tool_menu: None,
            selected_guide: None,
            unselected_shape_path: None,
            brush_tool: Tool::Brush,
            tool_brushes: Vec::new(),
            brush_reset_pattern: None,
            clone_source: None,
            clone_offset: None,
            alt_click_grabbed: false,
            pattern_stamp_phase: None,
            extras: Extras::default(),
            document_snap: Default::default(),
            document_show: Default::default(),
            view: Default::default(),
            actions: Default::default(),
            layer_comp_selected: None,
            layer_comp_selected_doc: None,
            presets_ui: Default::default(),
            libraries: Default::default(),
            type_panels: Default::default(),
            find_replace: Default::default(),
            font_filters: Default::default(),
            analysis: Default::default(),
            timeline: Default::default(),
            slices: Default::default(),
            web_table: Default::default(),
            frame_tool: Default::default(),
            task_bar_shown: None,
            task_bar_track: TaskBarTrack::default(),
            artboard_tool: Default::default(),
            shell: Default::default(),
            layer_filter: LayerFilter::default(),
            layer_filter_off: false,
            layer_filters: Default::default(),
            layers_settings: LayersSettings::default(),
            pen: None,
            pen_doc: None,
            shape_stroke_open: false,
            paint_folders: PresetState::new(),
            shape_gradient_state: PresetState::new(),
            arrow_default: None,
            path_align_to: 0,
            direct_selection: Default::default(),
            added_component: None,
            type_path_geometry_cache: Default::default(),
            selected_path: None,
            selected_path_saved: false,
            drawn_work_paths: HashMap::new(),
            hidden_work_path: None,
            drawn_work_path: None,
            put_away_shape: None,
            put_away_work: None,
            freeform_enter_ready: None,
            panels: Panels::default(),
            views: Vec::new(),
            windows: Vec::new(),
            document_windows: DocumentWindows::default(),
            split_at: SplitAt::default(),
            extra_views: ExtraViews::default(),
            theme: crate::theme::AppTheme::default(),
            palette: Default::default(),
            docking: default_docking(),
            flyout: None,
            color_panel: Default::default(),
            color_panel_synced: None,
            swatches: SwatchesState::default(),
            histogram: ScopePanelState::default(),
            history_snapshot: None,
            history_reveal: None,
            properties_linked: true,
            properties_field_units: Default::default(),
            brush_section: 0,
            brush_tip_seen: None,
            brush_tip_bare: None,
            brush_tip_reveal: None,
            brush_curves_open: BTreeSet::new(),
            brushes_panel: brushes_list(),
            tool_options: Tracked::new(ToolOptions::default()),
            recent_gradients: Vec::new(),
            next_id: 1,
            status: String::new(),
            status_error: false,
            notices: Vec::new(),
            updates_open: false,
            gpu_fallback_notice: None,
            slow_refresh_noticed: Vec::new(),
            chrome: Default::default(),
        }
    }
}

impl UiState {
    /// The current tool's remembered options-bar operation. Modifier keys override this for a gesture.
    pub(crate) fn selection_mode(&self) -> u8 {
        self.tool_options.selection_mode(self.tool)
    }

    pub(crate) fn set_selection_mode(&mut self, mode: u8) {
        self.tool_options.set_selection_mode(self.tool, mode);
    }

    /// Records `tool` as the last one used in its shortcut group and toolbar slot.
    pub fn remember_group_tool(&mut self, tool: Tool) {
        if self.group_tools.first() != Some(&tool) {
            self.group_tools.retain(|t| *t != tool);
            self.group_tools.insert(0, tool);
        }
    }

    /// The last tool used in the shortcut group of `key`, if any.
    #[cfg(test)]
    pub fn group_tool(&self, key: char) -> Option<Tool> {
        self.group_tools.iter().copied().find(|t| t.key() == key)
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_group_rows() -> Vec<PresetRow<BrushKey>> {
        photocraft_paint::presets::GROUPS.iter().map(|g| PresetRow::group(BrushKey::Folder { group: (*g).to_string(), folder: Vec::new() }, *g, 0)).collect()
    }

    #[test]
    fn fresh_brushes_panel_starts_with_every_default_group_collapsed() {
        // #17654: the panel opens every group a state does not name; none may start open.
        let rows = default_group_rows();
        let state = brushes_list();
        for (at, row) in rows.iter().enumerate() {
            assert!(!state.is_open(&rows, at, BRUSHES_DEFAULT_OPEN), "{} starts collapsed", row.label);
        }
    }

    #[test]
    fn saved_brushes_panel_state_keeps_its_own_toggled_groups() {
        // A saved state round-trips with the group the user closed still closed.
        let rows = default_group_rows();
        let mut saved = PresetState::<BrushKey>::new();
        saved.view = PresetView::List;
        saved.set_open(&rows, 1, BRUSHES_DEFAULT_OPEN, false);
        let json = serde_json::json!({ "brushes_panel": serde_json::to_value(&saved).unwrap() });
        let back: PresetState<BrushKey> = serde_json::from_value(json["brushes_panel"].clone()).unwrap();
        assert!(!back.is_open(&rows, 1, BRUSHES_DEFAULT_OPEN), "the user's closed group stays closed");
        assert!(back.is_open(&rows, 0, BRUSHES_DEFAULT_OPEN), "an untouched group keeps the panel's own default");
    }

    #[test]
    fn saved_brushes_panel_state_keeps_groups_toggled_under_an_old_name() {
        // #17654: a group the user closed as "Dry Media" stays closed as "Dry Media Brushes".
        let rows = default_group_rows();
        let mut saved = PresetState::<BrushKey>::new();
        saved.toggled.insert(BrushKey::Folder { group: "Dry Media".into(), folder: Vec::new() });
        saved.toggled.insert(BrushKey::Folder { group: "Inks".into(), folder: vec!["Wet".into()] });
        let back = brushes_saved(serde_json::to_value(&saved).unwrap()).unwrap();
        assert!(!back.is_open(&rows, 1, BRUSHES_DEFAULT_OPEN), "the renamed group keeps the user's closed state");
        assert!(back.toggled.contains(&BrushKey::Folder { group: "Inks".into(), folder: vec!["Wet".into()] }), "the user's own groups keep theirs");
    }

    #[test]
    fn sample_all_layers_is_per_tool_and_old_prefs_load() {
        // The single shared flag of older preferences is dropped: every tool starts off (#5524).
        let o: ToolOptions = serde_json::from_str(r#"{"sample_all_layers": true, "magic_wand_tolerance": 3.0}"#).unwrap();
        assert_eq!((o.sample_all, o.magic_wand_tolerance), (SampleAllLayers::default(), 3.0));
        let mut o = ToolOptions::default();
        o.sample_all.magic_wand = true;
        let back: ToolOptions = serde_json::from_value(serde_json::to_value(&o).unwrap()).unwrap();
        assert!(back.sample_all.magic_wand && !back.sample_all.get(Tool::Blur));
        assert!(!back.sample_all.get(Tool::Brush), "a tool without the option reads false");
        let mut s = SampleAllLayers::default();
        assert!(s.slot(Tool::Brush).is_none());
        for t in [Tool::MagicWand, Tool::PaintBucket, Tool::Blur, Tool::Sharpen, Tool::Smudge, Tool::Remove] {
            *s.slot_mut(t).unwrap() = true;
            assert!(s.get(t), "{t:?}");
        }
        assert!(!s.get(Tool::QuickSelection));
    }

    #[test]
    fn tool_names_parse() {
        basic_and_retouch_tool_names_parse();
        vector_tool_names_parse();
    }

    fn basic_and_retouch_tool_names_parse() {
        assert_eq!(Tool::from_name("brush"), Some(Tool::Brush));
        assert_eq!(Tool::from_name("Rect"), Some(Tool::RectMarquee));
        assert_eq!(Tool::from_name("RectMarquee"), Some(Tool::RectMarquee));
        assert_eq!(Tool::from_name("Eraser Tool"), Some(Tool::Eraser));
        assert_eq!(Tool::from_name("mixerBrush"), Some(Tool::MixerBrush));
        assert_eq!(Tool::from_name("Mixer Brush Tool"), Some(Tool::MixerBrush));
        assert_eq!(Tool::from_name("colorReplacement"), Some(Tool::ColorReplacement));
        assert_eq!(Tool::from_name("Color Replacement Tool"), Some(Tool::ColorReplacement));
        assert_eq!(Tool::from_name("redEye"), Some(Tool::RedEye));
        assert_eq!(Tool::from_name("Red Eye Tool"), Some(Tool::RedEye));
        assert_eq!(Tool::from_name("artHistoryBrush"), Some(Tool::ArtHistoryBrush));
        assert_eq!(Tool::from_name("Art History Brush"), Some(Tool::ArtHistoryBrush));
        assert_eq!(Tool::from_name("Art History Brush Tool"), Some(Tool::ArtHistoryBrush));
        assert_eq!(Tool::RedEye.key(), 'J');
        assert!(!Tool::RedEye.is_brushlike());
        assert_eq!(Tool::from_name("patternStamp"), Some(Tool::PatternStamp));
        assert_eq!(Tool::from_name("Pattern Stamp Tool"), Some(Tool::PatternStamp));
        assert_eq!(Tool::ALL.len(), 72);
    }

    fn vector_tool_names_parse() {
        assert_eq!(Tool::from_name("Vertical Type Mask Tool"), Some(Tool::VerticalTypeMask));
        assert_eq!(Tool::from_name("addAnchorPoint"), Some(Tool::AddAnchorPoint));
        assert_eq!(Tool::from_name("Delete Anchor Point Tool"), Some(Tool::DeleteAnchorPoint));
        assert_eq!(Tool::DeleteAnchorPoint.key(), ' ');
        assert_eq!(Tool::from_name("convertPoint"), Some(Tool::ConvertPoint));
        assert_eq!(Tool::from_name("Convert Point Tool"), Some(Tool::ConvertPoint));
        assert_eq!(Tool::ConvertPoint.key(), ' ', "P never reaches it");
        assert!(!Tool::ConvertPoint.is_brushlike());
        assert_eq!(Tool::from_name("Remove Tool"), Some(Tool::Remove));
        assert_eq!(Tool::Remove.key(), 'J');
        assert!(Tool::Remove.is_brushlike());
        assert_eq!(Tool::from_name("RotateView"), Some(Tool::RotateView));
        assert_eq!(Tool::from_name("Rotate View Tool"), Some(Tool::RotateView));
        assert_eq!(Tool::RotateView.key(), 'R');
        assert_eq!(Tool::ArtHistoryBrush.key(), 'Y');
        assert!(Tool::ArtHistoryBrush.is_brushlike());
        assert_eq!(Tool::from_name("nope"), None);
    }

    /// The README's "Everything in the box" tool heading and list name exactly the tools a user can
    /// pick, `Tool::ALL` (#996).
    #[test]
    fn readme_tool_list_matches_tool_all() {
        let readme = include_str!("../../../README.md");
        let (_, rest) = readme.split_once("<h4>🧰 ").unwrap();
        let (count, rest) = rest.split_once(" tools</h4>").unwrap();
        assert_eq!(count.parse::<usize>().unwrap(), Tool::ALL.len(), "README.md tool heading");
        let list = rest.trim_start().lines().next().unwrap();
        // "Rectangular and Elliptical Marquee" names two tools: "Rectangular Marquee", "Elliptical Marquee".
        let mut named: Vec<String> = Vec::new();
        for entry in list.split(" · ") {
            match entry.split_once(" and ").and_then(|(first, rest)| Some((first, rest.split_once(' ')?))) {
                Some((first, (second, noun))) => named.extend([format!("{first} {noun}"), format!("{second} {noun}")]),
                None => named.push(entry.to_owned()),
            }
        }
        named.sort();
        let mut labels: Vec<String> = Tool::ALL.iter().map(|tool| tool.label().trim_end_matches(" Tool").to_owned()).collect();
        labels.sort();
        assert_eq!(named, labels, "README.md tool list");
    }

    #[test]
    fn ui_state_serializes() {
        let s = UiState::default();
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["tool"], "Move");
        let back: UiState = serde_json::from_value(v).unwrap();
        assert_eq!(back, s);
    }
}
