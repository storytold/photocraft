use std::collections::BTreeMap;

use craft::behavior::geometry::Constraint;
use craft::color_ui::ui::EyedropperOptions;
use craft::draw::ui::crop::{CropSettings, CropSizeFields};
use craft::draw::ui::shape_drag::BoxConstraints;
use craft::draw::ui::{PathOptionsSettings, TransformSettings, VectorMode};
use craft::imaging::ui::select::MagneticSettings;
use craft::ui::runtime::env::UnitKind;

use craft::ui::contract::PlainData;

use super::tool::Tool;
use super::{Deserialize, Serialize};

mod stroke_memory;

/// Object Selection › gear › Object Finder Mode (#12857).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, PlainData)]
pub enum ObjectFinderMode {
    /// Auto Refresh: the finder re-analyses the document after every edit.
    #[default]
    Auto,
    /// Manual Refresh: the finder re-analyses only when Refresh is clicked.
    Manual,
}

/// Warp › the guide-line gear: the three visibility rows (#12501, as measured by the maintainers on
/// 2026-11-26). Auto draws the thin lines only while a drag of the grid runs - hidden at rest and
/// under the pointer, hidden again on mouse-up; Always draws them everywhere, the rule the grid has
/// always painted; Never leaves them out while the patch boundaries stay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, PlainData)]
pub enum WarpGuideShow {
    Auto,
    #[default]
    Always,
    Never,
}

/// Warp › the guide-line gear's Color dropdown (#12501): the named entries in the reference
/// application's order, as the maintainers measured it on 2026-11-26, with Default picked at the
/// start. The issue rules the entries' colour values as ours to choose, not measured: each name
/// takes its standard colour, and Default and Seafoam - names no standard table carries - take the
/// app's own label hues.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, PlainData)]
pub enum WarpGuideColor {
    /// The theme's own overlay line: what the grid drew before a host had a say.
    Classic,
    /// The reference application's blue default.
    #[default]
    Default,
    Green,
    Chartreuse,
    Yellow,
    Orange,
    Red,
    Magenta,
    Purple,
    Indigo,
    Fuchsia,
    Seafoam,
    White,
    Black,
}

/// Remove tool › the options bar's Generative AI mode (#12558). Off, the default and what Reset Tool
/// restores, is today's fill. Auto and On would reach a generative fill through craft-ai-integrations;
/// none is wired yet, so the bar offers them disabled and they fill as Off does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, PlainData)]
pub enum GenerativeMode {
    /// Auto: may use generative AI, depending on the scene.
    Auto,
    /// Generative AI on.
    On,
    /// Generative AI off: the Remove tool's own fill.
    #[default]
    Off,
}

/// Remove tool › Generative AI mode › Generative AI processing (#12558): where a generative fill
/// would run. Greyed while the mode is Off; not measured, so it changes nothing yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, PlainData)]
pub enum GenerativeProcessing {
    /// Cloud.
    #[default]
    Cloud,
    /// Device.
    Device,
}

/// Remove tool › the Generative AI mode button and its popup (#12558).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, PlainData)]
#[serde(default)]
pub struct RemoveGenerative {
    /// The Mode radios: Auto, Generative AI on, Generative AI off (the default).
    pub mode: GenerativeMode,
    /// The Generative AI processing radios: Cloud or Device.
    pub processing: GenerativeProcessing,
}

/// Object Selection › gear › Overlay Options › the Show Overlay radios (#12860). Only Never is
/// measured (no tint at all); Auto and Always keep today's hover preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, PlainData)]
pub enum OverlayShow {
    /// Auto Show Overlay: the tint follows the hover preview as today.
    #[default]
    Auto,
    /// Always Show Overlay: not measured in detail, so it behaves as Auto.
    Always,
    /// Never Show Overlay: no tint.
    Never,
}

/// Quick Selection › the options bar's selection mode (#12925): New, Add or Subtract, with no
/// Intersect for this tool. The first New-mode stroke on an empty image switches the bar to Add;
/// Reset Tool sets New.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, PlainData)]
pub enum QuickSelectionMode {
    /// A stroke outside the selection replaces it; a click inside deselects and a drag inside
    /// moves the outline.
    #[default]
    New,
    /// A stroke adds to the selection.
    Add,
    /// A stroke subtracts from the selection.
    Subtract,
}

impl QuickSelectionMode {
    /// The mode as the options-bar index (0 New, 1 Add, 2 Subtract), in the order the shared
    /// selection operations are numbered.
    pub fn bar(self) -> u8 {
        match self {
            QuickSelectionMode::New => 0,
            QuickSelectionMode::Add => 1,
            QuickSelectionMode::Subtract => 2,
        }
    }
}

/// Selection Brush › gear › Overlay Option › Color (#16849): the colour of the tint the selection
/// shows in while the tool is active. The names, their order and each colour are measured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, PlainData)]
#[serde(rename_all = "lowercase")]
pub enum SelectionOverlayColor {
    Blue,
    Green,
    Chartreuse,
    Yellow,
    Orange,
    Red,
    #[default]
    Magenta,
    Purple,
    Indigo,
    Fuchsia,
    Seafoam,
    White,
    Black,
}

impl WarpGuideColor {
    /// The dropdown's entries, in the measured order.
    pub const ALL: [Self; 14] = [
        Self::Classic,
        Self::Default,
        Self::Green,
        Self::Chartreuse,
        Self::Yellow,
        Self::Orange,
        Self::Red,
        Self::Magenta,
        Self::Purple,
        Self::Indigo,
        Self::Fuchsia,
        Self::Seafoam,
        Self::White,
        Self::Black,
    ];

    /// The entry's visible name.
    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic",
            Self::Default => "Default",
            Self::Green => "Green",
            Self::Chartreuse => "Chartreuse",
            Self::Yellow => "Yellow",
            Self::Orange => "Orange",
            Self::Red => "Red",
            Self::Magenta => "Magenta",
            Self::Purple => "Purple",
            Self::Indigo => "Indigo",
            Self::Fuchsia => "Fuchsia",
            Self::Seafoam => "Seafoam",
            Self::White => "White",
            Self::Black => "Black",
        }
    }

    /// The entry's colour, channels 0..=255; `None` (Classic) keeps the theme's own overlay line.
    /// The chromatic names take the standard value of their name as the app's SVG colour parser
    /// knows it; Default and Seafoam - names no standard table carries - take the app's own
    /// label hues (#12501: these values are the app's choice, not measured numbers).
    pub fn rgb(self) -> Option<[u8; 3]> {
        match self {
            Self::Classic => None,
            Self::Default => Some([0x78, 0xAD, 0xF6]),
            Self::Green => Some([0x00, 0x80, 0x00]),
            Self::Chartreuse => Some([0x7F, 0xFF, 0x00]),
            Self::Yellow => Some([0xFF, 0xFF, 0x00]),
            Self::Orange => Some([0xFF, 0xA5, 0x00]),
            Self::Red => Some([0xFF, 0x00, 0x00]),
            Self::Magenta => Some([0xFF, 0x00, 0xFF]),
            Self::Purple => Some([0x80, 0x00, 0x80]),
            Self::Indigo => Some([0x4B, 0x00, 0x82]),
            Self::Fuchsia => Some([0xFF, 0x00, 0xFF]),
            Self::Seafoam => Some([0x1C, 0x84, 0x88]),
            Self::White => Some([0xFF, 0xFF, 0xFF]),
            Self::Black => Some([0x00, 0x00, 0x00]),
        }
    }
}

impl SelectionOverlayColor {
    /// Every colour, in the dropdown's order.
    pub const ALL: [Self; 13] = [
        Self::Blue,
        Self::Green,
        Self::Chartreuse,
        Self::Yellow,
        Self::Orange,
        Self::Red,
        Self::Magenta,
        Self::Purple,
        Self::Indigo,
        Self::Fuchsia,
        Self::Seafoam,
        Self::White,
        Self::Black,
    ];

