//! Canvas context menus for the selection tools, the Pen, the shape tools, the Slice and Slice
//! Select tools, the Zoom and Hand tools, text being edited with a Type tool, committed type under a
//! Type tool, the pasteboard (outside the image), a guide, a pending crop, the layer list and the
//! painting tools' mode list.
//! The menu is state in `UiState::canvas_tool_menu`; [`run`] shows it on the framework's menu layer
//! every pass.

use craft::behavior::{CanvasView, IconId, PointerButton, PressPhase};
use craft::draw::ui::crop::{CROP_RATIOS, CROP_SIZES, CropBarWords, CropPresetChoice, CropRatio, CropSettings, CropSizeFields};
use craft::keymap::Mods;
use craft::ui::canvas::{CanvasOutput, ContextRequest, ContextSource, MomentaryTool, ToolHostResponse};
use craft::ui::canvas_controls::GuidesOutput;
use craft::ui::contract::overlay::{Anchor, Trigger};
use craft::ui::contract::{Bind, CommandSet, Entry};
use craft::ui::menu::Menu;
use craft::ui::runtime::commands::CommandRef;
use craft::ui::runtime::env::{Env, UnitKind};
use craft::ui::runtime::focus::{self, FocusTarget};
use egui::{Context, Pos2};
use photocraft_doc::vector::Knot;
use photocraft_doc::{ColorMode, LayerContent};
use photocraft_engine::prefs::{self, CanvasColor};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::direct_select::PathRef;
use crate::{PhotocraftApp, state::Tool};
use craft::draw::ui::BezierHit;

pub(crate) mod pen_dialogs;

/// Which menu is open. The kind decides the rows, the checks and what a pick runs; the pen, sampler,
/// eyedropper, count, slice and Content-Aware Move menus are [`MenuKind::Tool`] and are told apart by the
/// menu's `tool`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum MenuKind {
    /// The tool's own actions.
    #[default]
    Tool,
    /// Opened outside the image: the pasteboard colour.
    Pasteboard,
    /// The Zoom and Hand tools' view menu.
    View,
    /// Opened on a guide: the guide menu (`guide_select`).
    Guide,
    /// Opened on a pending crop, listing the saved crop presets by the names they had when it opened.
    Crop {
        /// The saved crop presets' names.
        presets: Vec<String>,
    },
    /// Opened while a Type tool edits text: the text and type rows.
    TypeEdit {
        /// The misspelled word under the pointer when the menu opened: its suggestions head the menu.
        spelling: Option<Spelling>,
    },
    /// Opened with a Type tool over committed type (no edit running): the type layer rows.
    TypeLayer {
        /// The shape of the committed text, which picks the Convert row (#12043).
        shape: TypeShape,
    },
    /// The layers with visible pixels under the pointer, topmost first (id, name), each preceded
    /// by the artboard and groups that hold it where the picker lists them (`hierarchy_rows`).
    Layers {
        /// The layers listed.
        layers: Vec<(u64, String)>,
        /// Each row's level: a layer one in under each artboard and group holding it (#9951), or with the
        /// Frame tool a frame's image one in, under its frame (#13885); empty: none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        depth: Vec<u8>,
        /// A separator and Isolate Layers end the rows (the Frame tool, #13885).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        isolate: bool,
    },
    /// A painting tool's Shift+right-click mode list (`brush_mode_menu`).
    BrushMode { plain: bool },
    /// Opened on a pending Perspective Crop quad: Crop and Cancel (#11805).
    PerspectiveCrop,
}

fn no_canvas() -> egui::Id {
    egui::Id::NULL
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanvasToolMenu {
    pub pos: [f32; 2],
    /// The document the menu was opened on (#12359): its rows act on that document only, and the
    /// menu closes when another becomes active. `None` (a menu built without a document, or saved
    /// UI state from before this field) checks nothing.
    #[serde(default)]
    pub doc: Option<photocraft_doc::DocId>,
    pub tool: Tool,
    /// Which menu this is.
    #[serde(default)]
    pub kind: MenuKind,
    /// The canvas that shows the menu: the one that opened it. `Id::NULL` until a canvas's [`run`]
    /// adopts a menu opened outside it.
    #[serde(skip, default = "no_canvas")]
    pub canvas: egui::Id,
    pub has_selection: bool,
    #[serde(default)]
    pub has_path: bool,
    #[serde(default)]
    pub path_name: Option<String>,
    /// Whether `path_name` "layer" is a saved path called that, not the active layer's own path (#23869).
    #[serde(default)]
    pub path_saved: bool,
    /// The selected tool when Space holds the Hand over it (`tool` is then the Hand): the menu
    /// closes when that tool changes (#11271).
    #[serde(default)]
    pub under: Option<Tool>,
    /// The Color Sampler menu's sampler: the one under the pointer when it opened (its index),
    /// `None` off a sampler, where every row is greyed.
    #[serde(default)]
    pub sampler: Option<usize>,
    /// Which sampler that was when the menu opened: the active document's index, the sampler's
    /// position and its id (`None` while it has none). Once a control command deletes, moves or renumbers
    /// samplers, or another document becomes active, the index may name a different sampler, so the menu closes
    /// and its rows grey. The id tells two samplers apart that meet at the same index and position.
    #[serde(default)]
    pub sampler_at: Option<(usize, [f64; 2], Option<u32>)>,
    /// The Eyedropper's menu (#11747): the composite colour under the right-click, averaged with
    /// the Sample Size, which its Copy Color rows put on the clipboard. `None` over transparency.
    #[serde(default)]
    pub color: Option<[f32; 3]>,
    /// Opened with the Content-Aware Move tool inside the active selection (#12194).
    #[serde(default)]
    pub inside_selection: bool,
    /// The active layer is a pixel layer other than the Background (the case measured for the Quick
    /// Selection, marquee, lasso and Patch menus without a selection, #12935, #10835).
    #[serde(default)]
    pub pixel_layer: bool,
    /// The Slice or Slice Select menu's slice: the display number under the pointer when the menu
    /// opened. `None` for every other menu. A row re-selects this number before it runs.
    #[serde(default)]
    pub in_slice: Option<u32>,
    /// The document id and revision `in_slice` was read from. Display numbers follow position, so
    /// any edit meanwhile (a control-channel `slice.new`, an Undo) may give the number to another
    /// slice: the menu then closes and its rows run nothing, as `point` expires.
    #[serde(default)]
    pub in_slice_at: Option<(u64, u64)>,
    /// Opened with the Delete Anchor Point or Convert Point tool, or the Pen (#12771, #12744,
    /// #12915), over an anchor or a segment of the targeted path: the engine command that entry
    /// runs and its params. It heads the path menu, above a separator. The third part is the
    /// document id and revision it was read from: the knot index means something only there, so
    /// the entry expires once either moves on.
    #[serde(default)]
    pub point: Option<(String, Value, (u64, u64))>,
    /// The path the point entry edits.
    #[serde(skip)]
    pub(crate) point_target: Option<PathRef>,
    /// The shape of the text being edited when a type edit menu opened, which picks its Convert
    /// row (#19575). `None` for other menus.
    #[serde(default)]
    pub edit_shape: Option<TypeShape>,
    /// What a layer, type layer or crop menu was opened on (#13057): its rows act on that target only, so
    /// the menu closes once it changes, as `point` expires with its document revision. `None`
    /// (other menus, or saved UI state from before this field) checks nothing.
    #[serde(default)]
    pub target: Option<MenuTarget>,
    /// Runtime ownership of Direct Selection's Subpath / Points rows. Saved/legacy menus
    /// have no owner and retain their existing whole-path behavior.
    #[serde(skip)]
    pub direct_points: Option<DirectPointMenuOwner>,
}

/// The exact document generation and anchor selection a Subpath / Points popup captured.
/// A weak source identity rejects a closed/reopened document without retaining its pixels.
#[derive(Clone, Debug)]
pub struct DirectPointMenuOwner {
    document: photocraft_doc::DocId,
    revision: u64,
    layer: Option<photocraft_doc::LayerId>,
    target: PathRef,
    subpath: usize,
    anchors: Vec<[usize; 2]>,
    source: std::sync::Weak<photocraft_doc::Document>,
}

impl PartialEq for DirectPointMenuOwner {
    fn eq(&self, other: &Self) -> bool {
        self.document == other.document
            && self.revision == other.revision
            && self.layer == other.layer
            && self.target == other.target
            && self.subpath == other.subpath
            && self.anchors == other.anchors
            && self.source.ptr_eq(&other.source)
    }
}

impl DirectPointMenuOwner {
    fn capture(app: &PhotocraftApp, menu: &CanvasToolMenu) -> Option<Self> {
        let subpath = direct_selected_subpath(app, menu)?;
        let (target, _) = direct_menu_selection(app, menu)?;
        let st = app.session.active()?;
        let mut anchors = Vec::new();
        anchors.try_reserve(app.ui.direct_selection.anchors.len()).ok()?;
        anchors.extend_from_slice(&app.ui.direct_selection.anchors);
        Some(Self { document: st.doc.id, revision: st.revision, layer: st.active_layer, target, subpath, anchors, source: std::sync::Arc::downgrade(&st.doc) })
    }

    fn current(&self, app: &PhotocraftApp, menu: &CanvasToolMenu) -> bool {
        app.session.active().is_some_and(|st| {
            self.document == st.doc.id
                && self.revision == st.revision
                && self.layer == st.active_layer
                && self.source.upgrade().is_some_and(|source| std::sync::Arc::ptr_eq(&source, &st.doc))
        }) && self.anchors == app.ui.direct_selection.anchors
            && direct_menu_selection(app, menu) == Some((self.target, Some(self.subpath)))
    }
}

/// The target a type layer or crop menu was opened on (#13057).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MenuTarget {
    /// The right-clicked type layer (its id): the menu closes once it is gone or no longer the
    /// active layer, e.g. after an Undo removed it.
    Layer(u64),
    /// The pending crop frame (its rect `x0, y0, x1, y1` and angle): the menu closes once another
    /// frame replaces it.
    CropFrame([f64; 5]),
    /// The layer the layer menu ([`COUNT_MENU`]) was opened on: its rows act on the active layer, so
    /// the menu closes once another layer is active (#10835).
    ActiveLayer(Option<u64>),
}

/// A misspelled word in the type layer being edited (`edit.checkSpelling`'s `list` entry).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spelling {
    pub layer: u64,
    /// The word's characters `start..end` in the layer's text.
    pub start: usize,
    pub end: usize,
    pub word: String,
    pub suggestions: Vec<String>,
}

/// Most suggestions the type edit menu lists.
const MAX_SUGGESTIONS: usize = 3;
/// The spelling rows' ids: `spelling.replace.<n>` picks the n-th suggestion.
const SPELLING_REPLACE: &str = "spelling.replace.";
const SPELLING_NONE: &str = "spelling.none";
const SPELLING_ADD: &str = "spelling.add";
/// Ignore All: the word is not underlined, nor offered spelling rows, for the rest of the run (#8204).
const SPELLING_IGNORE_ALL: &str = "spelling.ignoreAll";

/// One menu row: label and command id. `None` is a separator.
pub type Row<S = &'static str> = Option<(S, S)>;

/// The two rows of the transform menu that belong to the app: Content-Aware Scale and Puppet Warp.
/// They show only while a box is open, where they are greyed. The transform family passes them to
/// `TransformOverlay::menu_rows`.
pub fn transform_app_rows() -> [Entry<String>; 2] {
    [
        Entry::new("edit.contentAwareScale".to_string(), tl!("Content-Aware Scale").to_string()).enabled(false),
        Entry::new("edit.puppetWarp".to_string(), tl!("Puppet Warp").to_string()).enabled(false),
    ]
}

/// Photoshop's pasteboard menu (right-click outside the image): the pasteboard colour, the choice
/// Preferences › Interface also offers. The ids are this menu's own: [`choose`] turns them into
/// `prefs.set` (`pasteboard.<CanvasColor name>`) or opens the Color Picker.
pub const PASTEBOARD_MENU: &[Row] = PASTEBOARD_MOVE_MENU.split_at(2).1;

/// The Window item the Move tool's pasteboard menu toggles the contextual task bar with (#16757).
pub const PASTEBOARD_TASK_BAR: &str = "window.panel.contextualTaskBar";

/// The Move tool's pasteboard menu, as measured (#16757): Hide Contextual Task Bar (Show… while the
/// bar is off, [`row_label`]) and a separator above the colour rows. Other tools weren't measured and
/// keep [`PASTEBOARD_MENU`].
pub const PASTEBOARD_MOVE_MENU: &[Row] = &[
    Some(("Hide Contextual Task Bar", PASTEBOARD_TASK_BAR)),
    None,
    Some(("Default", "pasteboard.default")),
    Some(("Black", "pasteboard.black")),
    Some(("Dark Gray", "pasteboard.darkGray")),
    Some(("Medium Gray", "pasteboard.mediumGray")),
    Some(("Light Gray", "pasteboard.lightGray")),
    Some(("Custom", "pasteboard.custom")),
    Some(("Select Custom Color…", PASTEBOARD_PICK)),
];

/// The right-click menu inside text being edited with the Type or Vertical Type tool, in the
/// measured reference order (#19575): the edit rows act on the text (its selection, the OS
/// clipboard), the type rows on the layer, as the Type menu's do. Faux Bold and Faux Italic are the
/// Character panel's toggles (this menu's own ids, run as `type.setStyle`). Clear deletes the
/// selected characters. Show Alternates for Selection follows Clear in a group of its own (#19579).
/// Only the Convert row the edited text's shape allows is listed. The layer
/// rows (Rasterize Type, Create Work Path, Convert to Shape, the orientation) stay in the type
/// layer menu.
macro_rules! type_edit_menu {
    ($($convert:expr),*) => {
        &[
            Some(("Select All", "select.all")),
            None,
            Some(("Cut", "edit.cut")),
            Some(("Copy", "edit.copy")),
            Some(("Paste", "edit.paste")),
            Some(("Paste without Formatting", "edit.pasteSpecial.pasteWithoutFormatting")),
            Some(("Paste Text Attributes", PASTE_TEXT_ATTRIBUTES)),
            Some(("Clear", EDIT_CLEAR)),
            None,
            Some(("Show Alternates for Selection", SHOW_ALTERNATES)),
            None,
            Some(("Check Spelling…", "edit.checkSpelling")),
            Some(("Find and Replace Text…", "edit.findAndReplaceText")),
            None,
            Some(("None", "type.antiAlias.none")),
            Some(("Sharp", "type.antiAlias.sharp")),
            Some(("Crisp", "type.antiAlias.crisp")),
            Some(("Strong", "type.antiAlias.strong")),
            Some(("Smooth", "type.antiAlias.smooth")),
            Some(("Windows LCD", "type.antiAlias.windowsLcd")),
            Some(("Windows", "type.antiAlias.windows")),
            None,
            Some(("Faux Bold", FAUX_BOLD)),
            Some(("Faux Italic", FAUX_ITALIC)),
            None,
            $($convert,)*
            None,
            Some(("Warp Text…", "type.warpText")),
        ]
    };
}

/// Editing point text: the only Convert row is Convert to Paragraph Text.
pub const TYPE_EDIT_MENU: &[Row] = type_edit_menu!(Some(("Convert to Paragraph Text", "type.convertToParagraphText")));
/// Editing paragraph (box) text: the only Convert row is Convert to Point Text.
pub const TYPE_EDIT_MENU_PARAGRAPH: &[Row] = type_edit_menu!(Some(("Convert to Point Text", "type.convertToPointText")));
/// Editing path or area text: not measured, so both Convert rows stay, each greyed unless the
/// engine takes the layer.
pub const TYPE_EDIT_MENU_OTHER: &[Row] =
    type_edit_menu!(Some(("Convert to Paragraph Text", "type.convertToParagraphText")), Some(("Convert to Point Text", "type.convertToPointText")));

/// The type edit menu's Clear row: deletes the selected characters of the running edit (#19575).
pub const EDIT_CLEAR: &str = "edit.clear";
/// The type edit menu's Show Alternates for Selection row (this menu's own id): opens the glyph alternates popup
/// under the selection, live for a selection within one line (#19579).
pub const SHOW_ALTERNATES: &str = "type.showAlternatesForSelection";

/// Paste Text Attributes, in the type edit menu and in Edit › Paste Special: applies copied character attributes to the
/// selected characters (#19578) and the copied paragraph's to their paragraphs, or to the caret's (#28246), without
/// changing the text. At a caret the copied character attributes wait for the characters typed next (#28247).
pub const PASTE_TEXT_ATTRIBUTES: &str = "type.pasteTextAttributes";

/// The right-click menu while a Type Mask tool edits its mask text (#12084): the type edit rows
/// without the type layer rows a mask has no layer for (Rasterize Type, Create Work Path, Convert
/// to Shape) and without Horizontal and Vertical, as the reference's menu.
pub const TYPE_MASK_EDIT_MENU: &[Row] = &[
    Some(("Undo", "edit.undo")),
    None,
    Some(("Cut", "edit.cut")),
    Some(("Copy", "edit.copy")),
    Some(("Paste", "edit.paste")),
    Some(("Paste without Formatting", "edit.pasteSpecial.pasteWithoutFormatting")),
    Some(("Select All", "select.all")),
    None,
    Some(("Check Spelling…", "edit.checkSpelling")),
    Some(("Find and Replace Text…", "edit.findAndReplaceText")),
    None,
    Some(("Faux Bold", FAUX_BOLD)),
    Some(("Faux Italic", FAUX_ITALIC)),
    None,
    Some(("None", "type.antiAlias.none")),
    Some(("Sharp", "type.antiAlias.sharp")),
    Some(("Crisp", "type.antiAlias.crisp")),
    Some(("Strong", "type.antiAlias.strong")),
    Some(("Smooth", "type.antiAlias.smooth")),
    Some(("Windows LCD", "type.antiAlias.windowsLcd")),
    Some(("Windows", "type.antiAlias.windows")),
    None,
    Some(("Convert to Paragraph Text", "type.convertToParagraphText")),
    Some(("Convert to Point Text", "type.convertToPointText")),
    Some(("Warp Text…", "type.warpText")),
];

/// The type edit menu's rows: a Type Mask edit keeps its own, a Type edit lists the Convert row
/// of the shape captured when the menu opened.
fn type_edit_rows(menu: &CanvasToolMenu) -> &'static [Row] {
    if menu.tool.is_type_mask() {
        return TYPE_MASK_EDIT_MENU;
    }
    match menu.edit_shape {
        Some(TypeShape::Point) => TYPE_EDIT_MENU,
        Some(TypeShape::Paragraph) => TYPE_EDIT_MENU_PARAGRAPH,
        _ => TYPE_EDIT_MENU_OTHER,
    }
}

/// Right-click with a Type tool over type that isn't being edited (#7324): the type layer rows,
/// in the reference menu's order (#12043) — Edit Type… on top, Faux Bold and Faux Italic for the
/// whole layer, Layer Style… last, and only the Convert row the layer's text shape allows. Its
/// text-edit rows (Undo, Cut, Copy, Paste, Select All) stay in [`TYPE_EDIT_MENU`]: away from an
/// edit they would act on the document instead of the text.
macro_rules! type_layer_menu {
    ($($convert:expr),*) => {
        &[
            Some(("Edit Type…", "type.editText")),
            None,
            Some(("Check Spelling…", "edit.checkSpelling")),
            Some(("Find and Replace Text…", "edit.findAndReplaceText")),
            None,
            Some(("Rasterize Type", "type.rasterizeTypeLayer")),
            Some(("Create Work Path", "type.createWorkPath")),
            Some(("Convert to Shape", "type.convertToShape")),
            None,
            Some(("Horizontal", "type.orientation.horizontal")),
            Some(("Vertical", "type.orientation.vertical")),
            None,
            Some(("None", "type.antiAlias.none")),
            Some(("Sharp", "type.antiAlias.sharp")),
            Some(("Crisp", "type.antiAlias.crisp")),
            Some(("Strong", "type.antiAlias.strong")),
            Some(("Smooth", "type.antiAlias.smooth")),
            Some(("Windows LCD", "type.antiAlias.windowsLcd")),
            Some(("Windows", "type.antiAlias.windows")),
            None,
            Some(("Faux Bold", FAUX_BOLD)),
            Some(("Faux Italic", FAUX_ITALIC)),
            None,
            $($convert,)*
            None,
            Some(("Warp Text…", "type.warpText")),
            None,
            Some(("Layer Style…", LAYER_STYLE)),
        ]
    };
}

/// Point text: the only Convert row that applies turns it into paragraph text.
pub const TYPE_LAYER_MENU: &[Row] = type_layer_menu!(Some(("Convert to Paragraph Text", "type.convertToParagraphText")));
/// Paragraph (box) text: the mirror case, per the measured reference (#12043).
pub const TYPE_LAYER_MENU_PARAGRAPH: &[Row] = type_layer_menu!(Some(("Convert to Point Text", "type.convertToPointText")));
/// Path and area text: how the layer could be converted was not measured, so both rows stay as
/// before, each greyed unless the engine takes the layer.
pub const TYPE_LAYER_MENU_OTHER: &[Row] =
    type_layer_menu!(Some(("Convert to Paragraph Text", "type.convertToParagraphText")), Some(("Convert to Point Text", "type.convertToPointText")));

/// The shape of the committed text a type layer menu was opened on, which decides the Convert
/// rows it lists (#12043). Captured when the menu opens and refreshed by [`close_stale`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TypeShape {
    /// Point text: the menu lists Convert to Paragraph Text ([`TYPE_LAYER_MENU`]).
    Point,
    /// Paragraph (box) text: the menu lists Convert to Point Text ([`TYPE_LAYER_MENU_PARAGRAPH`]).
    Paragraph,
    /// Path or area text: both rows, greyed unless applicable ([`TYPE_LAYER_MENU_OTHER`]).
    Other,
}

/// The type layer menu's rows for the shape the menu captured.
fn type_layer_rows(menu: &CanvasToolMenu) -> &'static [Row] {
    match &menu.kind {
        MenuKind::TypeLayer { shape: TypeShape::Point } => TYPE_LAYER_MENU,
        MenuKind::TypeLayer { shape: TypeShape::Paragraph } => TYPE_LAYER_MENU_PARAGRAPH,
        _ => TYPE_LAYER_MENU_OTHER,
    }
}

/// The type edit menu's Faux Bold and Faux Italic rows. In the type layer menu they toggle the
/// style of the whole layer instead of the characters being edited (#12043).
pub const FAUX_BOLD: &str = "type.fauxBold";
pub const FAUX_ITALIC: &str = "type.fauxItalic";
/// The type layer menu's Layer Style… row: the Layer Style dialog on the target layer, as the
/// Layer menu's Blending Options… (#12043).
pub const LAYER_STYLE: &str = "layer.layerStyle.blendingOptions";

/// Type edit rows that act on the whole layer (it may stop being type): the edit ends first.
pub(crate) const ENDS_TYPE_EDIT: [&str; 6] = [
    "type.rasterizeTypeLayer",
    "type.createWorkPath",
    "type.convertToShape",
    "type.convertToParagraphText",
    "type.convertToPointText",
    "type.togglePointParagraph",
];

/// The pasteboard menu's Select Custom Color… row.
pub const PASTEBOARD_PICK: &str = "pasteboard.selectCustomColor";

/// The guide menu's Edit Selected Guides row: New Guide's dialog on the selected guide.
pub const GUIDE_EDIT: &str = "view.editSelectedGuides";
/// The guide menu's Clear Selected Guides row.
pub const GUIDE_CLEAR: &str = "view.clearSelectedGuides";

/// The guide menu (right-click on a guide), in its order. Its two Selected Guides rows act
/// on the existing selection; the rest are the View menu's.
pub const GUIDE_MENU: &[Row] = &[
    Some(("Edit Selected Guides", GUIDE_EDIT)),
    None,
    Some(("Lock Guides", "view.lockGuides")),
    Some(("Clear Guides", "view.clearGuides")),
    Some(("Clear Canvas Guides", "view.clearCanvasGuides")),
    Some(("Clear Selected Guides", GUIDE_CLEAR)),
    Some(("Clear Selected Artboard Guides", "view.clearSelectedArtboardGuides")),
];

/// The crop menu's row ids. A ratio row is `crop.ratio.<key>`, the options bar's preset dropdown
/// key; a saved preset is `crop.preset.<n>`, the n-th name the menu opened with; an overlay row is
/// `crop.overlay.<id>` or `crop.overlayShow.<id>`.
const CROP_RATIO: &str = "crop.ratio.";
const CROP_PRESET: &str = "crop.preset.";
const CROP_OVERLAY: &str = "crop.overlay.";
const CROP_SHOW: &str = "crop.overlayShow.";
pub const CROP_CLEAR: &str = "crop.clear";
pub const CROP_NEW: &str = "crop.newPreset";
pub const CROP_DELETE: &str = "crop.deletePreset";
pub const CROP_CANCEL: &str = "crop.cancel";
pub const CROP_COMMIT: &str = "crop.commit";

/// The saved crop presets the open crop menu lists; `None` for any other menu.
fn crop_presets(menu: &CanvasToolMenu) -> Option<&[String]> {
    match &menu.kind {
        MenuKind::Crop { presets } => Some(presets),
        _ => None,
    }
}

/// The preset list's entries the menu offers, in the options bar's order: Ratio, W x H x
/// Resolution, the ratios, the sizes, the `users` saved presets, Front Image.
fn crop_choices(users: usize) -> impl Iterator<Item = CropPresetChoice> {
    [CropPresetChoice::Free, CropPresetChoice::Size]
        .into_iter()
        .chain((0..CROP_RATIOS.len()).map(CropPresetChoice::Ratio))
        .chain((0..CROP_SIZES.len()).map(CropPresetChoice::SizePreset))
        .chain((0..users).map(CropPresetChoice::User))
        .chain([CropPresetChoice::FrontImage])
}

