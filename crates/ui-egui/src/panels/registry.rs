//! The panel registry: every panel PhotoCraft shows in its workspace, with its name, icon, size policy, body and
//! panel menu, and the built-in workspaces those panels are arranged in.
//!
//! The dock (`panel_docking`) reads a panel's spec and body from here; the framework reads each panel's menu states as
//! a command source of its own ([`PanelEntry::states`]) and runs its fired commands through [`run_fired`]. One
//! arrangement serves every theme.

use craft::behavior::Axis;
use craft::behavior::dock::{Action, Column, DockEdge, DockPlacement, Floating, Group, Layout, Node, Permissions, SplitSize, Workspace};
use craft::color_ui::ui::{ColorPanelCommand, ColorPanelLayout, ColorPanelMenu, ColorPanelShown};
use craft::ui::contract::{Scroll, ShowContainer as _};
use craft::ui::docking::DockHeights;
use craft::ui::layout_components::Stack;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use egui::{Rect, pos2, vec2};

use std::sync::Arc;

use super::PhotocraftApp;
use crate::app::framework::{SourceStates, StatesOf, derived_states, no_states};
use crate::tools::analysis::NOTES;

/// One registered panel.
pub(crate) struct PanelEntry {
    /// The stable id: the dock's panel key, the `window.panel.<id>` command suffix and the saved layouts' name.
    pub id: &'static str,
    /// The translated name: tab text, menu rows and the icon's accessible name.
    pub label: fn() -> String,
    /// The icon of the panel's iconic form.
    pub icon: &'static str,
    /// The heights its group asks for in a dock column; the first panel of each group carries them.
    pub heights: Option<DockHeights>,
    /// The least body size, width and height.
    pub min: [f32; 2],
    /// The size the panel floats at, for the panels that float by default.
    pub float_size: Option<[f32; 2]>,
    /// Draws the panel's contents.
    pub body: fn(&mut PhotocraftApp, &mut egui::Ui),
    /// The rows of the panel's menu, before the dock's own rows.
    pub rows: fn(&PhotocraftApp) -> Vec<PanelRow>,
    /// The state of each command the rows name, for a panel whose rows are a framework command set: a value derived
    /// under the panel's id from what the states read, so one panel's change builds only its own.
    pub states: StatesOf,
    /// Runs a fired command of the panel's command set; `false` when the command is not the panel's.
    pub run: fn(&mut PhotocraftApp, &egui::Context, &CommandRef) -> bool,
    /// The dock adds only Close and Close Tab Group after the panel's own rows, none of its other rows (Float, Move
    /// Panel To, Float Tab Group, Maximize Frame …), as the reference's Character panel menu ends (#20414).
    pub closing_rows_only: bool,
    /// The panel's group shows its panel menu button also while `rows` is empty; the menu then holds the dock's rows.
    pub menu_button: bool,
    /// Whether the panel's Close and Close Tab Group rows are greyed now.
    pub close_held: fn(&PhotocraftApp) -> bool,
}

/// The toolbar: a column of tool buttons that docks, floats and resizes in whole tool columns like a panel of its own.
/// Its group view (`panel_docking`) draws the rail in the group's full rect.
pub(crate) const TOOLBAR: &str = "toolbar";

/// The panel that holds the document area. It never moves, floats or closes, and panels open beside it.
pub(crate) const CANVAS: &str = "canvas";

/// The canvas panel's least size: a strip, so a dock can take nearly the whole document area (#28299). The dock gives no
/// pane less than `size.pane.least`, which `app/sizes.json` sets to the same.
pub(crate) const CANVAS_MIN: [f32; 2] = [30.0, 30.0];

/// The least width of a panel's body.
const MIN_WIDTH: f32 = 220.0;

/// The standalone Tool Presets window, one list cell and its scrollbar gutter wide.
pub(super) const TOOL_PRESETS_FLOAT_WIDTH: f32 = 208.0;

fn no_rows(_: &PhotocraftApp) -> Vec<PanelRow> {
    Vec::new()
}

/// The body of a panel whose group view draws it.
fn drawn_by_group_view(_: &mut PhotocraftApp, _: &mut egui::Ui) {}

fn runs_nothing(_: &mut PhotocraftApp, _: &egui::Context, _: &CommandRef) -> bool {
    false
}