    /// The English name the dropdown shows (the translation key).
    pub fn name(self) -> &'static str {
        match self {
            Self::Blue => "Blue",
            Self::Green => "Green",
            Self::Chartreuse => "Chartreuse",
            Self::Yellow => "Yellow",
            Self::Orange => "Orange",
            Self::Red => "Red",
            Self::Magenta => "Magenta",
            Self::Purple => "Purple",
            Self::Indigo => "Indigo",
            Self::Fuchsia => "Fuchsia",
            Self::Seafoam => "Seafoam",
            Self::White => "White",
            Self::Black => "Black",
        }
    }

    /// The id automation reads and writes: the name in lower case.
    pub fn id(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Green => "green",
            Self::Chartreuse => "chartreuse",
            Self::Yellow => "yellow",
            Self::Orange => "orange",
            Self::Red => "red",
            Self::Magenta => "magenta",
            Self::Purple => "purple",
            Self::Indigo => "indigo",
            Self::Fuchsia => "fuchsia",
            Self::Seafoam => "seafoam",
            Self::White => "white",
            Self::Black => "black",
        }
    }

    /// The colour the tint blends in (measured).
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Blue => [86, 142, 240],
            Self::Green => [56, 186, 144],
            Self::Chartreuse => [155, 237, 84],
            Self::Yellow => [250, 217, 0],
            Self::Orange => [250, 164, 64],
            Self::Red => [248, 109, 117],
            Self::Magenta => [237, 89, 169],
            Self::Purple => [168, 115, 233],
            Self::Indigo => [129, 129, 246],
            Self::Fuchsia => [228, 102, 239],
            Self::Seafoam => [33, 208, 213],
            Self::White => [244, 244, 244],
            Self::Black => [0, 0, 0],
        }
    }
}

/// Warp › the gear right of the style dropdown: the guide lines inside each grid cell (#12501), with
/// the starting values the maintainers measured on 2026-11-26: Default's colour, 70 % and 2 lines.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, PlainData)]
#[serde(default)]
pub struct WarpGuideOptions {
    /// Color: the dropdown entry the thin lines take. Classic keeps the theme's own overlay line.
    pub color: WarpGuideColor,
    /// Opacity in whole percent, 1..=100: the share of the colour's alpha the lines show.
    pub opacity: f32,
    /// Density: the thin lines inside every cell, each way, whole numbers 1..=10.
    pub density: f32,
    /// Auto / Always / Never Show Guides.
    pub show: WarpGuideShow,
    /// The last mode used other than Always: Toggle Guides swaps between it and Always (#28970).
    pub other: WarpGuideShow,
}

impl WarpGuideOptions {
    /// Picks a Show Guides mode, remembering the one it leaves for [`Self::toggle`].
    pub fn set_show(&mut self, show: WarpGuideShow) {
        if self.show != WarpGuideShow::Always {
            self.other = self.show;
        }
        self.show = show;
    }

    /// Toggle Guides: Always becomes the last other mode, any other mode becomes Always.
    pub fn toggle(&mut self) {
        self.set_show(match (self.show, self.other) {
            (WarpGuideShow::Always, WarpGuideShow::Never) => WarpGuideShow::Never,
            (WarpGuideShow::Always, _) => WarpGuideShow::Auto,
            _ => WarpGuideShow::Always,
        });
    }
}

impl Default for WarpGuideOptions {
    fn default() -> Self {
        WarpGuideOptions { color: WarpGuideColor::Default, opacity: 70.0, density: 2.0, show: WarpGuideShow::Always, other: WarpGuideShow::Auto }
    }
}
/// The Remove tool's overlay colour on a fresh start, whatever the theme: pink, #EC5AAA (measured, #17078).
pub const REMOVE_OVERLAY_COLOR: [f32; 3] = [236.0 / 255.0, 90.0 / 255.0, 170.0 / 255.0];

/// The Remove tool's overlay opacity on a fresh start, in percent (measured, #17078).
pub const REMOVE_OVERLAY_OPACITY: f32 = 50.0;

/// A marquee's Style with its Width and Height. The Rectangular and the Elliptical Marquee each keep their own (#33536).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, PlainData)]
#[serde(default)]
pub struct MarqueeOptions {
    /// "normal" | "fixedRatio" | "fixedSize", with the ratio or size in `width` and `height`.
    pub style: String,
    pub width: f32,
    pub height: f32,
    /// The Width and Height Fixed Ratio and Fixed Size each keep while the other Style (or Normal)
    /// is picked: switching back shows them again, with no conversion (#18144).
    pub ratio: [f32; 2],
    pub size: [f32; 2],
    /// The unit Fixed Size's Width shows (a [`photocraft_engine::prefs::Unit`] name, picked by
    /// right-clicking it); the size itself stays in pixels (#7910).
    pub unit: String,
    /// Height's own unit (#18145); `None` (settings saved when both fields shared one) is Width's.
    /// Read it through [`Self::height_unit`].
    pub height_unit: Option<String>,
}

impl Default for MarqueeOptions {
    /// Normal, with 1 : 1 and 64 x 64 px kept for the other Styles.
    fn default() -> Self {
        Self { style: default_marquee_style(), width: 1.0, height: 1.0, ratio: [1.0, 1.0], size: [64.0, 64.0], unit: "pixels".into(), height_unit: None }
    }
}

impl MarqueeOptions {
    /// Picks the Style: the Width and Height of the Style left are kept for it, and a
    /// Fixed Ratio or Fixed Size picked shows the pair it kept (Normal shows 1 and 1) (#18144).
    pub(crate) fn set_style(&mut self, style: &str) {
        if style == self.style {
            return;
        }
        let held = [self.width, self.height];
        match self.style.as_str() {
            "fixedRatio" => self.ratio = held,
            "fixedSize" => self.size = held,
            _ => {}
        }
        [self.width, self.height] = match style {
            "fixedRatio" => self.ratio,
            "fixedSize" => self.size,
            _ => [1.0, 1.0],
        };
        self.style = style.into();
    }

    /// The Style, Width and Height as a drag's constraint.
    pub(crate) fn constraint(&self) -> Constraint {
        let (w, h) = (f64::from(self.width), f64::from(self.height));
        match self.style.as_str() {
            "fixedRatio" => Constraint::Ratio(w, h),
            "fixedSize" => Constraint::Size(w, h),
            _ => Constraint::Free,
        }
    }

    /// The unit Fixed Size's Height shows: its own, else (settings from before #18145) Width's.
    pub fn height_unit(&self) -> &str {
        self.height_unit.as_deref().unwrap_or(&self.unit)
    }
}

/// A colour of new type set by a tool preset (#31825). It holds while the foreground colour is the one it was set
/// over: a new foreground colour is the colour of new type again.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, PlainData)]
pub struct TypeColor {
    pub color: [f32; 4],
    pub foreground: [f32; 4],
}