/// The name of a built-in preset-list entry, as the options bar's list shows it: the ratio words, or a size preset's values
/// named as New Crop Preset… would name them.
fn choice_name(words: &CropBarWords, choice: CropPresetChoice, units: &craft::ui::runtime::env::Units) -> String {
    match choice {
        CropPresetChoice::Free => words.ratio.as_str().to_owned(),
        CropPresetChoice::Size => words.size_mode.as_str().to_owned(),
        CropPresetChoice::Ratio(i) => match i {
            0 => words.ratio_original.as_str(),
            1 => words.ratio_square.as_str(),
            2 => words.ratio_4_5.as_str(),
            3 => words.ratio_5_7.as_str(),
            4 => words.ratio_2_3.as_str(),
            _ => words.ratio_16_9.as_str(),
        }
        .to_owned(),
        CropPresetChoice::SizePreset(i) => {
            let Some(preset) = CROP_SIZES.get(i) else { return String::new() };
            let mut size = CropSizeFields::default();
            size.width = Some(preset.width);
            size.height = Some(preset.height);
            size.resolution = preset.resolution.to_owned();
            let mut settings = CropSettings::default();
            settings.ratio = CropRatio::Size;
            settings.size = size;
            settings.preset_name(words, units).unwrap_or_default()
        }
        CropPresetChoice::FrontImage => words.front_image.as_str().to_owned(),
        CropPresetChoice::Selection => words.selection.as_str().to_owned(),
        _ => String::new(),
    }
}

/// The overlay's name in the bar's words.
fn guide_name(words: &CropBarWords, guide: craft::behavior::geometry::CropGuide) -> &str {
    use craft::behavior::geometry::CropGuide;
    match guide {
        CropGuide::Grid => words.grid.as_str(),
        CropGuide::Diagonal => words.diagonal.as_str(),
        CropGuide::Triangle => words.triangle.as_str(),
        CropGuide::GoldenRatio => words.golden_ratio.as_str(),
        CropGuide::GoldenSpiral => words.golden_spiral.as_str(),
        _ => words.thirds.as_str(),
    }
}

/// The show rule's name in the bar's words.
fn show_name(words: &CropBarWords, show: craft::behavior::geometry::GuideShow) -> &str {
    use craft::behavior::geometry::GuideShow;
    match show {
        GuideShow::Always => words.show_always.as_str(),
        GuideShow::Never => words.show_never.as_str(),
        _ => words.show_auto.as_str(),
    }
}

/// The overlay's glyph, the one the options bar's overlay menu draws.
fn guide_icon(guide: craft::behavior::geometry::CropGuide) -> IconId {
    use craft::behavior::geometry::CropGuide;
    IconId::new(match guide {
        CropGuide::Grid => "crop_overlay_grid",
        CropGuide::Diagonal => "crop_overlay_diagonal",
        CropGuide::Triangle => "crop_overlay_triangle",
        CropGuide::GoldenRatio => "crop_overlay_golden_ratio",
        CropGuide::GoldenSpiral => "crop_overlay_golden_spiral",
        _ => "crop_overlay_thirds",
    })
}

/// The key of a built-in entry in its row id, the options bar's dropdown key since before the
/// bar was the framework's, so saved scripts keep working: `""` Ratio, `whr`, `original`, `4:5`,
/// `preset:4x5in`, `preset:1024x768px`, `front`, `selection`.
fn crop_key(choice: CropPresetChoice) -> String {
    match choice {
        CropPresetChoice::Size => "whr".into(),
        CropPresetChoice::Ratio(i) => match CROP_RATIOS.get(i) {
            Some(CropRatio::Sides { width, height, .. }) => format!("{width}:{height}"),
            _ => "original".into(),
        },
        CropPresetChoice::SizePreset(i) => CROP_SIZES.get(i).map_or_else(String::new, |p| {
            let unit = if p.width.unit == UnitKind::Inches { "in" } else { "px" };
            format!("preset:{}x{}{unit}", p.width.value, p.height.value)
        }),
        CropPresetChoice::FrontImage => "front".into(),
        CropPresetChoice::Selection => "selection".into(),
        _ => String::new(),
    }
}

/// The row id of a preset-list entry: `crop.preset.<n>` for a saved preset, else `crop.ratio.<key>`.
fn crop_id(choice: CropPresetChoice) -> String {
    match choice {
        CropPresetChoice::User(i) => format!("{CROP_PRESET}{i}"),
        choice => format!("{CROP_RATIO}{}", crop_key(choice)),
    }
}

/// The crop menu (right-click on a pending crop, #6561): the options bar's preset dropdown, in its
/// order, and its Clear; the overlay and when it shows; then Cancel and Crop, the bar's ⊘ and ✓.
/// Built from the bar's own entries and words, so the two cannot disagree. The labels are shown
/// as given. Empty for any other menu.
pub fn crop_rows(app: &PhotocraftApp, menu: &CanvasToolMenu) -> Vec<Row<String>> {
    use craft::behavior::geometry::{CropGuide, GuideShow};
    let Some(users) = crop_presets(menu) else { return Vec::new() };
    let env = Env::of_root(app.ctx());
    let words = env.words::<CropBarWords>();
    let units = env.units();
    let mut rows: Vec<Row<String>> = crop_choices(users.len())
        .map(|choice| {
            let label = match choice {
                CropPresetChoice::User(i) => users.get(i).cloned().unwrap_or_default(),
                choice => choice_name(&words, choice, &units),
            };
            Some((label, crop_id(choice)))
        })
        .collect();
    rows.push(Some((words.clear.as_str().to_owned(), CROP_CLEAR.into())));
    rows.push(None);
    rows.push(Some((words.new_preset.as_str().to_owned(), CROP_NEW.into())));
    rows.push(Some((words.delete_preset.as_str().to_owned(), CROP_DELETE.into())));
    rows.push(None);
    rows.extend(CropGuide::ALL.iter().map(|k| Some((guide_name(&words, *k).to_owned(), format!("{CROP_OVERLAY}{}", serde_id(k))))));
    rows.push(None);
    rows.extend(GuideShow::ALL.iter().map(|k| Some((show_name(&words, *k).to_owned(), format!("{CROP_SHOW}{}", serde_id(k))))));
    rows.push(None);
    rows.push(Some((tl!("Cancel").to_string(), CROP_CANCEL.into())));
    rows.push(Some((tl!("Crop").to_string(), CROP_COMMIT.into())));
    rows
}

/// Is `command` one of the crop menu's rows?
fn is_crop(app: &PhotocraftApp, menu: &CanvasToolMenu, command: &str) -> bool {
    crop_rows(app, menu).iter().flatten().any(|(_, id)| id == command)
}

/// The crop menu's checkmarks, as the options bar shows them: the dropdown's entry (a saved
/// preset the fields hold, else the mode or ratio), the overlay and when it shows.
fn crop_checked(app: &PhotocraftApp, command: &str) -> bool {
    let crop = &app.ui.tool_options.crop;
    if command.starts_with(CROP_RATIO) || command.starts_with(CROP_PRESET) {
        return command == crop_id(crop.choice(&crate::crop_presets::user_presets(app)));
    }
    if let Some(k) = command.strip_prefix(CROP_OVERLAY) {
        return k == serde_id(&crop.guide);
    }
    command.strip_prefix(CROP_SHOW).is_some_and(|k| k == serde_id(&crop.guide_show))
}

/// The id of a crop overlay or show rule: its serde name, the one the settings store.
fn serde_id<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(id)) => id,
        _ => String::new(),
    }
}

/// The value a [`serde_id`] names, if any.
fn from_serde_id<T: serde::de::DeserializeOwned>(id: &str) -> Option<T> {
    serde_json::from_value(Value::String(id.to_owned())).ok()
}

fn crop_enabled(app: &PhotocraftApp, menu: &CanvasToolMenu, command: &str) -> bool {
    match command {
        CROP_NEW => {
            let env = Env::of_root(app.ctx());
            app.ui.tool_options.crop.preset_name(&env.words::<CropBarWords>(), &env.units()).is_some()
        }
        CROP_DELETE => crop_presets(menu).is_some_and(|u| !u.is_empty()),
        c => is_crop(app, menu, c),
    }
}

/// A crop row: each runs what its options-bar twin runs.
fn choose_crop(app: &mut PhotocraftApp, menu: &CanvasToolMenu, command: &str) -> Result<(), String> {
    use craft::behavior::geometry::{CropGuide, GuideShow};
    let users = crop_presets(menu).map_or(0, <[String]>::len);
    match command {
        CROP_CANCEL => crate::crop_ui::discard(app),
        CROP_COMMIT => {
            crate::crop_ui::apply(app);
        }
        CROP_NEW => {
            crate::crop_presets::open_new(app);
        }
        CROP_DELETE => {
            crate::crop_presets::open_delete(app);
        }
        _ => {
            let before = app.ui.tool_options.crop.clone();
            if let Some(choice) = crop_choices(users).find(|c| crop_id(*c) == command) {
                let saved = crate::crop_presets::user_presets(app);
                let Some(document) = crate::crop_ui::document(app) else { return Ok(()) }; // PLAN: assumed `crop_ui::document(app) -> Option<CropDocument>`, the document the bar and the tool run over (tools-w45)
                app.ui.tool_options.crop.choose(choice, &document, &saved);
            } else if command == CROP_CLEAR {
                app.ui.tool_options.crop.clear();
            } else if let Some(k) = command.strip_prefix(CROP_OVERLAY).and_then(from_serde_id::<CropGuide>) {
                app.ui.tool_options.crop.set_guide(k);
            } else if let Some(k) = command.strip_prefix(CROP_SHOW).and_then(from_serde_id::<GuideShow>) {
                app.ui.tool_options.crop.guide_show = k;
            }
            // As the options bar does: a ratio or W x H change refits the frame.
            crate::crop_ui::refit(app, &before, false);
        }
    }
    Ok(())
}

/// The pasteboard colours in the menu's order, which Space+F steps through.
const CANVAS_COLORS: [CanvasColor; 6] =
    [CanvasColor::Default, CanvasColor::Black, CanvasColor::DarkGray, CanvasColor::MediumGray, CanvasColor::LightGray, CanvasColor::Custom];

/// Photoshop's Space+F and ⇧Space+F: F while the Hand key is held steps the pasteboard colour in place of Cycle Screen
/// Mode. The keys are the held Hand's scope (`canvasHand`, which `MomentaryCommands::Hand` holds), so they work only
/// while Space is down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "canvasColor", scope = "canvasHand")]
pub(crate) enum CanvasColorCommands {
    #[command(label = "Next Pasteboard Color", default = "F")]
    Next,
    #[command(label = "Previous Pasteboard Color", default = "Shift+F")]
    Previous,
}

impl CanvasColorCommands {
    pub(crate) const ALL: [CanvasColorCommands; 2] = [CanvasColorCommands::Next, CanvasColorCommands::Previous];
}

/// Runs a fired [`CanvasColorCommands`]; whether `command` is one.
pub(crate) fn run_canvas_color(app: &mut PhotocraftApp, _ctx: &Context, command: &CommandRef) -> bool {
    let Some(step) = CanvasColorCommands::from_ref(command) else { return false };
    if let Err(e) = cycle_canvas_color(app, step == CanvasColorCommands::Previous) {
        app.ui.status = e;
    }
    true
}

/// The next pasteboard colour, round and round (`backward`: the previous). Saved like a choice in the pasteboard menu,
/// in the active document's slot (the screen mode's, or Artboards, #16879).
pub fn cycle_canvas_color(app: &mut PhotocraftApp, backward: bool) -> Result<(), String> {
    let slot = crate::prefs_ui::active_pasteboard_slot(app);
    let n = CANVAS_COLORS.len();
    let current = app.session.prefs().interface.pasteboard(slot).0;
    let at = CANVAS_COLORS.iter().position(|c| *c == current).unwrap_or(0);
    let next = if backward { (at + n - 1) % n } else { (at + 1) % n };
    let name = CANVAS_COLORS.get(next).map_or("default", |c| c.name());
    app.run("prefs.set", json!({"values": {slot.color_key(): name}})).map(|_| ())
}

/// The Zoom tool's context menu: the fixed zooms of the View menu, then the zoom steps last, in
/// the reference application's order (#6005); no Fill Screen, as measured (#12069).
pub const VIEW_MENU: &[Row] = &[
    Some(("Fit on Screen", "view.fitOnScreen")),
    Some(("100%", "view.actualPixels")),
    Some(("200%", "view.twoHundredPercent")),
    Some(("Print Size", "view.printSize")),
    None,
    Some(("Zoom In", "view.zoomIn")),
    Some(("Zoom Out", "view.zoomOut")),
];

/// The Hand tool's context menu: only the fixed zooms, as measured in the reference application (#12022).
pub const HAND_MENU: &[Row] = &[
    Some(("Fit on Screen", "view.fitOnScreen")),
    Some(("100%", "view.actualPixels")),
    Some(("200%", "view.twoHundredPercent")),
    Some(("Print Size", "view.printSize")),
];

/// A selection menu: the rows every selection menu shares, with `$fills` (the rows between
/// Transform Selection and Last Filter) in its own order.
macro_rules! selection_menu {
    ($($fills:expr),* $(,)?) => {
        &[
            Some(("Deselect", "select.deselect")),
            Some(("Select Inverse", "select.inverse")),
            Some(("Feather…", "select.modify.feather")),
            Some(("Select and Mask…", "select.selectAndMask")),
            None,
            Some(("Save Selection…", "select.saveSelection")),
            Some(("Make Work Path…", "select.toWorkPath")),
            None,
            Some(("Layer Via Copy", "layer.new.layerViaCopy")),
            Some(("Layer Via Cut", "layer.new.layerViaCut")),
            Some(("New Layer…", "layer.new.layer")),
            None,
            Some(("Free Transform", "edit.freeTransform")),
            Some(("Transform Selection", "select.transformSelection")),
            $($fills,)*
            None,
            Some(("Last Filter", "filter.lastFilter")),
            None,
            Some(("Fade…", "edit.fade")),
        ]
    };
}

/// The selection menu of the tools `selection_rows` has no measured table for: the Content-Aware
/// Move tool outside its selection. Rows stay visible and follow their menu-bar twins; AI Fill… is
/// greyed until its command exists (#41).
pub const SELECTION_MENU: &[Row] = selection_menu![
    Some(("Distort", "edit.transform.distort")),
    Some(("Perspective", "edit.transform.perspective")),
    None,
    Some(("Delete and Fill Selection", "edit.deleteAndFillSelection")),
    Some(("Fill…", "edit.fill")),
    Some(("Stroke…", "edit.stroke")),
    Some(("Content-Aware Fill…", "edit.contentAwareFill")),
    Some(("AI Fill…", "edit.generativeFill")),
];

/// The Perspective Crop session's menu (#11805): Crop, then Cancel, no separator.
pub const PCROP_COMMIT: &str = "canvasMenu.perspectiveCrop.crop";
pub const PCROP_CANCEL: &str = "canvasMenu.perspectiveCrop.cancel";
pub const PERSPECTIVE_CROP_MENU: &[Row] = &[Some(("Crop", PCROP_COMMIT)), Some(("Cancel", PCROP_CANCEL))];

/// The selection tools' context menu with nothing selected and no pixel layer active: making a
/// selection. Over a pixel layer they show [`COUNT_MENU`] (#10835), except the Content-Aware Move
/// tool, which keeps these rows.
pub const NO_SELECTION_MENU: &[Row] = &[
    Some(("Select All", "select.all")),
    Some(("Reselect", "select.reselect")),
    Some(("Color Range…", "select.colorRange")),
    None,
    Some(("Load Selection…", "select.loadSelection")),
];

/// The Magic Wand's rows that set the options bar's selection mode (#11783).
pub const WAND_ADD: &str = "canvasMenu.wand.addToSelection";
pub const WAND_SUBTRACT: &str = "canvasMenu.wand.subtractFromSelection";
pub const WAND_INTERSECT: &str = "canvasMenu.wand.intersectSelection";

/// The Magic Wand's menus: its Sample Sizes (the current one checked) head both (#11783).
macro_rules! wand_menu {
    ($($row:expr),* $(,)?) => {
        &[
            Some(("Point Sample", "canvasMenu.wand.size.1")),
            Some(("3 by 3 Average", "canvasMenu.wand.size.3")),
            Some(("5 by 5 Average", "canvasMenu.wand.size.5")),
            Some(("11 by 11 Average", "canvasMenu.wand.size.11")),
            Some(("31 by 31 Average", "canvasMenu.wand.size.31")),
            Some(("51 by 51 Average", "canvasMenu.wand.size.51")),
            Some(("101 by 101 Average", "canvasMenu.wand.size.101")),
            None,
            $($row),*
        ]
    };
}

/// The Magic Wand's context menu with a selection, in the reference application's order (#11783).
pub const WAND_SELECTION_MENU: &[Row] = wand_menu![
    Some(("Add To Selection", WAND_ADD)),
    Some(("Subtract From Selection", WAND_SUBTRACT)),
    Some(("Intersect Selection", WAND_INTERSECT)),
    None,
    Some(("Grow", "select.grow")),
    Some(("Similar", "select.similar")),
    None,
    Some(("Deselect", "select.deselect")),
    Some(("Select Inverse", "select.inverse")),
    Some(("Feather…", "select.modify.feather")),
    Some(("Select and Mask…", "select.selectAndMask")),
    None,
    Some(("Save Selection…", "select.saveSelection")),
    Some(("Make Work Path…", "select.toWorkPath")),
    None,
    Some(("Layer Via Copy", "layer.new.layerViaCopy")),
    Some(("Layer Via Cut", "layer.new.layerViaCut")),
    None,
    Some(("Last Filter", "filter.lastFilter")),
    None,
    Some(("Fade…", "edit.fade")),
];

/// The Magic Wand's context menu with nothing selected (#11783).
pub const WAND_NO_SELECTION_MENU: &[Row] =
    wand_menu![Some(("Select All", "select.all")), None, Some(("Color Range…", "select.colorRange")), Some(("Load Selection…", "select.loadSelection"))];

/// The Sample Size a Magic Wand menu row sets, in pixels.
fn wand_size(command: &str) -> Option<u32> {
    command.strip_prefix("canvasMenu.wand.size.")?.parse().ok().filter(|n| photocraft_engine::sample_cmds::SAMPLE_SIZES.contains(n))
}

/// Is `menu` the Magic Wand's own menu (not the pasteboard or guide menu it can also open)?
fn is_wand(menu: &CanvasToolMenu) -> bool {
    menu.tool == Tool::MagicWand && menu.kind == MenuKind::Tool
}

/// Photoshop's generic layer menu, in its order for a pixel layer without a selection: the Count
/// tool's canvas menu on a marker or off one (#11772), the Red Eye and Object Selection (#12866)
/// tools' without a selection, the Horizontal Type tool's away from text (#12042), and the Quick
/// Selection, marquee, lasso and Patch tools' over a pixel layer without a selection (#10835). Each row is
/// enabled as the Layers panel menu enables it for the active layer (`menus::is_enabled`) and runs
/// like the menu item.
pub const COUNT_MENU: &[Row] = &[
    Some(("Blending Options…", "layer.layerStyle.blendingOptions")),
    None,
    Some(("Duplicate Layer…", "layer.duplicate")),
    Some(("Delete Layer", "layer.delete")),
    Some(("Group from Layers…", "layer.new.groupFromLayers")),
    None,
    Some(("Convert to Smart Object", "layer.smartObjects.convertToSmartObject")),
    Some(("Convert to Layers", "layer.smartObjects.convertToLayers")),
    None,
    Some(("Rasterize Layer", "layer.rasterize.layer")),
    Some(("Rasterize Layer Style", "layer.rasterize.layerStyle")),
    None,
    Some(("Free Transform", "edit.freeTransform")),
    None,
    Some(("Color Range…", "select.colorRange")),
    Some(("Load Selection…", "select.loadSelection")),
    Some(("Reselect", "select.reselect")),
];

/// Right-click with the Content-Aware Move tool inside an active selection (#12194).
pub const CAM_INSIDE_SELECTION_MENU: &[Row] = &[Some(("Color Range…", "select.colorRange")), Some(("Load Selection…", "select.loadSelection"))];

/// The Patch tool's rows (#12122). Use Pattern stays greyed: the Patch tool has no pattern mode yet.
pub const PATCH_USE_PATTERN: &str = "canvasMenu.patch.usePattern";
pub const PATCH_SOURCE: &str = "canvasMenu.patch.source";
pub const PATCH_DESTINATION: &str = "canvasMenu.patch.destination";

/// Right-click with the Patch tool inside the active selection, in the reference application's
/// order (#12122). Outside it the Patch tool opens the Lasso's selection menu.
pub const PATCH_INSIDE_SELECTION_MENU: &[Row] = &[
    Some(("Use Pattern to Patch Selection", PATCH_USE_PATTERN)),
    None,
    Some(("Use Patch as Source", PATCH_SOURCE)),
    Some(("Use Patch as Destination", PATCH_DESTINATION)),
    None,
    Some(("Color Range…", "select.colorRange")),
    Some(("Load Selection…", "select.loadSelection")),
];

/// The options bar's Patch mode a row sets: `source` or `destination`.
fn patch_mode(command: &str) -> Option<&'static str> {
    match command {
        PATCH_SOURCE => Some("source"),
        PATCH_DESTINATION => Some("destination"),
        _ => None,
    }
}

/// The selection menu as measured in the reference application with the Red Eye tool (#12577),
/// the Object Selection tool (#12866), the Quick Selection tool (#12935), the Horizontal Type
/// tool away from text (#12042), the Count tool (#33357) and the marquee and lasso tools
/// (#19566), which add mode restrictions in Indexed and Bitmap (#19572): no Distort or
/// Perspective, and Delete and Fill Selection after the fills. AI Fill… is greyed until its command exists (#41).
pub const MEASURED_SELECTION_MENU: &[Row] = selection_menu![
    None,
    Some(("Fill…", "edit.fill")),
    Some(("Stroke…", "edit.stroke")),
    Some(("Content-Aware Fill…", "edit.contentAwareFill")),
    Some(("AI Fill…", "edit.generativeFill")),
    Some(("Delete and Fill Selection", "edit.deleteAndFillSelection")),
];

/// The Eyedropper's copy rows (#11747).
pub const EYEDROPPER_COPY_HTML: &str = "canvasMenu.eyedropper.copyHtml";
pub const EYEDROPPER_COPY_HEX: &str = "canvasMenu.eyedropper.copyHex";

/// The Eyedropper's canvas menu, in the reference application's order (#11747): the Sample Sizes
/// (the current one checked), then the two Copy Color rows for the colour under the pointer.
pub const EYEDROPPER_MENU: &[Row] = &[
    Some(("Point Sample", "canvasMenu.eyedropper.size.1")),
    Some(("3 by 3 Average", "canvasMenu.eyedropper.size.3")),
    Some(("5 by 5 Average", "canvasMenu.eyedropper.size.5")),
    Some(("11 by 11 Average", "canvasMenu.eyedropper.size.11")),
    Some(("31 by 31 Average", "canvasMenu.eyedropper.size.31")),
    Some(("51 by 51 Average", "canvasMenu.eyedropper.size.51")),
    Some(("101 by 101 Average", "canvasMenu.eyedropper.size.101")),
    None,
    Some(("Copy Color as HTML", EYEDROPPER_COPY_HTML)),
    Some(("Copy Color's Hex Code", EYEDROPPER_COPY_HEX)),
];

/// The Slice and Slice Select tools' menu over a user or an auto slice, in the measured order (#26582, #26583).
/// [`crate::slice_ui::row_enabled`] greys the rows as measured on each.
pub const SLICE_MENU: &[Row] = &[
    Some(("Delete Slice", "slice.delete")),
    Some(("Edit Slice Options…", "slice.set")),
    None,
    Some(("Promote to User Slice", "slice.promote")),
    Some(("Combine Slices", "slice.combine")),
    Some(("Divide Slice…", "slice.divide")),
    None,
    Some(("Bring to Front", SLICE_BRING_TO_FRONT)),
    Some(("Bring Forward", SLICE_BRING_FORWARD)),
    Some(("Send Backward", SLICE_SEND_BACKWARD)),
    Some(("Send to Back", SLICE_SEND_TO_BACK)),
];

/// The slice menu's stacking rows. They run `slice.arrange` with the row's direction ([`slice_direction`]).
pub const SLICE_BRING_TO_FRONT: &str = "canvasMenu.slice.bringToFront";
pub const SLICE_BRING_FORWARD: &str = "canvasMenu.slice.bringForward";
pub const SLICE_SEND_BACKWARD: &str = "canvasMenu.slice.sendBackward";
pub const SLICE_SEND_TO_BACK: &str = "canvasMenu.slice.sendToBack";

/// The `slice.arrange` direction of a stacking row, `None` for any other row.
pub(crate) fn slice_direction(command: &str) -> Option<&'static str> {
    match command {
        SLICE_BRING_TO_FRONT => Some("front"),
        SLICE_BRING_FORWARD => Some("forward"),
        SLICE_SEND_BACKWARD => Some("backward"),
        SLICE_SEND_TO_BACK => Some("back"),
        _ => None,
    }
}

/// Is the slice menu's display number still read from the document as it is? `true` for a menu
/// without a slice, where there is nothing to go stale.
fn slice_current(app: &PhotocraftApp, menu: &CanvasToolMenu) -> bool {
    menu.in_slice.is_none() || (menu.in_slice_at.is_some() && app.session.active().map(|st| (st.doc.id.0, st.revision)) == menu.in_slice_at)
}

/// The Slice or Slice Select tool's own menu (not the pasteboard or layer menu it can also open).
fn slice_tool_menu(menu: &CanvasToolMenu) -> bool {
    matches!(menu.tool, Tool::Slice | Tool::SliceSelect) && menu.kind == MenuKind::Tool
}