/// A panel with no menu rows, a 220-point least width and `least` points of body height, docked by default.
const fn panel(id: &'static str, label: fn() -> String, icon: &'static str, least: f32, body: fn(&mut PhotocraftApp, &mut egui::Ui)) -> PanelEntry {
    PanelEntry {
        id,
        label,
        icon,
        heights: None,
        min: [MIN_WIDTH, least],
        float_size: None,
        body,
        rows: no_rows,
        states: no_states,
        run: runs_nothing,
        closing_rows_only: false,
        menu_button: false,
        close_held: |_| false,
    }
}

/// A panel that floats by default at `size`.
const fn floating(id: &'static str, label: fn() -> String, icon: &'static str, size: [f32; 2], body: fn(&mut PhotocraftApp, &mut egui::Ui)) -> PanelEntry {
    PanelEntry { float_size: Some(size), ..panel(id, label, icon, LEAST, body) }
}

/// Shows `body`, whose content neither fills the group nor scrolls itself, in a stack that fills the group and scrolls
/// vertically. Bodies whose root fills the group scroll themselves and are shown as they are.
fn scrolled(app: &mut PhotocraftApp, ui: &mut egui::Ui, body: fn(&mut PhotocraftApp, &mut egui::Ui)) {
    Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| body(app, ui));
}

/// The least body height of a group other than Layers and Brushes.
const LEAST: f32 = 50.0;

// Group heights exclude the tab strip. The dock fills each column with its last open group, which asks for its `fill`:
// Layers wants room for about ten rows at 900 points (#147).
const COLOR_HEIGHTS: DockHeights = DockHeights::new(160.0).compact(100.0).fill(LEAST);
const PROPERTIES_HEIGHTS: DockHeights = DockHeights::new(220.0).compact(130.0).fill(LEAST);
const CHARACTER_HEIGHTS: DockHeights = DockHeights::new(240.0).compact(130.0).fill(LEAST);
const NAVIGATOR_HEIGHTS: DockHeights = DockHeights::new(180.0).compact(110.0).fill(LEAST);
const HISTORY_HEIGHTS: DockHeights = DockHeights::new(170.0).compact(100.0).fill(LEAST);
const LAYERS_HEIGHTS: DockHeights = DockHeights::new(290.0).compact(170.0).fill(470.0);
const BRUSHES_HEIGHTS: DockHeights = DockHeights::new(170.0).compact(120.0).fill(70.0);