/// Options-bar state for tools (Photoshop keeps these per tool).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, PlainData)]
#[serde(default)]
pub struct ToolOptions {
    /// Magic Wand: its own Tolerance, Contiguous and Anti-alias (#27099). The Paint Bucket and the
    /// Magic Eraser have theirs below. Older settings shared one `tolerance`, `contiguous` and
    /// `anti_alias`; `tool_memory::upgrade` hands those to every tool that used them.
    pub magic_wand_tolerance: f32,
    pub magic_wand_contiguous: bool,
    pub magic_wand_anti_alias: bool,
    /// Paint Bucket: its own Tolerance, Contiguous and Anti-alias (#27099).
    pub bucket_tolerance: f32,
    pub bucket_contiguous: bool,
    pub bucket_anti_alias: bool,
    /// Magic Eraser: its own Tolerance, Contiguous and Anti-alias (#27099).
    pub magic_eraser_tolerance: f32,
    pub magic_eraser_contiguous: bool,
    pub magic_eraser_anti_alias: bool,
    /// Anti-alias of Outline Fill, and of the selections of the tools whose bars don't offer it (Patch,
    /// Content-Aware Move). The marquees and lassos have their own ([`Self::selection_anti_alias`]).
    /// Stored under a new key, so the `anti_alias` or `selection_anti_alias` of an older file is known
    /// to be from when the marquees and lassos shared it.
    #[serde(rename = "shared_anti_alias")]
    pub anti_alias: bool,
    /// Sample All Layers, kept per tool as in Photoshop (#5524). Stored under a new key, so the
    /// single shared `sample_all_layers` of older preferences is ignored on load.
    pub sample_all: SampleAllLayers,
    /// Non-default selection operations by stable tool ID. Missing entries start in New mode.
    #[plain_data(assume = "a map of owned tool names and integers has no interior mutability")]
    pub(crate) selection_modes: BTreeMap<String, u8>,
    /// The marquees' and lassos' own Feather by stable tool ID. Missing entries are 0 px.
    #[plain_data(assume = "a map of owned tool names and numbers has no interior mutability")]
    pub(crate) selection_feather: BTreeMap<String, f32>,
    /// The marquees' and lassos' own Anti-alias by stable tool ID. Missing entries are on.
    #[plain_data(assume = "a map of owned tool names and booleans has no interior mutability")]
    pub(crate) selection_anti_aliases: BTreeMap<String, bool>,
    /// Object Selection › Object Finder: hovering highlights the object a click selects (#4087).
    pub object_finder: bool,
    /// Object Selection › gear › Object Subtract; stored only, today's subtract behaviour is unchanged (#12857).
    pub object_subtract: bool,
    /// Object Selection › gear › Object Finder Mode: when the finder re-analyses (#12857).
    pub object_finder_mode: ObjectFinderMode,
    /// Object Selection › Hard Edge (#12855): off, the result gets a softer, slightly wider rim.
    pub object_hard_edge: bool,
    /// Object Selection › gear › Overlay Options › Color (#12860): the id of the hover tint's colour
    /// in [`crate::object_finder::OVERLAY_COLORS`], `"magenta"` by default.
    #[serde(default = "default_object_overlay_color")]
    pub object_overlay_color: String,
    /// Overlay Options › Outline, whole px 0..50 (#12860); 0 (the default) asks for no outline.
    pub object_overlay_outline: f32,
    /// Overlay Options › Opacity, whole percents 0..100 (#12860), 32 by default. Settings written
    /// before #12860 load as 32, as the field's default.
    #[serde(default = "thirty_two")]
    pub object_overlay_opacity: f32,
    /// Overlay Options › the three Show Overlay radios (#12860), Auto by default.
    pub object_overlay_show: OverlayShow,
    /// Object Selection › bar › Show all objects (#12860): off by default, and N flips it while held.
    pub object_show_all_objects: bool,
    /// Remove tool: the fill goes to a new layer above the target (Photoshop's Create a new layer).
    pub remove_new_layer: bool,
    /// Remove tool: each stroke is filled when released (Photoshop's default). Off, the strokes
    /// collect as a tint on the canvas and ↩ applies them together (Esc drops them).
    pub remove_after_each_stroke: bool,
    /// Remove tool › Overlay options: the colour of the overlay over the brushed area, channels 0..=1.
    /// A fresh start holds [`REMOVE_OVERLAY_COLOR`] in every theme (#17078); `None` shows the theme's
    /// own overlay colour (#12549).
    pub remove_overlay_color: Option<[f32; 3]>,
    /// Remove tool › Overlay options: the overlay's opacity in percent, 1..=100; 50 on a fresh start (#17078).
    pub remove_overlay_opacity: f32,
    /// Remove tool (#12543): the options bar's Subtract from brushed area is picked instead of Add to
    /// brushed area. Off (the default, and what Reset Tool restores) a waiting stroke adds its
    /// footprint to the pending area; on, or with Alt held during the drag, it takes its footprint out.
    #[serde(default)]
    pub remove_subtract: bool,
    /// Remove tool (#12558): the options bar's Generative AI mode, Off by default. Settings written
    /// before #12558 load as Off.
    pub remove_generative: RemoveGenerative,
    /// Selection Brush (#16848): the options bar's Subtract is chosen instead of Add. It only
    /// counts while the document has a selection, and the bar goes back to Add once the selection
    /// is gone (`retouch_ui::selection_brush_subtracts`). Its Size, Hardness and Opacity are the
    /// tool's own brush, kept per tool like every brush.
    pub selection_brush_subtract: bool,
    /// Selection Brush › gear › Overlay Option › Color (#16849): the tint the selection shows in
    /// while the tool is active, Magenta by default.
    pub selection_brush_overlay: SelectionOverlayColor,
    /// Adjustment Brush: the Adjustment dropdown's entry (`photocraft_engine::adjustment_brush_cmds::ENTRIES`).
    pub adjustment_brush_kind: String,
    /// Adjustment Brush: Subtract (paints black into the mask) instead of Add.
    pub adjustment_brush_subtract: bool,
    /// Adjustment Brush: the Overlay checkbox (its tint over the mask is #12520).
    pub adjustment_brush_overlay: bool,
    /// Adjustment Brush › "Choose an object": the click applies the adjustment to the object the
    /// finder shows under the pointer, and the button turns itself off afterwards (#17619).
    pub adjustment_brush_choose_object: bool,
    /// Adjustment Brush: the active layer the dropdown last followed, so selecting another
    /// adjustment layer sets it once and a pick in the dropdown sticks.
    #[serde(skip)]
    pub adjustment_brush_followed: Option<u64>,
    /// linear | radial | angle | reflected | diamond
    pub gradient_style: String,
    pub gradient_reverse: bool,
    /// Gradient tool: dither to reduce 8-bit banding (Photoshop default on).
    pub gradient_dither: bool,
    /// Gradient tool mode: false = "Gradient" (live: a Gradient Fill layer, editable on canvas),
    /// true = "Classic gradient" (paints the pixels).
    pub gradient_classic: bool,
    /// Blend mode used by both live and classic gradient drags.
    pub gradient_blend_mode: photocraft_color::BlendMode,
    /// Classic gradient › Mode: Behind, which paints only the pixels' transparency (#12011).
    /// Picking it sets `gradient_blend_mode` to Normal, as the Paint Bucket's Behind does; picking
    /// any other mode leaves it.
    pub gradient_behind: bool,
    /// Gradient tool › Method (#12004): perceptual | linear | classic | smooth | stripes, as
    /// `paint.gradient` takes it. Smooth by default and after Reset Tool.
    #[serde(default = "default_gradient_method")]
    pub gradient_method: String,
    /// Classic gradient › Transparency (#12009): the gradient's opacity stops apply. On by default
    /// and after Reset Tool.
    pub gradient_transparency: bool,
    /// Gradient › Opacity, 1..=100 (#33320). Paint Bucket has its own (`bucket_opacity`). Stored
    /// under a new key so the `fill_opacity` of an older file is known to be from when the two
    /// shared it (`tool_memory::upgrade`).
    #[serde(rename = "gradient_opacity")]
    pub fill_opacity: f32,
    /// Paint Bucket › Opacity, 1..=100 (#33320).
    pub bucket_opacity: f32,
    /// Paint Bucket fill source: false = Foreground colour, true = Pattern (Patterns panel selection).
    pub bucket_fill_pattern: bool,
    /// Paint Bucket › Mode (any layer mode; Clear is `bucket_clear`).
    pub bucket_blend_mode: photocraft_color::BlendMode,
    /// Paint Bucket › Mode: Clear, which erases the filled area (see `brush_clear`).
    pub bucket_clear: bool,
    /// Paint Bucket › Mode: Behind, which fills only the pixels' transparency (#12531). Picking
    /// it sets `bucket_blend_mode` to Normal, as the Brush's Behind does; picking any other mode
    /// leaves it.
    pub bucket_behind: bool,
    /// Outline Fill › Mode (any layer mode; Clear is `outline_fill_clear`, Behind is
    /// `outline_fill_behind`), kept apart from the Paint Bucket's so one tool does not change the other.
    pub outline_fill_blend_mode: photocraft_color::BlendMode,
    /// Outline Fill › Mode: Clear, which erases the area inside the outline.
    pub outline_fill_clear: bool,
    /// Outline Fill › Mode: Behind, which fills only the pixels' transparency.
    pub outline_fill_behind: bool,
    /// Outline Fill › Opacity, 1..=100.
    pub outline_fill_opacity: f32,
    /// Outline Fill › Fill: Average, which fills with the mean colour inside the outline instead
    /// of the foreground colour.
    pub outline_fill_average: bool,
    /// Outline Fill › All Layers: Average reads the visible image instead of the layer being filled.
    pub outline_fill_all_layers: bool,
    /// Outline Fill › Shape: `freehand` (the Lasso's outline), `rectangle` or `ellipse` (a marquee drag).
    pub outline_fill_shape: String,
    /// Outline Fill › Style: `fill`, `stroke` (the outline only) or `fillStroke` (the stroke in the
    /// background colour).
    pub outline_fill_style: String,
    /// Outline Fill › Width of the stroke, whole pixels 1..=250.
    pub outline_fill_stroke_width: f32,
    /// Outline Fill › Position of the stroke: `inside`, `center` or `outside` the outline.
    pub outline_fill_stroke_location: String,
    /// Outline Fill › Feather, in pixels 0..=250: softens the edge of the fill and the stroke.
    pub outline_fill_feather: f32,
    /// Outline Fill › New Layer: paints on a new layer above the target instead of on it.
    pub outline_fill_new_layer: bool,
    /// Type tool: family, style name, size (pt), anti-aliasing and paragraph alignment.
    pub type_font: String,
    pub type_style: String,
    pub type_size: f32,
    pub type_aa: String,
    pub type_align: String,
    /// Character/Paragraph panel defaults beyond the options bar, in `type.setStyle`'s
    /// parameter format. Kept as overrides so saved engine defaults still supply unset fields.
    /// OpenType features and variable-font axes are merged per tag/axis.
    #[serde(default)]
    #[plain_data(assume = "a JSON map of owned values: no interior mutability")]
    pub type_style_defaults: serde_json::Map<String, serde_json::Value>,
    /// Type tool: the colour of new type a tool preset set; `None`: the foreground colour.
    pub type_color: Option<TypeColor>,
    /// Type tool: paragraph direction of new type, "auto" (from the first strong character),
    /// "ltr" or "rtl" (TYPE-218-2).
    pub type_direction: String,
    /// Clone Stamp.
    pub clone_aligned: bool,
    /// Healing Brush keeps Aligned separately; preferences from before this field start with it off.
    #[serde(default)]
    pub healing_aligned: bool,
    /// Pattern Stamp: lock the tile origin in document space across strokes.
    pub pattern_stamp_aligned: bool,
    /// Pattern Stamp: jitter each dab's phase (seeded, replayable).
    pub pattern_stamp_impressionist: bool,
    /// Pattern Stamp scale %, 1..1000 (100 = the tile's native size).
    pub pattern_stamp_scale: f32,
    /// Pattern Stamp rotation in degrees (counter-clockwise).
    pub pattern_stamp_angle: f32,
    /// Pattern Stamp's own pattern, separate from the shared selection Fill and the Paint Bucket
    /// read (#12868). `None` follows the shared selection until the tool chooses or resets one.
    pub pattern_stamp_pattern: Option<String>,
    /// Clone Stamp › Sample: current | currentAndBelow | all (#33320). Healing Brush has its own
    /// (`healing_sample`). Stored under a new key so the `clone_sample` of an older file is known
    /// to be from when the two shared it (`tool_memory::upgrade`).
    #[serde(rename = "clone_stamp_sample")]
    pub clone_sample: String,
    /// Healing Brush › Sample: current | currentAndBelow | all (#33320).
    pub healing_sample: String,
    /// Healing Brush: sample the composite with adjustment layers hidden.
    pub healing_ignore_adjustments: bool,
    /// Healing Brush › Mode: Replace, which copies the source without healing (#12101). Like the
    /// painting tools' Clear flags it is tool-only: the stroke params carry it, not the brush.
    pub healing_replace: bool,
    /// Healing Brush › Source: "sampled" (the Alt-clicked clone source) or "pattern" (the pattern
    /// named by `healing_pattern`) (#12104). Tool-only like the Replace flag: the stroke params
    /// carry it, and the Clone Stamp's bar never shows it.
    pub healing_source: String,
    /// Healing Brush › Source › Pattern: the picker's pattern, by id; empty is the library's
    /// current one, as the Pattern Stamp's picker holds no own selection (#12104). Reset Tool
    /// keeps it, the reference application's measured row.
    pub healing_pattern: String,
    /// Spot Healing: contentAware | createTexture | proximityMatch
    pub spot_type: String,
    /// Spot Healing blend mode, including Replace. Passed to the stroke as a tool option.
    pub spot_mode: String,
    /// Patch: source (repair the selection) | destination (repair where it is dragged).
    pub patch_mode: String,
    /// Normal Patch option; the pixel operation is unchanged until its effect is measured.
    pub patch_transparent: bool,
    /// Normal Patch: Diffusion, a whole number from 1 through 7.
    pub patch_diffusion: f32,
    /// Patch: Content-Aware instead of Normal, with its Structure 1..7 and Color 0..10.
    pub patch_content_aware: bool,
    pub patch_structure: f32,
    pub patch_color: f32,
    /// Content-Aware Move: move | extend, Structure 1..7, Color 0..10.
    pub cam_mode: String,
    pub cam_structure: f32,
    pub cam_color: f32,
    /// Content-Aware Move: Transform On Drop (a transform box on the dropped patch). On by
    /// default (#12185); a saved `false` stays off.
    #[serde(default = "yes")]
    pub cam_transform_on_drop: bool,
    /// Dodge's and Burn's own Range, Exposure and Protect Tones (#33244).
    pub dodge: ToneOptions,
    pub burn: ToneOptions,
    /// Sponge: desaturate | saturate, vibrance.
    pub sponge_mode: String,
    /// Sponge: Flow %, whole numbers 1..100 (#12976). Settings saved before it load as 50.
    #[serde(default = "fifty")]
    pub sponge_flow: f32,
    pub vibrance: bool,
    /// Blur › Strength % (#33405). Sharpen and Smudge have their own. Stored under a new key, so the `strength`
    /// of an older file is known to be from when the three shared it (`tool_memory::upgrade`).
    #[serde(rename = "blur_strength")]
    pub strength: f32,
    /// Sharpen › Strength % (#33405).
    pub sharpen_strength: f32,
    /// Smudge › Strength % (#33405).
    pub smudge_strength: f32,
    /// Sharpen protect detail, Smudge finger painting.
    pub protect_detail: bool,
    pub finger_painting: bool,
    /// Blur �?� Mode (#12642): Normal, Darken, Lighten, Hue, Saturation, Color or Luminosity.
    pub blur_mode: photocraft_color::BlendMode,
    /// Smudge �?� Mode (#12959): Normal, Darken, Lighten, Hue, Saturation, Color or Luminosity.
    pub smudge_mode: photocraft_color::BlendMode,
    /// Sharpen › Mode (#12943): the same seven Painting Modes, the Sharpen tool's own value.
    pub sharpen_mode: photocraft_color::BlendMode,
    /// Quick Selection enhance edge.
    pub enhance_edge: bool,
    /// Quick Selection › the options bar's New / Add / Subtract mode (#12925).
    pub quick_selection_mode: QuickSelectionMode,
    /// Pen: a work path or a shape layer.
    pub vector_mode: VectorMode,
    /// Pen, Freeform Pen and Curvature Pen › Path Operations (#1397, #12905), the Shape-mode half
    /// of the setting: how a new path combines with the shape it is drawn into: "newLayer" (a new
    /// shape layer), "combine", "subtract", "intersect" or "exclude". Path mode has its own value,
    /// [`Self::pen_path_mode_op`], which Path Selection and Direct Selection share.
    #[serde(default = "default_pen_path_op")]
    pub pen_path_op: String,
    /// The Path-mode half of the Pen family's Path Operations (#12905): the operation a subpath is
    /// added to a document path or vector mask with, one value shared by the Pen, the Freeform Pen,
    /// the Curvature Pen, Path Selection and Direct Selection. `None` means Path mode has no value of
    /// its own yet and falls back to `pen_path_op` - the only value a settings file from an older
    /// build wrote; with that at its "newLayer" default, Path mode reads Exclude Overlapping Shapes,
    /// where the older build combined. Any pick that would move that fallback (a Path-mode pick,
    /// or a Shape-mode one) first pins the resolved value here.
    #[serde(default)]
    pub pen_path_mode_op: Option<String>,
    /// Shape tools › Path operations (#13235): how a drag combines with the active shape layer
    /// (Shape mode) or work path (Path mode). Same values as `pen_path_op`; in Path mode "newLayer"
    /// means Exclude Overlapping Shapes.
    #[serde(default = "default_shape_path_op")]
    pub shape_path_op: String,
    /// Shape tools: a shape layer or the work path, as Photoshop's tool mode (#9453). Shape by
    /// default, where the Pen's own mode defaults to Path.
    pub shape_mode: VectorMode,
    /// Shape tools: fill on/off and colour, stroke width (0 = none) and colour, rectangle corner
    /// radius, polygon sides, line weight. The colours are the tool's own, independent of the
    /// foreground and background colours, as in Photoshop (#6695).
    pub shape_fill: bool,
    pub shape_fill_color: [f32; 4],
    pub stroke_width: f32,
    pub shape_stroke_color: [f32; 4],
    /// The inks the tool's Fill / Stroke colour was picked as in a CMYK document's Color Picker,
    /// so a CMYK document's next shape keeps them exactly; `None` when picked as RGB.
    pub shape_fill_cmyk: Option<[f32; 4]>,
    pub shape_stroke_cmyk: Option<[f32; 4]>,
    #[serde(default)]
    pub shape_stroke: crate::shape_stroke_ui::StrokeOptions,
    /// Shape tools: the gradient the next shape's fill / stroke takes (the swatches' Gradient
    /// tab) instead of the foreground / background colour; `None` = the colour.
    pub shape_fill_gradient: Option<photocraft_doc::Fill>,
    pub shape_stroke_gradient: Option<photocraft_doc::Fill>,
    /// The stroke of the group (the Pen tools, or all other tools) that is not active.
    /// `None`: settings from a build with one stroke for all tools, kept until a shape tool is reset.
    pub(crate) shape_stroke_memory: Option<stroke_memory::StrokeMemory>,
    pub corner_radius: f32,
    /// The unit the Shape bar's stroke width shows, picked from its units menu or named by a typed length (#16812);
    /// the width itself stays in pixels.
    pub shape_stroke_width_unit: UnitKind,
    /// The unit the Shape bar's Radius shows, as [`Self::shape_stroke_width_unit`] (#16812).
    pub shape_radius_unit: UnitKind,
    /// The shape tools' and the Pen's (Shape mode) one Align Edges checkbox, as in the reference
    /// application: a drag lands on whole pixels, and the new shape layer gets Align Edges
    /// (`ShapeLayer::use_aligned_rendering`), which fits it to whole pixels at render time. With it off, the Rectangle (#13346),
    /// Triangle (#13370) and Polygon (#13326) drags keep their fractions. On by
    /// default and after Reset Tool; enabled in Shape mode only. Scripted and stored by the
    /// reference's name, `useAlignedRendering` (`align_edges` in older settings and presets).
    #[serde(rename = "useAlignedRendering", alias = "align_edges")]
    pub align_edges: bool,
    pub polygon_sides: u32,
    /// The Star tool's points for the next star (#16867): its own, apart from the Polygon tool's
    /// [`Self::polygon_sides`]. 3 to 20; 5 to start and after Reset Tool.
    pub star_points: u32,
    /// The Polygon tool's corner radius in px for the next polygon (#13302): its own, not the
    /// Rectangle's [`Self::corner_radius`]. 0 draws sharp corners.
    pub polygon_corner_radius: f32,
    /// The Triangle tool's corner radius in px for the next triangle (#13355): its own, not the
    /// Rectangle's [`Self::corner_radius`]. 0 draws sharp corners.
    pub triangle_corner_radius: f32,
    pub line_weight: f32,
    /// Line arrowheads.
    pub arrow_start: bool,
    pub arrow_end: bool,
    pub arrow_width: f32,
    pub arrow_length: f32,
    pub arrow_concavity: f32,
    /// Rectangle tool › gear (#13343): how a drag sizes the rectangle: "unconstrained" (the
    /// default), "square", "fixedSize" or "proportional".
    pub rect_constraint: String,
    /// Rectangle tool › gear › Fixed Size W and H in px; 0 is an empty field, as they start.
    pub rect_fixed_width: f32,
    pub rect_fixed_height: f32,
    /// Rectangle tool › gear › Proportional W : H, 1 : 1 to start.
    pub rect_ratio_width: f32,
    pub rect_ratio_height: f32,
    /// Rectangle tool › gear › From Center: every drag draws from its centre. Off to start.
    pub rect_from_center: bool,
    /// Ellipse tool › gear (#13233), its own settings apart from the Rectangle's: how a drag sizes the ellipse and
    /// From Center, which OK in Create Ellipse with From Center on turns on too.
    pub ellipse_gear: BoxConstraints,
    /// Freeform Pen › Curve Fit: how far (px) the fitted path may stray from the pointer trace.
    #[serde(default = "default_curve_fit")]
    pub curve_fit: f32,
    /// Pen › Auto Add/Delete: a Pen click on a segment of the active path adds an anchor there,
    /// on one of its anchors deletes it (#4144).
    #[serde(default = "yes")]
    pub pen_auto_add_delete: bool,
    /// Pen › gear › Path Options: the rubber band (off by default, as in Photoshop, #12900), the
    /// path colour and the line thickness. The Ellipse's gear edits the last two as well (#13233).
    #[serde(default)]
    pub path_options: PathOptionsSettings,
    /// Constrain Path Dragging on the Path Selection and Direct Selection bars, off by default (#13279, #13214).
    /// Reset Tool clears it. With it on, a curved segment dragged with Direct Selection keeps its two handles on their
    /// own lines; what it changes while dragging with Path Selection was not measured.
    #[serde(default)]
    pub path_constrain_dragging: bool,
    /// The Rectangular and the Elliptical Marquee's own Style, Width and Height (#33536); read them through
    /// [`Self::marquee`].
    #[serde(default)]
    pub rect_marquee: MarqueeOptions,
    #[serde(default)]
    pub ellipse_marquee: MarqueeOptions,
    /// Slice tool options bar: the same Styles as the marquee's, with the ratio or the size in px
    /// (#8360).
    #[serde(default = "default_marquee_style")]
    pub slice_style: String,
    #[serde(default = "one")]
    pub slice_width: f32,
    #[serde(default = "one")]
    pub slice_height: f32,
    /// Move tool: Auto-Select (with "layer" or "group" target) and Show Transform Controls.
    /// Auto-Select is on with the "layer" target by default, as Photoshop's Reset Tool leaves it
    /// (measured for #11380; #4056 had asked for "group"); ⌘/Ctrl-click inverts it.
    #[serde(default = "yes")]
    pub move_auto_select: bool,
    #[serde(default = "default_move_target")]
    pub move_target: String,
    #[serde(default)]
    pub move_show_transform: bool,
    /// Move tool and Properties › Align To: Canvas aligns the selected layers to the canvas;
    /// off (Selection) to their own bounds, or an active selection's (#10337).
    #[serde(default)]
    pub move_align_to_canvas: bool,
    /// Content-Aware Scale: Amount, the Protect channel (by name) and Protect Skin Tones, as the last session left
    /// them, also after Cancel (#30921). The W/H link is not one of them: it is on at every start.
    pub content_aware_amount: f32,
    pub content_aware_protect: Option<String>,
    pub content_aware_skin_tones: bool,
    /// Path Selection's and Direct Selection's Select: All Layers (true) or Active Layers (#13272, #33164). Reset Tool
    /// keeps it.
    #[serde(default = "yes")]
    pub path_select_all_layers: bool,
    /// Move tool options bar, gear menu (#11381), all on by default: outline the layer under the
    /// pointer, open the closed groups of a layer picked by a canvas click, and outline the layer
    /// whose Layers panel row is hovered. Preferences > Show Highlight on Rollover still gates
    /// the two outlines.
    #[serde(default = "yes")]
    pub move_show_hover_bounds: bool,
    #[serde(default = "yes")]
    pub move_expand_group_on_click: bool,
    #[serde(default = "yes")]
    pub move_show_layers_hover_bounds: bool,
    /// Free Transform and the Move tool's Transform controls: Show Reference Point (off by
    /// default, as in Photoshop, #11098), relative positioning (#11679), the last interpolation
    /// picked (unset follows General's default), Legacy scaling, the W/H link and unit.
    #[serde(default)]
    pub transform: TransformSettings,
    /// Warp (Free Transform's Warp phase) › the gear's guide-line options: the colour, opacity,
    /// density and visibility of the thin lines inside each grid cell (#12501).
    #[serde(default)]
    pub warp_guides: WarpGuideOptions,
    /// The Crop tool: ratio, W x H x Resolution, Delete Cropped Pixels, Fill, the guide
    /// overlay and the shield (#1919, #2443, #3823).
    #[serde(default)]
    pub crop: CropSettings,
    /// Perspective Crop's own W, H and Resolution fields; the Crop tool's are `crop.size`.
    #[serde(default)]
    pub perspective_crop: CropSizeFields,
    /// Perspective Crop's Show Grid.
    #[serde(default = "yes")]
    pub perspective_crop_grid: bool,
    /// Magic Eraser opacity %. Its Tolerance, Contiguous and Anti-alias are the `magic_eraser_*`
    /// fields above.
    pub magic_eraser_opacity: f32,
    /// Background Eraser: sampling (continuous | once | backgroundSwatch), limits (discontiguous |
    /// contiguous | findEdges), tolerance % and Protect Foreground Color.
    pub bg_sampling: String,
    pub bg_limits: String,
    pub bg_tolerance: f32,
    pub bg_protect_fg: bool,
    /// The Background Eraser popup's "Tolerance:" pen control (#11910): `off`, `penPressure` (the
    /// reference's default) or `stylusWheel`.
    pub bg_tolerance_control: String,
    /// Color Replacement: mode (hue | saturation | color | luminosity), sampling (continuous |
    /// once | backgroundSwatch), limits (discontiguous | contiguous | findEdges), tolerance % and
    /// anti-alias, as `paint.colorReplacement` takes them.
    pub cr_mode: String,
    pub cr_sampling: String,
    pub cr_limits: String,
    pub cr_tolerance: f32,
    pub cr_anti_alias: bool,
    /// The Color Replacement popup's "Tolerance:" pen control (#11931): `off` (the reference's
    /// default), `penPressure` or `stylusWheel`.
    pub cr_tolerance_control: String,
    /// Zoom tool › Scrubby Zoom: dragging left/right zooms continuously (else a zoom rectangle).
    #[serde(default = "yes")]
    pub zoom_scrubby: bool,
    /// Zoom tool › Zoom In / Zoom Out: which way a click steps (⌥ turns it around). Reset Tool
    /// leaves it, as in Photoshop.
    #[serde(default = "yes")]
    pub zoom_in: bool,
    /// Zoom tool › Zoom All Windows: a Zoom tool click steps every shown document view one stop,
    /// not only the one clicked (`zoom_all_windows.rs`). Off by default.
    #[serde(default)]
    pub zoom_all_windows: bool,
    /// Hand tool › Scroll All Windows: a Hand drag pans every shown document view, not only the
    /// one dragged in (`scroll_all_windows.rs`). Shift held while dragging does the same.
    #[serde(default)]
    pub hand_scroll_all: bool,
    /// Rotate View, Rotate All Windows synchronizes absolute tool-drag angles across open document views.
    #[serde(default)]
    pub rotate_all_windows: bool,
    /// Pencil › Auto Erase: a stroke that starts on the foreground colour paints the background colour.
    #[serde(default)]
    pub pencil_auto_erase: bool,
    /// Brush › Mode: Clear, which erases with the Brush (Photoshop's painting-only mode, #3439).
    /// Not a blend mode, so it is kept beside the brush's `mode` rather than in it.
    #[serde(default)]
    pub brush_clear: bool,
    /// Pencil › Mode: Clear (see `brush_clear`).
    #[serde(default)]
    pub pencil_clear: bool,
    /// Eraser › Mode: `brush` (soft, anti-aliased) or `pencil` (hard, aliased pixels, through
    /// `paint.pencil`), as in Photoshop's options bar (#2662).
    #[serde(default = "default_eraser_mode")]
    pub eraser_mode: String,
    /// Eraser › Erase to History: the Eraser paints the History panel's source state back
    /// instead of erasing, as in Photoshop.
    #[serde(default)]
    pub erase_to_history: bool,
    /// Mixer Brush › Useful mixer brush combinations: the entry last picked, an index into
    /// `craft::draw::ui::MIXER_COMBINATIONS` (0 = Custom, #11946).
    pub mixer_combination: usize,
    /// Magnetic Lasso: detection width, edge contrast, frequency and Stylus Pressure.
    #[serde(default)]
    pub magnetic: MagneticSettings,
    /// Red Eye: pupil search size (1–100) and how far corrected pixels darken (0–100).
    #[serde(default = "fifty")]
    pub red_eye_pupil_size: f32,
    #[serde(default = "fifty")]
    pub red_eye_darken: f32,
    /// Eyedropper: Sample Size, Sample and Show Sampling Ring. The size is shared, as in
    /// Photoshop, with the ⌥-click eyedropper of the painting tools, the dialog eyedroppers and
    /// the Info panel.
    #[serde(default)]
    pub eyedropper: EyedropperOptions,
    /// Magic Wand › Sample Size: 1 = Point Sample, else the side of the averaged square the
    /// click compares against (`select.magicWand`'s `sampleSize`). The wand's own value, not the
    /// Eyedropper's.
    #[serde(default = "one_u32")]
    pub magic_wand_sample_size: u32,
    /// Art History Brush: dab layout, Area (0–100), Tolerance (0–100).
    #[serde(default = "default_art_history_style")]
    pub art_history_style: String,
    #[serde(default = "fifty")]
    pub art_history_area: f32,
    #[serde(default)]
    pub art_history_tolerance: f32,
}

