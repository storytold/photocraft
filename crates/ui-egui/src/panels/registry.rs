//! The panel registry: every panel PhotoCraft shows in its workspace, with its name, icon, size policy, body and
//! panel menu, and the built-in workspaces those panels are arranged in.
//!
//! The dock (`panel_docking`) reads a panel's spec and body from here; the framework reads each panel's menu states as
//! a command source of its own ([`PanelEntry::states`]) and runs its fired commands through [`run_fired`]. One
//! arrangement serves every theme.

use craft::behavior::Axis;
use craft::behavior::dock::{Action, Column, DockEdge, DockPlacement, Floating, Group, Layout, Node, PanelPlace, Permissions, SplitSize, Workspace};
use craft::color_ui::ui::{ColorPanelCommand, ColorPanelLayout, ColorPanelMenu, ColorPanelShown};
use craft::ui::contract::{Scroll, ShowContainer as _};
use craft::ui::docking::DockHeights;
use craft::ui::layout_components::Stack;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};
use egui::{Rect, pos2, vec2};

use std::sync::Arc;

use super::PhotocraftApp;
use super::plugins_panel::PANEL as PLUGINS;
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
    PanelEntry {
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
        rows: super::properties::flyout_rows,
        states: super::properties::flyout_states,
        run: super::properties::run_flyout,
        closing_rows_only: true,
        menu_button: true,
        close_held: super::properties::masks_flyout::close_held,
        ..panel("properties", || tl!("Properties").to_string(), "adjustments", LEAST, super::properties::panel)
    },
    panel("adjustments", || tl!("Adjustments").to_string(), "contrast", LEAST, |app, ui| scrolled(app, ui, super::properties::adjustments::panel)),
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
    PanelEntry {
        rows: crate::type_tool::paragraph_menu_ui::panel_rows,
        states: crate::type_tool::paragraph_menu_ui::source_states,
        run: crate::type_tool::paragraph_menu_ui::run_fired,
        closing_rows_only: true,
        ..panel(
            "paragraph",
            || tl!("Paragraph").to_string(),
            "pilcrow",
            LEAST,
            |app, ui| scrolled(app, ui, |app, ui| crate::type_tool::character_panel(app, ui, true)),
        )
    },
    // The Navigator's preview grows with its group, as in Photoshop (#2726).
    PanelEntry { heights: Some(NAVIGATOR_HEIGHTS), ..panel("navigator", || tl!("Navigator").to_string(), "navigation", LEAST, super::navigator::navigator) },
    PanelEntry {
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
    // The reference's menu has only Tab Group, its manage entry and the closing rows (#30805).
    PanelEntry {
        rows: super::plugins_panel::panel_rows,
        closing_rows_only: true,
        ..panel(PLUGINS, || tl!("Plugins").to_string(), super::plugins_panel::ICON, LEAST, |app, ui| scrolled(app, ui, super::plugins_panel::body))
    },
    PanelEntry {
        rows: super::comps_ui::panel_rows,
        run: super::comps_ui::run_fired,
        ..panel("layerComps", || tl!("Layer Comps").to_string(), "copy", LEAST, super::comps_ui::panel)
    },
    panel(NOTES, || tl!("Notes").to_string(), "note", LEAST, crate::tools::analysis::notes_panel::body),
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
        rows: super::type_panels_ui::styles::paragraph_panel_rows,
        states: super::type_panels_ui::styles::paragraph_source_states,
        run: super::type_panels_ui::styles::paragraph_run_fired,
        ..floating(
            "paragraphStyles",
            || tl!("Paragraph Styles").to_string(),
            "pilcrow",
            [280.0, 360.0],
            |app, ui| super::type_panels_ui::styles::panel(app, ui, true),
        )
    },
    // Glyphs and Measurement Log hold collections that scroll themselves.
    PanelEntry {
        rows: super::type_panels_ui::glyphs::panel_rows,
        states: super::type_panels_ui::glyphs::source_states,
        run: super::type_panels_ui::glyphs::run_fired,
        closing_rows_only: true,
        ..floating("glyphs", || tl!("Glyphs").to_string(), "text_cursor", [360.0, 320.0], super::type_panels_ui::glyphs::body)
    },
    // The Timeline docks below the canvas; it lays out its own tracks.
    panel("timeline", || tl!("Timeline").to_string(), "split_horizontal", LEAST, super::timeline_ui::body),
    floating("modifierKeys", || tl!("Modifier Keys").to_string(), "keyboard", [240.0, 140.0], |app, ui| scrolled(app, ui, crate::modifier_keys::panel)),
    floating("gradientEditor", || tl!("Gradient Editor").to_string(), "blend", [520.0, 440.0], |app, ui| scrolled(app, ui, crate::gradient_ui::editor::show)),
    // Window › Agent docks at the foot of the expanded column (`full_layout`); it lays out and scrolls its own
    // conversation.
    panel(crate::agent_panel::PANEL, || tl!("Agent").to_string(), "robot", 160.0, crate::agent_panel::body),
    // The default workspace docks it below the canvas ([`BELOW_CANVAS`]); the size is the one it floats at.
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
        // Dropped at the left or right edge of the documents, a panel gets a dock column with a collapse bar, unless a
        // split stands between the documents and the dock (one saved by an earlier version, or made by a `left` or
        // `right` zone beside the documents).
        _ => Permissions::ALL.side_edge_columns(true),
    }
}