/// The Sample Size an Eyedropper menu row sets, in pixels.
fn eyedropper_size(command: &str) -> Option<u32> {
    command.strip_prefix("canvasMenu.eyedropper.size.")?.parse().ok()
}

/// Is `menu` the Eyedropper's own menu (not the pasteboard, guide or crop menu it can also open)?
fn is_eyedropper(menu: &CanvasToolMenu) -> bool {
    menu.tool == Tool::Eyedropper && menu.kind == MenuKind::Tool
}

/// Photoshop's Pen context menu order. Rows whose operation is not applicable to the current
/// path or layer stay visible and disabled.
pub const PEN_MENU: &[Row] = &[
    Some(("Create Vector Mask", "layer.vectorMask.fromPath")),
    Some(("Delete Path", "path.delete")),
    None,
    Some(("Define Custom Shape…", "edit.defineCustomShape")),
    None,
    Some(("Make Selection…", "path.toSelection")),
    Some(("New Guides From Shape", "view.newGuidesFromShape")),
    Some(("Fill Path…", "path.fill")),
    Some(("Stroke Path…", "path.stroke")),
    None,
    Some(("Clipping Path…", "path.clippingPath.set")),
    None,
    Some(("Free Transform Path", "path.transform")),
    None,
    Some(("Unite Shapes", "layer.combineShapes.unite")),
    Some(("Subtract Front Shape", "layer.combineShapes.subtractFrontShape")),
    Some(("Unite Shapes at Overlap", "layer.combineShapes.intersectShapeAreas")),
    Some(("Subtract Shapes at Overlap", "layer.combineShapes.excludeOverlappingShapes")),
    None,
    Some(("Copy Fill", "path.style.copyFill")),
    Some(("Copy Complete Stroke", "path.style.copyStroke")),
    None,
    Some(("Paste Fill", "path.style.pasteFill")),
    Some(("Paste Complete Stroke", "path.style.pasteStroke")),
    None,
    Some(("Isolate Layers", "select.isolateLayers")),
    None,
    Some(("Make Symmetry Path", "paint.symmetryFromPath")),
    Some(("Disable Symmetry Path", "paint.symmetryDisable")),
];

/// Several layers are selected in the front document (#12358).
fn several_layers_selected(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.selected_layers().len() > 1)
}

/// Several layers are selected in the front document, every one a pixel layer: the case #12358
/// measured on the Count tool's layer menu.
fn several_pixel_layers_selected(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| {
        let selected = st.selected_layers();
        selected.len() > 1 && selected.iter().all(|id| st.doc.layer(*id).is_some_and(|l| matches!(l.content, LayerContent::Raster(_))))
    })
}

/// Is a path with at least two points being drawn with the Pen?
pub(crate) fn pen_pending(app: &PhotocraftApp) -> bool {
    app.ui.pen.as_ref().is_some_and(|p| p.draft.knots.len() >= 2)
}

/// The shape tools' canvas menu in Shape mode (#13249), measured with the Line tool: the Pen's
/// path rows without Create Vector Mask, Delete Path, Clipping Path… or the Symmetry rows, plus
/// Blending Options… and the Rasterize rows. `$transform` is the transform row: Free Transform with
/// no path, which runs the menu bar's, Free Transform Path on a path or shape layer.
macro_rules! shape_menu {
    ($transform:expr) => {
        &[
            Some(("Define Custom Shape…", "edit.defineCustomShape")),
            None,
            Some(("Blending Options…", "layer.layerStyle.blendingOptions")),
            None,
            Some(("Make Selection…", "path.toSelection")),
            Some(("New Guides From Shape", "view.newGuidesFromShape")),
            Some(("Fill Path…", "path.fill")),
            Some(("Stroke Path…", "path.stroke")),
            None,
            Some(("Rasterize Layer", "layer.rasterize.layer")),
            Some(("Rasterize Layer Style", "layer.rasterize.layerStyle")),
            Some(("Rasterize Vector Mask", "layer.rasterize.vectorMask")),
            None,
            $transform,
            None,
            Some(("Unite Shapes", "layer.combineShapes.unite")),
            Some(("Subtract Front Shape", "layer.combineShapes.subtractFrontShape")),
            Some(("Unite Shapes at Overlap", "layer.combineShapes.intersectShapeAreas")),
            Some(("Subtract Shapes at Overlap", "layer.combineShapes.excludeOverlappingShapes")),
            None,
            Some(("Copy Fill", "path.style.copyFill")),
            Some(("Copy Complete Stroke", "path.style.copyStroke")),
            None,
            Some(("Paste Fill", "path.style.pasteFill")),
            Some(("Paste Complete Stroke", "path.style.pasteStroke")),
            None,
            Some(("Isolate Layers", "select.isolateLayers")),
        ]
    };
}

/// [`shape_menu!`] with a path or a shape layer: Free Transform Path, as the Pen's.
pub const SHAPE_MENU: &[Row] = shape_menu!(Some(("Free Transform Path", "path.transform")));

/// [`shape_menu!`] with no path: Free Transform, the menu bar's, on the active layer.
pub const SHAPE_MENU_NO_PATH: &[Row] = shape_menu!(Some(("Free Transform", "edit.freeTransform")));

/// The shape menu's rows that act on the layer, not the path: enabled and run as the menu bar's.
fn shape_layer_row(command: &str) -> bool {
    matches!(
        command,
        "layer.layerStyle.blendingOptions"
            | "layer.rasterize.layer"
            | "layer.rasterize.layerStyle"
            | "layer.rasterize.vectorMask"
            | "edit.freeTransform"
            | "view.newGuidesFromShape"
    )
}

/// Is the active document's active layer a pixel layer?
fn active_is_pixel_layer(app: &PhotocraftApp) -> bool {
    app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).is_some_and(|l| matches!(l.content, LayerContent::Raster(_)))
}

/// Shape tools whose right-click opens [`SHAPE_MENU`]: the Line (#13249), the Ellipse (#13232),
/// the Rectangle (#13341), the Triangle (#13367), the Polygon (#13323) and the Star (#16874). The
/// other shape tools join here once measured.
pub fn shape_tool_menu(tool: Tool) -> bool {
    matches!(tool, Tool::Line | Tool::EllipseShape | Tool::Rectangle | Tool::Triangle | Tool::Polygon | Tool::Star)
}

/// Shape tools whose menu was measured in Path mode too, over a Work Path with a pixel layer
/// active: the Rectangle (#13341), the Triangle (#13367), the Polygon (#13323), the Ellipse and the
/// Line (#33967).
fn shape_menu_in_path_mode(tool: Tool) -> bool {
    matches!(tool, Tool::Rectangle | Tool::Triangle | Tool::Polygon) || path_mode_without_path(tool)
}

/// Shape tools whose Path mode menu was measured before any path is drawn too (#33967). Their Path
/// mode menus grey Copy Fill and Paste Fill.
fn path_mode_without_path(tool: Tool) -> bool {
    matches!(tool, Tool::EllipseShape | Tool::Line)
}

/// The subpaths Fill Subpath… and Stroke Subpath… act on in the Ellipse's and Line's Path mode menu:
/// the shape a shape tool just added to a Work Path that already held another (#33967). `None` with
/// one shape, or while the path is not the one that shape left, after Undo of the shape too: the rows
/// then act on the whole path.
fn drawn_subpaths(app: &PhotocraftApp, menu: &CanvasToolMenu) -> Option<Vec<usize>> {
    if !path_mode_without_path(menu.tool)
        || app.ui.tool_options.shape_mode != craft::draw::ui::VectorMode::Path
        || menu.path_name.as_deref() != Some("work")
        || pen_pending(app)
    {
        return None;
    }
    let st = app.session.active_tracked()?;
    let path = st.doc.work_path.as_ref()?;
    let (drawn, first) = app.ui.drawn_work_paths.get(&st.source())?;
    (*first > 0 && drawn == path).then(|| (*first..path.subpaths.len()).collect())
}

/// The Polygon's Path mode menu (#13323), measured over a Work Path of two polygons: the fill and
/// stroke rows read Fill Subpath… / Stroke Subpath… and, with Define Custom Shape…, are greyed.
/// These commands take no subpath yet, so greyed they can't act on the whole path instead.
fn polygon_path_menu(app: &PhotocraftApp, menu: &CanvasToolMenu) -> bool {
    menu.tool == Tool::Polygon && menu.has_path && app.ui.tool_options.shape_mode == craft::draw::ui::VectorMode::Path
}

/// Is `layer` one of the other layer kinds the Ellipse's Shape mode menu was measured over (#34022): a
/// group, a smart object or a type layer? Artboards and frames weren't measured.
fn ellipse_menu_layer(layer: &photocraft_doc::Layer) -> bool {
    let measured = match &layer.content {
        LayerContent::Group(group) => group.artboard.is_none(),
        LayerContent::Smart(_) | LayerContent::Text(_) => true,
        _ => false,
    };
    measured && layer.frame.is_none()
}

/// Does a right-click with shape tool `tool` at document point `doc` open its menu? Only where
/// measured: in Shape mode over a pixel or shape layer, for the Ellipse over an [`ellipse_menu_layer`]
/// too, and for [`shape_menu_in_path_mode`]'s tools in Path mode over a pixel layer with the Work Path
/// shown, for [`path_mode_without_path`]'s also with no path active, but not while a Pen path is being
/// drawn. Pixels mode, Path mode elsewhere and other layer kinds keep opening nothing; so does the
/// Rectangle's right-click on a shape where [`rectangle_keeps_right_click`] says so, and in Shape mode
/// the Ellipse's with a path active or being drawn, except on a shape layer, which #13232 left
/// unmeasured. `zoom` is the clicked canvas's, in points per document pixel.
fn shape_menu_measured(app: &PhotocraftApp, tool: Tool, doc: [f64; 2], zoom: f64) -> bool {
    use craft::draw::ui::VectorMode;
    let Some(st) = app.session.active() else { return false };
    let Some(layer) = st.active_layer.and_then(|id| st.doc.layer(id)) else { return false };
    let pixel = matches!(layer.content, LayerContent::Raster(_));
    let ellipse_path = tool == Tool::EllipseShape && (crate::vector_ui::active_path_name(app).is_some() || pen_pending(app));
    let opens = match app.ui.tool_options.shape_mode {
        VectorMode::Shape => (pixel && !ellipse_path) || matches!(layer.content, LayerContent::Shape(_)),
        VectorMode::Path => {
            pixel
                && !(path_mode_without_path(tool) && pen_pending(app))
                && match crate::vector_ui::active_path_name(app).as_deref() {
                    Some(name) => name == "work" && shape_menu_in_path_mode(tool),
                    None => path_mode_without_path(tool),
                }
        }
        _ => false,
    };
    let ellipse_kind = tool == Tool::EllipseShape && app.ui.tool_options.shape_mode == VectorMode::Shape && !ellipse_path && ellipse_menu_layer(layer);
    (opens || ellipse_kind) && !(tool == Tool::Rectangle && rectangle_keeps_right_click(app, doc, zoom))
}

/// Does the Rectangle's right-click at document point `doc` open nothing? Off every shape and corner
/// radius widget it does not. With a rectangle shape layer active, neither does a right-click on one
/// of its widgets or on another shape (#27746). Inside or on the active rectangle away from its
/// widgets, on another selected layer's widgets off every shape, and on a shape with any other layer
/// active, weren't measured, so those open nothing. The
/// widgets sit inside the sharp outline of a selected live shape (`shape_controls::live_corners`;
/// a polygon has one widget, so its corners alone give no outline). `zoom` is the clicked canvas's, in
/// points per document pixel: another view of the document shows its shapes and widgets at its own.
fn rectangle_keeps_right_click(app: &PhotocraftApp, doc: [f64; 2], zoom: f64) -> bool {
    if !doc.iter().all(|v| v.is_finite()) {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    let zoom = zoom.max(0.01);
    // The press tolerance in the clicked view: the same screen points as in the front view.
    let tol = crate::path_components::press_tolerance(app) * f64::from(app.point_zoom().max(0.01)) / zoom;
    let picked = crate::vector_ui::pick_shape_at(&st.doc, doc, tol);
    if picked.is_none() && !crate::shape_controls::inside_widget_shape(app, doc) {
        return false;
    }
    let Some(layer) = st.active_layer.and_then(|id| st.doc.layer(id)) else { return true };
    let LayerContent::Shape(shape) = &layer.content else { return true };
    let Some(photocraft_doc::vector::LiveShape::Rect { rect: [x, y, w, h], .. }) = shape.live else { return true };
    if on_corner_widget(app, layer.id, doc, zoom) {
        return false;
    }
    let inside = (x.min(x + w)..=x.max(x + w)).contains(&doc[0]) && (y.min(y + h)..=y.max(y + h)).contains(&doc[1]);
    // A point on a widget only of another selected layer (picked nothing) stays unmeasured, as inside
    // the active rectangle does: only a pick of another shape opens the menu.
    inside || picked.is_none_or(|id| id == layer.id)
}

/// Is document point `doc` on one of the corner radius widgets the rectangle layer `layer` shows? A
/// widget sits at its arc's centre, at least `CornerWidgets::INSET` points inside the corner (the
/// framework places it in document units at the view's zoom, here `zoom`). It shows unless a side is under 30
/// screen points, and a press within the pointer's reach of it takes it. Both of those are measured
/// on the screen, where View › Pixel Aspect Ratio Correction widens a document unit's width. A hidden or
/// locked rectangle shows none and counts by where they would be.
fn on_corner_widget(app: &PhotocraftApp, layer: photocraft_doc::LayerId, doc: [f64; 2], zoom: f64) -> bool {
    let aspect = f64::from(app.ui.view.display_aspect());
    // The length on the screen, in points, of a document vector (rotation and flip keep lengths).
    let on_screen = |v: craft::behavior::kurbo::Vec2| (v.x * aspect).hypot(v.y) * zoom;
    let inset = f64::from(craft::draw::ui::corner::CornerWidgets::INSET) / zoom;
    let reach = app.tool_reach() * f64::from(app.point_zoom().max(0.01));
    let at = craft::behavior::kurbo::Point::new(doc[0], doc[1]);
    crate::shape_controls::live_corners(app).iter().filter(|t| t.key == layer.0).flat_map(|t| &t.corners).any(|c| {
        let (a, b) = (c.prev - c.vertex, c.next - c.vertex);
        if on_screen(a).min(on_screen(b)) < 30.0 {
            return false;
        }
        let side = a.hypot().min(b.hypot());
        let centre = c.vertex + (a / a.hypot() + b / b.hypot()) * c.radius.max(inset).min(side / 2.0);
        on_screen(centre - at) <= reach
    })
}

/// The Freeform Pen's menu in Shape mode, whose rows over a shape layer are the Pen's (#33952). In Path mode they
/// keep their own names and states.
fn freeform_shape_menu(app: &PhotocraftApp, menu: &CanvasToolMenu) -> bool {
    menu.tool == Tool::FreeformPen && app.ui.tool_options.vector_mode == craft::draw::ui::VectorMode::Shape
}

/// Is the Pen's, Path Selection's or Shape-mode Freeform Pen's menu on the own path of the one selected layer, a
/// shape layer of one component (#27724)? That path is the shape's vector mask. Other tools, several selected layers
/// and paths of several components weren't measured.
fn own_shape_path(app: &PhotocraftApp, menu: &CanvasToolMenu) -> bool {
    (matches!(menu.tool, Tool::Pen | Tool::PathSelection) || freeform_shape_menu(app, menu))
        && !pen_pending(app)
        && menu.path_name.as_deref() == Some("layer")
        && !menu.path_saved
        && !several_layers_selected(app)
        && app
            .session
            .active()
            .and_then(|st| st.doc.layer(st.active_layer?))
            .is_some_and(|l| matches!(&l.content, LayerContent::Shape(sh) if sh.path.components().len() == 1))
}

/// The label a row shows, untranslated. The Pen's transform row names what it acts on, as in
/// Photoshop (#12913): the points of the path being drawn, or nothing when the document has no
/// path at all. A path that exists but isn't active, and the Path Selection and Direct Selection
/// menus, keep the table's label. The Add Anchor Point menu names the selected anchors (#12710), the
/// Delete Anchor Point menu in its transform row only (#33464).
/// The layer rows that act on every selected layer (Duplicate, Delete, Rasterize) read in the
/// plural with several layers selected, as in the Layers panel menu (#12358).
pub(crate) fn row_label(app: &PhotocraftApp, menu: &CanvasToolMenu, label: &'static str, command: &str) -> &'static str {
    // Only these rows count the selected layers (the menu asks for every row each frame).
    if crate::layer_menu_ui::layer_count_label(command, false).is_some() {
        let multi = several_layers_selected(app);
        if let Some(label) = crate::layer_menu_ui::layer_count_label(command, multi) {
            return label;
        }
    }
    // The marquees' menu with a selection over one shape layer (#27743). The other selection tools keep their labels.
    if menu.has_selection
        && matches!(menu.tool, Tool::RectMarquee | Tool::EllipseMarquee | Tool::SingleRowMarquee | Tool::SingleColumnMarquee)
        && matches!(command, "layer.new.layerViaCopy" | "layer.new.layerViaCut")
        && !several_layers_selected(app)
        && app.session.active().is_some_and(|st| st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_))))
    {
        return if command == "layer.new.layerViaCopy" { "Shape Layer Via Copy" } else { "Shape Layer Via Cut" };
    }
    if menu.tool == Tool::AddAnchorPoint {
        return add_anchor_row_label(app, menu, label, command);
    }
    if command == "path.transform" && menu.tool == Tool::DeleteAnchorPoint && crate::vector_ui::free_transform_points(app) {
        return "Free Transform Points";
    }
    if matches!(command, "path.fill" | "path.stroke" | "path.transform") && direct_menu_subpath(menu).is_some() {
        return match command {
            "path.fill" => "Fill Subpath…",
            "path.stroke" => "Stroke Subpath…",
            _ => "Free Transform Points",
        };
    }
    if command == PASTEBOARD_TASK_BAR && !app.ui.panels.context_task_bar {
        return "Show Contextual Task Bar";
    }
    if polygon_path_menu(app, menu) || (matches!(command, "path.fill" | "path.stroke") && drawn_subpaths(app, menu).is_some()) {
        match command {
            "path.fill" => return "Fill Subpath…",
            "path.stroke" => return "Stroke Subpath…",
            _ => {}
        }
    }
    if command == "path.delete" && own_shape_path(app, menu) {
        return "Delete Vector Mask";
    }
    if menu.tool == Tool::PathSelection {
        return path_selection_row_label(app, menu, label, command);
    }
    if command != "path.transform" || !matches!(menu.tool, Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen) {
        return label;
    }
    if pen_pending(app) {
        return "Free Transform Points";
    }
    // #27723: a saved path or shape layer that isn't selected names nothing for the Pen to transform.
    if menu.tool == Tool::Pen && !menu.has_path && app.session.active().is_some_and(|st| st.doc.work_path.is_none()) {
        return "Free Transform";
    }
    let any_path = app.session.active().is_some_and(|st| {
        st.doc.work_path.is_some()
            || !st.doc.paths.is_empty()
            || st.doc.walk().iter().any(|(_, _, l)| l.vector_mask.is_some() || matches!(l.content, LayerContent::Shape(_)))
    });
    if any_path { label } else { "Free Transform" }
}