/// Every registered panel: the docked panels in their groups' one tab order, top to bottom, then the panels that
/// float or open below the canvas.
pub(crate) static PANELS: &[PanelEntry] = &[
    PanelEntry { min: [0.0, 0.0], states: super::toolbar::source_states, ..panel(TOOLBAR, || tl!("Tools").to_string(), "move", 0.0, drawn_by_group_view) },
    // The Color panel sizes its field to the group and scrolls its slider modes itself (#6000).
    PanelEntry {
        heights: Some(COLOR_HEIGHTS),
        rows: |_| ColorPanelMenu::rows(ColorPanelLayout::ForegroundBackground),
        states: color_source_states,
        run: color_run,
        ..panel("color", || tl!("Color").to_string(), "palette", LEAST, super::color::panel)
    },
    // As high as Color where it leads its group without that panel (#28311).
    PanelEntry {
        heights: Some(COLOR_HEIGHTS),
        rows: super::swatches_ui::panel_rows,
        states: super::swatches_ui::source_states,
        run: super::swatches_ui::run_fired,
        ..panel("swatches", || tl!("Swatches").to_string(), "swatch_book", LEAST, super::swatches_ui::panel)
    },
    PanelEntry {
        rows: super::preset_browser::gradient_export::panel_rows,
        states: super::preset_browser::gradient_export::source_states,
        run: super::preset_browser::gradient_export::run_fired,
        ..panel("gradients", || tl!("Gradients").to_string(), "blend", LEAST, super::preset_panels::gradients_panel)
    },
    panel("patterns", || tl!("Patterns").to_string(), "grid", LEAST, super::preset_panels::patterns_panel),
    PanelEntry {
        heights: Some(PROPERTIES_HEIGHTS),
        rows: super::properties::masks_flyout::panel_rows,
        states: super::properties::masks_flyout::source_states,
        run: super::properties::masks_flyout::run_fired,
        closing_rows_only: true,
        menu_button: true,
        close_held: super::properties::masks_flyout::close_held,
        ..panel("properties", || tl!("Properties").to_string(), "adjustments", LEAST, super::properties::panel)
    },
    // As high as beside Properties where a workspace shows it alone (#28311).
    PanelEntry {
        heights: Some(PROPERTIES_HEIGHTS),
        ..panel("adjustments", || tl!("Adjustments").to_string(), "contrast", LEAST, |app, ui| scrolled(app, ui, super::properties::adjustments::panel))
    },
    PanelEntry {
        heights: Some(CHARACTER_HEIGHTS),
        rows: crate::type_tool::character_menu_ui::panel_rows,
        states: crate::type_tool::character_menu_ui::source_states,
        run: crate::type_tool::character_menu_ui::run_fired,
        closing_rows_only: true,
        ..panel(
            "character",
            || tl!("Character").to_string(),
            "type",
            LEAST,
            |app, ui| scrolled(app, ui, |app, ui| crate::type_tool::character_panel(app, ui, false)),
        )
    },
    panel(
        "paragraph",
        || tl!("Paragraph").to_string(),
        "pilcrow",
        LEAST,
        |app, ui| scrolled(app, ui, |app, ui| crate::type_tool::character_panel(app, ui, true)),
    ),
    // The Navigator's preview grows with its group, as in Photoshop (#2726).
    PanelEntry { heights: Some(NAVIGATOR_HEIGHTS), ..panel("navigator", || tl!("Navigator").to_string(), "navigation", LEAST, super::navigator::navigator) },
    // Its group is as high as beside the Navigator where a workspace shows it without that panel (#28311).
    PanelEntry {
        heights: Some(NAVIGATOR_HEIGHTS),
        rows: super::histogram_panel::panel_rows,
        states: super::histogram_panel::source_states,
        run: super::histogram_panel::run_fired,
        ..panel("histogram", || tl!("Histogram").to_string(), "chart_line", LEAST, |app, ui| scrolled(app, ui, super::histogram_panel::show))
    },
    PanelEntry {
        rows: |_| vec![PanelRow::Command(CommandRef::from(InfoCommand::ColorSamplers))],
        states: info_source_states,
        run: info_run,
        ..panel("info", || tl!("Info").to_string(), "info", LEAST, |app, ui| scrolled(app, ui, super::info::info_panel))
    },
    PanelEntry {
        heights: Some(HISTORY_HEIGHTS),
        rows: super::history_menu_ui::panel_rows,
        states: super::history_menu_ui::source_states,
        run: super::history_menu_ui::run_fired,
        ..panel("history", || tl!("History").to_string(), "clock", LEAST, super::history::history)
    },
    PanelEntry {
        rows: super::actions::menu::panel_rows,
        states: super::actions::menu::source_states,
        run: super::actions::menu::run_fired,
        ..panel("actions", || tl!("Actions").to_string(), "play", LEAST, super::actions::panel)
    },
    PanelEntry {
        rows: super::comps_ui::panel_rows,
        run: super::comps_ui::run_fired,
        ..panel("layerComps", || tl!("Layer Comps").to_string(), "copy", LEAST, super::comps_ui::panel)
    },
    panel(NOTES, || tl!("Notes").to_string(), "square_plus", LEAST, |app, ui| scrolled(app, ui, crate::tools::analysis::notes_panel::body)),
    PanelEntry {
        heights: Some(LAYERS_HEIGHTS),
        rows: super::layers_panel_ui::panel_rows,
        states: super::layers_panel_ui::source_states,
        run: super::layers_panel_ui::run_fired,
        ..panel("layers", || tl!("Layers").to_string(), "layers", 110.0, super::layers::layers)
    },
    PanelEntry {
        rows: super::channels_panel::panel_rows,
        states: super::channels_panel::source_states,
        run: super::channels_panel::run_fired,
        ..panel("channels", || tl!("Channels").to_string(), "squares_subtract", 110.0, super::channels_panel::show)
    },
    panel("paths", || tl!("Paths").to_string(), "pen_tool", 110.0, crate::vector_ui::paths_panel),
    PanelEntry {
        heights: Some(BRUSHES_HEIGHTS),
        states: super::brush_panel::export::source_states,
        run: super::brush_panel::export::run_fired,
        ..panel("brushes", || tl!("Brushes").to_string(), "brush", 70.0, super::brush_panel::brushes::panel)
    },
    PanelEntry {
        rows: super::brush_panel::panel_rows,
        states: super::brush_panel::source_states,
        run: super::brush_panel::run_fired,
        ..panel("brushSettings", || tl!("Brush Settings").to_string(), "brush_cleaning", 70.0, super::brush_settings::brush_settings)
    },
    PanelEntry {
        rows: super::preset_browser::styles_rows,
        states: super::preset_browser::styles_source_states,
        run: super::preset_browser::styles_run,
        ..floating("styles", || tl!("Styles").to_string(), "sparkles", [300.0, 420.0], |app, ui| scrolled(app, ui, super::preset_panels::styles_panel))
    },
    floating("shapes", || tl!("Shapes").to_string(), "square", [300.0, 420.0], super::preset_panels::shapes_panel),
    PanelEntry {
        rows: super::preset_browser::tool_presets_rows,
        states: super::preset_browser::tool_presets_source_states,
        run: super::preset_browser::tool_presets_run,
        ..floating("toolPresets", || tl!("Tool Presets").to_string(), "target", [TOOL_PRESETS_FLOAT_WIDTH, 380.0], super::preset_panels::tool_presets_panel)
    },
    floating("cloneSource", || tl!("Clone Source").to_string(), "stamp", [300.0, 360.0], |app, ui| scrolled(app, ui, super::preset_panels::clone_source_panel)),
    PanelEntry {
        rows: super::type_panels_ui::styles::character_panel_rows,
        states: super::type_panels_ui::styles::character_source_states,
        run: super::type_panels_ui::styles::run_fired,
        ..floating(
            "characterStyles",
            || tl!("Character Styles").to_string(),
            "type",
            [280.0, 360.0],
            |app, ui| super::type_panels_ui::styles::panel(app, ui, false),
        )
    },
    PanelEntry {
        rows: super::type_panels_ui::styles::panel_rows,
        run: super::type_panels_ui::styles::run_fired,
        ..floating(
            "paragraphStyles",
            || tl!("Paragraph Styles").to_string(),
            "pilcrow",
            [280.0, 360.0],
            |app, ui| super::type_panels_ui::styles::panel(app, ui, true),
        )
    },
    // Glyphs and Measurement Log hold collections that scroll themselves.
    floating("glyphs", || tl!("Glyphs").to_string(), "text_cursor", [360.0, 320.0], super::type_panels_ui::glyphs::body),
    // The Timeline docks below the canvas; it lays out its own tracks.
    panel("timeline", || tl!("Timeline").to_string(), "split_horizontal", LEAST, super::timeline_ui::body),
    floating("modifierKeys", || tl!("Modifier Keys").to_string(), "keyboard", [240.0, 140.0], |app, ui| scrolled(app, ui, crate::modifier_keys::panel)),
    floating("gradientEditor", || tl!("Gradient Editor").to_string(), "blend", [520.0, 440.0], |app, ui| scrolled(app, ui, crate::gradient_ui::editor::show)),
    // Window › Agent docks at the foot of the expanded column (`full_layout`); it lays out and scrolls its own
    // conversation.
    panel(crate::agent_panel::PANEL, || tl!("Agent").to_string(), "robot", 160.0, crate::agent_panel::body),
    floating("measurementLog", || tl!("Measurement Log").to_string(), "ruler", [620.0, 320.0], crate::tools::analysis::log_panel::body),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft::ui::contract::CommandSet)]