/// Runs a fired panel menu command through the panel whose command set it belongs to; `false` when none takes it.
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    PANELS.iter().any(|panel| (panel.run)(app, ctx, command))
}

/// The groups of saved layouts written before the workspace (`panels.<group>`, `dockTabs.<group>`,
/// `dock.collapsed`): each old group key with its panels in the fixed legacy order the `dockTabs` indices count in (the built-in
/// workspaces may list a group's tabs differently: Brush Settings comes first there). Color, Properties, Character and
/// Layers are the default expanded dock column from top to bottom; Navigator, History and Brushes the default column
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

/// The old groups the default expanded column holds, top to bottom; the rest are the column of icons.
const EXPANDED_GROUPS: [&str; 4] = ["color", "properties", "character", "layers"];

/// The width of the Start dock's split: the toolbar's dock takes its column's own width.
const TOOLBAR_DOCK_WIDTH: f32 = 60.0;

/// The panels of the History group that start closed, in every built-in workspace, and are not among [`LEGACY_GROUPS`].
pub(super) const STARTS_CLOSED: [&str; 2] = [PLUGINS, NOTES];

/// A built-in workspace group. Plugins (the third tab) and Notes (the last) share the History group without joining the
/// legacy visibility settings.
fn workspace_group(key: &str) -> Group<String> {
    let panels: &[&str] = match key {
        // Brush Settings is the first tab (#27467); `LEGACY_GROUPS` keeps the order the `dockTabs` indices count in.
        "brushes" => &["brushSettings", "brushes"],
        _ => LEGACY_GROUPS.iter().find(|(group, _)| *group == key).map_or(&[], |(_, panels)| *panels),
    };
    let mut panels: Vec<String> = panels.iter().copied().map(str::to_owned).collect();
    if key == "history" {
        panels.insert(panels.len().min(2), PLUGINS.to_owned());
        panels.push(NOTES.to_owned());
    }
    Group::new(panels, 0)
}

/// The style panels, one group below the [`LEGACY_GROUPS`] of the column of icons (#27594). They floated in the layouts
/// saved before, so they are not among those.
pub(crate) const STYLE_GROUP: [&str; 2] = ["paragraphStyles", "characterStyles"];

/// The panels below the canvas in the default workspace, one group: the Measurement Log is the tab after the Timeline
/// (#30814). In the other built-in workspaces it floats at first.
const BELOW_CANVAS: [&str; 2] = ["timeline", "measurementLog"];