/// The Path Selection menu's transform, Fill and Stroke rows, as measured (#13289): with no path targeted the
/// transform row reads **Free Transform** (greyed), whatever saved paths or shape layers the document has; with
/// components of the targeted path selected the Fill and Stroke rows read **Fill Subpath…** / **Stroke Subpath…**,
/// and act on those components only. Several selected components read **Fill Subpaths…** / **Stroke Subpaths…**, the
/// Add Anchor Point menu's wording (#12710; not measured for Path Selection).
fn path_selection_row_label(app: &PhotocraftApp, menu: &CanvasToolMenu, label: &'static str, command: &str) -> &'static str {
    match command {
        "path.transform" if !menu.has_path => "Free Transform",
        "path.fill" | "path.stroke" if !own_shape_path(app, menu) => {
            let Some(components) = selected_components(app, menu) else { return label };
            match (command, components.len() > 1) {
                ("path.fill", false) => "Fill Subpath…",
                ("path.fill", true) => "Fill Subpaths…",
                (_, false) => "Stroke Subpath…",
                (_, true) => "Stroke Subpaths…",
            }
        }
        _ => label,
    }
}

/// The subpaths of the path `name` that Path Selection has selected, for the Paths panel's Stroke Path; `None` means the
/// whole path.
pub(crate) fn subpaths_selected_on(app: &PhotocraftApp, name: &str, saved: bool) -> Option<Vec<usize>> {
    if app.ui.tool != Tool::PathSelection || pen_pending(app) {
        return None;
    }
    components_selected_on(app, name, saved).map(|components| components.into_iter().flatten().collect())
}

/// The components Path Selection has selected on the path the menu was opened for, as the subpath ranges of each;
/// `None` for another tool, with nothing selected, or with the selection on another path (the menu's rows then act on
/// the whole path, or on the shape drawn last: [`drawn_subpaths`]).
fn selected_components(app: &PhotocraftApp, menu: &CanvasToolMenu) -> Option<Vec<std::ops::Range<usize>>> {
    if menu.tool != Tool::PathSelection || pen_pending(app) {
        return None;
    }
    components_selected_on(app, menu.path_name.as_deref()?, menu.path_saved)
}

/// The components selected on the path the engine calls `name` (`saved`: a saved path called "layer").
fn components_selected_on(app: &PhotocraftApp, name: &str, saved: bool) -> Option<Vec<std::ops::Range<usize>>> {
    let (target, path, heads) = crate::path_components::selected(app)?;
    let components: Vec<_> = path.components().into_iter().filter(|c| heads.contains(&c.start)).collect();
    (engine_name_is(app, target, name, saved) && !components.is_empty()).then_some(components)
}

/// Is `target` the path the engine calls `name` (`saved`: a saved path called "layer")?
fn engine_name_is(app: &PhotocraftApp, target: PathRef, name: &str, saved: bool) -> bool {
    let Some(st) = app.session.active() else { return false };
    match target {
        PathRef::Work => name == "work",
        PathRef::Saved(i) => st.doc.paths.get(i).is_some_and(|p| p.name == name && (name != "layer" || saved)),
        // Without a Work Path, "work" is the layer's path too, as in the engine.
        PathRef::Layer(id) => (name == "layer" && !saved || name == "work" && st.doc.work_path.is_none()) && st.active_layer.is_some_and(|a| a.0 == id),
        _ => false,
    }
}

/// The subpaths with anchors selected in the Add Anchor Point tool, on the path the menu was opened for (#33081);
/// `None` for another tool, with no current anchor selection, with the anchors on another path, or while a Pen path is
/// being drawn (the menu's rows then act on the whole path).
fn anchor_subpaths(app: &PhotocraftApp, menu: &CanvasToolMenu) -> Option<Vec<usize>> {
    let ds = &app.ui.direct_selection;
    if menu.tool != Tool::AddAnchorPoint || ds.anchors.is_empty() || pen_pending(app) || !crate::direct_select::still_valid(app, ds) {
        return None;
    }
    if !engine_name_is(app, ds.target?, menu.path_name.as_deref()?, menu.path_saved) {
        return None;
    }
    let subpaths: std::collections::BTreeSet<usize> = ds.anchors.iter().map(|&[subpath, _]| subpath).collect();
    Some(subpaths.into_iter().collect())
}

/// The subpath indices Fill Subpath…, Stroke Subpath… and Make Selection… act on: every subpath of the selected
/// components, or with Add Anchor Point those with selected anchors (Fill and Stroke only). With Direct Selection, the
/// selected anchors' subpath; Make Selection… takes the shape (component) that holds it, so a joined inner subpath that
/// cuts a hole stays with its outer one. With the Ellipse or the Line in Path mode, fill and stroke take the shape
/// drawn last ([`drawn_subpaths`]).
fn selected_subpaths(app: &PhotocraftApp, menu: &CanvasToolMenu, command: &str) -> Option<Vec<usize>> {
    if let Some(subpath) = direct_menu_subpath(menu) {
        if command != "path.toSelection" {
            return Some(vec![subpath]);
        }
        let shape = direct_menu_selection(app, menu)
            .and_then(|(target, _)| crate::direct_select::path_of(app, &target))
            .and_then(|path| path.components().into_iter().find(|c| c.contains(&subpath)));
        return Some(shape.map_or_else(|| vec![subpath], |c| c.collect()));
    }
    if menu.tool == Tool::AddAnchorPoint && command != "path.toSelection" {
        return anchor_subpaths(app, menu);
    }
    if command != "path.toSelection"
        && let Some(drawn) = drawn_subpaths(app, menu)
    {
        return Some(drawn);
    }
    selected_components(app, menu).map(|components| components.into_iter().flatten().collect())
}

/// Whether `subpaths` is every subpath of the path they were selected on.
fn is_whole_path(app: &PhotocraftApp, menu: &CanvasToolMenu, subpaths: &[usize]) -> bool {
    let target = match &menu.direct_points {
        Some(_) => direct_menu_selection(app, menu).map(|(target, _)| target),
        None => crate::path_components::selected(app).map(|(target, ..)| target),
    };
    target.and_then(|target| crate::direct_select::path_of(app, &target)).is_some_and(|path| path.subpaths.len() == subpaths.len())
}

/// #13210 was measured on a targeted saved path over an unlocked, shown RGB8 pixel layer,
/// with no anchors selected or anchors of just one subpath selected. Other targets and selections
/// retain their existing whole-path menu. Borrow the path rather than cloning it for each row.
fn direct_menu_selection(app: &PhotocraftApp, menu: &CanvasToolMenu) -> Option<(PathRef, Option<usize>)> {
    if menu.tool != Tool::DirectSelection || app.ui.tool != Tool::DirectSelection || pen_pending(app) {
        return None;
    }
    let st = app.session.active()?;
    if st.doc.mode != ColorMode::Rgb || st.doc.depth != photocraft_doc::SampleType::U8 {
        return None;
    }
    let layer = st.active_layer?;
    let at = st.doc.path_of(layer)?;
    if !st.doc.shown_at(&at) || st.doc.locks_at(&at) != photocraft_doc::Locks::default() || !matches!(st.doc.layer(layer)?.content, LayerContent::Raster(_)) {
        return None;
    }
    let name = app.ui.selected_path.as_deref()?;
    if menu.path_name.as_deref() != Some(name) {
        return None;
    }
    let (index, saved) = st.doc.paths.iter().enumerate().find(|(_, path)| path.name == name)?;
    let target = PathRef::Saved(index);
    let ds = &app.ui.direct_selection;
    // A clicked segment clears the anchors, so a segment-only selection counts as no anchors selected.
    if ds.editing.is_some() || (ds.segment.is_some() && !ds.anchors.is_empty()) {
        return None;
    }
    let Some(&[subpath, _]) = ds.anchors.first() else { return Some((target, None)) };
    if ds.target != Some(target) || !crate::direct_select::still_valid(app, ds) || ds.shown.as_ref().is_some_and(|shown| !shown.contains(&subpath)) {
        return None;
    }
    if ds.anchors.len() > saved.path.subpaths.get(subpath)?.knots.len() {
        return None;
    }
    for &[sub, knot] in &ds.anchors {
        if sub != subpath {
            return None;
        }
        saved.path.subpaths.get(sub)?.knots.get(knot)?;
    }
    Some((target, Some(subpath)))
}

/// The selected-subpath wording/actions apply only to a shown anchor of that subpath, not
/// a segment or a hidden anchor elsewhere on the path. A secondary click never selects a point.
fn direct_menu_subpath(menu: &CanvasToolMenu) -> Option<usize> {
    // Keep the captured wording even when the owner expires; availability then disables the
    // rows and the next canvas pass closes the popup. Never relabel them as whole-path actions.
    menu.direct_points.as_ref().map(|owner| owner.subpath)
}

fn direct_selected_subpath(app: &PhotocraftApp, menu: &CanvasToolMenu) -> Option<usize> {
    let (command, params, _) = menu.point.as_ref()?;
    if command != POINT_DELETE {
        return None;
    }
    let (_, subpath) = direct_menu_selection(app, menu)?;
    let subpath = subpath?;
    let expected = u64::try_from(subpath).ok()?;
    (params.get("subpath").and_then(Value::as_u64) == Some(expected)).then_some(subpath)
}

fn direct_point_at(app: &PhotocraftApp, menu: &CanvasToolMenu, doc: [f64; 2], target: PathRef, hit: BezierHit) -> Option<(String, Value, (u64, u64))> {
    let (expected, selected) = direct_menu_selection(app, menu)?;
    if target != expected {
        return None;
    }
    let mut point = point_at(app, target, hit)?;
    if let BezierHit::Anchor { knot, .. } = hit
        && selected != Some(knot.subpath)
    {
        // A right-click on a hidden anchor counts as one on the segment beside it (#25563): Add,
        // at the clicked point, half a screen point off the anchor when the click is right on it.
        let path = crate::direct_select::path_of(app, &target)?;
        let gap = 0.5 / f64::from(app.point_zoom().max(0.01));
        let at = photocraft_geom::Point::new(doc[0], doc[1]);
        let ([subpath, from], t) = photocraft_vector::edit::split_beside_anchor(&path, [knot.subpath, knot.knot], at, gap)?;
        point.0 = POINT_ADD.into();
        let params = point.1.as_object_mut()?;
        params.extend([("subpath".into(), json!(subpath)), ("knot".into(), json!(from)), ("t".into(), json!(t))]);
    }
    Some(point)
}

/// The Add Anchor Point menu's Fill, Stroke and transform rows, labelled as measured (#12710): with
/// anchors of the targeted path selected they read **Fill Subpath…** / **Stroke Subpath…** for one
/// subpath, **Fill Subpaths…** / **Stroke Subpaths…** for several, and **Free Transform Points**.
/// With no path targeted the transform row reads **Free Transform**. The transform row opens the box
/// over the selected anchors (#33087). Fill and Stroke act on the subpaths they name (#33081).
fn add_anchor_row_label(app: &PhotocraftApp, menu: &CanvasToolMenu, label: &'static str, command: &str) -> &'static str {
    if !menu.has_path {
        return if command == "path.transform" { "Free Transform" } else { label };
    }
    match command {
        "path.fill" | "path.stroke" => {
            let Some(subpaths) = anchor_subpaths(app, menu) else { return label };
            match (command, subpaths.len() > 1) {
                ("path.fill", false) => "Fill Subpath…",
                ("path.fill", true) => "Fill Subpaths…",
                (_, false) => "Stroke Subpath…",
                (_, true) => "Stroke Subpaths…",
            }
        }
        "path.transform" if crate::vector_ui::free_transform_points(app) => "Free Transform Points",
        _ => label,
    }
}

/// The Color Sampler menu's Delete row: removes the sampler the menu opened on.
pub const SAMPLER_DELETE: &str = "view.colorSamplers.delete";

/// The Color Sampler's canvas menu (#11733), in the reference application's order: Delete, then
/// the readout modes for the sampler under the pointer. The readout rows are this menu's own ids
/// for `view.colorSamplers.setReadout` ([`sampler_mode`]).
pub const SAMPLER_MENU: &[Row] = &[
    Some(("Delete", SAMPLER_DELETE)),
    None,
    Some(("Actual Color", "colorSampler.readout.actual")),
    Some(("Proof Color", "colorSampler.readout.proof")),
    None,
    Some(("Grayscale", "colorSampler.readout.gray")),
    Some(("RGB Color", "colorSampler.readout.rgb")),
    Some(("Web Color", "colorSampler.readout.web")),
    Some(("HSB Color", "colorSampler.readout.hsb")),
    Some(("HSL Color", "colorSampler.readout.hsl")),
    Some(("CMYK Color", "colorSampler.readout.cmyk")),
    Some(("Lab Color", "colorSampler.readout.lab")),
    None,
    Some(("Grayscale 16 bit", "colorSampler.readout.gray16")),
    Some(("RGB 16 bit", "colorSampler.readout.rgb16")),
    Some(("CMYK 16 bit", "colorSampler.readout.cmyk16")),
    Some(("Lab 16 bit", "colorSampler.readout.lab16")),
    None,
    Some(("Total Ink", "colorSampler.readout.totalInk")),
];

/// The mode a readout row of [`SAMPLER_MENU`] picks. The "16 bit" rows pick the mode alone, as measured: the range
/// stays what it is.
fn sampler_mode(command: &str) -> Option<&str> {
    let mode = command.strip_prefix("colorSampler.readout.")?;
    Some(mode.strip_suffix("16").unwrap_or(mode))
}

/// Is the document `menu` was opened on still the active one (#12359)? A menu built without a
/// document checks nothing.
pub(crate) fn opened_here(app: &PhotocraftApp, menu: &CanvasToolMenu) -> bool {
    menu.doc.is_none_or(|doc| app.session.active().is_some_and(|st| st.doc.id == doc))
}

/// Is the target `menu` was opened on still there (#13057): its layer still the active layer, its
/// crop frame not replaced by another? A menu without a target checks nothing.
pub(crate) fn target_current(app: &PhotocraftApp, menu: &CanvasToolMenu) -> bool {
    if menu.direct_points.as_ref().is_some_and(|owner| !owner.current(app, menu)) {
        return false;
    }
    match menu.target {
        None => true,
        Some(MenuTarget::Layer(id)) => app.session.active().is_some_and(|st| {
            let id = photocraft_doc::LayerId(id);
            // The type layer menu also opens on the active shape layer (#27745).
            let shape_too = matches!(menu.kind, MenuKind::TypeLayer { .. });
            st.active_layer == Some(id)
                && st.doc.layer(id).is_some_and(|l| matches!(l.content, LayerContent::Text(_)) || (shape_too && matches!(l.content, LayerContent::Shape(_))))
        }),
        Some(target @ MenuTarget::CropFrame(_)) => crop_target(app) == Some(target),
        Some(target @ MenuTarget::ActiveLayer(_)) => active_layer_target(app) == Some(target),
    }
}

/// The active layer, which the layer menu is bound to.
fn active_layer_target(app: &PhotocraftApp) -> Option<MenuTarget> {
    app.session.active().map(|st| MenuTarget::ActiveLayer(st.active_layer.map(|id| id.0)))
}

/// The crop frame the crop menu is bound to: the current frame's rect and angle.
fn crop_target(app: &PhotocraftApp) -> Option<MenuTarget> {
    crate::crop_ui::frame(app).map(|f| MenuTarget::CropFrame([f.rect.x0, f.rect.y0, f.rect.x1, f.rect.y1, f.angle]))
}

/// Does the Color Sampler menu's index still name the sampler it opened on (same position and id), in the same
/// document? `true` off a sampler, where there is nothing to go stale.
fn sampler_current(app: &PhotocraftApp, menu: &CanvasToolMenu) -> bool {
    let Some(i) = menu.sampler else { return true };
    now_sampler_at(app, i).is_some_and(|now| Some(now) == menu.sampler_at)
}

/// The active document's index, and sampler `i`'s position and id there.
fn now_sampler_at(app: &PhotocraftApp, i: usize) -> Option<(usize, [f64; 2], Option<u32>)> {
    let doc = app.session.active()?;
    Some((app.session.active_index()?, *doc.color_samplers.get(i)?, doc.sampler_id(i)))
}

/// Is `menu` the Color Sampler's own menu (not the pasteboard or guide menu opened with it)?
fn sampler_menu(menu: &CanvasToolMenu) -> bool {
    menu.tool == Tool::ColorSampler && menu.kind == MenuKind::Tool
}

/// Do `tool`'s menu rows depend on whether the right-click is inside the selection: Content-Aware
/// Move (#12194) and Patch (#12122)?
fn splits_at_selection(tool: Tool) -> bool {
    matches!(tool, Tool::ContentAwareMove | Tool::Patch)
}

/// Is `menu` the Content-Aware Move (#12194) or Patch (#12122) tool's menu opened inside the
/// active selection?
pub fn inside_selection(menu: &CanvasToolMenu) -> bool {
    splits_at_selection(menu.tool) && menu.kind == MenuKind::Tool && menu.has_selection && menu.inside_selection
}

/// Content-Aware Move's canvas context menu requires an open document and leaves Bitmap, Duotone
/// and Multichannel documents on their existing no-menu path (#12194).
fn cam_allowed(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|s| !matches!(s.doc.mode, ColorMode::Bitmap | ColorMode::Duotone | ColorMode::Multichannel))
}

/// Is document point `d` on the image and inside the active selection?
fn selected_at(app: &PhotocraftApp, d: [f64; 2]) -> bool {
    d.iter().all(|v| v.is_finite())
        && d[0] >= 0.0
        && d[1] >= 0.0
        && app.session.active().is_some_and(|s| {
            d[0] < f64::from(s.doc.size.width)
                && d[1] < f64::from(s.doc.size.height)
                && s.doc.selection.as_ref().is_some_and(|sel| sel.sample_channel(d[0].floor() as i32, d[1].floor() as i32, 0) >= 0.5)
        })
}

/// Does a Red Eye right-click at `doc` open a menu (#12577)? Only where the reference application
/// was measured: an RGB document whose one layer is a pixel layer, with no selection or the pointer
/// inside it. Elsewhere it keeps opening nothing.
fn red_eye_measured(app: &PhotocraftApp, doc: Option<[f64; 2]>) -> bool {
    app.session.active().is_some_and(|s| {
        s.doc.mode == ColorMode::Rgb
            && matches!(s.doc.layers.as_slice(), [l] if matches!(l.content, LayerContent::Raster(_)) && l.frame.is_none())
            && (s.doc.selection.is_none() || doc.is_some_and(|d| selected_at(app, d)))
    })
}

/// Tools whose plain canvas right-click opens a menu: the selection tools' actions, the
/// Content-Aware Move menu, the path menu, the Color Sampler's, the Red Eye tool's, the shape
/// tools' (in Shape mode only: [`open`] checks it), the Horizontal Type tool's layer or
/// selection menu away from text (#12042), the Vertical Type Mask tool's selection or layer
/// menu while it edits no mask (#12091), and the Slice and Slice Select tools' menu over a slice
/// ([`open`] opens it only on one).
pub fn applies(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::RectMarquee
            | Tool::EllipseMarquee
            | Tool::SingleRowMarquee
            | Tool::SingleColumnMarquee
            | Tool::Lasso
            | Tool::PolygonLasso
            | Tool::MagneticLasso
            | Tool::MagicWand
            | Tool::ObjectSelection
            // Its brush is set from the options bar's chip; the canvas right-click is the
            // selection menu, as in Photoshop (#7268).
            | Tool::QuickSelection
            | Tool::ColorSampler
            // The layer menu (#11772), the selection menu with an active selection (#33357).
            | Tool::Count
            // The layer or selection menu away from text (#12042); Vertical Type and the
            // Horizontal Type Mask tool are not measured and stay on their no-menu path.
            | Tool::Type
            // The measured selection menu with an active selection, the layer menu without one
            // (#12091). Only the Vertical Type Mask tool was measured; while its mask is edited
            // the type edit menu of #12084 comes first.
            | Tool::VerticalTypeMask
            // Sample Size and Copy Color (#11747).
            | Tool::Eyedropper
            | Tool::ContentAwareMove
            // The patch rows inside the selection, the selection menu outside it (#12122).
            | Tool::Patch
            // The layer or selection menu, where measured (#12577).
            | Tool::RedEye
            // Over a slice: the slice menu (#26582). Off every slice [`open`] opens nothing, so
            // the pasteboard and layer routes stay.
            | Tool::Slice
            | Tool::SliceSelect
    ) || path_menu(tool)
        || shape_tool_menu(tool)
}

/// A Magnetic Lasso border is being drawn on the document in front: a right-click opens no menu
/// over it, and the border stays live, as in Photoshop (#11689). A border left on another
/// document doesn't count, and neither does an ⌥-drag's freehand segment (not measured).
pub fn magnetic_drawing(app: &PhotocraftApp) -> bool {
    app.canvas_tools.selection.outline_open()
}

/// Tools whose canvas right-click opens the path menu ([`PEN_MENU`]): the Pen, and the Path
/// Selection and Direct Selection tools, whose Photoshop menu offers the same whole-path actions
/// for the selected path (#1056).
pub fn path_menu(tool: Tool) -> bool {
    matches!(tool, Tool::Pen | Tool::PathSelection | Tool::DirectSelection) || point_menu(tool)
}

/// The tools whose path menu also heads with the entry for the point under the right-click: the anchor tools
/// (#12771, #12744, #12710), and the Freeform and Curvature Pens, which open the Pen's path menu (#12837, #12753).
fn point_menu(tool: Tool) -> bool {
    matches!(tool, Tool::AddAnchorPoint | Tool::DeleteAnchorPoint | Tool::ConvertPoint | Tool::FreeformPen | Tool::CurvaturePen)
}

/// The path part under screen point `at` for a Freeform Pen right-click (#12837). That tool draws no path overlay, so
/// its right-click brings no part along: the part is looked up as the overlay's press would take it, so the menu gets
/// the same point entry as the anchor tools'.
fn freeform_pen_hit(app: &PhotocraftApp, tool: Tool, view: &CanvasView, at: Pos2) -> Option<(PathRef, BezierHit)> {
    if tool != Tool::FreeformPen {
        return None;
    }
    overlay_hit(app, craft::draw::ui::BezierTool::Direct, view, at)
}

/// The path part under screen point `at` of the canvas showing `view`, among the paths the overlay
/// edits with `bezier`, as its press would take it.
fn overlay_hit(app: &PhotocraftApp, bezier: craft::draw::ui::BezierTool, view: &CanvasView, at: Pos2) -> Option<(PathRef, BezierHit)> {
    use craft::draw::ui::{BezierOverlay, HandlesShown};
    let (paths, _) = crate::direct_select::edit_paths(app, bezier);
    let selection = crate::direct_select::selection(app, bezier);
    let reach = craft::ui::runtime::env::Env::root_hit_reach(app.ctx());
    let hit = BezierOverlay::hit_test(&paths, &selection, HandlesShown::Selected, view, at, reach)?;
    Some((PathRef::from_key(hit.path())?, hit))
}

/// The Pen's Auto Add/Delete overlay leaves the two ends of an open subpath to the path being
/// drawn, so it reports no hit on them: the end anchor under a right-click is looked up here, among
/// the paths that overlay edits and only while paths are shown.
fn pen_end_hit(app: &PhotocraftApp, tool: Tool, view: &CanvasView, at: Pos2) -> Option<(PathRef, BezierHit)> {
    if tool != Tool::Pen || !app.ui.tool_options.pen_auto_add_delete {
        return None;
    }
    if !crate::vector_ui::overlay::paths_shown(app, app.session.active().map(|st| st.doc.id)) {
        return None;
    }
    let (target, hit) = overlay_hit(app, craft::draw::ui::BezierTool::AutoAddDelete, view, at)?;
    let BezierHit::Anchor { knot, .. } = hit else { return None };
    let path = crate::direct_select::path_of(app, &target)?;
    let sub = path.subpaths.get(knot.subpath)?;
    (!sub.closed && (knot.knot == 0 || knot.knot + 1 == sub.knots.len())).then_some((target, hit))
}

/// The Add Anchor Point tool's right-click on anchor `knot` of `target` selects it, as measured
/// (#12710), and Direct Selection's Add Anchor Point row selects the anchor it added (#25563). An
/// anchor already among the selected ones keeps the selection. A right-click passes only an anchor
/// that got a point entry, so the Pen draft and paths the anchor tools ignore never get here.
fn select_right_clicked_anchor(app: &mut PhotocraftApp, target: PathRef, knot: [usize; 2]) {
    let owner = crate::direct_select::Owner::current(app);
    let ds = &app.ui.direct_selection;
    if ds.target != Some(target) || !crate::direct_select::still_valid(app, ds) {
        app.ui.direct_selection = crate::direct_select::DirectSelection { target: Some(target), ..Default::default() };
    }
    let ds = &mut app.ui.direct_selection;
    ds.owner = owner;
    ds.segment = None;
    ds.after_delete = false;
    if !ds.anchors.contains(&knot) {
        ds.anchors = vec![knot];
    }
}

/// After the menu's Delete Anchor Point no anchor is selected, only the segment that took the deleted anchor's place,
/// as measured with Convert Point (#33386). `removed`: the anchor was its subpath's last, so another subpath may have
/// its index now. The keyboard goes to the canvas: the closing menu would give it back to the deleted anchor's index,
/// and its arrival there selects the anchor that has the index now.
fn select_joined_segment(app: &mut PhotocraftApp, menu: &CanvasToolMenu, target: PathRef, [subpath, knot]: [usize; 2], removed: bool) {
    let segment = crate::direct_select::path_of(app, &target).filter(|_| !removed).and_then(|path| {
        let sub = path.subpaths.get(subpath)?;
        let before = match knot.checked_sub(1) {
            Some(before) => before,
            None if sub.closed => sub.knots.len().checked_sub(1)?,
            None => return None,
        };
        // The end of an open subpath leaves no segment in its place.
        (sub.knots.len() > 1 && (sub.closed || knot < sub.knots.len())).then_some([subpath, before])
    });
    let owner = crate::direct_select::Owner::current(app);
    app.ui.direct_selection = crate::direct_select::DirectSelection { target: Some(target), segment, owner, ..Default::default() };
    if menu.canvas != egui::Id::NULL {
        focus::request(app.ctx(), FocusTarget::Id(menu.canvas));
    }
}

/// Runs the open menu's top point entry. Direct Selection's Add selects the anchor it added, as
/// measured (#25563); its Delete, Convert Point's and Add Anchor Point's leave none selected ([`select_joined_segment`]).
fn run_point(app: &mut PhotocraftApp, menu: &CanvasToolMenu) -> Result<(), String> {
    let Some((command, params, _)) = &menu.point else { return Ok(()) };
    let adds_to = if command == POINT_ADD { direct_menu_selection(app, menu) } else { None };
    let result = app.run(command, params.clone())?;
    // The anchor just added shows, also on a shape layer that showed only its outline (#33484).
    if command == POINT_ADD
        && let Some(layer) = params.get("layer").and_then(Value::as_u64)
    {
        crate::direct_select::mark_shape_drawn(app, layer);
    }
    let index = |key: &str| result.get("anchor")?.get(key)?.as_u64().and_then(|i| usize::try_from(i).ok());
    if let (Some((target, _)), Some(subpath), Some(knot)) = (adds_to, index("subpath"), index("knot")) {
        select_right_clicked_anchor(app, target, [subpath, knot]);
    }
    let deleted = |key: &str| usize::try_from(params.get(key)?.as_u64()?).ok();
    // A click with the Delete Anchor Point tool selects the next anchor (#12769); after its menu the reference was not measured.
    if command == POINT_DELETE
        && matches!(menu.tool, Tool::DirectSelection | Tool::ConvertPoint | Tool::AddAnchorPoint)
        && let (Some(target), Some(subpath), Some(knot)) = (menu.point_target, deleted("subpath"), deleted("knot"))
    {
        let removed = result.get("subpathRemoved").and_then(Value::as_bool).unwrap_or(false);
        select_joined_segment(app, menu, target, [subpath, knot], removed);
    }
    Ok(())
}

/// The entry for the anchor or segment `hit` on path `target`, as the anchor tools hit it: Delete
/// Anchor Point on an anchor, Add Anchor Point on a segment, at the clicked point. `None` for a
/// handle, or the Pen draft, which the engine doesn't edit.
fn point_at(app: &PhotocraftApp, target: PathRef, hit: BezierHit) -> Option<(String, Value, (u64, u64))> {
    let (command, mut params) = match hit {
        BezierHit::Anchor { knot, .. } => (POINT_DELETE, json!({"subpath": knot.subpath, "knot": knot.knot})),
        BezierHit::Segment { segment, t, .. } => (POINT_ADD, json!({"subpath": segment.subpath, "knot": segment.knot, "t": t})),
        // A handle, or a hit the framework adds later: no point entry.
        _ => return None,
    };
    if target == PathRef::Pen || crate::direct_select::ignores(app, &target) {
        return None;
    }
    if let (Some(o), Some(t)) = (params.as_object_mut(), target.params(app).as_object()) {
        o.extend(t.clone());
    }
    let stamp = app.session.active().map(|st| (st.doc.id.0, st.revision))?;
    Some((command.to_string(), params, stamp))
}

/// The Pen's menu takes the `target`/`hit` the right-click reported as its point entry only in
/// these cases (#12915, #27734): the Pen in Path mode with no path being drawn, on a closed
/// subpath, or on an open subpath of a saved or work path with none of its anchors selected.
/// Its overlay reports the hit as the anchor tools' does (the Auto Add/Delete mode the Pen runs
/// by default), except on an open subpath's ends ([`pen_end_hit`]). Every other case keeps the
/// plain list.
/// The gate reads no modifiers: `capture` never receives the click's, and with ⌥ held the overlay
/// is Convert, which senses the closed path's anchors and straight segments as well, so the row
/// appears there too - observed and pinned, not measured.
fn pen_point_allowed(app: &PhotocraftApp, target: PathRef, hit: &BezierHit) -> bool {
    if app.ui.pen.is_some() || app.ui.tool_options.vector_mode != craft::draw::ui::VectorMode::Path {
        return false;
    }
    let subpath = match *hit {
        BezierHit::Anchor { knot, .. } => knot.subpath,
        BezierHit::Segment { segment, .. } => segment.subpath,
        _ => return false,
    };
    let Some(path) = crate::direct_select::path_of(app, &target) else { return false };
    let Some(closed) = path.subpaths.get(subpath).map(|sub| sub.closed) else { return false };
    // The engine refuses to delete the Work Path's only anchor, so that one gets no row.
    let only_work_anchor = target == PathRef::Work && path.subpaths.iter().map(|sub| sub.knots.len()).sum::<usize>() <= 1;
    let ds = &app.ui.direct_selection;
    let anchors_selected = ds.target == Some(target) && !ds.anchors.is_empty() && crate::direct_select::still_valid(app, ds);
    closed || (matches!(target, PathRef::Work | PathRef::Saved(_)) && !anchors_selected && !only_work_anchor)
}

/// The Pen's point entry for `hit`: the anchor tools' ([`point_at`]), except that an inner anchor
/// of an open subpath offers Add Anchor Point, on the segment just before it.
fn pen_point_at(app: &PhotocraftApp, target: PathRef, hit: BezierHit) -> Option<(String, Value, (u64, u64))> {
    let (mut command, mut params, stamp) = point_at(app, target, hit)?;
    if let BezierHit::Anchor { knot, .. } = hit
        && let Some(path) = crate::direct_select::path_of(app, &target)
        && let Some(sub) = path.subpaths.get(knot.subpath)
        && !sub.closed
        && knot.knot + 1 < sub.knots.len()
        && let Some(previous) = knot.knot.checked_sub(1)
        && let (Some(a), Some(b)) = (sub.knots.get(previous), sub.knots.get(knot.knot))
        && let Some(o) = params.as_object_mut()
    {
        command = POINT_ADD.to_string();
        o.insert("knot".into(), json!(previous));
        o.insert("t".into(), json!(just_before_end(a, b)));
    }
    Some((command, params, stamp))
}

/// The curve parameter, strictly between 0 and 1, of a point about half a document pixel short of
/// `b` on the segment from `a` to `b` (`path.addAnchor` refuses the ends themselves). The middle of
/// the segment when the search finds no point farther than that from `b`.
fn just_before_end(a: &Knot, b: &Knot) -> f64 {
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    for _ in 0..40 {
        let t = (low + high) / 2.0;
        let u = 1.0 - t;
        let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        let x = w0 * a.anchor.x + w1 * a.out_ctrl.x + w2 * b.in_ctrl.x + w3 * b.anchor.x;
        let y = w0 * a.anchor.y + w1 * a.out_ctrl.y + w2 * b.in_ctrl.y + w3 * b.anchor.y;
        if (x - b.anchor.x).hypot(y - b.anchor.y) > 0.5 {
            low = t;
        } else {
            high = t;
        }
    }
    if low == 0.0 { 0.5 } else { (low + high) / 2.0 }
}