fn default_art_history_style() -> String {
    "tightShort".into()
}

pub(super) fn yes() -> bool {
    true
}

fn one_u32() -> u32 {
    1
}

fn default_move_target() -> String {
    "layer".into()
}

fn default_pen_path_op() -> String {
    "newLayer".into()
}

fn default_shape_path_op() -> String {
    "newLayer".into()
}

fn default_curve_fit() -> f32 {
    2.0
}

fn default_eraser_mode() -> String {
    "brush".into()
}

fn default_marquee_style() -> String {
    "normal".into()
}

fn one() -> f32 {
    1.0
}

fn fifty() -> f32 {
    50.0
}

/// The Overlay Options Color dropdown's measured default (#12860).
fn default_object_overlay_color() -> String {
    "magenta".into()
}

fn thirty_two() -> f32 {
    32.0
}

/// The session brush starts out as the Brush's (the tool the app opens with).
pub(super) fn default_brush_tool() -> Tool {
    Tool::Brush
}

/// The toning options of Dodge or of Burn: each tool keeps its own set (#33244).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, PlainData)]
#[serde(default)]
pub struct ToneOptions {
    /// shadows | midtones | highlights
    pub range: String,
    /// Exposure %, 1..100.
    pub exposure: f32,
    pub protect_tones: bool,
}