/// The size Glyphs opens at beside the column of icons, tab strip included, until the user resizes it (#30298).
const GLYPHS_FLYOUT: [f32; 2] = [305.0, 245.0];

/// Every panel laid out: the toolbar's column in a dock at the start edge, the canvas with the Timeline below it, an
/// end dock of two columns (from the window edge inward: the expanded groups, then the column of icons Photoshop keeps
/// beside the canvas), and each floating panel in its own window. The built-in workspaces close what they do not show,
/// so every closed panel keeps the place it comes back to. In the `default` workspace Glyphs is
/// the last icon and the Measurement Log joins the Timeline's group, else they float.
fn full_layout(default: bool) -> Layout<String> {
    let toolbar = Column::new(vec![Group::new(vec![TOOLBAR.to_owned()], 0)]).with_steps(1);
    // Window › Agent's place, at the foot of the expanded column; no built-in workspace shows it.
    let agent = Group::new(vec![crate::agent_panel::PANEL.to_owned()], 0);
    let expanded = Column::new(EXPANDED_GROUPS.iter().map(|key| workspace_group(key)).chain(std::iter::once(agent)).collect());
    let styles = Group::new(STYLE_GROUP.map(str::to_owned).to_vec(), 0);
    let icon_groups = LEGACY_GROUPS.iter().map(|(key, _)| *key).filter(|key| !EXPANDED_GROUPS.contains(key)).map(workspace_group);
    let mut glyphs = Group::new(vec!["glyphs".to_owned()], 0);
    [glyphs.flyout_width, glyphs.flyout_height] = GLYPHS_FLYOUT.map(Some);
    let icons = Column::new(icon_groups.chain(std::iter::once(styles)).chain(default.then_some(glyphs)).collect()).with_iconic(true);
    let below = if default { BELOW_CANVAS.map(str::to_owned).to_vec() } else { vec!["timeline".to_owned()] };
    let canvas = Node::split(Axis::Y, SplitSize::FixedSecond(TIMELINE_HEIGHT), Node::tabs(vec![CANVAS.to_owned()], 0), Node::tabs(below, 0));
    let beside = Node::split(Axis::X, SplitSize::Ratio(0.8), canvas, Node::dock(DockEdge::End, vec![expanded, icons]));
    let root = Node::split(Axis::X, SplitSize::FixedFirst(TOOLBAR_DOCK_WIDTH), Node::dock(DockEdge::Start, vec![toolbar]), beside);
    // Ids from the table order, so the built-in layout's windows are the same on every build of it.
    let floating = PANELS
        .iter()
        .filter_map(|panel| panel.float_size.map(|size| (panel.id, size)))
        .zip(1_u64..)
        .filter(|((id, _), _)| !STYLE_GROUP.contains(id) && !(default && (*id == "glyphs" || BELOW_CANVAS.contains(id))))
        .map(|((id, size), window)| Floating::single(window, vec![id.to_owned()], 0, float_rect(id, size)))
        .collect();
    Layout::new(Some(root), floating)
}

/// The panels a built-in workspace shows, by name; any other name is Essentials.
fn preset_panels(name: &str) -> Vec<&'static str> {
    let groups: &[&str] = match name {
        "Core Tools" => &["properties", "layers", "history"],
        "Photography" => &["navigator", "history", "properties", "layers"],
        "Painting" => &["color", "layers"],
        // Room for typography beside Properties and Layers.
        "Graphic and Web" => &["properties", "character", "layers"],
        // Color includes Swatches; the Navigator keeps the pixel canvas easy to inspect.
        "Pixel Art" => &["color", "navigator", "layers"],
        "Motion" => &["properties", "layers"],
        _ => &["color", "properties", "layers", "navigator", "history", "brushes"],
    };
    let mut shown: Vec<&'static str> = vec![TOOLBAR];
    // Brush Settings shares the Brushes tab group but starts closed: `load_at_launch` still treats it as a
    // transient panel and closes it on a fresh launch, and Window › Brush Settings (F5) opens it into that group.
    shown.extend(
        LEGACY_GROUPS.iter().filter(|(key, _)| groups.contains(key)).flat_map(|(_, panels)| panels.iter().copied()).filter(|panel| *panel != "brushSettings"),
    );
    if name == "Motion" {
        shown.push("timeline");
    }
    if name == "Core Tools" {
        // Layers stands alone, and the icons are History and Actions.
        shown.retain(|panel| !["channels", "paths", "layerComps"].contains(panel));
    }
    shown
}