/// With no anchor selected, the Pen's entry on a corner of a one-component shape layer is Add
/// Anchor Point, not Delete (#27727). The new anchor goes just before the corner, on the segment
/// arriving at it (the engine refuses `t` 0 and 1). The shape's components are counted, not its
/// subpaths: a component's later loops are joined subpaths. A corner with no arriving segment (a
/// one-knot subpath, the first knot of an open one) keeps `entry`, and so does every other case.
fn pen_shape_corner(app: &PhotocraftApp, target: PathRef, hit: BezierHit, entry: (String, Value, (u64, u64))) -> (String, Value, (u64, u64)) {
    let (BezierHit::Anchor { knot, .. }, PathRef::Layer(id)) = (hit, target) else { return entry };
    let Some(layer) = app.session.active().and_then(|st| st.doc.layer(photocraft_doc::LayerId(id))) else { return entry };
    let is_shape = matches!(layer.content, LayerContent::Shape(_));
    let ds = &app.ui.direct_selection;
    let selected = ds.target == Some(target) && !ds.anchors.is_empty() && crate::direct_select::still_valid(app, ds);
    if !is_shape || selected {
        return entry;
    }
    let Some(path) = crate::direct_select::path_of(app, &target) else { return entry };
    let [_] = path.components().as_slice() else { return entry };
    let Some(subpath) = path.subpaths.get(knot.subpath) else { return entry };
    let count = subpath.knots.len();
    // A segment arrives at the corner only when the subpath has two knots or more and, for its
    // first knot, is closed (`path.addAnchor` refuses the rest).
    let before = match knot.knot {
        _ if count < 2 || knot.knot >= count => return entry,
        0 if subpath.closed => count - 1,
        0 => return entry,
        k => k - 1,
    };
    let (_, mut params, stamp) = entry;
    if let Some(o) = params.as_object_mut() {
        o.insert("knot".into(), json!(before));
        o.insert("t".into(), json!(0.99));
    }
    (POINT_ADD.to_string(), params, stamp)
}

const POINT_DELETE: &str = "path.deleteAnchor";
const POINT_ADD: &str = "path.addAnchor";

/// The label of a menu's top point entry, spelled out so `cargo xtask i18n-coverage` lists it.
fn point_label(command: &str) -> String {
    if command == POINT_DELETE { tl!("Delete Anchor Point").to_string() } else { tl!("Add Anchor Point").to_string() }
}

/// Is `command` the open menu's top point entry?
fn is_point(menu: &CanvasToolMenu, command: &str) -> bool {
    menu.point.as_ref().is_some_and(|(c, ..)| c == command)
}

/// Is the open menu's point entry still about the path as it is? The document and its revision are
/// the ones the entry was read from; an edit meanwhile (say a control-channel `path.addAnchor`)
/// shifts the knot indexes, so a stale entry runs nothing.
fn point_current(app: &PhotocraftApp, menu: &CanvasToolMenu) -> bool {
    menu.point.as_ref().is_some_and(|(.., stamp)| app.session.active().map(|st| (st.doc.id.0, st.revision)) == Some(*stamp))
}

/// Tools whose plain canvas right-click offers the view menu.
pub fn is_view_tool(tool: Tool) -> bool {
    matches!(tool, Tool::Zoom | Tool::Hand)
}

/// The marquee and lasso tools, and the Patch tool, which opens the Lasso's menu.
fn marquee_or_lasso_menu(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::RectMarquee
            | Tool::EllipseMarquee
            | Tool::SingleRowMarquee
            | Tool::SingleColumnMarquee
            | Tool::Lasso
            | Tool::PolygonLasso
            | Tool::MagneticLasso
            | Tool::Patch
    )
}

/// The selection tools' rows, with or without an active selection. With one, the marquee and
/// lasso tools (and the Patch tool outside its selection) show the measured table: no Distort or
/// Perspective, Delete and Fill Selection after the fills (#19566). With none, [`rows`] gives
/// them the layer menu over a pixel layer.
pub fn selection_rows(tool: Tool, has_selection: bool) -> &'static [Row] {
    if !has_selection {
        NO_SELECTION_MENU
    } else if marquee_or_lasso_menu(tool) {
        MEASURED_SELECTION_MENU
    } else {
        SELECTION_MENU
    }
}

/// Does the marquee and lasso selection menu grey `command` in a document of `mode` (#19572)?
fn selection_menu_mode_blocks(mode: ColorMode, command: &str) -> bool {
    match command {
        "select.selectAndMask"
        | "layer.new.layerViaCopy"
        | "layer.new.layerViaCut"
        | "layer.new.layer"
        | "edit.contentAwareFill"
        | "edit.generativeFill"
        | "filter.lastFilter" => matches!(mode, ColorMode::Indexed | ColorMode::Bitmap),
        "edit.freeTransform" => mode == ColorMode::Bitmap,
        _ => false,
    }
}

/// The rows of an open menu. The crop, layer and brush-mode menus build theirs per menu: empty here.
pub fn rows(menu: &CanvasToolMenu) -> &'static [Row] {
    match &menu.kind {
        MenuKind::Crop { .. } | MenuKind::Layers { .. } | MenuKind::BrushMode { .. } => &[],
        MenuKind::Guide => GUIDE_MENU,
        MenuKind::PerspectiveCrop => PERSPECTIVE_CROP_MENU,
        MenuKind::Pasteboard if menu.tool == Tool::Move => PASTEBOARD_MOVE_MENU,
        MenuKind::Pasteboard => PASTEBOARD_MENU,
        MenuKind::View => {
            if menu.tool == Tool::Hand {
                HAND_MENU
            } else {
                VIEW_MENU
            }
        }
        MenuKind::TypeEdit { .. } => type_edit_rows(menu),
        MenuKind::TypeLayer { .. } => type_layer_rows(menu),
        MenuKind::Tool => {
            if path_menu(menu.tool) {
                PEN_MENU
            } else if shape_tool_menu(menu.tool) {
                if menu.has_path { SHAPE_MENU } else { SHAPE_MENU_NO_PATH }
            } else if sampler_menu(menu) {
                SAMPLER_MENU
            } else if menu.tool == Tool::MagicWand {
                if menu.has_selection { WAND_SELECTION_MENU } else { WAND_NO_SELECTION_MENU }
            } else if menu.tool == Tool::VerticalTypeMask {
                // #12091: the measured selection table when the document has an active selection -
                // the rows the Type, Red Eye and Object Selection branch shows, no Distort or
                // Perspective - and the generic layer menu of #12042 when it has none. Which rows
                // are greyed was not measured, so this tool adds no rule: `entry_enabled` keeps the
                // menu bar's.
                if menu.has_selection { MEASURED_SELECTION_MENU } else { COUNT_MENU }
            } else if matches!(menu.tool, Tool::RedEye | Tool::ObjectSelection | Tool::Type | Tool::Count) {
                if menu.has_selection { MEASURED_SELECTION_MENU } else { COUNT_MENU }
            } else if menu.tool == Tool::QuickSelection && menu.has_selection {
                // #12935: the same rows as Object Selection.
                MEASURED_SELECTION_MENU
            } else if !menu.has_selection && menu.pixel_layer && (menu.tool == Tool::QuickSelection || marquee_or_lasso_menu(menu.tool)) {
                // Nothing selected: the layer menu, measured over a pixel layer only (#12935,
                // #10835); over the Background and every other layer kind these tools keep
                // [`NO_SELECTION_MENU`].
                COUNT_MENU
            } else if menu.tool == Tool::Eyedropper {
                EYEDROPPER_MENU
            } else if matches!(menu.tool, Tool::Slice | Tool::SliceSelect) {
                // [`open`] stores this menu only over a slice, so the rows are that slice's.
                SLICE_MENU
            } else if inside_selection(menu) {
                if menu.tool == Tool::Patch { PATCH_INSIDE_SELECTION_MENU } else { CAM_INSIDE_SELECTION_MENU }
            } else {
                selection_rows(menu.tool, menu.has_selection)
            }
        }
    }
}

/// Is `command` one of the open menu's rows, and enabled?
pub fn available(app: &PhotocraftApp, menu: &CanvasToolMenu, command: &str) -> bool {
    // A row never acts on another document than the menu's (#12359), nor on another target (#13057).
    if !opened_here(app, menu) || !target_current(app, menu) || !slice_current(app, menu) {
        return false;
    }
    (is_point(menu, command) && point_current(app, menu))
        || ((rows(menu).iter().flatten().any(|(_, id)| *id == command) || is_spelling(menu, command) || is_crop(app, menu, command))
            && entry_enabled(app, menu, command))
}

/// Is `command` checked in the open menu: the crop bar's choice, a locked guide, the pasteboard
/// colour, the type styles or the Eyedropper's Sample Size?
pub(crate) fn mode_checked(app: &PhotocraftApp, menu: &CanvasToolMenu, command: &str) -> bool {
    match &menu.kind {
        MenuKind::Crop { .. } => crop_checked(app, command),
        MenuKind::Guide => command == "view.lockGuides" && app.ui.extras.lock_guides,
        MenuKind::Pasteboard => pasteboard_choice(command) == Some(app.session.prefs().interface.pasteboard(crate::prefs_ui::active_pasteboard_slot(app)).0),
        MenuKind::TypeEdit { .. } if indexed_antialias_row(app, command) => false,
        MenuKind::TypeEdit { .. } | MenuKind::TypeLayer { .. } => type_checked(app, command),
        _ if is_eyedropper(menu) => eyedropper_size(command).is_some_and(|n| app.ui.tool_options.eyedropper.size.pixels() == n),
        _ if is_wand(menu) => wand_size(command).is_some_and(|n| app.ui.tool_options.magic_wand_sample_size == n),
        _ => false,
    }
}

/// Indexed Color's live Type Edit menu shows its anti-alias rows without an available choice.
fn indexed_antialias_row(app: &PhotocraftApp, command: &str) -> bool {
    command.starts_with("type.antiAlias.") && app.session.active().is_some_and(|st| st.doc.mode == ColorMode::Indexed)
}

/// The type edit menu's checkmarks: the faux styles at the selection, the layer's orientation and
/// anti-aliasing.
fn type_checked(app: &PhotocraftApp, command: &str) -> bool {
    use photocraft_doc::text::Orientation;
    let Some(t) = crate::type_tool::target_text(app) else { return false };
    match command {
        FAUX_BOLD | FAUX_ITALIC => crate::type_tool::styles_at(app).is_some_and(|(c, _)| if command == FAUX_BOLD { c.faux_bold } else { c.faux_italic }),
        "type.orientation.horizontal" => t.orientation == Orientation::Horizontal,
        "type.orientation.vertical" => t.orientation == Orientation::Vertical,
        c => c.strip_prefix("type.antiAlias.") == Some(photocraft_engine::type_extra_cmds::aa_name(t.antialias)),
    }
}

/// Is the Type tool editing text, so that a right-click opens the type edit menu?
pub fn editing_text(app: &PhotocraftApp, tool: Tool) -> bool {
    tool.is_type() && app.ui.text_edit.is_some()
}

/// The committed type layer under document point `doc` when a right-click there with a Type tool
/// opens the type layer menu (#7324). The Type Mask tools are left out: to them existing type is
/// just pixels.
pub fn type_layer_at(app: &mut PhotocraftApp, tool: Tool, doc: [f64; 2]) -> Option<photocraft_doc::LayerId> {
    if !tool.is_type() || tool.is_type_mask() || app.ui.text_edit.is_some() || !doc.iter().all(|v| v.is_finite()) {
        return None;
    }
    crate::type_tool::hit_layer(app, doc[0], doc[1])
}

/// The active shape layer when a right-click inside it with the Horizontal Type tool opens the type
/// layer menu (#27745): the only selected layer, in a document with no selection and no type.
pub fn type_menu_shape_at(app: &mut PhotocraftApp, tool: Tool, doc: [f64; 2]) -> Option<photocraft_doc::LayerId> {
    if tool != Tool::Type || app.ui.text_edit.is_some() {
        return None;
    }
    let st = app.session.active()?;
    let id = st.active_layer?;
    if st.selected_layers().len() != 1 || st.doc.selection.is_some() || photocraft_engine::type_extra_cmds::has_type_layers(&st.doc) || !active_is_shape(app) {
        return None;
    }
    crate::layer_pick_ui::layers_at(app, doc[0], doc[1]).iter().any(|(layer, _)| *layer == id.0).then_some(id)
}

fn active_is_shape(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_))))
}

/// Make the right-clicked type layer `id` the active layer, which the structural rows (Rasterize
/// Type, Convert to Shape…) act on and the checks show. Inside a multiselection the selection stays,
/// so the formatting rows still act on every selected type layer, as the Type menu's do; outside it
/// the type replaces the selection, as a click with the Type tool does.
fn target_type_layer(app: &mut PhotocraftApp, id: photocraft_doc::LayerId) -> bool {
    let Some(st) = app.session.active() else { return false };
    let selected = st.selected_layers();
    if st.active_layer == Some(id) {
        true
    } else if selected.contains(&id) {
        let selected = selected.to_vec();
        photocraft_engine::layer_multi_cmds::set_selection(&mut app.session, selected, Some(id), Some(id)).is_ok()
    } else {
        app.session.select_layer(id).is_ok()
    }
}

/// Are the type layer menu's faux rows live? They run `type.setStyle` on the selected type
/// layers, so they are offered exactly when that command takes them (#12043 review): at least
/// one selected type layer, and none of them under Lock All - `check_text_unlocked`'s one
/// rejection. A position lock styles fine, as the command does.
fn faux_rows_enabled(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let targets: Vec<photocraft_doc::LayerId> =
        st.selected_layers().iter().copied().filter(|id| st.doc.layer(*id).is_some_and(|l| matches!(l.content, LayerContent::Text(_)))).collect();
    !targets.is_empty() && targets.iter().all(|id| !st.doc.effective_locks(*id).all)
}

/// The text shape of the menu's target layer, which is active after [`target_type_layer`]:
/// point or paragraph text get their single Convert row, anything else the pair (#12043).
fn active_type_shape(app: &PhotocraftApp) -> TypeShape {
    let Some(st) = app.session.active() else { return TypeShape::Other };
    match st.active_layer.and_then(|id| st.doc.layer(id)) {
        Some(l) => match &l.content {
            LayerContent::Text(t) => match t.shape {
                photocraft_doc::text::TextShape::Point => TypeShape::Point,
                photocraft_doc::text::TextShape::Box { .. } => TypeShape::Paragraph,
                _ => TypeShape::Other,
            },
            // Over a shape the menu lists the single Convert to Paragraph Text row (#27745).
            LayerContent::Shape(_) => TypeShape::Point,
            _ => TypeShape::Other,
        },
        None => TypeShape::Other,
    }
}

/// The text shape of the layer being edited: point or paragraph text get their single Convert
/// row in the type edit menu, anything else the pair (#19575).
fn edited_type_shape(app: &PhotocraftApp) -> Option<TypeShape> {
    let layer = photocraft_doc::LayerId(app.ui.text_edit.as_ref()?.layer);
    match &app.session.active()?.doc.layer(layer)?.content {
        LayerContent::Text(t) => Some(match t.shape {
            photocraft_doc::text::TextShape::Point => TypeShape::Point,
            photocraft_doc::text::TextShape::Box { .. } => TypeShape::Paragraph,
            _ => TypeShape::Other,
        }),
        _ => None,
    }
}

/// The misspelled word of the edited text under document point `doc`, with its suggestions.
fn spelling_at(app: &mut PhotocraftApp, doc: [f64; 2]) -> Option<Spelling> {
    let layer = app.ui.text_edit.as_ref()?.layer;
    if !doc.iter().all(|v| v.is_finite()) {
        return None;
    }
    let at = crate::type_tool::offset_at(app, photocraft_doc::LayerId(layer), doc[0], doc[1]);
    // A word Ignore All took is not offered again.
    let ignore = crate::type_tool::ignored_words(app);
    let found = app.session.execute("edit.checkSpelling", json!({"action": "list", "layer": layer, "suggestions": MAX_SUGGESTIONS, "ignore": ignore})).ok()?;
    let hit = found["misspellings"].as_array()?.iter().find(|m| {
        let (a, b) = (m["start"].as_u64().unwrap_or(u64::MAX) as usize, m["end"].as_u64().unwrap_or(0) as usize);
        a <= at && at <= b
    })?;
    Some(Spelling {
        layer,
        start: hit["start"].as_u64()? as usize,
        end: hit["end"].as_u64()? as usize,
        word: hit["word"].as_str()?.to_string(),
        suggestions: hit["suggestions"].as_array()?.iter().filter_map(|s| s.as_str().map(str::to_string)).take(MAX_SUGGESTIONS).collect(),
    })
}

/// The spelling rows heading the type edit menu (label, id): the suggestions, or a greyed note
/// when there are none, then Ignore All and Add to Dictionary. Empty away from a misspelled word.
pub fn spelling_rows(menu: &CanvasToolMenu) -> Vec<(String, String)> {
    let MenuKind::TypeEdit { spelling: Some(sp), .. } = &menu.kind else { return Vec::new() };
    let mut rows: Vec<(String, String)> = sp.suggestions.iter().enumerate().map(|(i, s)| (s.clone(), format!("{SPELLING_REPLACE}{i}"))).collect();
    if rows.is_empty() {
        rows.push(("No Spelling Suggestions".into(), SPELLING_NONE.into()));
    }
    rows.push(("Ignore All".into(), SPELLING_IGNORE_ALL.into()));
    rows.push(("Add to Dictionary".into(), SPELLING_ADD.into()));
    rows
}

/// Is `command` one of the menu's spelling rows?
fn is_spelling(menu: &CanvasToolMenu, command: &str) -> bool {
    spelling_rows(menu).iter().any(|(_, id)| id == command)
}

/// Does a spelling row's label come from the UI (translated) rather than from the dictionary?
pub fn spelling_label_is_ui(id: &str) -> bool {
    matches!(id, SPELLING_NONE | SPELLING_IGNORE_ALL | SPELLING_ADD)
}

/// The pasteboard colour a pasteboard menu row picks (`None` for Select Custom Color… or a row
/// of another menu).
fn pasteboard_choice(command: &str) -> Option<CanvasColor> {
    command.strip_prefix("pasteboard.").and_then(CanvasColor::parse)
}

/// The engine command (and params) a pasteboard row runs, for the automation policy: every row
/// changes a preference.
pub fn engine_call(app: &PhotocraftApp, menu: &CanvasToolMenu, command: &str) -> (String, Value) {
    if matches!(menu.kind, MenuKind::Crop { .. }) && command == CROP_COMMIT {
        return ("image.crop".into(), json!({}));
    }
    if menu.kind == MenuKind::PerspectiveCrop && command == PCROP_COMMIT {
        // The `image.perspectiveCrop` call Enter's commit makes, with its params.
        let corners = crate::perspective_crop_ui::quad(app).unwrap_or_default();
        return ("image.perspectiveCrop".into(), crate::perspective_crop_ui::crop_params(app, corners));
    }
    if menu.kind == MenuKind::Guide {
        let selected = crate::guide_select::selected(app);
        return match command {
            GUIDE_EDIT => ("view.editGuide".into(), json!({})),
            GUIDE_CLEAR => {
                let params = selected.map_or(json!({}), |(v, i)| {
                    let mut params = crate::guide_select::delete_params(v, i);
                    params["selected"] = json!(true);
                    params
                });
                ("view.deleteGuide".into(), params)
            }
            _ => (command.into(), json!({})),
        };
    }
    if sampler_menu(menu) {
        return match (menu.sampler, sampler_mode(command)) {
            (Some(i), Some(mode)) => ("view.colorSamplers.setReadout".into(), json!({"index": i, "mode": mode})),
            (Some(i), None) => (command.into(), json!({"index": i})),
            (None, _) => (command.into(), json!({})),
        };
    }
    // The slice the menu opened on, so the policy sees the same target the row runs.
    if slice_tool_menu(menu)
        && let Some(n) = menu.in_slice
    {
        return crate::slice_ui::menu_call(app, n, command);
    }
    let typing = matches!(menu.kind, MenuKind::TypeEdit { .. } | MenuKind::TypeLayer { .. });
    match pasteboard_choice(command) {
        Some(c) if menu.kind == MenuKind::Pasteboard => {
            let key = crate::prefs_ui::active_pasteboard_slot(app).color_key();
            ("prefs.set".into(), json!({"values": {key: c.name()}}))
        }
        _ if menu.kind == MenuKind::Pasteboard => ("prefs.set".into(), json!({})),
        _ if typing && matches!(command, FAUX_BOLD | FAUX_ITALIC) => ("type.setStyle".into(), json!({})),
        _ if is_spelling(menu, command) => spelling_call(menu, command),
        _ => (command.into(), json!({})),
    }
}

/// The `edit.checkSpelling` call a spelling row makes: replace the word with a suggestion, or add
/// it to the user dictionary. Ignore All changes no engine state: it is its own row id.
fn spelling_call(menu: &CanvasToolMenu, command: &str) -> (String, Value) {
    let MenuKind::TypeEdit { spelling: Some(sp), .. } = &menu.kind else { return ("edit.checkSpelling".into(), json!({})) };
    if command == SPELLING_IGNORE_ALL {
        return (command.into(), json!({"word": sp.word}));
    }
    let replace = command.strip_prefix(SPELLING_REPLACE).and_then(|n| n.parse::<usize>().ok()).and_then(|n| sp.suggestions.get(n));
    match replace {
        Some(to) => {
            ("edit.checkSpelling".into(), json!({"action": "change", "layer": sp.layer, "start": sp.start, "end": sp.end, "word": sp.word, "replace": to}))
        }
        None => ("edit.checkSpelling".into(), json!({"action": "addToDictionary", "word": sp.word})),
    }
}

/// Does a right-click with `tool` at document point `doc` open the pasteboard menu?
/// Outside the image, some tools give the pasteboard menu priority over their canvas menu or picker.
pub fn pasteboard_at(app: &PhotocraftApp, tool: Tool, doc: [f64; 2]) -> bool {
    let Some(st) = app.session.active() else { return false };
    let (w, h) = (f64::from(st.doc.size.width), f64::from(st.doc.size.height));
    let outside = doc.iter().all(|v| v.is_finite()) && (doc[0] < 0.0 || doc[1] < 0.0 || doc[0] >= w || doc[1] >= h);
    // Every tool with the Brush Preset picker gets the pasteboard menu there (#25076); the Healing Brush, Color
    // Replacement, Background Eraser and Remove tools are not measured and keep their picker.
    let uses_pasteboard_menu = matches!(
        tool,
        Tool::Brush
            | Tool::Pencil
            | Tool::MixerBrush
            | Tool::Eraser
            | Tool::CloneStamp
            | Tool::PatternStamp
            | Tool::HistoryBrush
            | Tool::ArtHistoryBrush
            | Tool::Blur
            | Tool::Sharpen
            | Tool::Smudge
            | Tool::Dodge
            | Tool::Burn
            | Tool::Sponge
            | Tool::SpotHealing
            | Tool::Pen
            | Tool::PathSelection
            | Tool::QuickSelection
    ) || (!path_menu(tool) && !crate::paint_mouse::has_brush_picker(tool));
    // The Gradient tool opens its preset picker there instead, where it opens one over the image (#17508).
    let uses_pasteboard_menu = uses_pasteboard_menu && !(tool == Tool::Gradient && crate::gradient_ui::right_click_picks_preset(app));
    outside && uses_pasteboard_menu && !crate::paint_mouse::right_erases(app, tool) && !editing_text(app, tool)
}

/// A guide row: every row is a View › Guides command, the two Selected Guides ones included.
fn choose_guide(app: &mut PhotocraftApp, ctx: &Context, command: &str) -> Result<(), String> {
    crate::menus::invoke(app, ctx, command, json!({})).map(|_| ())
}

/// A pasteboard row: set the colour, open the Color Picker on the custom one, or run the Window
/// item that hides or shows the contextual task bar.
fn choose_pasteboard(app: &mut PhotocraftApp, menu: &CanvasToolMenu, command: &str) -> Result<(), String> {
    if command == PASTEBOARD_TASK_BAR {
        let ctx = app.ctx().clone();
        return crate::menus::invoke(app, &ctx, command, json!({})).map(|_| ());
    }
    if command == PASTEBOARD_PICK {
        let custom = app.session.prefs().interface.pasteboard(crate::prefs_ui::active_pasteboard_slot(app)).1;
        let rgb = prefs::parse_hex(custom).map_or([0.5; 3], |c| c.map(|v| f32::from(v) / 255.0));
        crate::color_picker_ui::open_for_target(app, "pasteboard", "Color Picker (Custom Canvas Color)", rgb)?;
        return Ok(());
    }
    let (command, params) = engine_call(app, menu, command);
    app.run(&command, params).map(|_| ())
}

/// The layer a type menu's convert rows change: the edited one, else the clicked one, which opening the menu made
/// active. The menu bar's rows take every selected type layer instead (#27881). `None` during a Type Mask edit.
fn type_row_layer(app: &PhotocraftApp) -> Option<u64> {
    match app.ui.text_edit.as_ref() {
        Some(edit) => (!edit.mask).then_some(edit.layer),
        None => app.session.active().and_then(|st| st.active_layer).map(|id| id.0),
    }
}