#[command(prefix = "info")]
enum InfoCommand {
    #[command(label = "Color Samplers")]
    ColorSamplers,
}

fn has_color_samplers(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|doc| !doc.color_samplers.is_empty())
}

#[derive(craft::ui::contract::MemoProps)]
struct InfoMenuFacts {
    available: bool,
    visible: bool,
}

fn info_source_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    let facts = InfoMenuFacts { available: has_color_samplers(app), visible: !app.ui.analysis.hide_color_samplers };
    derived_states(app, name, &facts, || {
        vec![(CommandRef::from(InfoCommand::ColorSamplers), CommandState::new().enabled(facts.available).checked(!facts.available || facts.visible))]
    })
}

fn info_run(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    if InfoCommand::from_ref(command) != Some(InfoCommand::ColorSamplers) {
        return false;
    }
    if has_color_samplers(app) {
        app.ui.analysis.hide_color_samplers = !app.ui.analysis.hide_color_samplers;
        ctx.request_repaint();
    }
    true
}

/// The Color panel menu's states, from the panel's own state.
fn color_states(app: &PhotocraftApp) -> SourceStates {
    let state = &app.ui.color_panel.panel;
    // Photoshop's layout: the views follow the state's mode, and the foreground and background always hold a colour.
    ColorPanelMenu::states(ColorPanelLayout::ForegroundBackground, state, &ColorPanelShown::Mode(state.mode), true)
        .into_iter()
        .map(|(command, state)| (command.into(), state))
        .collect()
}