/// The built-in workspace `name` (Essentials for any other name): the full layout with the panels it does not show
/// closed, so each of them reopens at its place.
pub(crate) fn preset(name: &str) -> Workspace<String> {
    // Every app starts on this one and lists it among the built-in workspaces; it is the same each time.
    static DEFAULT: std::sync::OnceLock<Workspace<String>> = std::sync::OnceLock::new();
    if name == DEFAULT_PRESET { DEFAULT.get_or_init(|| build_preset(name)).clone() } else { build_preset(name) }
}

/// The preset a first launch shows.
const DEFAULT_PRESET: &str = "Essentials";

fn build_preset(name: &str) -> Workspace<String> {
    let shown = preset_panels(name);
    // Glyphs and the Measurement Log are docked in the default workspace; in the others they float at first (#30298,
    // #30814).
    let default = name == DEFAULT_PRESET;
    // Panels of one group that close together come back together. Plugins and Notes close on their own, so that restoring a
    // preset's History group leaves them closed until requested, and so does the Measurement Log beside the Timeline.
    let apart: Vec<&str> = STARTS_CLOSED.into_iter().chain(default.then_some("measurementLog")).collect();
    let closes = PANELS.iter().map(|panel| panel.id).filter(|id| !apart.contains(id) && !shown.contains(id)).map(|id| Action::close(id.to_owned()));
    let mut workspace = Workspace::new(full_layout(default));
    let separate = apart.iter().try_for_each(|id| workspace.apply(Action::close((*id).to_owned()), false, |panel: &String| permissions(panel)).map(drop));
    // The built-in layout holds every registered panel once and each of them may close, so a refusal does not arise; the
    // full layout with every panel shown is the fallback.
    if separate.and_then(|_| workspace.apply_all(closes, false, |panel: &String| permissions(panel))).is_err() {
        workspace = Workspace::new(full_layout(default));
    }
    keep_glyphs_apart(&Workspace::new(full_layout(default)), &[], &mut workspace);
    workspace
}