/// Whether a type menu's row is live, a convert row for the one layer it changes ([`type_row_layer`]).
fn type_row_enabled(app: &PhotocraftApp, command: &str) -> bool {
    let Some(layer) = type_row_layer(app).filter(|_| ENDS_TYPE_EDIT.contains(&command)) else { return crate::menus::is_enabled(app, command) };
    // The menu bar greys Create Work Path with several type layers selected. The clicked layer alone is its source
    // here, so the shell's own rules are read from Convert to Shape.
    let shell = if command == "type.createWorkPath" { "type.convertToShape" } else { command };
    crate::menus::is_enabled(app, shell) && app.session.is_enabled_with(command, &json!({"layer": layer}))
}

/// Whether the menu's path is a saved one, not the Work Path or the active layer's own path.
fn targets_saved_path(menu: &CanvasToolMenu) -> bool {
    menu.path_name.as_deref().is_some_and(|n| n != "work" && (n != "layer" || menu.path_saved))
}

pub fn entry_enabled(app: &PhotocraftApp, menu: &CanvasToolMenu, command: &str) -> bool {
    // Rows of a menu opened on another document (#12359) or whose target changed (#13057) list
    // greyed until it closes.
    if !opened_here(app, menu) || !target_current(app, menu) {
        return false;
    }
    match &menu.kind {
        // Not after a switch to another tool that the menu hasn't seen yet (`close_stale` closes it on the next
        // frame): a queued `ui.context.choose` neither crops nor clears the quad.
        MenuKind::PerspectiveCrop => {
            return app.ui.tool == Tool::PerspectiveCrop && crate::perspective_crop_ui::quad(app).is_some() && matches!(command, PCROP_COMMIT | PCROP_CANCEL);
        }
        MenuKind::Crop { .. } => return crop_enabled(app, menu, command),
        MenuKind::Guide => {
            return match command {
                GUIDE_EDIT | GUIDE_CLEAR => crate::guide_select::selected(app).is_some(),
                _ => GUIDE_MENU.iter().flatten().any(|(_, id)| *id == command) && crate::menus::is_enabled(app, command),
            };
        }
        MenuKind::Pasteboard => return rows(menu).iter().flatten().any(|(_, id)| *id == command),
        // The Zoom tool’s context menu keeps Zoom Out available at the minimum and Zoom In at the maximum.
        MenuKind::View if matches!(command, "view.zoomOut" | "view.zoomIn") => return app.session.active().is_some(),
        MenuKind::View => return crate::menus::is_enabled(app, command),
        MenuKind::TypeEdit { .. } => {
            return match command {
                SPELLING_NONE => false,
                c if is_spelling(menu, c) => app.ui.text_edit.is_some(),
                FAUX_BOLD | FAUX_ITALIC => app.ui.text_edit.is_some(),
                // #19578: enabled when the clipboard holds text, also with only a caret; greyed with an empty clipboard.
                PASTE_TEXT_ATTRIBUTES if listed(menu, PASTE_TEXT_ATTRIBUTES) => paste_text_attributes_enabled(app),
                // #19575: Clear deletes the selected characters; with only a caret it greys.
                EDIT_CLEAR if listed(menu, EDIT_CLEAR) => crate::type_tool::selected_range(app).is_some(),
                // #19579: live for selected characters within one line; greyed at a caret or over several lines.
                SHOW_ALTERNATES => listed(menu, SHOW_ALTERNATES) && crate::type_tool::selection_in_one_line(app),
                c if indexed_antialias_row(app, c) => false,
                c => listed(menu, c) && type_row_enabled(app, c),
            };
        }
        MenuKind::TypeLayer { .. } => {
            return match command {
                // #27745: over a shape only the two text searches are live.
                c if active_is_shape(app) => matches!(c, "edit.checkSpelling" | "edit.findAndReplaceText") && crate::menus::is_enabled(app, c),
                // #12043: over committed type the faux rows toggle the whole layer: they run as
                // `type.setStyle` on its type layers, so they are live exactly when that command
                // takes them.
                FAUX_BOLD | FAUX_ITALIC => faux_rows_enabled(app),
                c => type_layer_rows(menu).iter().flatten().any(|(_, id)| *id == c) && type_row_enabled(app, c),
            };
        }
        MenuKind::Layers { .. } | MenuKind::BrushMode { .. } => return true,
        MenuKind::Tool => {}
    }
    let selection_menu = menu.has_selection
        && matches!(
            menu.tool,
            Tool::RectMarquee
                | Tool::EllipseMarquee
                | Tool::SingleRowMarquee
                | Tool::SingleColumnMarquee
                | Tool::Lasso
                | Tool::PolygonLasso
                | Tool::MagneticLasso
        )
        && app.session.active().is_some_and(|st| st.doc.selection.is_some());
    // #19572: these selection-menu rows stay visible in Indexed and Bitmap documents.
    if selection_menu && app.session.active().is_some_and(|st| selection_menu_mode_blocks(st.doc.mode, command)) {
        return false;
    }
    // #19571: the selection menu greys rows by the active layer's state; Last Filter follows the
    // rule of the filter it repeats, which is what it runs.
    if selection_menu {
        if command == "filter.lastFilter"
            && let Some((filter, _)) = photocraft_engine::filters::last_filter(&app.session)
        {
            return crate::menus::is_enabled(app, &filter) && !crate::enable_rules::selection_menu_layer_blocks(app, menu.tool, &filter);
        }
        if crate::enable_rules::selection_menu_layer_blocks(app, menu.tool, command) {
            return false;
        }
    }
    if is_eyedropper(menu) {
        return eyedropper_size(command).is_some() || (matches!(command, EYEDROPPER_COPY_HTML | EYEDROPPER_COPY_HEX) && menu.color.is_some());
    }
    // Off a sampler every row is greyed.
    if sampler_menu(menu) {
        return (command == SAMPLER_DELETE || sampler_mode(command).is_some()) && menu.sampler.is_some() && sampler_current(app, menu);
    }
    // The Magic Wand's size and selection-mode rows set the options bar: always enabled (#11783).
    if is_wand(menu) && (wand_size(command).is_some() || matches!(command, WAND_ADD | WAND_SUBTRACT | WAND_INTERSECT)) {
        return true;
    }
    // The Patch mode rows set the options bar's mode; Use Pattern waits for a pattern patch (#12122).
    if menu.tool == Tool::Patch && (patch_mode(command).is_some() || command == PATCH_USE_PATTERN) {
        return inside_selection(menu) && patch_mode(command).is_some();
    }
    // Inside the Content-Aware Move (#12194) and Patch (#12122) selection menus, Load Selection…
    // stays greyed until a selection channel (non-spot alpha channel) has been saved.
    if inside_selection(menu) && command == "select.loadSelection" {
        return app.session.active().is_some_and(|st| st.doc.channels.iter().any(|c| c.spot.is_none())) && crate::menus::is_enabled(app, command);
    }
    // #12358, measured on the Count tool's layer menu: with several pixel layers selected,
    // Blending Options…, Color Range… and Load Selection… work on one layer, so they are greyed.
    // Other layer kinds and the other tools' layer menus weren't measured with several layers and
    // keep `menus::is_enabled`.
    if menu.tool == Tool::Count
        && matches!(command, "layer.layerStyle.blendingOptions" | "select.colorRange" | "select.loadSelection")
        && several_pixel_layers_selected(app)
    {
        return false;
    }
    // #16607: the Type tool's off-text selection menu greys Free Transform on a text layer.
    if menu.tool == Tool::Type
        && menu.has_selection
        && command == "edit.freeTransform"
        && app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).is_some_and(|layer| matches!(layer.content, LayerContent::Text(_)))
    {
        return false;
    }
    // The options bar's predicate for the slice the menu opened on, not the engine's (that one stays
    // live for an auto slice on a document that also has a user slice, and `slice.delete` then errors).
    // A document edit since the menu opened can renumber slices, so its rows grey like `available`.
    if slice_tool_menu(menu) {
        return slice_current(app, menu) && crate::slice_ui::row_enabled(app, menu.in_slice, command);
    }
    if !(path_menu(menu.tool) || shape_tool_menu(menu.tool)) {
        return crate::menus::is_enabled(app, command);
    }
    if shape_tool_menu(menu.tool) {
        if !rows(menu).iter().flatten().any(|(_, id)| *id == command) {
            return false;
        }
        // Measured enabled over a pixel layer too, where the menu bar greys it (#13249).
        if command == "view.newGuidesFromShape" {
            return app.session.active().is_some();
        }
        // Copy Fill and Paste Fill are measured enabled over a pixel layer as well (#13705, #13706),
        // copied fill or not; Copy Complete Stroke and Paste Complete Stroke grey there. While a Pen
        // path is being drawn, which wasn't measured, they stay greyed like the other style rows.
        // The Ellipse and the Line grey both in Path mode (#33967).
        if matches!(command, "path.style.copyFill" | "path.style.pasteFill") && active_is_pixel_layer(app) {
            if path_mode_without_path(menu.tool) && app.ui.tool_options.shape_mode == craft::draw::ui::VectorMode::Path {
                return false;
            }
            return !pen_pending(app);
        }
        if shape_layer_row(command) {
            return crate::menus::is_enabled(app, command);
        }
        if polygon_path_menu(app, menu) && matches!(command, "edit.defineCustomShape" | "path.fill" | "path.stroke") {
            return false;
        }
    }
    let Some(st) = app.session.active() else { return false };
    let layer = st.active_layer.and_then(|id| st.doc.layer(id));
    let locked = layer.is_some_and(|l| st.doc.effective_locks(l.id).all);
    let can_paint = layer.is_some_and(|l| matches!(l.content, LayerContent::Raster(_))) && !locked;
    let shape_layer = layer.and_then(|l| match &l.content {
        LayerContent::Shape(sh) => Some(sh),
        _ => None,
    });
    let shape = shape_layer.is_some();
    let can_mask = layer.is_some_and(|l| !matches!(l.content, LayerContent::Shape(_))) && !locked;
    let saved = targets_saved_path(menu);
    let has_path = menu.has_path;
    let pending = pen_pending(app);
    let pending_layer = pending && (app.ui.tool_options.vector_mode == craft::draw::ui::VectorMode::Shape || app.ui.vector_mask_target);
    // #27723: the Pen's guides and clipping rows don't need the saved path selected. With a Work Path that isn't a
    // selected saved path they keep their old states.
    let pen_rows = menu.tool == Tool::Pen && (saved || st.doc.work_path.is_none());
    let two_shapes = two_shape_layers(app, menu);
    match command {
        "layer.vectorMask.fromPath" => has_path && can_mask && !pending_layer,
        "path.delete" => has_path && !pending_layer && (pending || menu.path_name.as_deref() != Some("layer") || menu.path_saved || (two_shapes && !locked)),
        "edit.defineCustomShape" | "path.toSelection" | "path.transform" => has_path,
        "paint.symmetryFromPath" => has_path && !own_shape_path(app, menu),
        // #13289: Path Selection lists both enabled with or without a targeted path (what they do then was not measured
        // and is unchanged).
        "view.newGuidesFromShape" => (shape || menu.tool == Tool::PathSelection || pen_rows) && !pending,
        // The engine also refuses Fill Path with several layers selected.
        "path.fill" => has_path && can_paint && !pending_layer && app.session.is_enabled("path.fill"),
        "path.stroke" => has_path && can_paint && !pending_layer,
        "path.clippingPath.set" => (saved || menu.tool == Tool::PathSelection || (pen_rows && !st.doc.paths.is_empty())) && !pending,
        "layer.combineShapes.unite"
        | "layer.combineShapes.subtractFrontShape"
        | "layer.combineShapes.intersectShapeAreas"
        | "layer.combineShapes.excludeOverlappingShapes" => !pending && (two_shapes || shape_layer.is_some_and(|sh| sh.path.subpaths.len() > 1)),
        // With two shape layers selected there is no one style to copy (#27737).
        "path.style.copyFill" => !pending && !two_shapes && shape_layer.is_some_and(|sh| sh.fill.is_some()),
        // The Pen, the Freeform Pen in Shape mode and Path Selection copy "no stroke" as well (#27725, #33952); the
        // other menus weren't measured.
        "path.style.copyStroke" => {
            let copies_none = matches!(menu.tool, Tool::Pen | Tool::PathSelection) || freeform_shape_menu(app, menu);
            !pending && !two_shapes && shape_layer.is_some_and(|sh| sh.stroke.is_some() || copies_none)
        }
        "path.style.pasteFill" => !pending && shape && app.session.path_fill_clipboard.is_some(),
        "path.style.pasteStroke" => !pending && shape && app.session.path_stroke_clipboard.is_some(),
        "select.isolateLayers" => layer.is_some(),
        "paint.symmetryDisable" => st.symmetry.is_some(),
        _ => false,
    }
}

/// Path Selection with two shape layers and nothing else selected (#27737).
fn two_shape_layers(app: &PhotocraftApp, menu: &CanvasToolMenu) -> bool {
    menu.tool == Tool::PathSelection
        && !pen_pending(app)
        && app.session.active().is_some_and(|st| {
            let selected = st.selected_layers();
            selected.len() == 2 && selected.iter().all(|id| st.doc.layer(*id).is_some_and(|l| matches!(l.content, LayerContent::Shape(_))))
        })
}

/// A right-click with `tool` and `mods` at screen point `at`, over document point `doc`: asks the
/// canvas's router (`paint_mouse::context_popup`) what opens, then opens it. `false` when nothing
/// opens.
pub fn open_at(app: &mut PhotocraftApp, tool: Tool, mods: Mods, at: Pos2, doc: [f64; 2], point: Option<(PathRef, BezierHit)>) -> bool {
    let zoom = f64::from(app.point_zoom());
    open_at_from(app, tool, mods, at, doc, point, Clicked { source: ContextSource::Pointer, zoom, view: None })
}

/// What a context request says besides its place.
struct Clicked {
    source: ContextSource,
    /// The zoom of the canvas it landed on, in points per document pixel.
    zoom: f64,
    /// The view of that canvas; `None` is the active document's main canvas.
    view: Option<CanvasView>,
}

fn open_at_from(app: &mut PhotocraftApp, tool: Tool, mods: Mods, at: Pos2, doc: [f64; 2], point: Option<(PathRef, BezierHit)>, clicked: Clicked) -> bool {
    use crate::paint_mouse::ContextPopup;
    // The Custom Shape tool's right-click opens its Shape picker at the pointer, never a menu (#13463).
    // Command / Ctrl keep the layer picker, as for every tool. Outside the image it was not measured,
    // so it keeps the pasteboard colour menu.
    if tool == Tool::CustomShape && !mods.cmd && at.x.is_finite() && at.y.is_finite() && !pasteboard_at(app, tool, doc) {
        crate::panels::preset_browser::open_shape_popover(app, [at.x, at.y]);
        return true;
    }
    // The Menu key and Shift+F10 come with the view's centre as their point, not a place the user chose: the slice menu
    // opens on the selected slice, so the key neither moves the selection nor misses the slice (#26582).
    let doc = match clicked.source {
        ContextSource::Key if matches!(tool, Tool::Slice | Tool::SliceSelect) => crate::slice_ui::selected_center(app).unwrap_or(doc),
        _ => doc,
    };
    match crate::paint_mouse::context_popup(app, tool, mods, doc, clicked.source) {
        Some(ContextPopup::Menu(kind)) => {
            // The Freeform Pen, and the Pen on an open path's end, bring no part along: look it up in the clicked view.
            let point = point.or_else(|| {
                let view = clicked.view.or_else(|| crate::canvas::document_display::active_view(app))?;
                freeform_pen_hit(app, tool, &view, at).or_else(|| pen_end_hit(app, tool, &view, at))
            });
            let opened = open_in_view(app, tool, kind, at, doc, point, clicked.zoom);
            if opened
                && crate::layer_pick_ui::selection_isolate(tool, mods)
                && let Some(CanvasToolMenu { kind: MenuKind::Layers { isolate, .. }, .. }) = &mut app.ui.canvas_tool_menu
            {
                *isolate = true;
            }
            opened
        }
        // A right-click while the picker is open closes it rather than moving it to the new point (#23076).
        Some(ContextPopup::BrushPicker) if app.ui.brush_picker.is_some() => {
            crate::brush_picker::close(app);
            false
        }
        Some(ContextPopup::BrushPicker) => {
            crate::brush_picker::open(app, [at.x, at.y]);
            true
        }
        Some(ContextPopup::GradientPicker) => {
            crate::gradient_ui::open_picker(app, [at.x, at.y]);
            true
        }
        None => false,
    }
}

/// Opens the menu of `kind` for `tool` at screen point `at`, over document point `doc`, gathering
/// what the rows need: the misspelled word, the type layer, the saved crop presets, the layers
/// under the point, the sampler, the eyedropper's colour, the point entry. `false` (and nothing
/// open) when the menu has nothing to show: a non-finite point, a crop that isn't pending, no layers,
/// a tool without the menu, Content-Aware Move outside RGB, Gray and Lab, an unmeasured Red Eye, or a
/// Slice tool with no slice under the pointer.
pub fn open(app: &mut PhotocraftApp, tool: Tool, kind: MenuKind, at: Pos2, doc: [f64; 2], point: Option<(PathRef, BezierHit)>) -> bool {
    let zoom = f64::from(app.point_zoom());
    open_in_view(app, tool, kind, at, doc, point, zoom)
}

/// [`open`] for a press on a canvas that shows the document at `zoom` points per document pixel, which a second view
/// has of its own.
fn open_in_view(app: &mut PhotocraftApp, tool: Tool, kind: MenuKind, at: Pos2, doc: [f64; 2], point: Option<(PathRef, BezierHit)>, zoom: f64) -> bool {
    if !at.x.is_finite() || !at.y.is_finite() || !doc.iter().all(|v| v.is_finite()) {
        return false;
    }
    // The Curvature Pen's path menu was measured in Path mode only: its Shape-mode right-click keeps opening nothing
    // (#12753). The Freeform Pen's opens in both (#12837, #33952).
    if tool == Tool::CurvaturePen && kind == MenuKind::Tool && app.ui.tool_options.vector_mode == craft::draw::ui::VectorMode::Shape {
        return false;
    }
    let mut menu = CanvasToolMenu {
        pos: [at.x, at.y],
        doc: app.session.active().map(|d| d.doc.id),
        tool,
        kind: MenuKind::Tool,
        canvas: egui::Id::NULL,
        has_selection: false,
        has_path: false,
        path_name: None,
        path_saved: false,
        under: None,
        sampler: None,
        sampler_at: None,
        color: None,
        inside_selection: false,
        pixel_layer: false,
        in_slice: None,
        in_slice_at: None,
        point: None,
        point_target: None,
        edit_shape: None,
        target: None,
        direct_points: None,
    };
    match kind {
        MenuKind::BrushMode { .. } if crate::brush_mode_menu::items(tool).is_empty() => {
            return false;
        }
        MenuKind::Pasteboard | MenuKind::Guide => {
            // Space's Hand keeps the menu over the selected tool (#11271), and so does a held Zoom's, as its View
            // menu does: the selected tool has not changed.
            if kind == MenuKind::Pasteboard {
                menu.under = (matches!(tool, Tool::Hand | Tool::Zoom) && tool != app.ui.tool).then_some(app.ui.tool);
            }
            menu.kind = kind;
        }
        MenuKind::BrushMode { .. } => {
            // The checked row reads the tool's own brush.
            crate::paint_mouse::sync_tool_brush(app);
            menu.kind = kind;
        }
        MenuKind::View => {
            if !is_view_tool(tool) {
                return false;
            }
            menu.under = (tool != app.ui.tool).then_some(app.ui.tool);
            menu.kind = kind;
        }
        MenuKind::Crop { .. } => {
            if tool != Tool::Crop || !crate::crop_ui::pending(app) {
                return false;
            }
            let presets = crate::crop_presets::user_presets(app).into_iter().map(|p| p.name).collect(); // PLAN: assumed `CropUserPreset { name, .. }` (tools-w46)
            menu.kind = MenuKind::Crop { presets };
            menu.target = crop_target(app);
        }
        MenuKind::PerspectiveCrop => {
            // Only with the quad completed: no menu while corners are still being clicked (not measured).
            if tool != Tool::PerspectiveCrop || crate::perspective_crop_ui::quad(app).is_none() {
                return false;
            }
            menu.kind = kind;
        }
        MenuKind::Layers { isolate, .. } => {
            let layers = crate::layer_pick_ui::layers_at(app, doc[0], doc[1]);
            if layers.is_empty() {
                return false;
            }
            // The Frame tool's picker nests frames' images and ends with Isolate Layers (#13885);
            // Gradient Ctrl(+Shift)+right-click keeps Isolate Layers from `context_popup` (#17509).
            // The other pickers list each layer under its artboard and groups (#9951).
            let frame = tool == Tool::Frame;
            let (layers, depth) = if frame { crate::layer_pick_ui::frame_rows(app, layers) } else { crate::layer_pick_ui::hierarchy_rows(app, layers) };
            menu.kind = MenuKind::Layers { layers, depth, isolate: isolate || frame };
        }
        MenuKind::TypeEdit { .. } => {
            if !editing_text(app, tool) {
                return false;
            }
            menu.kind = MenuKind::TypeEdit { spelling: spelling_at(app, doc) };
            menu.edit_shape = edited_type_shape(app);
            capture(app, &mut menu, doc, None);
        }
        MenuKind::TypeLayer { .. } => {
            let id = match type_layer_at(app, tool, doc) {
                Some(id) if target_type_layer(app, id) => id,
                Some(_) => return false,
                None => match type_menu_shape_at(app, tool, doc) {
                    Some(id) => id,
                    None => return false,
                },
            };
            // The clicked layer is the menu's target; its shape picks the Convert row (#12043).
            menu.kind = MenuKind::TypeLayer { shape: active_type_shape(app) };
            menu.target = Some(MenuTarget::Layer(id.0));
            capture(app, &mut menu, doc, None);
        }
        MenuKind::Tool => {
            if !applies(tool) {
                return false;
            }
            // Without an active document or in Bitmap/Duotone/Multichannel modes, Content-Aware Move
            // opens no menu (#12194); release any non-held control-channel HUD that would otherwise
            // stay open.
            if tool == Tool::ContentAwareMove && !cam_allowed(app) {
                crate::color_hud::release(&mut app.ui);
                return false;
            }
            if tool == Tool::RedEye && !red_eye_measured(app, Some(doc)) {
                return false;
            }
            if shape_tool_menu(tool) && !shape_menu_measured(app, tool, doc, zoom) {
                return false;
            }
            // A right-click on a slice selects it, then lists its actions. Off every slice nothing
            // opens: the click never creates or moves a slice.
            if !take_slice(app, &mut menu, tool, doc) {
                return false;
            }
            capture(app, &mut menu, doc, point);
            if rows(&menu) == COUNT_MENU {
                menu.target = active_layer_target(app);
            }
            // The Eyedropper reads the colour now, under the right-click: all layers, with the Sample
            // Size, whatever its Sample setting (#11747). Picking a row later copies this colour.
            if tool == Tool::Eyedropper {
                menu.color = crate::canvas::composite_color(app, doc[0], doc[1]);
            }
        }
    }
    crate::brush_picker::close(app);
    app.ui.canvas_tool_menu = Some(menu);
    true
}

/// What a tool or type menu captures at the right-click: the selection, the path, the point
/// entry (`point`, the anchor or segment the caller hit), the Content-Aware Move selection and the
/// Color Sampler's sampler.
fn capture(app: &mut PhotocraftApp, menu: &mut CanvasToolMenu, doc: [f64; 2], point: Option<(PathRef, BezierHit)>) {
    menu.has_selection = app.session.active().is_some_and(|s| s.doc.selection.is_some());
    menu.path_name = crate::vector_ui::active_path_name(app);
    menu.path_saved = crate::vector_ui::active_path_is_saved(app);
    menu.has_path = menu.path_name.is_some() || pen_pending(app);
    if menu.tool == Tool::DirectSelection && menu.has_path {
        menu.point = point.and_then(|(target, hit)| direct_point_at(app, menu, doc, target, hit));
        menu.direct_points = DirectPointMenuOwner::capture(app, menu);
    } else if point_menu(menu.tool) && menu.has_path {
        menu.point = point.and_then(|(target, hit)| point_at(app, target, hit));
        // Add Anchor Point: the anchor the menu offers to delete is selected too (#12710).
        if menu.tool == Tool::AddAnchorPoint
            && menu.point.is_some()
            && let Some((target, BezierHit::Anchor { knot, .. })) = point
        {
            select_right_clicked_anchor(app, target, [knot.subpath, knot.knot]);
        }
    } else if menu.tool == Tool::Pen && menu.has_path {
        // The Pen's overlay reports the right-click's hit as the anchor tools' does; only the
        // cases `pen_point_allowed` lets through head the menu with the entry (#12915, #27734).
        menu.point = point
            .filter(|(target, hit)| pen_point_allowed(app, *target, hit))
            .and_then(|(target, hit)| pen_point_at(app, target, hit).map(|entry| pen_shape_corner(app, target, hit, entry)));
    }
    menu.point_target = point.filter(|_| menu.point.is_some()).map(|(target, _)| target);
    menu.inside_selection = splits_at_selection(menu.tool) && selected_at(app, doc);
    menu.pixel_layer = app.session.active().is_some_and(|st| {
        st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Raster(_)) && !st.doc.is_background(l.id))
    });
    if menu.tool == Tool::ColorSampler {
        menu.sampler = crate::analysis::sampler_at(app, doc); // PLAN: assumed name `analysis::sampler_at` (tools-w53)
        menu.sampler_at = menu.sampler.and_then(|i| now_sampler_at(app, i));
    }
}

/// A view menu row: the View menu's item, which asks the canvas for its own command when the row is one (zoom, fit,
/// 100%: the command its chord fires, zooming about the centre).
fn choose_view(app: &mut PhotocraftApp, ctx: &Context, command: &str) -> Result<(), String> {
    crate::menus::invoke(app, ctx, command, json!({})).map(|_| ())
}