/// [`color_states`], derived from the panel's state.
fn color_source_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    derived_states(app, name, &app.ui.color_panel.panel, || color_states(app))
}

/// Runs a fired Color panel menu command; Copy Color as HTML and Copy Color's Hex Code put their text on the
/// clipboard.
fn color_run(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(command) = ColorPanelCommand::from_ref(command) else { return false };
    if let Some(text) = super::color::run_menu_command(app, command) {
        ctx.copy_text(text);
    }
    true
}

/// The entry of panel `id`.
pub(crate) fn entry(id: &str) -> Option<&'static PanelEntry> {
    static BY_ID: std::sync::OnceLock<std::collections::HashMap<&'static str, &'static PanelEntry>> = std::sync::OnceLock::new();
    BY_ID
        .get_or_init(|| {
            let mut panels = std::collections::HashMap::new();
            for panel in PANELS {
                panels.entry(panel.id).or_insert(panel);
            }
            panels
        })
        .get(id)
        .copied()
}

/// The id of the panel `name` names: its id or its label, in any case. The canvas is not a registered panel.
pub(crate) fn normalize(name: &str) -> Option<&'static str> {
    let name = name.trim();
    type PanelLabels = std::sync::Arc<Vec<(&'static str, String)>>;
    static LABELS: crate::i18n::LangCache<(), PanelLabels> = crate::i18n::LangCache::new();
    let labels = LABELS.get_or_build((), || std::sync::Arc::new(PANELS.iter().map(|panel| (panel.id, (panel.label)())).collect()));
    labels.iter().find(|(id, label)| id.eq_ignore_ascii_case(name) || label.eq_ignore_ascii_case(name)).map(|(id, _)| *id)
}

/// Whether the workspace may hold `panel`: the canvas or a registered panel.
pub(crate) fn registered(panel: &str) -> bool {
    panel == CANVAS || entry(panel).is_some()
}

/// What may happen to `panel`: the canvas stays docked and open and takes no tabs, but panels open beside it; the
/// toolbar never collapses to icons, never shares its column or tab group and docks only in dock columns, so it is
/// always a vertical strip, never one across the window (#12517); every other panel moves, floats and closes. A
/// locked workspace narrows these itself.
pub(crate) fn permissions(panel: &str) -> Permissions {
    match panel {
        CANVAS => Permissions::PROTECTED.accepts_splits(true),
        TOOLBAR => Permissions::ALL.collapses(false).shares_column(false).docks_outside_columns(false),
        _ => Permissions::ALL,
    }
}

/// Runs a fired panel menu command through the panel whose command set it belongs to; `false` when none takes it.
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    PANELS.iter().any(|panel| (panel.run)(app, ctx, command))
}

/// The groups of saved layouts written before the workspace (`panels.<group>`, `dockTabs.<group>`,
/// `dock.collapsed`): each old group key with its panels in the fixed legacy order the `dockTabs` indices count in (the built-in
/// workspaces list the tabs in an order of their own, [`HOME_GROUPS`]). Color, Properties, Character and
/// Layers were the default expanded dock column from top to bottom; Navigator, History and Brushes the default column
/// of icons.
pub(crate) const LEGACY_GROUPS: &[(&str, &[&str])] = &[
    ("color", &["color", "swatches", "gradients", "patterns"]),
    ("properties", &["properties", "adjustments"]),
    ("character", &["character", "paragraph"]),
    ("navigator", &["navigator", "histogram", "info"]),
    ("history", &["history", "actions", "layerComps"]),
    ("layers", &["layers", "channels", "paths"]),
    ("brushes", &["brushes", "brushSettings"]),
];

/// The height of the Timeline's frame below the canvas, its tab strip included.
const TIMELINE_HEIGHT: f32 = 154.0;

/// The height a Paths or Channels frame starts at below the documents, its tab strip included:
/// their least height.
const SMALL_ROW_HEIGHT: f32 = 140.0;

/// The width a column or frame starts at when a panel docks beside the documents; a panel that needs more gets its
/// least width.
pub(crate) const SIDE_WIDTH: f32 = 238.0;