impl Default for ToneOptions {
    fn default() -> Self {
        Self { range: "midtones".into(), exposure: 50.0, protect_tones: true }
    }
}

/// Each tool's Sample All Layers (the Paint Bucket calls it All Layers). Photoshop keeps one per
/// tool, all off by default except the Patch tool's Content-Aware Sample All Layers (#5524,
/// #12125): turning it on for the Magic Wand must not leave Blur or Smudge copying the composite
/// onto the active layer. The Mixer Brush keeps its own with the brush (`MixerSettings`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, PlainData)]
#[serde(default)]
pub struct SampleAllLayers {
    pub magic_wand: bool,
    pub quick_selection: bool,
    pub object_selection: bool,
    pub paint_bucket: bool,
    pub magic_eraser: bool,
    pub spot_healing: bool,
    pub patch: bool,
    pub content_aware_move: bool,
    pub remove: bool,
    pub blur: bool,
    pub sharpen: bool,
    pub smudge: bool,
}

impl Default for SampleAllLayers {
    fn default() -> Self {
        Self {
            magic_wand: false,
            quick_selection: false,
            object_selection: false,
            paint_bucket: false,
            magic_eraser: false,
            spot_healing: false,
            patch: true,
            content_aware_move: false,
            remove: false,
            blur: false,
            sharpen: false,
            smudge: false,
        }
    }
}