/// Keeps the places Glyphs and the style panels return to independent of each other (#30298), after `actions` made
/// `after` of `before`. They are neighbours at the foot of the column of icons, so the dock would record one's place
/// against the other and take it along wherever the other goes. A place recorded that way is taken as if the other were
/// not there, and Glyphs, which opens at the foot, goes below the style group again. An order the user chose, Glyphs
/// above the style group, stays as recorded.
pub(crate) fn keep_glyphs_apart(before: &Workspace<String>, actions: &[Action<String>], after: &mut Workspace<String>) {
    let mut hidden = after.hidden().to_vec();
    let mut floated = after.floated().to_vec();
    let mut rewritten = false;
    let layout = before.layout();
    let floats = |layout: &Layout<String>, panel: &String| layout.floating.iter().any(|window| window.contains(panel));
    // Only the places these actions recorded: of a panel they closed, or floated out of the dock.
    let closed = hidden.iter_mut().filter(|(panel, _)| layout.contains(panel));
    let undocked = floated.iter_mut().filter(|(panel, _)| layout.contains(panel) && !floats(layout, panel) && floats(after.layout(), panel));
    for (panel, location) in closed.chain(undocked) {
        let style = STYLE_GROUP.contains(&panel.as_str());
        let DockPlacement::Group { below, .. } = location.placement else { continue };
        let linked = location.anchor.as_deref().is_some_and(|anchor| match panel.as_str() {
            "glyphs" => below && STYLE_GROUP.contains(&anchor),
            _ => style && !below && anchor == "glyphs",
        });
        if !linked {
            continue;
        }
        // The layout without the other one and without what else closed here: what is left to be placed against.
        let mut without = layout.clone();
        for other in layout.panels() {
            let theirs = if style { other == "glyphs" } else { STYLE_GROUP.contains(&other.as_str()) };
            if other != panel && (theirs || !after.layout().contains(other)) {
                // One the layout would not close stays, and the place is taken beside it.
                let _ = without.apply(Action::close(other.clone()));
            }
        }
        // With no other group in its column or window the two stay as the user put them: the layout then names a
        // neighbouring column as the anchor (a `Column` placement), which is no place beside the panel's own group.
        if let Ok(alone) = without.location(panel)
            && alone.anchor.is_some()
            && matches!(alone.placement, DockPlacement::Group { .. })
        {
            (location.anchor, location.placement, location.size, location.sibling) = (alone.anchor, alone.placement, alone.size, alone.sibling);
            rewritten = true;
        }
    }
    if rewritten {
        // Not `replace`, which would give every floating window a new id and so a new OS window.
        *after = Workspace::from_parts(after.layout().clone(), hidden, floated);
    }

    let glyphs = "glyphs".to_owned();
    // The place Glyphs was opened at, when these actions opened it or docked it back.
    let place = actions.iter().find_map(|action| match action {
        Action::Open { panel, .. } if *panel == glyphs && !layout.contains(panel) => {
            before.hidden().iter().find(|(hidden, _)| hidden == panel).map(|(_, location)| location)
        }
        Action::Restore { panel, location, .. } if *panel == glyphs => Some(location),
        _ => None,
    });
    if place.is_none_or(|place| place.anchor.as_deref().is_some_and(|anchor| STYLE_GROUP.contains(&anchor))) {
        return;
    }
    let above_styles = after.layout().place(&glyphs).is_some_and(|place| {
        let groups = after.layout().column(&place).map(|column| &column.groups[..]).unwrap_or_default();
        let Some(at) = place.group_index() else { return false };
        groups.get(at).is_some_and(|group| group.panels.len() == 1)
            && groups.get(at + 1).is_some_and(|below| below.panels.iter().all(|panel| STYLE_GROUP.contains(&panel.as_str())))
    });
    // Unlocked: this is part of opening the panel, which a locked workspace allows. A refusal leaves it above them.
    if above_styles && let Err(error) = after.apply(Action::step_group(glyphs, false), false, |panel: &String| permissions(panel)) {
        log::warn!("Glyphs did not go below the style panels: {error}");
    }
}

/// The panels of the group holding `panel`, in order; just `panel` when it sits in no tab group, none when it is not in
/// `layout`.
fn group_of(layout: &Layout<String>, panel: &String) -> Vec<String> {
    let Some(place) = layout.place(panel) else { return Vec::new() };
    if let Some(group) = layout.group(&place) {
        return group.panels.clone();
    }
    match layout.node_of(&place) {
        Some(Node::Tabs { panels, .. }) => panels.clone(),
        _ => vec![panel.clone()],
    }
}