/// The height `panel`'s frame starts at when it docks below the documents. `None`: a share of the documents'
/// height, as the layout model gives it.
pub(crate) fn row_height(panel: &str) -> Option<f32> {
    match panel {
        "paths" | "channels" => Some(SMALL_ROW_HEIGHT),
        "timeline" => Some(TIMELINE_HEIGHT),
        _ => None,
    }
}

/// The window width the Measurement Log's default floating position is laid out for.
const REFERENCE_WIDTH: f32 = 1440.0;

/// Where a panel that floats by default opens: the Measurement Log near the end edge, the others at (400, 140).
fn float_rect(id: &str, size: [f32; 2]) -> Rect {
    let min = match id {
        "measurementLog" => pos2(REFERENCE_WIDTH - 300.0 - size[0], 470.0),
        _ => pos2(400.0, 140.0),
    };
    Rect::from_min_size(min, vec2(size[0], size[1]))
}

/// The width of the Start dock's split: the toolbar's dock takes its column's own width.
const TOOLBAR_DOCK_WIDTH: f32 = 60.0;

/// The style panels, one group at the foot of the column of icons (#27594). They floated in the layouts saved before,
/// so they are not among [`LEGACY_GROUPS`].
pub(crate) const STYLE_GROUP: [&str; 2] = ["paragraphStyles", "characterStyles"];

/// A tab group of a built-in workspace, its front tab first.
type Tabs = &'static [&'static str];

/// What a built-in workspace shows beside the toolbar and the documents.
struct PanelSet {
    /// The groups of the expanded column, top to bottom.
    expanded: &'static [Tabs],
    /// The groups of the column of icons beside it, top to bottom.
    icons: &'static [Tabs],
    /// The Timeline shows below the documents.
    timeline: bool,
}

/// The default workspace of versions before the built-in workspaces had panels of their own (#28311). Their saves name
/// only the groups they changed, so [`legacy_workspace`] still builds it.
const LEGACY_SET: PanelSet = PanelSet {
    expanded: &[&["color", "swatches", "gradients", "patterns"], &["properties", "adjustments"], &["layers", "channels", "paths"]],
    icons: &[&["navigator", "histogram", "info"], &["history", "actions", "layerComps"], &["brushes"]],
    timeline: false,
};

/// The panels of a built-in workspace, by name; any other name is Essentials (#28311).
fn panel_set(name: &str) -> PanelSet {
    match name {
        "Photography" => PanelSet {
            expanded: &[&["histogram", "navigator"], &["adjustments"], &["layers", "channels", "paths"]],
            icons: &[&["history", "actions"], &["properties", "info"], &["cloneSource"]],
            timeline: false,
        },
        "Painting" => PanelSet {
            expanded: &[&["swatches", "navigator"], &["brushes"], &["layers", "channels", "paths"]],
            icons: &[&["history"], &["brushSettings"], &["cloneSource"], &["toolPresets"]],
            timeline: false,
        },
        "Graphic and Web" => PanelSet {
            expanded: &[&["character", "paragraph", "glyphs"], &["properties", "layerComps"], &["layers"]],
            icons: &[&["history", "color", "swatches"]],
            timeline: false,
        },
        // Our own: Color includes Swatches; the Navigator keeps the pixel canvas easy to inspect.
        "Pixel Art" => PanelSet {
            expanded: &[&["color", "swatches", "gradients", "patterns"], &["layers", "channels", "paths"]],
            icons: &[&["navigator", "histogram", "info"]],
            timeline: false,
        },
        "Motion" => PanelSet {
            expanded: &[&["histogram", "info"], &["adjustments"], &["layers", "channels"]],
            icons: &[&["history", "actions"], &["properties"], &["brushSettings", "brushes"], &["cloneSource"], &["character", "paragraph"]],
            timeline: true,
        },
        _ => PanelSet {
            expanded: &[&["color", "swatches", "gradients", "patterns"], &["properties", "adjustments"], &["layers", "channels", "paths"]],
            icons: &[&["actions", "history"]],
            timeline: false,
        },
    }
}

/// The groups the panels belong to that a workspace does not show, in tab order, and whether such a group's place is in
/// the column of icons. Brush Settings comes before Brushes (#27467) and Notes beside Layer Comps (#17929), unlike in
/// [`LEGACY_GROUPS`], which keeps the order old saves count in.
const HOME_GROUPS: &[(Tabs, bool)] = &[
    (&["color", "swatches", "gradients", "patterns"], false),
    (&["properties", "adjustments"], false),
    (&["character", "paragraph"], false),
    (&["layers", "channels", "paths"], false),
    (&["navigator", "histogram", "info"], true),
    (&["history", "actions", "layerComps", NOTES], true),
    (&BRUSHES, true),
];