/// The field of `SampleAllLayers` that `$tool` keeps, borrowed as `$borrow`.
macro_rules! sample_all_slot {
    ($this:ident, $tool:ident, $($borrow:tt)+) => {
        Some(match $tool {
            Tool::MagicWand => $($borrow)+ $this.magic_wand,
            Tool::QuickSelection => $($borrow)+ $this.quick_selection,
            Tool::ObjectSelection => $($borrow)+ $this.object_selection,
            Tool::PaintBucket => $($borrow)+ $this.paint_bucket,
            Tool::MagicEraser => $($borrow)+ $this.magic_eraser,
            Tool::SpotHealing => $($borrow)+ $this.spot_healing,
            Tool::Patch => $($borrow)+ $this.patch,
            Tool::ContentAwareMove => $($borrow)+ $this.content_aware_move,
            Tool::Remove => $($borrow)+ $this.remove,
            Tool::Blur => $($borrow)+ $this.blur,
            Tool::Sharpen => $($borrow)+ $this.sharpen,
            Tool::Smudge => $($borrow)+ $this.smudge,
            _ => return None,
        })
    };
}

impl SampleAllLayers {
    /// `tool`'s setting; false for a tool without the option.
    pub fn get(self, tool: Tool) -> bool {
        self.slot(tool).unwrap_or(false)
    }

    /// `tool`'s setting, or `None` for a tool without the option.
    pub fn slot(&self, tool: Tool) -> Option<bool> {
        sample_all_slot!(self, tool, &).copied()
    }