/// Keeps the place the Timeline returns to below the canvas when the Measurement Log moves away (#30814). With the
/// Timeline closed, opening the log restores it at the Timeline's place, and the dock then records the Timeline as a tab
/// before the log, so that opening it joins the log. Hidden records are not updated when the log moves, so a log that
/// was floated, or dragged into another group, would take the Timeline along. When `actions` made `after` of `before`
/// and moved the log out of its group while the Timeline is closed and recorded against it, the Timeline takes the place
/// the log left: the log's location before the actions, unless that was beside a panel the actions moved with the log, when it
/// is the Timeline's own place below the canvas. A Timeline that closed in a window keeps that window's rectangle and
/// loses only its tie to the log.
pub(crate) fn keep_timeline_below_canvas(before: &Workspace<String>, actions: &[Action<String>], after: &mut Workspace<String>) {
    let (log, timeline) = ("measurementLog".to_owned(), "timeline".to_owned());
    let (from, to) = (before.layout(), after.layout());
    let Some(at) = after.hidden().iter().position(|(panel, location)| *panel == timeline && location.anchor.as_ref() == Some(&log)) else { return };
    if !from.contains(&log) || !to.contains(&log) || from.contains(&timeline) || to.contains(&timeline) {
        return;
    }
    // Only a move of the log itself, alone or with its group, column or window; another panel that joins it is no move.
    // `carried` holds the panels these moves took along with it.
    let place = from.place(&log);
    let column = || place.as_ref().and_then(|place| from.column(place)).map(|column| column.panels().cloned().collect::<Vec<_>>());
    let mut carried: Vec<String> = Vec::new();
    let mut moved = false;
    for action in actions {
        let unit = match action {
            Action::Move { panel, .. } | Action::MovePanel { panel, .. } | Action::Float { panel, .. } if *panel == log => vec![log.clone()],
            Action::MoveGroup { panel, .. } => Some(group_of(from, panel)).filter(|group| group.contains(&log)).unwrap_or_default(),
            Action::MoveColumn { panel, .. } | Action::MoveWindow { panel, .. } => column().filter(|members| members.contains(panel)).unwrap_or_default(),
            _ => Vec::new(),
        };
        moved |= !unit.is_empty();
        carried.extend(unit);
    }
    let floats = |layout: &Layout<String>| matches!(layout.place(&log), Some(PanelPlace::Floating { .. }));
    let mates = |layout: &Layout<String>| group_of(layout, &log).into_iter().filter(|member| *member != log).collect::<Vec<_>>();
    let left = moved && (mates(from) != mates(to) || floats(from) != floats(to) || place != to.place(&log));
    if !left {
        return;
    }
    let mut hidden = after.hidden().to_vec();
    let record = &mut hidden[at].1;
    if record.floating.is_some() {
        // A Timeline that closed in a window comes back at that window's rectangle: only its tie to the log goes, so that
        // it follows the log into no other window or group.
        (record.anchor, record.placement, record.size, record.sibling) = (None, DockPlacement::tab(None), None, Vec::new());
    } else {
        // Where the log stood; when what it stood beside moved with it, the Timeline's own place in the layout of one panel
        // below the canvas.
        let standing = from
            .location(&log)
            .ok()
            .filter(|location| location.floating.is_none() && location.anchor.as_ref().is_some_and(|anchor| to.contains(anchor) && !carried.contains(anchor)));
        let Some(standing) = standing
            .or_else(|| full_layout(false).location(&timeline).ok())
            .filter(|location| location.anchor.as_ref().is_some_and(|anchor| to.contains(anchor)))
        else {
            return;
        };
        // Its own group, height and the rest stay.
        (record.anchor, record.placement, record.size, record.sibling) = (standing.anchor, standing.placement, standing.size, standing.sibling);
    }
    // Not `replace`, which would give every floating window a new id and so a new OS window.
    *after = Workspace::from_parts(after.layout().clone(), hidden, after.floated().to_vec());
}

/// The workspace a first launch and Reset show: Essentials.
pub(crate) fn default_workspace() -> Workspace<String> {
    preset(DEFAULT_PRESET)
}

#[cfg(test)]
#[path = "brush_settings_tab_order_tests.rs"]
mod brush_settings_tab_order_tests;

#[cfg(test)]
#[path = "measurement_log_dock_tests.rs"]
mod measurement_log_dock_tests;