/// Brush Settings and Brushes, in tab order (#27467).
const BRUSHES: [&str; 2] = ["brushSettings", "brushes"];

/// The place of `panel` among `columns`: its column, group and tab.
fn tab_place(columns: &[Vec<Vec<&'static str>>; 2], panel: &str) -> Option<(usize, usize, usize)> {
    columns.iter().enumerate().find_map(|(column, groups)| {
        groups.iter().enumerate().find_map(|(group, tabs)| tabs.iter().position(|tab| *tab == panel).map(|tab| (column, group, tab)))
    })
}

/// The groups of the expanded column and of the column of icons, with a place for every panel `set` does not show: a tab
/// beside a panel of its home group that `set` shows, else its whole home group, above Layers or below the icons.
fn all_groups(set: &PanelSet) -> [Vec<Vec<&'static str>>; 2] {
    let mut columns = [set.expanded, set.icons].map(|groups| groups.iter().map(|tabs| tabs.to_vec()).collect::<Vec<_>>());
    for (home, iconic) in HOME_GROUPS {
        if home.iter().all(|panel| tab_place(&columns, panel).is_none()) {
            let [expanded, icons] = &mut columns;
            if *iconic {
                icons.push(home.to_vec());
            } else {
                let layers = expanded.iter().position(|tabs| tabs.contains(&"layers")).unwrap_or(expanded.len());
                expanded.insert(layers, home.to_vec());
            }
            continue;
        }
        for (at, panel) in home.iter().enumerate() {
            if tab_place(&columns, panel).is_some() {
                continue;
            }
            let (before, after) = home.split_at(at);
            // After the panels it follows at home, where the nearest of them is; else before the next one.
            let place = match before.iter().rev().find_map(|panel| tab_place(&columns, panel)) {
                Some((column, group, tab)) => {
                    let last = before.iter().filter_map(|panel| tab_place(&columns, panel)).filter(|place| (place.0, place.1) == (column, group));
                    Some((column, group, last.map(|place| place.2).fold(tab, usize::max) + 1))
                }
                None => after.iter().find_map(|panel| tab_place(&columns, panel)),
            };
            if let Some((column, group, tab)) = place
                && let Some(tabs) = columns.get_mut(column).and_then(|groups| groups.get_mut(group))
            {
                tabs.insert(tab.min(tabs.len()), panel);
            }
        }
    }
    columns
}

/// Every panel laid out: the toolbar's column in a dock at the start edge, the canvas with the Timeline below it, an
/// end dock of two columns (from the window edge inward: the expanded groups, then the column of icons beside the
/// canvas), and each floating panel in its own window. [`build`] closes what `set` does not show, so every closed panel
/// keeps the place it comes back to.
fn full_layout(set: &PanelSet) -> Layout<String> {
    let group = |tabs: Vec<&'static str>| {
        let shown = set.expanded.iter().chain(set.icons).find(|shown| shown.iter().any(|panel| tabs.contains(panel)));
        let front = shown.and_then(|shown| shown.first()).and_then(|front| tabs.iter().position(|panel| panel == front));
        Group::new(tabs.into_iter().map(str::to_owned).collect(), front.unwrap_or(0))
    };
    let toolbar = Column::new(vec![Group::new(vec![TOOLBAR.to_owned()], 0)]).with_steps(1);
    let [expanded, icons] = all_groups(set);
    // Window › Agent's place, at the foot of the expanded column; no built-in workspace shows it.
    let agent = vec![crate::agent_panel::PANEL];
    let expanded = Column::new(expanded.into_iter().chain([agent]).map(group).collect());
    let icons = Column::new(icons.into_iter().chain([STYLE_GROUP.to_vec()]).map(group).collect()).with_iconic(true);
    let docked: Vec<String> = expanded.panels().chain(icons.panels()).cloned().collect();
    let canvas =
        Node::split(Axis::Y, SplitSize::FixedSecond(TIMELINE_HEIGHT), Node::tabs(vec![CANVAS.to_owned()], 0), Node::tabs(vec!["timeline".to_owned()], 0));
    let beside = Node::split(Axis::X, SplitSize::Ratio(0.8), canvas, Node::dock(DockEdge::End, vec![expanded, icons]));
    let root = Node::split(Axis::X, SplitSize::FixedFirst(TOOLBAR_DOCK_WIDTH), Node::dock(DockEdge::Start, vec![toolbar]), beside);
    // Ids from the table order, so the built-in layout's windows are the same on every build of it.
    let floating = PANELS
        .iter()
        .filter_map(|panel| panel.float_size.map(|size| (panel.id, size)))
        .zip(1_u64..)
        .filter(|((id, _), _)| !docked.iter().any(|panel| panel == id))
        .map(|((id, size), window)| Floating::single(window, vec![id.to_owned()], 0, float_rect(id, size)))
        .collect();
    Layout::new(Some(root), floating)
}