/// Runs a row of the open menu and closes it.
pub fn choose(app: &mut PhotocraftApp, ctx: &Context, command: &str) {
    // The layer and brush-mode menus pick by id; the brush-mode menu reads itself while open.
    match app.ui.canvas_tool_menu.as_ref().map(|m| &m.kind) {
        Some(MenuKind::BrushMode { .. }) => {
            match crate::brush_mode_menu::find(app, command) {
                Ok(item) => crate::brush_mode_menu::choose(app, item),
                Err(e) => app.ui.status = e,
            }
            return;
        }
        Some(MenuKind::Layers { isolate, .. }) => {
            if *isolate && command == crate::layer_pick_ui::ISOLATE {
                crate::layer_pick_ui::isolate(app);
            } else if let Some(layer) = command.strip_prefix(crate::layer_pick_ui::ROW).and_then(|n| n.parse::<u64>().ok()) {
                crate::layer_pick_ui::choose(app, layer);
            }
            return;
        }
        _ => {}
    }
    let Some(menu) = app.ui.canvas_tool_menu.take() else { return };
    if !available(app, &menu, command) {
        return;
    }
    let result = if is_point(&menu, command) {
        run_point(app, &menu)
    } else {
        match &menu.kind {
            MenuKind::Crop { .. } => choose_crop(app, &menu, command),
            // Crop is Enter's commit, Cancel is Esc's; `available` already turned away any other id.
            MenuKind::PerspectiveCrop => {
                match command {
                    PCROP_COMMIT => crate::perspective_crop_ui::apply(app),
                    PCROP_CANCEL => crate::perspective_crop_ui::cancel(app),
                    _ => {}
                }
                Ok(())
            }
            MenuKind::Guide => choose_guide(app, ctx, command),
            MenuKind::Pasteboard => choose_pasteboard(app, &menu, command),
            MenuKind::View => choose_view(app, ctx, command),
            MenuKind::TypeEdit { .. } if is_spelling(&menu, command) => choose_spelling(app, &menu, command),
            MenuKind::TypeEdit { .. } | MenuKind::TypeLayer { .. } => choose_type(app, ctx, command, matches!(menu.kind, MenuKind::TypeEdit { .. })),
            MenuKind::Layers { .. } | MenuKind::BrushMode { .. } => Ok(()),
            // The shape menu's path rows run as the Pen's; its layer rows as the menu bar's, below.
            MenuKind::Tool if path_menu(menu.tool) || (shape_tool_menu(menu.tool) && !shape_layer_row(command)) => choose_pen(app, ctx, &menu, command),
            MenuKind::Tool if sampler_menu(&menu) => {
                let (id, params) = engine_call(app, &menu, command);
                app.run(&id, params).map(|_| ())
            }
            MenuKind::Tool if is_eyedropper(&menu) => choose_eyedropper(app, ctx, &menu, command),
            MenuKind::Tool if is_wand(&menu) && is_wand_row(command) => choose_wand(app, ctx, command),
            // A Patch mode row sets the options bar's Source / Destination choice (#12122).
            MenuKind::Tool if patch_mode(command).is_some() => {
                app.ui.tool_options.patch_mode = patch_mode(command).unwrap_or("source").into();
                Ok(())
            }
            // Photoshop's Make Work Path… asks for the tolerance first.
            MenuKind::Tool if command == "select.toWorkPath" => {
                pen_dialogs::open(app, command, "");
                Ok(())
            }
            MenuKind::Tool => choose_tool_command(app, ctx, &menu, command),
        }
    };
    if let Err(e) = result {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The Magic Wand's own rows (#11783): the sizes, the selection-mode rows and Grow / Similar.
fn is_wand_row(command: &str) -> bool {
    wand_size(command).is_some() || matches!(command, WAND_ADD | WAND_SUBTRACT | WAND_INTERSECT | "select.grow" | "select.similar")
}

/// A Magic Wand row of [`is_wand_row`]: a size sets the Sample Size and a selection-mode row the
/// mode, both shared with the options bar; Grow / Similar run with the wand's Tolerance and Sample
/// All Layers.
fn choose_wand(app: &mut PhotocraftApp, ctx: &Context, command: &str) -> Result<(), String> {
    if let Some(size) = wand_size(command) {
        app.ui.tool_options.magic_wand_sample_size = size;
        return Ok(());
    }
    let mode = match command {
        WAND_ADD => 1,
        WAND_SUBTRACT => 2,
        WAND_INTERSECT => 3,
        _ => {
            let o = &app.ui.tool_options;
            let p = json!({"tolerance": o.magic_wand_tolerance, "sampleAllLayers": o.sample_all.magic_wand});
            // Through `invoke`, as every other row runs, so the command palette lists it among the recent commands (#13058).
            return crate::menus::invoke(app, ctx, command, p).map(|_| ());
        }
    };
    app.ui.tool_options.set_selection_mode(Tool::MagicWand, mode);
    Ok(())
}

/// Selects the user or auto slice under `doc` onto a Slice tool menu. `false` for a slice tool with
/// no slice there, on a layer-based slice, or with View › Lock Slices on (both not measured: no
/// menu opens and the selection stays, as before the menu existed), so the caller opens nothing;
/// `true` for every other tool.
fn take_slice(app: &mut PhotocraftApp, menu: &mut CanvasToolMenu, tool: Tool, doc: [f64; 2]) -> bool {
    if !matches!(tool, Tool::Slice | Tool::SliceSelect) {
        return true;
    }
    if app.session.slices_locked() {
        return false;
    }
    let Some(number) = crate::slice_ui::slice_at(app, doc) else { return false };
    if crate::slice_ui::is_layer_slice(app, number) || !crate::slice_ui::select_for_menu(app, number) {
        return false;
    }
    menu.in_slice = Some(number);
    menu.in_slice_at = app.session.active().map(|st| (st.doc.id.0, st.revision));
    true
}

/// A tool menu's shared row. Slice Options and Divide Slice ask first. The other slice rows run on
/// the slice the menu opened on ([`engine_call`]), selected again so a later change of the
/// selection cannot retarget the row. Every other tool menu runs with `{}`.
fn choose_tool_command(app: &mut PhotocraftApp, ctx: &Context, menu: &CanvasToolMenu, command: &str) -> Result<(), String> {
    if !slice_tool_menu(menu) {
        return crate::menus::invoke(app, ctx, command, json!({})).map(|_| ());
    }
    if matches!(command, "slice.set" | "slice.divide") {
        return choose_slice_dialog(app, menu, command);
    }
    let number = menu.in_slice.ok_or_else(|| "no slice".to_string())?;
    if !crate::slice_ui::select_for_menu(app, number) {
        return Err("no such slice".into());
    }
    let (id, params) = engine_call(app, menu, command);
    let done = crate::menus::invoke(app, ctx, &id, params)?;
    // The command's slice stays selected (none after a delete): a new stacking order can renumber overlapping slices.
    crate::slice_ui::select_stored(app, done.get("slice").and_then(Value::as_u64));
    Ok(())
}

/// Opens Slice Options or Divide Slice for the slice the menu opened on. The dialog's OK runs the
/// engine command; opening it changes nothing.
fn choose_slice_dialog(app: &mut PhotocraftApp, menu: &CanvasToolMenu, command: &str) -> Result<(), String> {
    let number = menu.in_slice.ok_or_else(|| "no slice".to_string())?;
    if !crate::slice_ui::select_for_menu(app, number) {
        return Err("no such slice".into());
    }
    match command {
        "slice.set" => crate::slice_ui::open_options(app).map(|_| ()),
        "slice.divide" => crate::slice_ui::open_divide(app).map(|_| ()),
        _ => Err("not a slice dialog".into()),
    }
}

/// An Eyedropper row (#11747): a size sets the Sample Size (shared with the options bar); a Copy
/// Color row puts the colour read at the right-click on the clipboard, as the Color panel's menu
/// does. Neither touches the foreground colour or the history.
fn choose_eyedropper(app: &mut PhotocraftApp, ctx: &Context, menu: &CanvasToolMenu, command: &str) -> Result<(), String> {
    if let Some(size) = eyedropper_size(command).and_then(craft::color_ui::ui::SampleSize::from_pixels) {
        app.ui.tool_options.eyedropper.size = size;
        return Ok(());
    }
    let rgb = menu.color.ok_or("No colour under the pointer")?;
    use craft::color_ui::ui::{ColorPanelAction, ColorPanelCommand, ColorPanelMenu, ColorPanelState};
    let copy = if command == EYEDROPPER_COPY_HTML { ColorPanelCommand::CopyHtml } else { ColorPanelCommand::CopyHex };
    let color = craft::theme::Srgba::rgb(rgb[0], rgb[1], rgb[2]);
    if let Some(ColorPanelAction::Copy(text)) = ColorPanelMenu::run_command(&mut ColorPanelState::default(), copy, color) {
        ctx.copy_text(text);
    }
    Ok(())
}

/// A spelling row: replace the word under the pointer (the caret lands after the replacement),
/// ignore it for the rest of the run, or add it to the user dictionary.
fn choose_spelling(app: &mut PhotocraftApp, menu: &CanvasToolMenu, command: &str) -> Result<(), String> {
    if command == SPELLING_IGNORE_ALL {
        if let MenuKind::TypeEdit { spelling: Some(sp), .. } = &menu.kind {
            crate::type_tool::ignore_all(app, &sp.word);
        }
        return Ok(());
    }
    let (id, params) = engine_call(app, menu, command);
    let result = app.run(&id, params)?;
    if let Some(end) = result["end"].as_u64().map(|e| e as usize)
        && let Some(e) = app.ui.text_edit.as_mut()
    {
        (e.caret, e.anchor) = (end, end);
    }
    Ok(())
}

/// A type row. The live edit uses its own history key and accepts clipboard text in the Type editor.
fn choose_type(app: &mut PhotocraftApp, ctx: &Context, command: &str, editing: bool) -> Result<(), String> {
    let format_edit = editing && (matches!(command, FAUX_BOLD | FAUX_ITALIC | PASTE_TEXT_ATTRIBUTES) || command.starts_with("type.antiAlias."));
    if (format_edit || (editing && command == "edit.paste")) && crate::type_tool::active_edit(app).is_none() {
        return Err(tl!("No active type edit").into());
    }
    let runs_before = (editing && command == PASTE_TEXT_ATTRIBUTES).then(|| crate::type_tool::insertion_style::edit_char_runs(app)).flatten();
    match command {
        FAUX_BOLD | FAUX_ITALIC => {
            let bold = command == FAUX_BOLD;
            let on = !type_checked(app, command);
            // While editing, the selection's characters are styled; over a committed type layer
            // the same run takes the whole layer, which is what formatting_params scopes to with
            // no selection (#12043). Route through `apply_to_target` so the faux toggle is also
            // kept for new type (#26425), matching the Character panel and menu.
            let key = if bold { "fauxBold" } else { "fauxItalic" };
            crate::type_tool::apply_to_target(app, json!({ key: on }))?;
        }
        "edit.paste" if editing => {
            if !crate::type_tool::paste_from_menu(ctx) {
                return Err(tl!("The Type editor could not paste").into());
            }
        }
        // #19578: apply copied character attributes to the selection without changing characters, and the copied
        // paragraph's to every paragraph it touches or the caret's (#28246); the edit stays live and coalesces into
        // the edit session's history state.
        PASTE_TEXT_ATTRIBUTES if editing => {
            let mut p = crate::type_tool::formatting_params(app).ok_or("No type to format")?;
            // Text without attributes (#28245) changes nothing, the edit's history name included. A bare caret takes
            // the copied paragraph's attributes for its paragraph (#28246), and the characters typed next the style.
            let Some((style, paragraph)) = crate::type_tool::insertion_style::copied_attributes(app)? else { return Ok(()) };
            if let Some([start, end]) = crate::type_tool::selected_range(app) {
                p["range"] = json!([start, end]);
                p["style"] = pasted_char_style_json(&style);
                if let Some(paragraph) = &paragraph {
                    p["paragraph"] = photocraft_engine::type_cmds::pasted_paragraph(paragraph);
                }
                crate::type_tool::insertion_style::run_keeping_caret_style(app, PASTE_TEXT_ATTRIBUTES, p)?;
            } else {
                // The copied paragraph's attributes go to the caret's paragraph (#28246).
                let mut changed = false;
                if let Some(paragraph) = &paragraph {
                    changed = true;
                    let caret = app.ui.text_edit.as_ref().map_or(0, |e| e.caret);
                    p["range"] = json!([caret, caret]);
                    p["paragraph"] = photocraft_engine::type_cmds::pasted_paragraph(paragraph);
                    crate::type_tool::insertion_style::run_keeping_caret_style(app, PASTE_TEXT_ATTRIBUTES, p)?;
                }
                // #28247: the copied style waits for the characters typed next; no existing character changes.
                changed |= crate::type_tool::insertion_style::paste_attributes_at_caret(app)?;
                if !changed {
                    // Nothing in the document changed: no history step to name.
                    return Ok(());
                }
            }
        }
        // #19575: Clear deletes the selected characters as the Delete key does; the edit stays live.
        EDIT_CLEAR if app.ui.text_edit.is_some() => clear_selected_text(app)?,
        // #19579: the alternates popup under the selection; the edit stays live.
        SHOW_ALTERNATES if app.ui.text_edit.is_some() => crate::type_tool::show_for_selection(app)?,
        _ => {
            let mut params = json!({});
            if ENDS_TYPE_EDIT.contains(&command) {
                // Ending the edit deletes a new layer left empty and selects a neighbour, so name the edited
                // layer first: the command then refuses instead of changing the neighbour.
                if let Some(layer) = type_row_layer(app) {
                    params["layer"] = json!(layer);
                }
                crate::type_tool::commit(app);
            }
            crate::menus::invoke(app, ctx, command, params)?;
        }
    }
    if format_edit {
        crate::type_tool::name_edit_history(app);
    }
    // #28249: a paste that left the formatting as it was (the revision still advances) keeps Edit > Undo's name.
    if runs_before.is_some_and(|before| crate::type_tool::insertion_style::edit_char_runs(app).is_some_and(|after| after != before)) {
        crate::type_tool::insertion_style::name_attributes_paste(app);
    }
    Ok(())
}

/// Whether Paste Text Attributes may run, for its right-click row and its Edit › Paste Special row (#29697). Not while a
/// type mask is edited, whose right-click menu has no such row, nor while a job holds the document.
pub(crate) fn paste_text_attributes_enabled(app: &PhotocraftApp) -> bool {
    crate::type_tool::active_edit(app).is_some_and(|ed| !ed.mask)
        && crate::type_tool::insertion_style::paste_attributes_enabled(app)
        && app.session.is_enabled(PASTE_TEXT_ATTRIBUTES)
}

/// Paste Text Attributes from Edit › Paste Special: what the right-click row does (#29697).
pub(crate) fn paste_text_attributes(app: &mut PhotocraftApp, ctx: &Context) -> Result<(), String> {
    let pasted = choose_type(app, ctx, PASTE_TEXT_ATTRIBUTES, true);
    // The menu bar took the keyboard; typing goes on in the edit, also after a refusal.
    crate::type_tool::focus_editor(ctx);
    pasted
}

/// Paste Text Attributes from its key (#28244): what the right-click row does, and nothing while the clipboard holds
/// no text or no copied text is known. A host that cannot tell what the clipboard holds (the web build) knows only the
/// app's own copies.
pub(crate) fn paste_text_attributes_key(app: &mut PhotocraftApp, ctx: &Context) -> Result<(), String> {
    // The key asks the clipboard anew: another application may have copied while this window kept the focus.
    crate::menus::forget_clipboard_kinds(ctx);
    if !crate::menus::type_edit_paste_enabled(app) || app.ui.styled_text_clipboard.as_ref().is_none_or(|c| c.text.is_empty()) {
        return Ok(());
    }
    choose_type(app, ctx, PASTE_TEXT_ATTRIBUTES, true)
}

/// Deletes the running edit's selected characters, one `type.edit` in the edit's history state.
fn clear_selected_text(app: &mut PhotocraftApp) -> Result<(), String> {
    let [start, end] = crate::type_tool::selected_range(app).ok_or_else(|| tl!("No characters are selected").to_string())?;
    let layer = photocraft_doc::LayerId(app.ui.text_edit.as_ref().ok_or_else(|| tl!("No text is being edited").to_string())?.layer);
    use craft::text::ui::editor::{EditKind, TextEditorHost};
    let cleared = crate::type_tool::LayerHost::new(app, layer).replace(start..end, "", EditKind::Deleted).is_some();
    if cleared { Ok(()) } else { Err(app.ui.status.clone()) }
}

/// Serializes a copied `CharStyle` for `type.pasteTextAttributes`, dropping imported metrics
/// outside the command's accepted bounds so the rest of the style still applies.
fn pasted_char_style_json(style: &photocraft_doc::text::CharStyle) -> serde_json::Value {
    use photocraft_doc::text::{Caps, FontBaseline, Kerning};
    let rgb = style.color.to_rgb();
    let mut obj = json!({
        "font": style.font_family,
        "weight": style.weight,
        "italic": style.italic,
        "size": style.size_pt,
        "color": [rgb[0], rgb[1], rgb[2], style.color.alpha],
        "tracking": style.tracking,
        "tsume": f64::from(style.tsume) * 100.0,
        "baselineShift": style.baseline_shift_pt,
        "horizontalScale": style.horizontal_scale * 100.0,
        "verticalScale": style.vertical_scale * 100.0,
        "underline": style.underline,
        "strikethrough": style.strikethrough,
        "fauxBold": style.faux_bold,
        "fauxItalic": style.faux_italic,
        "ligatures": style.ligatures,
        "discretionaryLigatures": style.discretionary_ligatures,
        "features": style.features.iter().map(|f| (f.tag.clone(), json!(f.value))).collect::<serde_json::Map<_, _>>(),
        "variations": style.variations.iter().map(|v| (v.axis.clone(), json!(v.value))).collect::<serde_json::Map<_, _>>(),
        "language": style.language.as_ref().map_or(serde_json::Value::Null, |lang| json!(lang)),
        "digits": crate::panels::type_panels_ui::style_options::digit_name(style.digits),
    });
    if !style.font_style.is_empty() {
        obj["fontStyle"] = json!(style.font_style);
    }
    if let Some(face) = &style.postscript_name {
        obj["postscriptName"] = json!(face);
    }
    obj["leading"] = match style.leading_pt {
        Some(pt) => json!(pt),
        None => json!("auto"),
    };
    obj["kerning"] = match style.kerning {
        Kerning::Optical => json!("optical"),
        Kerning::Off => json!(style.kern),
        Kerning::Metrics => json!("metrics"),
    };
    obj["caps"] = json!(match style.caps {
        Caps::AllCaps => "all",
        Caps::SmallCaps => "small",
        Caps::Normal => "normal",
    });
    obj["baseline"] = json!(match style.baseline {
        FontBaseline::Superscript => "superscript",
        FontBaseline::Subscript => "subscript",
        FontBaseline::Normal => "normal",
    });
    for key in ["size", "tracking", "tsume", "leading", "baselineShift", "horizontalScale", "verticalScale", "kerning"] {
        let Some(value) = obj.get(key).cloned() else { continue };
        let probe = json!({ key: value });
        let refused = photocraft_engine::type_cmds::check_size_tracking(&probe).is_err() || photocraft_engine::type_cmds::check_kerning(&probe).is_err();
        if refused && let Some(map) = obj.as_object_mut() {
            map.remove(key);
        }
    }
    obj
}

/// Whether the open menu lists a row running `command`.
fn listed(menu: &CanvasToolMenu, command: &str) -> bool {
    rows(menu).iter().flatten().any(|(_, id)| *id == command)
}

/// What a path row reports when there is no path it can act on.
const NO_PATH: &str = "No path is available for this action";

fn choose_pen(app: &mut PhotocraftApp, ctx: &Context, menu: &CanvasToolMenu, command: &str) -> Result<(), String> {
    let tool_points = matches!(menu.tool, Tool::AddAnchorPoint | Tool::DeleteAnchorPoint) && crate::vector_ui::free_transform_points(app);
    if command == "path.transform" && (tool_points || direct_menu_subpath(menu).is_some()) {
        // Use the same selected-anchor box and commit as Ctrl+T (#13209), not the Pen's
        // whole-path numeric transform dialog.
        return crate::menus::invoke(app, ctx, "edit.freeTransform", json!({})).map(|_| ());
    }
    if command == "select.isolateLayers" {
        crate::menus::invoke(app, ctx, command, json!({}))?;
        return Ok(());
    }
    if command == "paint.symmetryDisable" {
        app.run(command, json!({}))?;
        return Ok(());
    }
    // The shape menu's fill rows act on the active layer, not on a path. Over a pixel layer, where
    // they stay live (#13705; not for the Ellipse and the Line in Path mode, #33967), there is no path
    // to name: they run as they are, and the command reports the layer it can't use, as New Guides
    // From Shape does there.
    if shape_tool_menu(menu.tool) && matches!(command, "path.style.copyFill" | "path.style.pasteFill") {
        app.run(command, json!({}))?;
        return Ok(());
    }
    let pending = pen_pending(app);
    let pending_layer = pending && (app.ui.tool_options.vector_mode == craft::draw::ui::VectorMode::Shape || app.ui.vector_mask_target);
    if pending && !crate::vector_ui::pen_commit(app, false) {
        return Err(app.ui.status.clone());
    }
    let name =
        if pending { Some(if pending_layer { "layer" } else { "work" }.to_string()) } else { menu.path_name.clone() }.ok_or_else(|| NO_PATH.to_string())?;
    // Only a saved path can be the clipping path. The row is also enabled over a shape layer or vector mask with no
    // saved path selected (#27723), whose own path the dialog's OK could only refuse.
    if command == "path.clippingPath.set" && !targets_saved_path(menu) {
        return Err(NO_PATH.to_string());
    }
    // Fill Subpath…, Stroke Subpath… and Make Selection… act on the selected components only (#13289, #29267); Fill
    // and Stroke also on the subpaths with selected anchors (#33081) and on the shape the Ellipse or the Line drew
    // last (#33967). Make Selection… takes a path that is selected whole as the path itself, inversion included.
    if matches!(command, "path.fill" | "path.stroke" | "path.toSelection")
        && !pending
        && let Some(subpaths) = selected_subpaths(app, menu, command)
        && !(command == "path.toSelection" && is_whole_path(app, menu, &subpaths))
    {
        pen_dialogs::open_subpaths(app, command, &name, &subpaths, menu.path_saved);
        return Ok(());
    }
    match command {
        // A shape layer's path is the shape: as in the Paths panel, Delete Path deletes the active layer (#27737).
        "path.delete" if name == "layer" && !menu.path_saved && two_shape_layers(app, menu) => {
            let id = app.session.active().and_then(|st| st.active_layer).ok_or_else(|| "No path is available for this action".to_string())?;
            app.run("layer.delete", json!({"layer": id.0}))?;
        }
        "edit.defineCustomShape" | "path.toSelection" | "path.fill" | "path.stroke" | "path.clippingPath.set" | "path.transform" => {
            pen_dialogs::open_target(app, command, &name, !pending && menu.path_saved);
        }
        // The engine refuses these with no layer named unless two or more shape layers are selected and nothing
        // else (#18450), but the row is enabled for one shape layer with several components, whatever else is
        // selected: name that layer, which sets the operation of its components. Only a selection of shape
        // layers alone is merged, as before.
        c if c.starts_with("layer.combineShapes.") => {
            let st = app.session.active();
            let merges = st.is_some_and(|st| {
                let selected = st.selected_layers();
                selected.len() > 1 && selected.iter().all(|id| st.doc.layer(*id).is_some_and(|l| matches!(l.content, LayerContent::Shape(_))))
            });
            let only = st.filter(|_| !merges).and_then(|st| st.active_layer);
            app.run(command, only.map_or(json!({}), |id| json!({"layer": id.0})))?;
        }
        _ => {
            // The path name goes only to the commands whose doc takes one (Copy Fill and the
            // other style rows work on the shape layer and take no parameters).
            let takes_name =
                photocraft_engine::commands::find(command).and_then(photocraft_engine::param_schema::of).is_none_or(|p| p.open() || p.has_key("name"));
            app.run(command, if takes_name { json!({"name": name}) } else { json!({}) })?;
        }
    }
    Ok(())
}

/// Closes the open menu once what it was opened for is gone: the tool changed (`under` while
/// Space holds the Hand), the text edit it listed ended (or began, for the type layer menu), the
/// crop is no longer pending, the sampler it names moved, the document the slice menu read its
/// slice from changed, or another document became active (the
/// menu belongs to the one it was opened on, #12359). A type layer menu follows its layer's
/// text shape, which a Convert or its Undo changes while the menu is open (#12043 review).
pub fn close_stale(app: &mut PhotocraftApp) {
    let Some(menu) = app.ui.canvas_tool_menu.as_ref() else { return };
    let stale = app.ui.tool != menu.under.unwrap_or(menu.tool)
        || !opened_here(app, menu)
        || !target_current(app, menu)
        || match &menu.kind {
            MenuKind::TypeEdit { .. } => app.ui.text_edit.is_none(),
            MenuKind::TypeLayer { .. } => app.ui.text_edit.is_some(),
            MenuKind::Crop { .. } => !crate::crop_ui::pending(app),
            MenuKind::PerspectiveCrop => crate::perspective_crop_ui::quad(app).is_none(),
            MenuKind::Tool => (sampler_menu(menu) && !sampler_current(app, menu)) || (slice_tool_menu(menu) && !slice_current(app, menu)),
            _ => false,
        };
    let type_layer = matches!(menu.kind, MenuKind::TypeLayer { .. });
    if stale {
        app.ui.canvas_tool_menu = None;
        return;
    }
    if type_layer {
        let fresh = active_type_shape(app);
        if let Some(MenuKind::TypeLayer { shape }) = app.ui.canvas_tool_menu.as_mut().map(|m| &mut m.kind) {
            *shape = fresh;
        }
    }
}

/// The rows of `menu` for the framework menu, each row's id the command [`choose`] takes: the
/// spelling suggestions, the crop rows, the point entry, then the table's rows. The layer menu is
/// `layer_pick_ui::entries`, the brush-mode menu `brush_mode_menu::entries`.
pub fn entries(app: &PhotocraftApp, menu: &CanvasToolMenu) -> Vec<Entry<String>> {
    // These two list their own rows, past `entry_enabled`: grey them on another document too (#12359).
    let here = opened_here(app, menu);
    let own = match &menu.kind {
        MenuKind::Layers { layers, depth, isolate } => {
            Some(crate::layer_pick_ui::entries(layers, depth, *isolate, app.session.active().and_then(|s| s.active_layer).map(|l| l.0)))
        }
        MenuKind::BrushMode { plain } => Some(crate::brush_mode_menu::entries(app, menu.tool, *plain)),
        _ => None,
    };
    if let Some(rows) = own {
        return if here { rows } else { rows.into_iter().map(|e| e.enabled(false)).collect() };
    }
    let mut out = Vec::new();
    let spelling = spelling_rows(menu);
    for (label, command) in &spelling {
        let text = if spelling_label_is_ui(command) { tl!(label).to_string() } else { label.clone() };
        out.push(Entry::new(command.clone(), text).enabled(entry_enabled(app, menu, command)));
    }
    if !spelling.is_empty() {
        out.push(Entry::separator());
    }
    for row in crop_rows(app, menu) {
        let Some((label, command)) = row else {
            out.push(Entry::separator());
            continue;
        };
        let mut entry = Entry::new(command.clone(), label).enabled(entry_enabled(app, menu, &command)).checked(mode_checked(app, menu, &command));
        // The overlay rows carry their own glyph (#10889); the rest stay text-only.
        if let Some(kind) = command.strip_prefix(CROP_OVERLAY).and_then(from_serde_id::<craft::behavior::geometry::CropGuide>) {
            entry = entry.icon(guide_icon(kind));
        }
        out.push(entry);
    }
    if let Some((command, ..)) = &menu.point {
        out.push(Entry::new(command.clone(), point_label(command)).enabled(available(app, menu, command)));
        out.push(Entry::separator());
    }
    for row in rows(menu) {
        let Some((label, command)) = *row else {
            out.push(Entry::separator());
            continue;
        };
        let shown = row_label(app, menu, label, command);
        // The same label as Edit › Fade (#13803).
        let text = if shown == "Fade…" {
            crate::menus::fade_label(app)
        } else if command == "filter.lastFilter" {
            // The name of the filter it repeats, as Filter › Last Filter reads (#30205).
            crate::menus::last_filter_label(app)
        } else {
            match shown {
                // Spelled out so `cargo xtask i18n-coverage` lists the new label.
                "Free Transform Points" => tl!("Free Transform Points"),
                "Delete Vector Mask" => tl!("Delete Vector Mask"),
                "Fill Subpath…" => tl!("Fill Subpath…"),
                "Fill Subpaths…" => tl!("Fill Subpaths…"),
                "Stroke Subpath…" => tl!("Stroke Subpath…"),
                "Stroke Subpaths…" => tl!("Stroke Subpaths…"),
                "Rasterize Vector Mask" => tl!("Rasterize Vector Mask"),
                "Shape Layer Via Copy" => tl!("Shape Layer Via Copy"),
                "Shape Layer Via Cut" => tl!("Shape Layer Via Cut"),
                // `layer_menu_ui::layer_count_label`'s labels, likewise (#12358).
                "Duplicate Layer…" => tl!("Duplicate Layer…"),
                "Delete Layer" => tl!("Delete Layer"),
                "Duplicate Layers…" => tl!("Duplicate Layers…"),
                "Delete Layers" => tl!("Delete Layers"),
                "Rasterize Layers" => tl!("Rasterize Layers"),
                "Hide Contextual Task Bar" => tl!("Hide Contextual Task Bar"),
                "Show Contextual Task Bar" => tl!("Show Contextual Task Bar"),
                // Spelled out so `cargo xtask i18n-coverage` lists the slice menu's labels.
                "Delete Slice" => tl!("Delete Slice"),
                "Edit Slice Options…" => tl!("Edit Slice Options…"),
                "Promote to User Slice" => tl!("Promote to User Slice"),
                "Combine Slices" => tl!("Combine Slices"),
                "Divide Slice…" => tl!("Divide Slice…"),
                "Bring to Front" => tl!("Bring to Front"),
                "Bring Forward" => tl!("Bring Forward"),
                "Send Backward" => tl!("Send Backward"),
                "Send to Back" => tl!("Send to Back"),
                key => tl!(key),
            }
            .to_string()
        };
        out.push(Entry::new(command.to_string(), text).enabled(entry_enabled(app, menu, command)).checked(mode_checked(app, menu, command)));
    }
    out
}

/// A canvas menu request: the tool host's [`ContextRequest`], or a right drag the host no longer reports.
#[derive(Clone, Copy)]
struct Asked {
    at: Pos2,
    mods: Mods,
    momentary: Option<MomentaryTool>,
    source: ContextSource,
}

impl From<ContextRequest> for Asked {
    fn from(request: ContextRequest) -> Self {
        Asked { at: request.at, mods: request.mods, momentary: request.momentary, source: request.source }
    }
}

/// A secondary press the tool did not take that came up after moving past the click distance. The tool host asks for
/// the canvas menu only when such a press ends as a click; a right press here opens the menu however far it moved
/// before the button came up (a high-DPI mouse's click, a drag that ends elsewhere). A press the tool or a stand-in
/// took ran a gesture and asks for nothing; one made with a momentary tool held, or with another modifier held (the
/// colour HUD's Shift+Alt drag), keeps the host's click rule. The two menu gestures count as plain here: the layer list
/// of Cmd (Ctrl) and the brush mode menu of Shift open after a move too, as a tablet's pen moves while it presses
/// (#35777).
fn refused_secondary_drag(ctx: &Context, app: &PhotocraftApp, canvas: &CanvasOutput, host: &ToolHostResponse) -> Option<Asked> {
    let PressPhase::Release { start, pos, click: false, .. } = canvas.press.phase else { return None };
    if start.button != PointerButton::Secondary {
        return None;
    }
    // What the press was when it went down picks the menu, not the state when the button comes up: Shift let go of
    // for Cmd during the drag still opens the brush mode menu, a momentary key let go of first still counts, and a
    // press the tool took in any pass asks for nothing (#35777). A press whose going down this canvas didn't see (its
    // press and release in one pass) is read from this pass.
    let press = secondary_press(ctx, canvas, start.time).unwrap_or_else(|| SecondaryPress {
        time: start.time.to_bits(),
        mods: event_mods(ctx),
        momentary: app.canvas_tools.momentary.held().is_some(),
        taken: false,
    });
    let mods = press.mods;
    let tool = app.ui.tool;
    let layer_list = mods.cmd && !mods.alt && !mods.shift && crate::layer_pick_ui::is_gesture(tool, mods);
    let menu = mods == Mods::NONE || layer_list || crate::brush_mode_menu::is_gesture(tool, mods);
    let refused = menu && !press.taken && host.gesture.is_none() && !press.momentary && app.canvas_tools.momentary.held().is_none();
    refused.then_some(Asked { at: pos, mods, momentary: None, source: ContextSource::Pointer })
}

/// A right press on a canvas, as it was when the button went down, kept for [`refused_secondary_drag`].
#[derive(Clone, Copy)]
struct SecondaryPress {
    /// The press's `PressStart::time`, as bits.
    time: u64,
    /// The modifiers the button event carried.
    mods: Mods,
    /// A momentary tool was held.
    momentary: bool,
    /// The tool took the press in some pass: it ran a gesture, so the press asks for no menu.
    taken: bool,
}

fn secondary_press_key(canvas: &CanvasOutput) -> egui::Id {
    canvas.response.id.with("secondary press")
}

/// The modifiers of this pass's button event, else the ones held now.
fn event_mods(ctx: &Context) -> Mods {
    let frame = craft::ui::runtime::pointer::frame(ctx);
    frame.press_mods.unwrap_or(frame.mods)
}

/// Keeps a right press as it was when it went down, and marks it taken in any pass of it where the tool runs a gesture.
fn note_secondary_press(ctx: &Context, app: &PhotocraftApp, canvas: &CanvasOutput, host: &ToolHostResponse) {
    let Some(start) = canvas.press.phase.start().filter(|start| start.button == PointerButton::Secondary) else { return };
    let key = secondary_press_key(canvas);
    let taken = host.gesture.is_some();
    if matches!(canvas.press.phase, PressPhase::Down { .. }) {
        let press = SecondaryPress { time: start.time.to_bits(), mods: event_mods(ctx), momentary: app.canvas_tools.momentary.held().is_some(), taken };
        ctx.data_mut(|data| data.insert_temp(key, press));
    } else if taken && let Some(mut press) = secondary_press(ctx, canvas, start.time) {
        press.taken = true;
        ctx.data_mut(|data| data.insert_temp(key, press));
    }
}

/// The right press of `time`, if this canvas saw it go down.
fn secondary_press(ctx: &Context, canvas: &CanvasOutput, time: f64) -> Option<SecondaryPress> {
    ctx.data(|data| data.get_temp::<SecondaryPress>(secondary_press_key(canvas))).filter(|press| press.time == time.to_bits())
}

/// Takes an ordinary Eyedropper right-click in another document's tile without changing the active document.
fn eyedropper_inactive_tile(app: &mut PhotocraftApp, canvas: &CanvasOutput, request: Asked) -> bool {
    if request.source != ContextSource::Pointer
        || request.mods != Mods::NONE
        || !matches!(canvas.press.phase, PressPhase::Release { start, click: true, .. } if start.button == PointerButton::Secondary)
    {
        return false;
    }
    // Only another document's pane samples without a menu: on the active document's other view the Eyedropper menu
    // opens, as on the active tile (#16893).
    let Some((key, idx)) =
        crate::canvas::document_area::inactive_tiled_view(app, canvas.response.id).filter(|&(_, idx)| app.session.active_index() != Some(idx))
    else {
        return false;
    };
    // Once the inactive tile owns the click, an unavailable sample must not open a menu for the active document.
    let Some(space) = canvas.space.as_ref().filter(|space| space.view.rect.contains(request.at)) else { return true };
    let point = space.view.to_doc(request.at);
    let size = app.session.documents()[idx].doc.size;
    if !(0.0..f64::from(size.width)).contains(&point.x) || !(0.0..f64::from(size.height)).contains(&point.y) {
        return true;
    }
    let Some(([r, g, b], inks)) = super::sampling::inactive_pick(app, key, [point.x, point.y]) else {
        app.ui.status = tl!("There is no color to sample at this point in this tile.").into();
        app.ui.status_error = true;
        return true;
    };
    let mut params = json!({"foreground": [r, g, b, 1.0]});
    if let Some(inks) = inks {
        params["foregroundCmyk"] = json!(inks);
    }
    let _ = app.run("tools.setColors", params);
    true
}

/// The view of the active document that the canvas `canvas` shows when it is not the document's front view.
fn other_view_of_active(app: &PhotocraftApp, canvas: egui::Id) -> Option<crate::state::ViewKey> {
    use crate::canvas::document_windows::{active_key, host_of, views_of};
    let active = active_key(app)?;
    views_of(app, active.doc).into_iter().find(|key| *key != active && host_of(app, *key).is_some_and(|host| host.canvas_id() == canvas))
}

/// Whether the canvas `canvas` shows the active document: its front view, or another view of it.
fn shows_active_document(app: &PhotocraftApp, canvas: egui::Id) -> bool {
    app.session.active_index().is_some_and(|idx| crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id() == canvas)
        || other_view_of_active(app, canvas).is_some()
}

/// Runs every pass of the canvas that owns the menu. Closes a menu whose reason is gone, opens the
/// one a request asks for (a secondary press the tool did not take, the Menu key, or a guide's
/// context request, or a secondary press on the Crop frame's overlay), and shows the open menu on the framework's menu layer at its press point, then
/// the Brush Preset picker. A pass applies only its own requests: `host.context`,
/// `guides.context` and `overlay_context` are this pass's, so a second pass in a frame opens nothing twice.
pub(crate) fn run(
    ui: &mut egui::Ui,
    app: &mut PhotocraftApp,
    canvas: &CanvasOutput,
    host: &ToolHostResponse,
    guides: Option<&GuidesOutput>,
    overlay_context: Option<(Pos2, Mods)>,
) {
    close_stale(app);
    if let Some((at, mods)) = overlay_context
        && let Some(view) = crate::canvas::document_display::active_view(app)
    {
        // The overlay takes the press the tool host would have reported, so the Space-held Hand's menu is picked here
        // the way the host picks it.
        let tool = if crate::hold_keys::reposition_held(app) { Tool::Hand } else { app.ui.tool };
        let doc = view.to_doc(at);
        open_at(app, tool, mods, at, [doc.x, doc.y], None);
    }
    note_secondary_press(ui.ctx(), app, canvas, host);
    let asked = host.context.map(Asked::from).or_else(|| refused_secondary_drag(ui.ctx(), app, canvas, host));
    if let Some(request) = asked {
        // The modifier that activates a held Zoom is part of the shortcut, so it cannot also
        // turn the Zoom context click into a layer picker. The selected Hand's own ⌘ and ⌥ zoom
        // holds no key: its right-click is routed like any other modified one.
        let key_held = app.canvas_tools.momentary.held().is_some() || craft::ui::runtime::keys::held(ui.ctx()).contains(&craft::keymap::Key::Space);
        let (tool, mods) = match request.momentary {
            Some(MomentaryTool::Hand) => (Some(Tool::Hand), request.mods),
            Some(MomentaryTool::ZoomIn | MomentaryTool::ZoomOut) if app.ui.tool != Tool::Hand || key_held => (Some(Tool::Zoom), Mods::NONE),
            Some(_) => (crate::layer_pick_ui::is_gesture(Tool::Zoom, request.mods).then_some(app.ui.tool), request.mods),
            None => (Some(app.ui.tool), request.mods),
        };
        if let Some(tool) = tool
            && !(tool == Tool::Eyedropper && request.momentary.is_none() && eyedropper_inactive_tile(app, canvas, request))
            // The press maps through the canvas it landed on: a second view of the active document shows another
            // zoom and centre than the front view (#16893).
            && let Some(view) = canvas.space.as_ref().map(|space| space.view).or_else(|| crate::canvas::document_display::active_view(app))
            && let doc = view.to_doc(request.at)
            // The slice menu reads the active document's slices, so a click on another document's tile (a pane the
            // press reached without activating its document) opens none and selects nothing. Its pasteboard menu
            // stays as it was.
            && !(matches!(tool, Tool::Slice | Tool::SliceSelect)
                && !shows_active_document(app, canvas.response.id)
                && !pasteboard_at(app, tool, [doc.x, doc.y]))
            && open_at_from(app, tool, mods, request.at, [doc.x, doc.y], None, Clicked { source: request.source, zoom: view.zoom, view: Some(view) })
            && let Some(key) = other_view_of_active(app, canvas.response.id)
            && let Some(menu) = app.ui.canvas_tool_menu.as_ref()
            && menu.tool == Tool::Eyedropper
            && menu.kind == MenuKind::Tool
        {
            // The Eyedropper's colour reads the Sample Size box at the zoom of the view that was clicked, not at
            // the front view's (#21700 review).
            let color = crate::canvas::sampling::composite_color_in_view(app, key, doc.x, doc.y);
            if let Some(menu) = app.ui.canvas_tool_menu.as_mut() {
                menu.color = color;
            }
        }
    }
    if let Some((_, at)) = guides.and_then(|g| g.context)
        && let Some(view) = crate::canvas::document_display::active_view(app)
    {
        let doc = view.to_doc(at);
        open(app, app.ui.tool, MenuKind::Guide, at, [doc.x, doc.y], None);
    }
    if let Some(menu) = app.ui.canvas_tool_menu.as_mut()
        && menu.canvas == egui::Id::NULL
    {
        menu.canvas = canvas.response.id;
    }
    if let Some(menu) = app.ui.canvas_tool_menu.clone()
        && menu.canvas == canvas.response.id
    {
        let list = entries(app, &menu);
        let mut open = true;
        let shown = Menu::new(tl!("Canvas menu").to_string())
            .opened_by(&canvas.response, Trigger::Manual)
            .anchor(Anchor::Point(Pos2::new(menu.pos[0], menu.pos[1])))
            .open(Bind::bound(&mut open))
            .pick(ui, &list);
        if let Some(command) = shown.picked {
            choose(app, &ui.ctx().clone(), &command);
        } else if !open || shown.closed.is_some() {
            app.ui.canvas_tool_menu = None;
        }
    }
    // The pickers open at a point of the canvas that was clicked, the active document's own one: another window or tile
    // would show them too, at the same point of its own (#16897).
    if app.session.active_index().is_some_and(|idx| crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id() == canvas.response.id) {
        crate::brush_picker::show_at(ui, app);
        crate::panels::preset_browser::show_shape_popover(ui, app);
        crate::gradient_ui::show_picker(ui, app);
    }
}

#[cfg(test)]
mod cam_menu_tests;
#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
#[path = "canvas_selection_menu_locked_and_adjustment_tests.rs"]
mod canvas_selection_menu_locked_and_adjustment_tests;
#[cfg(test)]
#[path = "canvas_selection_menu_mode_greying_tests.rs"]
mod canvas_selection_menu_mode_greying_tests;

#[cfg(test)]
#[path = "canvas_selection_menu_order_tests.rs"]
mod canvas_selection_menu_order_tests;
#[cfg(test)]
#[path = "type_edit_menu_rows_tests.rs"]
mod type_edit_menu_rows_tests;

#[cfg(test)]
mod patch_menu_tests;

#[cfg(test)]
#[path = "pasteboard_right_click_tools_tests.rs"]
mod pasteboard_right_click_tools_tests;

#[cfg(test)]
#[path = "../task_bar_pasteboard_entry_tests.rs"]
mod task_bar_pasteboard_entry_tests;

#[cfg(test)]
pub(crate) mod count_tests;

#[cfg(test)]
mod pen_anchor_row_tests;

#[cfg(test)]
mod pen_free_transform_label_tests;

#[cfg(test)]
mod pen_open_path_row_tests;

#[cfg(test)]
mod pen_untargeted_path_rows_tests;

#[cfg(test)]
#[path = "canvas_tool_menu/pen_shape_anchor_tests.rs"]
mod pen_shape_anchor_tests;

#[cfg(test)]
#[path = "canvas_tool_menu/shape_layer_rows_tests.rs"]
mod shape_layer_rows_tests;

#[cfg(test)]
#[path = "canvas_tool_menu/path_selection_states_tests.rs"]
mod path_selection_states_tests;

#[cfg(test)]
#[path = "canvas_tool_menu/path_selection_nothing_selected_tests.rs"]
mod path_selection_nothing_selected_tests;

#[cfg(test)]
mod make_selection_dialog_tests;

#[cfg(test)]
mod fill_path_fields_tests;

#[cfg(test)]
mod last_filter_row_tests;

#[cfg(test)]
mod make_selection_labels_tests;

#[cfg(test)]
mod make_selection_history_tests;

#[cfg(test)]
mod work_path_tolerance_tests;

#[cfg(test)]
mod fill_path_preserve_tests;

#[cfg(test)]
mod fill_path_contents_tests;

#[cfg(test)]
mod clipping_path_reopen_tests;

#[cfg(test)]
mod fill_path_anti_alias_tests;

#[cfg(test)]
mod make_selection_remembered_tests;

#[cfg(test)]
mod fill_path_remembered_tests;

#[cfg(test)]
mod stroke_path_no_source_tests;

#[cfg(test)]
mod saved_layer_path_tests;

#[cfg(test)]
mod type_layer_menu_tests;

#[cfg(test)]
#[path = "type_edit_menu_indexed_tests.rs"]
mod type_edit_menu_indexed_tests;

#[cfg(test)]
mod type_off_text_tests;

#[cfg(test)]
mod vertical_mask_idle_menu_tests;

#[cfg(test)]
mod mask_edit_menu_tests;

#[cfg(test)]
mod custom_shape_picker_tests;

#[cfg(test)]
mod add_anchor_menu_tests;
#[cfg(test)]
mod delete_anchor_menu_tests;

#[cfg(test)]
mod direct_selection_point_rows_tests;

#[cfg(test)]
mod convert_point_menu_tests;
#[cfg(test)]
#[path = "canvas_tool_menu/curvature_pen_menu_tests.rs"]
mod curvature_pen_menu_tests;
#[cfg(test)]
#[path = "canvas_tool_menu/freeform_pen_menu_tests.rs"]
mod freeform_pen_menu_tests;

#[cfg(test)]
mod layer_plural_tests;

#[cfg(test)]
mod object_selection_menu_tests;

#[cfg(test)]
mod rectangle_menu_tests;

#[cfg(test)]
mod rectangle_menu_on_shape_tests;

#[cfg(test)]
mod triangle_menu_tests;

#[cfg(test)]
mod polygon_menu_tests;

#[cfg(test)]
mod wand_menu_tests;

#[cfg(test)]
mod line_menu_tests;

#[cfg(test)]
mod ellipse_menu_tests;

#[cfg(test)]
mod shape_fill_rows_tests;

#[cfg(test)]
mod stroke_path_tool_list_tests;

#[cfg(test)]
#[path = "star_canvas_menu_tests.rs"]
mod star_canvas_menu_tests;

#[cfg(test)]
mod quick_selection_menu_tests;

#[cfg(test)]
mod shape_via_copy_label_tests;

#[cfg(test)]
mod document_switch_tests;
#[cfg(test)]
mod stale_target_tests;

#[cfg(test)]
#[cfg(test)]
mod zoom_menu_entries_tests;

#[cfg(test)]
#[path = "eyedropper_copy_hex_32bit_tests.rs"]
mod eyedropper_copy_hex_32bit_tests;

#[cfg(test)]
#[path = "../tools/perspective_crop_menu_tests.rs"]
mod perspective_crop_menu_tests;

#[cfg(test)]
mod type_edit_menu_paste_attributes_tests {
    use photocraft_doc::{LayerContent, LayerId};
    use serde_json::json;

    use super::tests::open_here;
    use super::{PASTE_TEXT_ATTRIBUTES, Tool, available, choose, rows};
    use crate::PhotocraftApp;
    use crate::state::StyledTextClipboard;

    #[test]
    fn paste_text_attributes_row_order_enabling_and_live_edit() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 240, "height": 120})).unwrap();
        app.ui.tool = Tool::Type;
        let layer = app.run("type.create", json!({"text": "wrold", "size": 20, "x": 10, "y": 50, "fauxBold": false})).unwrap()["layer"].as_u64().unwrap();
        let regular_style = match &app.session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
            LayerContent::Text(t) => t.char_runs()[0].style.clone(),
            _ => panic!("expected type layer"),
        };

        // Make it Faux Bold, then begin live editing.
        app.run("type.setStyle", json!({"layer": layer, "fauxBold": true})).unwrap();
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, "type.editText", json!({})).unwrap();
        assert!(open_here(&mut app, Tool::Type, [150.0, 100.0]));
        let menu = app.ui.canvas_tool_menu.clone().expect("edit menu opened");

        // Listed directly after Paste without Formatting, which follows Paste, as #19578 measured.
        let ids: Vec<&str> = rows(&menu).iter().flatten().map(|(_, id)| *id).collect();
        let paste_pos = ids.iter().position(|id| *id == "edit.paste").unwrap();
        assert_eq!(ids.get(paste_pos + 1), Some(&"edit.pasteSpecial.pasteWithoutFormatting"));
        assert_eq!(ids.get(paste_pos + 2), Some(&PASTE_TEXT_ATTRIBUTES));

        // Greyed with an empty clipboard.
        assert!(!available(&app, &menu, PASTE_TEXT_ATTRIBUTES));

        // Enabled with text on the clipboard even when only a bare caret is active.
        if let Some(ed) = app.ui.text_edit.as_mut() {
            ed.anchor = 2;
            ed.caret = 2;
        }
        app.ui.styled_text_clipboard =
            Some(StyledTextClipboard { text: "wrold".into(), runs: vec![(5, regular_style)], character_styles: Vec::new(), paragraph: None });
        assert!(available(&app, &menu, PASTE_TEXT_ATTRIBUTES));

        // Select All and choose Paste Text Attributes: Faux Bold clears, characters stay, edit stays live.
        if let Some(ed) = app.ui.text_edit.as_mut() {
            ed.anchor = 0;
            ed.caret = 5;
        }
        choose(&mut app, &ctx, PASTE_TEXT_ATTRIBUTES);
        assert!(app.ui.text_edit.is_some(), "edit stays live");
        let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content else {
            panic!("expected type layer");
        };
        assert_eq!(t.text, "wrold");
        assert!(!t.char_runs()[0].style.faux_bold, "Faux Bold removed by pasted regular attributes");

        // Plain clipboard text with no runs keeps the selection's attributes.
        app.run("type.setStyle", json!({"layer": layer, "fauxBold": true})).unwrap();
        app.ui.styled_text_clipboard = Some(StyledTextClipboard { text: "plain".into(), runs: Vec::new(), character_styles: Vec::new(), paragraph: None });
        assert!(open_here(&mut app, Tool::Type, [150.0, 100.0]));
        choose(&mut app, &ctx, PASTE_TEXT_ATTRIBUTES);
        assert!(app.ui.canvas_tool_menu.is_none(), "reopened menu handled Paste Text Attributes");
        let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content else {
            panic!("expected type layer");
        };
        assert!(t.char_runs()[0].style.faux_bold, "plain text without attributes leaves selection untouched");
    }
}

#[cfg(test)]
mod combine_single_layer_tests;

#[cfg(test)]
mod two_shapes_rows_tests;

#[cfg(test)]
#[path = "canvas_tool_menu/copy_no_stroke_tests.rs"]
mod copy_no_stroke_tests;