    /// `tool`'s setting to write, or `None` for a tool without the option.
    pub fn slot_mut(&mut self, tool: Tool) -> Option<&mut bool> {
        sample_all_slot!(self, tool, &mut)
    }
}

impl ToolOptions {
    /// The toning options of `tool`: Burn's for Burn, else Dodge's.
    pub(crate) fn tone(&self, tool: Tool) -> &ToneOptions {
        if tool == Tool::Burn { &self.burn } else { &self.dodge }
    }

    /// Tools whose options bars offer New, Add, Subtract and Intersect.
    pub(crate) fn has_selection_mode(tool: Tool) -> bool {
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
                | Tool::Patch
                | Tool::ContentAwareMove
        )
    }

    /// The tool's options-bar operation (0 New, 1 Add, 2 Subtract, 3 Intersect).
    pub(crate) fn selection_mode(&self, tool: Tool) -> u8 {
        if Self::has_selection_mode(tool) { self.selection_modes.get(tool.id()).copied().unwrap_or_default() } else { 0 }
    }

    pub(crate) fn set_selection_mode(&mut self, tool: Tool, mode: u8) {
        if mode == 0 || !Self::has_selection_mode(tool) {
            self.selection_modes.remove(tool.id());
        } else {
            self.selection_modes.insert(tool.id().into(), mode.min(3));
        }
    }

    /// Tools whose options bars offer Feather.
    pub(crate) fn has_feather(tool: Tool) -> bool {
        matches!(tool, Tool::SingleRowMarquee | Tool::SingleColumnMarquee) || Self::has_selection_anti_alias(tool)
    }

    /// Tools that keep an Anti-alias of their own. The single-line marquees are never anti-aliased.
    pub(crate) fn has_selection_anti_alias(tool: Tool) -> bool {
        matches!(tool, Tool::RectMarquee | Tool::EllipseMarquee | Tool::Lasso | Tool::PolygonLasso | Tool::MagneticLasso)
    }

    /// The tool's Feather in px; 0 for a tool without the field.
    pub(crate) fn feather(&self, tool: Tool) -> f32 {
        if Self::has_feather(tool) { self.selection_feather.get(tool.id()).copied().unwrap_or_default() } else { 0.0 }
    }

    pub(crate) fn set_feather(&mut self, tool: Tool, feather: f32) {
        if feather == 0.0 || !Self::has_feather(tool) {
            self.selection_feather.remove(tool.id());
        } else {
            self.selection_feather.insert(tool.id().into(), feather);
        }
    }

    /// The tool's Anti-alias: its own for the marquees and lassos, else the shared one.
    pub(crate) fn selection_anti_alias(&self, tool: Tool) -> bool {
        if Self::has_selection_anti_alias(tool) { self.selection_anti_aliases.get(tool.id()).copied().unwrap_or(true) } else { self.anti_alias }
    }

    pub(crate) fn set_selection_anti_alias(&mut self, tool: Tool, on: bool) {
        if !Self::has_selection_anti_alias(tool) {
            self.anti_alias = on;
        } else if on {
            self.selection_anti_aliases.remove(tool.id());
        } else {
            self.selection_anti_aliases.insert(tool.id().into(), false);
        }
    }

    /// `tool`'s Style, Width and Height, or `None` for a tool without them (the single-line marquees too).
    pub(crate) fn marquee(&self, tool: Tool) -> Option<&MarqueeOptions> {
        match tool {
            Tool::RectMarquee => Some(&self.rect_marquee),
            Tool::EllipseMarquee => Some(&self.ellipse_marquee),
            _ => None,
        }
    }

    pub(crate) fn marquee_mut(&mut self, tool: Tool) -> Option<&mut MarqueeOptions> {
        match tool {
            Tool::RectMarquee => Some(&mut self.rect_marquee),
            Tool::EllipseMarquee => Some(&mut self.ellipse_marquee),
            _ => None,
        }
    }
}

impl Default for ToolOptions {
    fn default() -> Self {
        Self {
            magic_wand_tolerance: 32.0,
            magic_wand_contiguous: true,
            magic_wand_anti_alias: true,
            bucket_tolerance: 32.0,
            bucket_contiguous: true,
            bucket_anti_alias: true,
            magic_eraser_tolerance: 32.0,
            magic_eraser_contiguous: true,
            magic_eraser_anti_alias: true,
            anti_alias: true,
            sample_all: SampleAllLayers::default(),
            selection_modes: BTreeMap::new(),
            selection_feather: BTreeMap::new(),
            selection_anti_aliases: BTreeMap::new(),
            object_finder: true,
            object_subtract: true,
            object_finder_mode: ObjectFinderMode::Auto,
            object_hard_edge: true,
            object_overlay_color: default_object_overlay_color(),
            object_overlay_outline: 0.0,
            object_overlay_opacity: 32.0,
            object_overlay_show: OverlayShow::Auto,
            object_show_all_objects: false,
            remove_new_layer: false,
            remove_after_each_stroke: true,
            remove_overlay_color: Some(REMOVE_OVERLAY_COLOR),
            remove_overlay_opacity: REMOVE_OVERLAY_OPACITY,
            remove_subtract: false,
            remove_generative: RemoveGenerative::default(),
            selection_brush_subtract: false,
            selection_brush_overlay: SelectionOverlayColor::Magenta,
            adjustment_brush_kind: photocraft_engine::adjustment_brush_cmds::DEFAULT_KIND.into(),
            adjustment_brush_subtract: false,
            adjustment_brush_overlay: false,
            adjustment_brush_choose_object: false,
            adjustment_brush_followed: None,
            gradient_style: "linear".into(),
            gradient_reverse: false,
            gradient_dither: true,
            gradient_classic: false,
            gradient_blend_mode: photocraft_color::BlendMode::Normal,
            gradient_behind: false,
            gradient_method: default_gradient_method(),
            gradient_transparency: true,
            fill_opacity: 100.0,
            bucket_opacity: 100.0,
            bucket_fill_pattern: false,
            bucket_blend_mode: photocraft_color::BlendMode::Normal,
            bucket_clear: false,
            bucket_behind: false,
            outline_fill_blend_mode: photocraft_color::BlendMode::Normal,
            outline_fill_clear: false,
            outline_fill_behind: false,
            outline_fill_opacity: 100.0,
            outline_fill_average: false,
            outline_fill_all_layers: false,
            outline_fill_shape: "freehand".into(),
            outline_fill_style: "fill".into(),
            outline_fill_stroke_width: 3.0,
            outline_fill_stroke_location: "center".into(),
            outline_fill_feather: 0.0,
            outline_fill_new_layer: false,
            type_font: "Inter".into(),
            type_style: "Regular".into(),
            type_size: 50.0,
            type_aa: "sharp".into(),
            type_align: "left".into(),
            type_style_defaults: serde_json::Map::new(),
            type_color: None,
            type_direction: "auto".into(),
            clone_aligned: true,
            healing_aligned: false,
            pattern_stamp_aligned: true,
            pattern_stamp_impressionist: false,
            pattern_stamp_scale: 100.0,
            pattern_stamp_angle: 0.0,
            pattern_stamp_pattern: None,
            clone_sample: "current".into(),
            healing_sample: "current".into(),
            healing_ignore_adjustments: false,
            healing_replace: false,
            healing_source: "sampled".into(),
            healing_pattern: String::new(),
            spot_type: "contentAware".into(),
            spot_mode: "normal".into(),
            patch_mode: "source".into(),
            patch_transparent: false,
            patch_diffusion: 5.0,
            patch_content_aware: false,
            patch_structure: 4.0,
            patch_color: 0.0,
            cam_mode: "move".into(),
            cam_structure: 4.0,
            cam_color: 0.0,
            cam_transform_on_drop: true,
            dodge: ToneOptions::default(),
            burn: ToneOptions::default(),
            sponge_mode: "desaturate".into(),
            sponge_flow: 50.0,
            vibrance: true,
            strength: 50.0,
            sharpen_strength: 50.0,
            smudge_strength: 50.0,
            protect_detail: true,
            finger_painting: false,
            blur_mode: photocraft_color::BlendMode::Normal,
            smudge_mode: photocraft_color::BlendMode::Normal,
            sharpen_mode: photocraft_color::BlendMode::Normal,
            enhance_edge: false,
            quick_selection_mode: QuickSelectionMode::New,
            vector_mode: VectorMode::Path,
            pen_path_op: default_pen_path_op(),
            pen_path_mode_op: None,
            shape_path_op: default_shape_path_op(),
            shape_mode: VectorMode::Shape,
            shape_fill: true,
            shape_fill_color: [0.0, 0.0, 0.0, 1.0],
            stroke_width: 1.0,
            shape_stroke_color: [0.0, 0.0, 0.0, 1.0],
            shape_fill_cmyk: None,
            shape_stroke_cmyk: None,
            shape_stroke: Default::default(),
            shape_fill_gradient: None,
            shape_stroke_gradient: None,
            shape_stroke_memory: Some(Default::default()),
            corner_radius: 0.0,
            shape_stroke_width_unit: UnitKind::Pixels,
            shape_radius_unit: UnitKind::Pixels,
            align_edges: true,
            polygon_sides: 5,
            star_points: 5,
            polygon_corner_radius: 0.0,
            triangle_corner_radius: 0.0,
            line_weight: 1.0,
            arrow_start: false,
            arrow_end: false,
            arrow_width: 5.0,
            arrow_length: 10.0,
            arrow_concavity: 0.0,
            rect_constraint: "unconstrained".into(),
            rect_fixed_width: 0.0,
            rect_fixed_height: 0.0,
            rect_ratio_width: 1.0,
            rect_ratio_height: 1.0,
            rect_from_center: false,
            ellipse_gear: BoxConstraints::default(),
            curve_fit: default_curve_fit(),
            pen_auto_add_delete: true,
            path_options: PathOptionsSettings::default(),
            path_constrain_dragging: false,
            rect_marquee: MarqueeOptions::default(),
            ellipse_marquee: MarqueeOptions::default(),
            slice_style: default_marquee_style(),
            slice_width: 1.0,
            slice_height: 1.0,
            move_auto_select: true,
            move_target: default_move_target(),
            move_show_transform: false,
            move_align_to_canvas: false,
            content_aware_amount: 100.0,
            content_aware_protect: None,
            content_aware_skin_tones: false,
            path_select_all_layers: true,
            move_show_hover_bounds: true,
            move_expand_group_on_click: true,
            move_show_layers_hover_bounds: true,
            transform: TransformSettings::default(),
            warp_guides: WarpGuideOptions::default(),
            crop: CropSettings::default(),
            perspective_crop: CropSizeFields::default(),
            perspective_crop_grid: true,
            magic_eraser_opacity: 100.0,
            bg_sampling: "continuous".into(),
            bg_limits: "contiguous".into(),
            bg_tolerance: 50.0,
            bg_protect_fg: false,
            bg_tolerance_control: "penPressure".into(),
            cr_mode: "color".into(),
            cr_sampling: "continuous".into(),
            cr_limits: "contiguous".into(),
            cr_tolerance: 30.0,
            cr_anti_alias: true,
            cr_tolerance_control: "off".into(),
            zoom_scrubby: true,
            zoom_in: true,
            zoom_all_windows: false,
            hand_scroll_all: false,
            rotate_all_windows: false,
            pencil_auto_erase: false,
            brush_clear: false,
            pencil_clear: false,
            eraser_mode: default_eraser_mode(),
            erase_to_history: false,
            mixer_combination: 0,
            magnetic: MagneticSettings::default(),
            red_eye_pupil_size: 50.0,
            red_eye_darken: 50.0,
            eyedropper: EyedropperOptions::default(),
            magic_wand_sample_size: 1,
            art_history_style: default_art_history_style(),
            art_history_area: 50.0,
            art_history_tolerance: 0.0,
        }
    }
}