/// The built-in workspace `name` (Essentials for any other name): the full layout with the panels it does not show
/// closed, so each of them reopens at its place.
pub(crate) fn preset(name: &str) -> Workspace<String> {
    // Every app starts on this one and lists it among the built-in workspaces; it is the same each time.
    static DEFAULT: std::sync::OnceLock<Workspace<String>> = std::sync::OnceLock::new();
    if name == DEFAULT_PRESET { DEFAULT.get_or_init(|| build(&panel_set(name))).clone() } else { build(&panel_set(name)) }
}

/// The preset a first launch shows.
const DEFAULT_PRESET: &str = "Essentials";

/// The full layout with the panels `set` does not show closed.
fn build(set: &PanelSet) -> Workspace<String> {
    let layout = full_layout(set);
    let shown = |id: &str| id == TOOLBAR || (id == "timeline" && set.timeline) || set.expanded.iter().chain(set.icons).any(|tabs| tabs.contains(&id));
    // Panels closed in one step come back together (Window › Character brings Paragraph along). Notes, Brush Settings and
    // Brushes, and the panels whose group shows others, close one by one, so each comes back alone: F5 twice leaves no
    // Brushes icon behind.
    let alone = |id: &str| {
        let group = layout.place(&id.to_owned()).and_then(|place| layout.group(&place));
        id == NOTES || BRUSHES.contains(&id) || group.is_some_and(|group| group.panels.iter().any(|panel| shown(panel)))
    };
    let (mut single, together): (Vec<_>, Vec<_>) = PANELS.iter().map(|panel| panel.id).filter(|id| !shown(id)).partition(|id| alone(id));
    let close = |id: &'static str| Action::close(id.to_owned());
    // Closed first, so no other closed panel's place hangs on them: one that did would open as a tab of Brushes.
    single.sort_by_key(|id| !BRUSHES.contains(id));
    let below = set.icons.last().and_then(|tabs| tabs.first()).filter(|_| !BRUSHES.iter().any(|id| shown(id)));
    let mut workspace = Workspace::new(layout.clone());
    let closed = single
        .into_iter()
        .try_for_each(|id| workspace.apply(close(id), false, |panel: &String| permissions(panel)).map(drop))
        .and_then(|()| workspace.apply_all(together.into_iter().map(close), false, |panel: &String| permissions(panel)))
        .and_then(|_| {
            let (Some(icon), [settings, brushes]) = (below, BRUSHES) else { return Ok(()) };
            // Their own place is below the icons that show.
            workspace.forget_hidden(|panel| BRUSHES.contains(&panel.as_str()));
            let group = DockPlacement::group(true, None);
            [
                Action::open_at(settings.to_owned(), (*icon).to_owned(), group),
                Action::open_at(brushes.to_owned(), settings.to_owned(), DockPlacement::tab(None)),
                close(brushes),
                close(settings),
            ]
            .into_iter()
            .try_for_each(|action| workspace.apply(action, false, |panel: &String| permissions(panel)).map(drop))
        });
    // The built-in layout holds every registered panel once and each of them may close, so a refusal does not arise; the
    // full layout with every panel shown is the fallback.
    if closed.is_err() {
        workspace = Workspace::new(layout);
    }
    workspace
}

/// The workspace that saves from before the dock was a workspace changed: they load onto it as they looked (#28311).
pub(crate) fn legacy_workspace() -> Workspace<String> {
    build(&LEGACY_SET)
}

/// The workspace a first launch and Reset show: Essentials.
pub(crate) fn default_workspace() -> Workspace<String> {
    preset(DEFAULT_PRESET)
}

#[cfg(test)]
#[path = "brush_settings_tab_order_tests.rs"]
mod brush_settings_tab_order_tests;

#[cfg(test)]
#[path = "workspace_panel_sets_tests.rs"]
mod workspace_panel_sets_tests;