/// The Path Options colour and width of Preferences › Guides, Grid & Slices, and the gear's colour and thickness, as
/// last linked: the side that differs from it changed since.
#[derive(Clone, Copy, PartialEq)]
struct PathOptionsLink {
    color: photocraft_engine::prefs::PathOptionsColor,
    width: f64,
    gear_color: Option<[u8; 3]>,
    gear_thickness: Option<f32>,
}

impl Default for PathOptionsLink {
    fn default() -> Self {
        let page = photocraft_engine::prefs::GuidesGridAndSlices::default();
        let gear = PathOptionsSettings::default();
        PathOptionsLink { color: page.path_options_color, width: page.path_options_width, gear_color: gear.color, gear_thickness: gear.thickness }
    }
}

/// The gear's thickness as the page's width: no thickness (the theme's line) is the page's 1 px.
fn width_of(thickness: Option<f32>) -> f64 {
    thickness.map_or(1.0, f64::from)
}

/// The page's width as the gear's thickness: 1 px keeps the theme's line, so the default draws as before.
fn thickness_of(width: f64) -> Option<f32> {
    let (lo, hi) = PathOptionsSettings::THICKNESS_RANGE.into_inner();
    (width != 1.0).then(|| (width as f32).clamp(lo, hi))
}

impl ToolOptions {
    /// Keeps Preferences › Guides, Grid & Slices › Path Options and the path tools' gear Path Options one setting
    /// (#18995): whichever side changed since the last frame is written to the other, the page first when both did.
    /// Each side is written only where it differs, so nothing loops. A gear colour no page entry has stays the gear's;
    /// the page then holds `custom`, which a pick on the page replaces. A page change that arrives together with such
    /// a gear colour does not overwrite it: the page follows it once and later frames leave both sides alone.
    pub(crate) fn sync_path_options(app: &mut crate::PhotocraftApp) {
        use photocraft_engine::prefs::PathOptionsColor;
        let id = egui::Id::unique("photocraft.path-options-link");
        let page = &app.session.prefs().guides_grid_and_slices;
        let gear = app.ui.tool_options.path_options;
        let now = PathOptionsLink { color: page.path_options_color, width: page.path_options_width, gear_color: gear.color, gear_thickness: gear.thickness };
        let ctx = app.ctx().clone();
        let last = ctx.data(|d| d.get_temp::<PathOptionsLink>(id)).unwrap_or_default();
        if now == last {
            return;
        }
        let mut next = now;
        // Colour and width each take their own direction, so a width edit on one side and a colour edit on the other
        // in the same frame both survive.
        let gear_named = PathOptionsColor::of(now.gear_color);
        if now.color != last.color {
            if now.gear_color != last.gear_color && gear_named == PathOptionsColor::Custom {
                // The gear moved to a colour no entry names since the link last saw it: the page cannot name it, so
                // it takes the gear's colour instead of pushing a name onto it (#18995 data loss).
                next.color = PathOptionsColor::Custom;
            } else if now.color == PathOptionsColor::Custom {
                // `custom` names the gear's own colour; with none to name, the page shows what the gear draws.
                next.color = gear_named;
            } else if gear_named != now.color {
                next.gear_color = now.color.rgb();
            }
        } else if now.gear_color != last.gear_color {
            next.color = gear_named;
        }
        let differs = width_of(now.gear_thickness) as f32 != now.width as f32;
        if now.width != last.width {
            if differs {
                next.gear_thickness = thickness_of(now.width);
            }
        } else if now.gear_thickness != last.gear_thickness && differs {
            next.width = width_of(now.gear_thickness);
        }
        if (next.gear_color, next.gear_thickness) != (now.gear_color, now.gear_thickness) {
            let options = &mut app.ui.tool_options.path_options;
            options.color = next.gear_color;
            options.thickness = next.gear_thickness;
        }
        if (next.color, next.width) != (now.color, now.width) {
            app.session.prefs.remember(|p| {
                p.guides_grid_and_slices.path_options_color = next.color;
                p.guides_grid_and_slices.path_options_width = next.width;
            });
        }
        ctx.data_mut(|d| d.insert_temp(id, next));
    }
}

impl ToolOptions {
    /// Commit Paint Bucket's displayed Normal after a measured Background tool/document close.
    pub(crate) fn set_bucket_normal(&mut self) {
        self.bucket_clear = false;
        self.bucket_behind = false;
        self.bucket_blend_mode = photocraft_color::BlendMode::Normal;
    }

    /// Whether an Outline Fill paints a new layer: New Layer is on and the mode is not Clear, which erases and so
    /// paints nothing a new layer could hold.
    pub(crate) fn outline_fill_makes_layer(&self) -> bool {
        self.outline_fill_new_layer && !self.outline_fill_clear
    }
}

#[cfg(test)]
#[path = "../cam_transform_on_drop_default_tests.rs"]
mod cam_transform_on_drop_default_tests;

/// The Gradient tool's Method after Reset Tool: Smooth, as measured (#12004).
fn default_gradient_method() -> String {
    "smooth".into()
}
