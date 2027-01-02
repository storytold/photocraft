//! The Preferences rows the app draws itself (`RuleKind::Custom`): memory, graphics, scratch disks, the lists with a
//! Clear button, the pressure curve, the tablet input and the Appearance page; and the Agents page
//! (`craft::automation::ui::agents`), drawn whole on the desktop. Every row edits the window's draft; nothing is
//! written before Apply or OK.

use craft::behavior::{IconId, NumberCodec, PaintedCursor};
use craft::theme::variant::Tone;
use craft::theme::{ModeChoice, Rgba, Size, Srgba, TextSize, ThemeId};
use craft::theme_store::{AppearanceAction, AppearanceDraft, SelectionChange, SuiteView, Target};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::choice::{Checkbox, Radio, RadioGroup, Swatch};
use craft::ui::contract::{Bind, Entry, FieldLayout, Gap, Props as _, Show as _, ShowContainer as _, Sizing, TooltipSpec};
use craft::ui::display::{Divider, Elide, Icon, Picture, PictureSize, Shade, Text};
use craft::ui::form::Field;
use craft::ui::layout::RowAlign;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::notices::{Notice, NoticeLayout};
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::patterns::preferences::appearance::AppearanceGroup;
use craft::ui::patterns::preferences::{PageSetting, PathSetting, setting_row};
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use craft::ui::primitives::painted_image;
use craft::ui::runtime::cursor::CursorBitmap;
use craft::ui::runtime::env::{Env, Label, UnitKind, Word};
use craft::ui::runtime::requests::ColorRequest;
use craft::ui::sections::GroupBox;
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, TextField, TextWords};
use craft::ui::value_drag::Slider;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use super::fields::{
    AUTOSAVE, AUTOSAVE_MINUTES, HAPTIC_REQUIREMENTS, NOTIFICATIONS_INTRO, NOTIFICATIONS_SYSTEM_ALERTS, PrefPages, QUIET_MODE, RECENT_FONTS,
    RESET_WARNING_DIALOGS_ROW, RESTORE_DEFAULT_WORKSPACES_ROW, RICH_TOOLTIPS, SAVE_IN_BACKGROUND, choice_label,
};
use super::{PhotocraftApp, prefs};
use craft::ui::patterns::preferences::{CustomSettings, PreferencesWords, SettingsDraft};
use photocraft_engine::prefs::{BrushTipOutlineWeight, RawIntent, RawSharpen, RawSharpenAmount};

pub(super) mod artboard_guides;
#[path = "path_control_color_rows.rs"]
pub(super) mod path_control_color_rows;
mod scratch_drives;
pub(super) mod screen_mode_canvas;

/// File Handling › Recent File List Contains, the length of File › Open Recent.
pub(super) const RECENT_FILE_COUNT: &str = "fileHandling.recentFileCount";
const MEMORY_PERCENT: &str = "performance.memoryUsagePercent";
const MEMORY_MB: &str = "performance.memoryUsageMb";
pub(super) const HISTORY_STATES: &str = "performance.historyStates";
pub(super) const CACHE_LEVELS: &str = "performance.cacheLevels";
const CACHE_TILE_SIZE: &str = "performance.cacheTileSize";
const RENDERING_MODE: &str = "performance.renderingMode";
const USE_GPU: &str = "performance.useGpu";
const GPU_BACKEND: &str = "performance.gpuBackend";
const GPU_ADAPTER: &str = "performance.gpuAdapter";
pub(super) const SCRATCH_DISKS: &str = "scratchDisks.disks";
const APPEARANCE_MODE: &str = "interface.appearanceMode";
const CMD_H_HIDES_APP: &str = "interface.cmdHHidesApp";
const LIGHT_THEME: &str = "interface.lightTheme";
const DARK_THEME: &str = "interface.darkTheme";
const FAVORITE_THEMES: &str = "interface.favoriteThemes";
const DENSITY: &str = "interface.density";
const UI_FONT_SIZE: &str = "interface.uiFontSize";
const RAW_XMP_SIDECARS: &str = "rawDefaults.writeXmpSidecars";
const RAW_IGNORE_XMP_SIDECARS: &str = "rawDefaults.ignoreXmpSidecars";
const RAW_RESOLUTION: &str = "rawDefaults.resolution";
const RAW_RESOLUTION_UNIT: &str = "rawDefaults.resolutionUnit";
const RAW_COLOR_SPACE: &str = "rawDefaults.colorSpace";
pub(super) const RAW_INTENT: &str = "rawDefaults.intent";
pub(super) const RAW_SIMULATE_PAPER_INK: &str = "rawDefaults.simulatePaperInk";
pub(super) const SPRING_TIMING: &str = "tools.springLoadedTimingMs";
pub(super) const GAMUT_OPACITY: &str = "transparencyAndGamut.gamutWarningOpacity";
const RAW_SHARPEN_FOR: &str = "rawDefaults.sharpenFor";
const RAW_SHARPEN_AMOUNT: &str = "rawDefaults.sharpenAmount";
const GRIDLINE_EVERY: &str = "guidesGridAndSlices.gridlineEvery";
const GRID_UNIT: &str = "guidesGridAndSlices.gridUnit";
const GRID_SUBDIVISIONS: &str = "guidesGridAndSlices.subdivisions";
pub(super) const COLUMN_WIDTH: &str = "unitsAndRulers.columnWidth";
pub(super) const GUTTER: &str = "unitsAndRulers.gutter";
pub(super) const COLUMN_WIDTH_UNIT: &str = "unitsAndRulers.columnWidthUnit";
pub(super) const GUTTER_UNIT: &str = "unitsAndRulers.gutterUnit";
pub(super) const PRINT_RESOLUTION: &str = "unitsAndRulers.printResolution";
pub(super) const SCREEN_RESOLUTION: &str = "unitsAndRulers.screenResolution";
pub(super) const PRINT_RESOLUTION_UNIT: &str = "unitsAndRulers.printResolutionUnit";
pub(super) const SCREEN_RESOLUTION_UNIT: &str = "unitsAndRulers.screenResolutionUnit";
pub(super) const POINT_SIZE: &str = "unitsAndRulers.pointSize";
const HOVER_LINE: &str = "guidesGridAndSlices.hoverLineColor";
const HOVER_WIDTH: &str = "guidesGridAndSlices.hoverLineWidth";
const HOVER_PANEL: &str = "guidesGridAndSlices.hoverPanelColor";
pub(super) const GRID_COLORS: &str = "transparencyAndGamut.gridColors";
pub(super) const GRID_CUSTOM_LIGHT: &str = "transparencyAndGamut.customLight";
pub(super) const GRID_CUSTOM_DARK: &str = "transparencyAndGamut.customDark";
/// A picker request for the first color of Custom…, followed by the second on OK.
pub(super) const GRID_PICK_PAIR: &str = "transparencyAndGamut.pickCustomPair";
pub(super) const GAMUT_COLOR: &str = "transparencyAndGamut.gamutWarningColor";
/// The Interface setting whose row is the Color / Border grid of the screen modes ([`screen_mode_canvas`]).
pub(super) const CANVAS_COLOR: &str = "interface.canvasColor";
/// The page agents' settings live on, drawn whole by [`craft::automation::ui::agents::AgentsPage`].
#[cfg(not(target_arch = "wasm32"))]
pub(super) const AGENTS_PAGE: &str = "integrations";
/// Let Agents Connect on the Agents page: without the suite's `AI-MCP` flag, the person's consent to agents.
#[cfg(not(target_arch = "wasm32"))]
const CONNECT_AGENTS: &str = "integrations.connectAgents";
/// Preferences › History Log (#25940): the check box that titles the page's one group, and the settings inside it.
pub(super) const HISTORY_LOG_ENABLED: &str = "historyLog.enabled";
pub(super) const HISTORY_LOG_DESTINATION: &str = "historyLog.destination";
pub(super) const HISTORY_LOG_FILE: &str = "historyLog.filePath";
pub(super) const HISTORY_LOG_DETAIL: &str = "historyLog.detail";
/// The scratch disk entry that names the system's temporary folder rather than a path.
const SYSTEM_TEMP: &str = "(system temp)";

/// The custom rows of the Preferences window. They read a copy of what they need from the app, taken before each pass
/// of the dialog host (`PrefsCustom::new`), because the dialog runs inside the host and has no app to read.
#[derive(Clone)]
pub(super) struct PrefsCustom {
    suite: Option<SuiteView>,
    picker_open: bool,
    /// Where the Advanced Graphics Processor Settings dialog keeps whether it is open ([`AdvancedGpu`]).
    ctx: egui::Context,
    /// History Log's save dialog is out: the window waits for its answer as it does for a Color Picker.
    log_file_pick_open: bool,
    // Shared only by clones for this Preferences pass; never a global pending picker request.
    pending_color: Arc<Mutex<Option<ColorRequest>>>,
    lang: crate::i18n::Lang,
    /// The name of the graphics card the window draws with; empty when none is known.
    gpu_name: String,
    gpu_info: Vec<String>,
    adapters: Vec<String>,
    /// The memory PhotoCraft can reach, which Memory Usage is a percent of.
    reachable_ram: Option<u64>,
    raw_cameras: super::fields::raw_opening_defaults::Cameras,
    /// Holding Ctrl+Alt at launch opens Scratch Disk Preferences here, so the Scratch Disks page says so.
    scratch_launch_keys: bool,
    /// Whether ⌘H Hides PhotoCraft would put View › Extras on ⌃⌘H ([`extras_moves_with_cmd_h`]).
    extras_moves: bool,
    /// The path tools' gear colour, which Path Options shows when no entry has it.
    path_color: Option<[u8; 3]>,
    /// The agent link's state, or why there is no link ([`crate::Services::agent_link_status`]), for the Agents page.
    #[cfg(not(target_arch = "wasm32"))]
    agent_status: craft::automation::agents::AgentLinkStatus,
    /// This window has an agent link; without one (nightly builds, or a control server that only
    /// environment variables asked for couldn't start) Let Agents Connect would do nothing.
    #[cfg(not(target_arch = "wasm32"))]
    has_agent_link: bool,
    /// The suite's `AI-MCP` flag: the Agents page points to the ArtCraft Launcher's switch.
    #[cfg(not(target_arch = "wasm32"))]
    mcp_flag: bool,
}

impl PrefsCustom {
    /// Why the window can't be confirmed now: the dialog that is open over it. Read when asked, not once a pass, so a
    /// dialog opened in this pass counts at once.
    pub(super) fn nested_refusal(&self) -> Option<&'static str> {
        if self.log_file_pick_open {
            Some(tl!("Close the save dialog first."))
        } else if self.picker_open {
            Some(tl!("Close the Color Picker first."))
        } else if self.ctx.data(|data| data.get_temp::<AdvancedGpu>(advanced_gpu_id())).is_some_and(|state| state.open) {
            Some(tl!("Close Advanced Graphics Processor Settings first."))
        } else {
            None
        }
    }

    /// Whether the Agents page has the Let Agents Connect box.
    #[cfg(not(target_arch = "wasm32"))]
    fn offers_connect(&self) -> bool {
        !self.mcp_flag && self.has_agent_link
    }

    /// The settings the Agents page draws, for the search's suggestions and results (#25898).
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn agents_settings(&self, app: &str) -> Vec<PageSetting> {
        let connect = PageSetting::new(CONNECT_AGENTS, Word::plain("Let Agents Connect"))
            .description(Word::plain("AI apps such as Claude can open, edit and save documents in this window. Only programs on this computer can connect."));
        let rows = craft::automation::ui::agents::AgentsPage::settings(AGENTS_PAGE, app, self.mcp_flag);
        self.offers_connect().then_some(connect).into_iter().chain(rows).collect()
    }

    pub(super) fn take_pending_color(&self) -> Option<ColorRequest> {
        self.pending_color.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
    }

    /// The rows for the next pass. `picker_open` is the dialog host's answer: whether a Color Picker opened from the
    /// window is open.
    pub(super) fn new(app: &PhotocraftApp, picker_open: bool) -> Self {
        let mut gpu_info = app.perf.gpu_info.lines();
        gpu_info.extend(gpu_memory_lines(app));
        PrefsCustom {
            suite: app.framework.appearance_view(),
            picker_open,
            ctx: app.ctx().clone(),
            log_file_pick_open: log_file_pick_open(app.ctx()),
            pending_color: Arc::default(),
            lang: crate::i18n::Lang::from_pref(&app.session.prefs().interface.language),
            gpu_name: app.perf.gpu_info.adapter.clone(),
            gpu_info,
            adapters: app.perf.gpu_info.adapters.clone(),
            reachable_ram: photocraft_engine::memory::reachable_memory(),
            raw_cameras: super::fields::raw_opening_defaults::cameras(app),
            scratch_launch_keys: app.services.scratch_disk_keys_held.is_some(),
            extras_moves: extras_moves_with_cmd_h(app),
            path_color: app.ui.tool_options.path_options.color,
            #[cfg(not(target_arch = "wasm32"))]
            agent_status: app.services.agent_link_status(),
            #[cfg(not(target_arch = "wasm32"))]
            has_agent_link: app.services.agent_link.is_some(),
            #[cfg(not(target_arch = "wasm32"))]
            mcp_flag: app.services.agent_switch.as_ref().is_some_and(|switch| switch.mcp_flag()),
        }
    }
}

// Every custom row and page writes the draft only: none has state of its own to report changed.
impl CustomSettings<PrefPages> for PrefsCustom {
    fn row(&mut self, ui: &mut egui::Ui, key: &str, draft: &mut SettingsDraft) -> bool {
        match key {
            RESET_WARNING_DIALOGS_ROW => {
                Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    // A browser tab closes without the exit hook that runs the reset.
                    if !cfg!(target_arch = "wasm32") && Button::new(tl!("Reset Preferences On Quit")).show(ui).clicked() {
                        ui.data_mut(|data| data.insert_temp(reset_preferences_on_quit_id(), true));
                    }
                    if Button::new(tl!("Reset All Warning Dialogs")).show(ui).clicked() {
                        ui.data_mut(|data| data.insert_temp(reset_warning_dialogs_id(), true));
                    }
                });
            }
            RESTORE_DEFAULT_WORKSPACES_ROW => {
                Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    let tip = tl!("Lists the built-in workspaces you deleted again.");
                    if Button::new(tl!("Restore Default Workspaces")).tooltip(tip).show(ui).clicked() {
                        ui.data_mut(|data| data.insert_temp(restore_default_workspaces_id(), true));
                    }
                });
            }
            artboard_guides::SHOW_INACTIVE => artboard_guides::rows(ui, draft, &self.pending_color),
            artboard_guides::GUIDE_COLOR | artboard_guides::SMART_GUIDE_COLOR | artboard_guides::GRID_COLOR | artboard_guides::SLICE_COLOR => {
                artboard_guides::color_rows(ui, key, draft, &self.pending_color)
            }
            MEMORY_MB => {
                GroupBox::new(tl!("Memory Usage"), None).show(ui, |ui, _| {
                    memory_usage_rows(ui, draft, self.reachable_ram);
                });
            }
            HISTORY_STATES | CACHE_LEVELS => performance_count_row(ui, draft, key),
            super::fields::GRAPHICS_PROCESSOR => self.graphics_processor_box(ui, draft),
            super::fields::CACHE_LEVELS_NOTE => cache_levels_note(ui),
            HISTORY_LOG_ENABLED => history_log_group(ui, draft),
            super::fields::EXPORT_LOCATION => export_location_row(ui, draft),
            RAW_XMP_SIDECARS => raw_xmp_sidecars_row(ui, draft),
            SCRATCH_DISKS => {
                scratch_disks_row(ui, draft);
                if self.scratch_launch_keys {
                    scratch_launch_hint(ui);
                }
            }
            "fileHandling.recentFiles" | "type.favoriteFonts" => self.clear_row(ui, key, draft),
            "tools.pressureCurve" => pressure_curve_row(ui, draft),
            CMD_H_HIDES_APP => self.cmd_h_hides_app_row(ui, draft),
            // The Notifications page's intro line (#17388): one caption, no control and no second
            // label, and the same translate-then-draw path as every other line in this file, so a
            // non-English interface shows its own words instead of the English literal.
            NOTIFICATIONS_INTRO => help(ui, tl!("Set your notification preferences.")),
            // Always shown, on every platform (#25897).
            HAPTIC_REQUIREMENTS => {
                help(ui, tl!("A haptics-supporting device, Windows 11 build 28000 or later, and the Windows setting for Haptic Signals must all be present."))
            }
            // The System alerts row has no control, but the ticket asks for the info glyph beside its
            // static label. A labelled `Icon` is an image in the accessibility tree and takes no focus,
            // so it never becomes a tab stop.
            NOTIFICATIONS_SYSTEM_ALERTS => {
                Icon::new(IconSpec::svg(IconId::new("info"))).label(tl!("System alerts (always active)")).show(ui);
            }
            QUIET_MODE => quiet_mode_row(ui, draft),
            RICH_TOOLTIPS => rich_tooltips_row(ui, draft),
            SAVE_IN_BACKGROUND | AUTOSAVE | AUTOSAVE_MINUTES => recovery_row(ui, key, draft),
            APPEARANCE_MODE => self.appearance_row(ui, draft),
            RAW_RESOLUTION => raw_resolution_row(ui, draft),
            SPRING_TIMING => spring_timing_row(ui, draft),
            GAMUT_COLOR => {
                let settings = draft.get::<prefs::TransparencyAndGamut>("transparencyAndGamut").unwrap_or_default();
                let [r, g, b] = settings.gamut_color();
                let color = craft::theme::Srgba::from(craft::theme::Rgba::rgb(r, g, b));
                let swatch = Swatch::new(tl!("Color"), color).picker(GAMUT_COLOR).tooltip(tl!("Color to use for out of gamut image areas")).show(ui);
                if let Some(request) = swatch.pick_color {
                    *self.pending_color.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(request);
                }
            }
            GAMUT_OPACITY => {
                Row::new().show(ui, |ui, _| {
                    gamut_warning_opacity_row(ui, draft);
                    Text::new("%").show(ui);
                });
            }
            RECENT_FONTS => recent_fonts_row(ui, draft),
            RECENT_FILE_COUNT => recent_file_count_row(ui, draft),
            RAW_COLOR_SPACE => raw_color_space_row(ui, draft),
            RAW_INTENT => raw_intent_row(ui, draft),
            RAW_SIMULATE_PAPER_INK => raw_simulate_paper_ink_row(ui, draft),
            RAW_SHARPEN_FOR => raw_sharpen_for_row(ui, draft),
            RAW_SHARPEN_AMOUNT => raw_sharpen_amount_row(ui, draft),
            super::fields::TYPE_ENGINE_NOTE => type_engine_note(ui),
            super::fields::OPTIMIZE_CACHE => optimize_cache_row(ui, draft),
            super::fields::raw_workflow_presets::WORKFLOW_PRESET => super::fields::raw_workflow_presets::row(ui, draft),
            super::fields::raw_opening_defaults::GLOBAL => super::fields::raw_opening_defaults::rows(ui, draft, &self.raw_cameras),
            GRIDLINE_EVERY => gridline_every_row(ui, draft),
            GRID_UNIT => grid_unit_row(ui, draft, self.lang),
            GRID_SUBDIVISIONS => grid_subdivisions_row(ui, draft),
            COLUMN_WIDTH | GUTTER => column_size_row(ui, draft, key),
            PRINT_RESOLUTION | SCREEN_RESOLUTION => preset_resolution_row(ui, draft, key),
            POINT_SIZE => point_size_rows(ui, draft),
            HOVER_LINE => hover_line_row(ui, draft, &self.pending_color),
            CANVAS_COLOR => screen_mode_canvas::grid(ui, draft, &self.pending_color),
            HOVER_WIDTH => hover_width_row(ui, draft, self.lang),
            HOVER_PANEL => hover_panel_row(ui, draft),
            GRID_COLORS => grid_colors_row(ui, draft, &self.pending_color),
            path_control_color_rows::PATH_COLOR => path_control_color_rows::path_row(ui, draft, self.path_color),
            path_control_color_rows::CONTROL_COLOR => path_control_color_rows::control_row(ui, draft),
            _ => {}
        }
        false
    }

    fn page(&mut self, ui: &mut egui::Ui, page: &str, draft: &mut SettingsDraft) -> bool {
        if page == "cursors" {
            cursors_rows(ui, draft, &self.pending_color);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if page == AGENTS_PAGE {
            // With the flag the ArtCraft Launcher's switch decides, and the page says so. A window with no agent link
            // (`has_agent_link`) can't accept agents, so it has no box to tick. Why it has none, when that is
            // known, is the status's problem: with the flag the page's own status line shows it, without it this does.
            if self.offers_connect() {
                setting_row(ui, CONNECT_AGENTS, |ui| connect_agents_row(ui, draft, &self.agent_status));
            } else if !self.mcp_flag
                && let Some(craft::automation::agents::LinkProblem::App(why)) = &self.agent_status.problem
            {
                Notice::new(Tone::Bad, Label::from(why.clone())).layout(NoticeLayout::Inline).show(ui);
            }
            craft::automation::ui::agents::AgentsPage::new(AGENTS_PAGE, draft, &self.agent_status).mcp_flag(self.mcp_flag).show(ui);
        }
        false
    }

    fn reset_page(&mut self, page: &str) {
        if page == "performance" {
            forget_memory_amount(&self.ctx);
        }
    }

    fn nested(&mut self, ui: &mut egui::Ui, draft: &mut SettingsDraft) {
        self.advanced_gpu_dialog(ui, draft);
    }

    fn nested_open(&self) -> bool {
        self.nested_refusal().is_some()
    }
}

/// Preferences › Type's note about the text engine (#17392): an info glyph and a sentence in the Text Engine group, with
/// no control, so it takes no focus and writes nothing.
fn type_engine_note(ui: &mut egui::Ui) {
    Row::new().show(ui, |ui, _| {
        Icon::new(IconSpec::svg(IconId::new("info"))).label(tl!("Text Engine")).show(ui);
        Text::new(tl!(
            "PhotoCraft sets every type layer with one text engine: it shapes complex scripts and mixes right-to-left with left-to-right text on the same line."
        ))
        .show(ui);
    });
}

/// Performance › History & Cache's line under its fields (#25956): it has no control, so it takes no focus.
fn cache_levels_note(ui: &mut egui::Ui) {
    Row::new().show(ui, |ui, _| {
        Icon::new(IconSpec::svg(IconId::new("info"))).show(ui);
        Text::new(tl!("Set Cache Levels to 2 or higher for optimum GPU performance.")).show(ui);
    });
}

/// Performance › Optimize Cache Levels and Tile Size for: (#25958). Each button sets Cache Levels and Cache Tile Size
/// in the window's draft, so Cancel undoes it, and changes nothing else on the page. Both rows change away from the
/// focus, so a change is announced; a preset that is already set says nothing.
fn optimize_cache_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let presets = [
        (tl!("Web / UI Design"), 2_u32, "132K", tl!("Sets few cache levels and small tiles, for small images with many layers.")),
        (tl!("Default / Photos"), 4, "1028K", tl!("Sets the cache levels and tile size of a new install, for images of ordinary size.")),
        (tl!("Huge Pixel Dimensions"), 6, "1028K", tl!("Sets many cache levels and large tiles, for very large images.")),
    ];
    Text::new(tl!("Optimize Cache Levels and Tile Size for:")).show(ui);
    Stack::new().show(ui, |ui, _| {
        for (label, levels, tile, tip) in presets {
            let new_levels = draft.get::<u32>(CACHE_LEVELS) != Some(levels);
            let new_tile = draft.get::<String>(CACHE_TILE_SIZE).as_deref() != Some(tile);
            if Button::new(label).tooltip(tip).show(ui).clicked() && (new_levels || new_tile) {
                draft.set(CACHE_LEVELS, &levels);
                draft.set(CACHE_TILE_SIZE, &tile);
                let note = match (new_levels, new_tile) {
                    (true, false) => tl!("Cache Levels changed."),
                    (false, _) => tl!("Cache Tile Size changed."),
                    (true, true) => tl!("Cache Levels and Cache Tile Size changed."),
                };
                craft::ui::runtime::access::announce(ui.ctx(), note, craft::ui::runtime::access::Politeness::Polite);
            }
        }
    });
}

/// Let Agents Connect, over the Agents page's own rows: without the suite's `AI-MCP` flag nothing else lets agents in
/// (Allow Agent Control can only refuse them). Off by default; OK or Apply starts or stops the agent link at once.
#[cfg(not(target_arch = "wasm32"))]
fn connect_agents_row(ui: &mut egui::Ui, draft: &mut SettingsDraft, status: &craft::automation::agents::AgentLinkStatus) {
    let on: bool = draft.get(CONNECT_AGENTS).unwrap_or(false);
    let mut next = on;
    Field::new(tl!("Let Agents Connect")).id_salt("connect-agents").layout(craft::ui::contract::FieldLayout::After).show(ui, |ui, _| {
        Checkbox::new(Bind::bound(&mut next)).show(ui);
    });
    if next != on {
        draft.set(CONNECT_AGENTS, &next);
    }
    help(ui, tl!("AI apps such as Claude can open, edit and save documents in this window. Only programs on this computer can connect."));
    // The page draws its own status line only with the flag, so say here why the link is not up (Allow Agent Control
    // off, a busy Control Port, an unwritable token file) or where it listens. Nothing while the box is unticked, or
    // ticked but not applied yet. With the launch options (`--control`) the box does not decide, ticked or not.
    if next || status.launch_flags {
        let env = Env::of(ui);
        let words = env.words::<craft::automation::ui::agents::AgentsWords>();
        let app = env.view().host().map_or("", |host| host.app().name);
        if status.launch_flags {
            Text::new(words.managed.clone()).shade(Shade::Muted).show(ui);
        } else if let Some(problem) = &status.problem {
            Notice::new(Tone::Bad, Label::from(words.problem(problem, app))).layout(NoticeLayout::Inline).show(ui);
        } else if let Some(port) = status.port {
            Text::new(words.listening.fill(&[("port", &port.to_string())])).show(ui);
        }
    }
}

fn recovery_row(ui: &mut egui::Ui, key: &str, draft: &mut SettingsDraft) {
    let background = draft.get(SAVE_IN_BACKGROUND).unwrap_or(true);
    let autosave = draft.get(AUTOSAVE).unwrap_or(true);
    if key == AUTOSAVE_MINUTES {
        let stored = draft.get(AUTOSAVE_MINUTES).unwrap_or_else(|| prefs::FileHandling::default().autosave_minutes);
        let mut minutes = stored;
        let units = Env::of(ui).units();
        let options = craft::platform::autosave::INTERVAL_CHOICES_MINUTES.map(|m| Entry::new(m, units.show(UnitKind::Minutes, f64::from(m))));
        Select::new(tl!("Recovery Interval").to_string(), Bind::bound(&mut minutes), &options).enabled(background && autosave).show(ui);
        if minutes != stored {
            draft.set(key, &minutes);
        }
        return;
    }
    let (label, was) = if key == SAVE_IN_BACKGROUND {
        (tl!("Save in Background"), background)
    } else {
        (tl!("Automatically Save Recovery Information Every"), autosave && background)
    };
    let mut on = was;
    Checkbox::new(Bind::bound(&mut on)).label(label).enabled(key == SAVE_IN_BACKGROUND || background).show(ui);
    if on != was {
        draft.set(key, &on);
        let note = if key == SAVE_IN_BACKGROUND {
            if on {
                tl!("Autosave is available.")
            } else {
                draft.set(AUTOSAVE, &false);
                tl!("Autosave is off while background saving is off.")
            }
        } else if on {
            tl!("The autosave interval is available.")
        } else {
            tl!("The autosave interval is disabled.")
        };
        craft::ui::runtime::access::announce(ui.ctx(), note, craft::ui::runtime::access::Politeness::Polite);
    }
}

/// Enable quiet mode (#17390): off by default, no description line. Turning it on or off changes only its own key:
/// Rich Tooltips keeps its saved value in the draft, so it comes back as it was ([`rich_tooltips_row`]). The row
/// under it changes state away from the focus, so the change is announced.
fn quiet_mode_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let was = draft.get(QUIET_MODE).unwrap_or(false);
    let mut on = was;
    Checkbox::new(Bind::bound(&mut on)).label(tl!("Enable quiet mode")).show(ui);
    if on != was {
        draft.set(QUIET_MODE, &on);
        let note = if on { tl!("Rich Tooltips is off while quiet mode is on.") } else { tl!("Rich Tooltips is back to its own setting.") };
        craft::ui::runtime::access::announce(ui.ctx(), note, craft::ui::runtime::access::Politeness::Polite);
    }
}

/// Rich Tooltips (#17389), indented under Enable quiet mode: on by default, with its description line. While quiet
/// mode is on it reads unchecked and greyed, and its saved value stays in the draft untouched.
fn rich_tooltips_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let quiet = draft.get(QUIET_MODE).unwrap_or(false);
    let saved = draft.get(RICH_TOOLTIPS).unwrap_or(true);
    let mut on = saved && !quiet;
    Row::new().indent(1).show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(&mut on)).label(tl!("Rich Tooltips")).enabled(!quiet).show(ui);
            help(ui, tl!("Hovering a tool in the toolbar shows a card with its name, its shortcut and what it does."));
        });
    });
    if !quiet && on != saved {
        draft.set(RICH_TOOLTIPS, &on);
    }
}

pub(super) fn reset_warning_dialogs_id() -> egui::Id {
    egui::Id::unique(RESET_WARNING_DIALOGS_ROW)
}

pub(super) fn restore_default_workspaces_id() -> egui::Id {
    egui::Id::unique(RESTORE_DEFAULT_WORKSPACES_ROW)
}

pub(super) fn reset_preferences_on_quit_id() -> egui::Id {
    egui::Id::unique("photocraft.resetPreferencesOnQuit")
}

/// The GPU memory budget lines of Performance › Advanced Graphics Processor Settings.
fn gpu_memory_lines(app: &PhotocraftApp) -> Vec<String> {
    let mut v = Vec::new();
    if app.perf.gpu_budget_mb > 0 {
        let budget = crate::chrome_ui::fmt_bytes(app.perf.gpu_budget_mb.saturating_mul(1 << 20));
        v.push(crate::i18n::fmt(tl!("GPU memory budget: {budget}"), &[("budget", &budget)]));
    }
    let doc = app.session.active().map(|st| st.doc.id.0);
    if let Some(fit) = app.perf.gpu_layer_fit.filter(|f| Some(f.doc) == doc) {
        let args = [("needed", crate::chrome_ui::fmt_bytes(fit.needed)), ("budget", crate::chrome_ui::fmt_bytes(fit.budget))];
        let args: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
        v.push(if fit.fits() {
            crate::i18n::fmt(tl!("This document's layers: {needed} of {budget} for layers"), &args)
        } else {
            crate::i18n::fmt(tl!("This document's layers need {needed} but may hold {budget}: whole-document redraws use the CPU"), &args)
        });
    }
    v
}

/// A line of help text under a row.
fn help(ui: &mut egui::Ui, text: &str) {
    Text::new(text.to_string()).role(TypeRole::Caption).show(ui);
}

/// A select over `(id, label)` options; the id picked this pass.
fn choose(ui: &mut egui::Ui, label: &str, salt: &'static str, current: String, options: &[(String, String)]) -> Option<String> {
    choose_with_tip(ui, label, salt, current, options, None)
}

/// [`choose`] with `tip` as the select's hover text.
fn choose_with_tip(ui: &mut egui::Ui, label: &str, salt: &'static str, current: String, options: &[(String, String)], tip: Option<&str>) -> Option<String> {
    let entries: Vec<Entry<String>> = options.iter().map(|(id, name)| Entry::new(id.clone(), name.clone())).collect();
    let mut picked = None;
    Field::new(label.to_string()).id_salt(salt).show(ui, |ui, _| {
        let select = Select::new(label.to_string(), Bind::given(current.clone()), &entries).id_salt(salt);
        let select = match tip {
            Some(tip) => select.tooltip(tip.to_string()),
            None => select,
        };
        picked = select.show(ui).value().cloned();
    });
    picked
}

/// Export › Quick Export Location as the reference application's two radio buttons (#13783). The stored values stay
/// `ask` and `sameFolder`.
fn export_location_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let mut v: String = draft.get(super::fields::EXPORT_LOCATION).unwrap_or_else(|| "ask".to_string());
    let before = v.clone();
    ui.vertical(|ui| {
        ui.radio_value(&mut v, "ask".to_string(), tl!("Ask where to export each time"));
        ui.radio_value(&mut v, "sameFolder".to_string(), tl!("Export files to an assets folder next to the current document"));
    });
    if v != before {
        draft.set(super::fields::EXPORT_LOCATION, &v);
    }
}

/// The two supported XMP sidecar policies.
fn raw_xmp_sidecars_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let ignore: bool = draft.get(RAW_IGNORE_XMP_SIDECARS).unwrap_or(false);
    let write: bool = draft.get(RAW_XMP_SIDECARS).unwrap_or(true);
    let current = if ignore || !write { "ignore" } else { "sidecars" };
    let options = [("sidecars".into(), tl!("Always use sidecar XMP files").to_string()), ("ignore".into(), tl!("Ignore sidecar XMP files").to_string())];
    if let Some(selected) = choose(ui, tl!("Sidecars"), "raw-xmp-sidecars", current.to_string(), &options) {
        let ignore = selected == "ignore";
        draft.set(RAW_XMP_SIDECARS, &!ignore);
        draft.set(RAW_IGNORE_XMP_SIDECARS, &ignore);
    }
}

/// The choices a preference path lists, with their shown labels.
fn choices_of(path: &str) -> Vec<(String, String)> {
    prefs::choices(path).unwrap_or(&[]).iter().map(|o| (o.to_string(), choice_label(o))).collect()
}

/// Whether this system has the graphics backend `id`: the table startup keeps (`gpu_startup::sanitize` turns the others
/// into Automatic).
fn backend_available(id: &str) -> bool {
    if cfg!(windows) {
        id != "metal"
    } else if cfg!(target_os = "macos") {
        !matches!(id, "vulkan" | "dx12" | "gl")
    } else {
        !matches!(id, "dx12" | "metal")
    }
}

/// The backends this system can use. A saved one it can't use stays listed, so opening the window doesn't change the
/// choice. CPU is not one of them: Use Graphics Processor chooses it, and startup reads a saved `cpu` as Auto while
/// that box is on.
fn backend_choices(current: &str) -> Vec<(String, String)> {
    let mut choices: Vec<(String, String)> =
        choices_of(GPU_BACKEND).into_iter().filter(|(id, _)| id != "cpu" && (backend_available(id) || id == current)).collect();
    if !choices.iter().any(|(id, _)| id == current) {
        choices.push((current.to_string(), choice_label(current)));
    }
    choices
}

/// A modal validation message left by a custom numeric row for the dialog host.
#[derive(Clone, Default)]
pub(super) struct RangeNotice {
    pub(super) title: Label,
    pub(super) message: String,
    pub(super) error_icon: bool,
}

pub(super) fn range_alert_id() -> egui::Id {
    egui::Id::unique("photocraft.preferences.range-alert")
}

/// Timing Sensitivity edits only the draft. The slider and the number share the same whole millisecond range.
fn spring_timing_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let (lo, hi) = prefs::Tools::SPRING_LOADED_TIMING_MS.into_inner();
    let range = f64::from(lo)..=f64::from(hi);
    let current = draft.get(SPRING_TIMING).unwrap_or_else(|| prefs::Tools::default().spring_loaded_timing_ms);
    let label = tl!("Timing Sensitivity");
    Field::new(label).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let shown = NumberField::new(label, Bind::given(Some(f64::from(current))))
                .range(range.clone())
                .step(1.0)
                .max_decimals(0)
                .whole_only(true)
                .snap_typed(true)
                .popup_slider(range.clone())
                .show(ui);
            Text::new(tl!("milliseconds")).show(ui);
            if let Some(alert) = &shown.out_of_range {
                let env = Env::of(ui);
                let (low, high) = (env.units().number(f64::from(lo), 0..=0), env.units().number(f64::from(hi), 0..=0));
                let message = env.words::<TextWords>().range_integer.fill(&[("low", low.as_str()), ("high", high.as_str())]);
                ui.data_mut(|data| data.insert_temp(range_alert_id(), RangeNotice { title: tl!("Preferences").into(), message, ..Default::default() }));
                // Whole-number fields round typed fractions. Timing Sensitivity keeps the previous value instead.
                if alert.typed.fract() != 0.0 {
                    return;
                }
            }
            if let Some(next) = shown.edit.events.landed().copied().flatten() {
                draft.set(SPRING_TIMING, &(next.round() as u32));
            }
        });
    });
}

/// Keeps only ASCII digits (and a leading minus sign so negative entries trigger the range alert
/// instead of silently turning positive). Entries with no digits return `None` so the field
/// restores its previous value without an alert.
fn parse_gamut_opacity(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    let negative = trimmed.starts_with(['-', '\u{2212}']);
    let digits: String = trimmed.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    let signed = if negative { format!("-{digits}") } else { digits };
    match signed.parse::<f64>() {
        Ok(value) if value.is_finite() => Some(value),
        // Digit strings too long for f64 are still out-of-range numbers, not non-numeric text.
        Ok(_) => Some(if negative { -1.0 } else { f64::from(u32::MAX) }),
        Err(_) => None,
    }
}

/// Transparency & Gamut › Gamut warning opacity: a `1..=100` integer with a popup slider and a
/// modal Preferences range alert when a typed entry falls outside `1..=100`.
fn gamut_warning_opacity_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let Some((lo, hi)) = prefs::range(GAMUT_OPACITY) else { return };
    let stored: u32 = draft.get(GAMUT_OPACITY).unwrap_or_else(|| prefs::TransparencyAndGamut::default().gamut_warning_opacity);
    let env = Env::of(ui);
    let codec = NumberCodec::new(env.units().reader(None), 0).parse_with(parse_gamut_opacity);
    let label = Word::keyed("setting.transparencyAndGamut.gamutWarningOpacity", "Gamut warning opacity");
    let shown = NumberField::new(label, Bind::given(Some(f64::from(stored))))
        .range(lo..=hi)
        .step(1.0)
        .codec(codec)
        .whole_only(true)
        .popup_slider(lo..=hi)
        .tooltip(tl!("Opacity for the out of gamut colored areas"))
        .show(ui);
    if let Some(next) = shown.edit.events.landed().copied().flatten() {
        let next = next.round().clamp(lo, hi) as u32;
        if next != stored {
            draft.set(GAMUT_OPACITY, &next);
        }
    }
    if shown.out_of_range.is_some() {
        let (low, high) = (env.units().number_ungrouped(lo, 0..=0), env.units().number_ungrouped(hi, 0..=0));
        let message = env.words::<TextWords>().range_integer.fill(&[("low", low.as_str()), ("high", high.as_str())]);
        let title = env.words::<PreferencesWords>().title.as_str().to_owned().into();
        ui.data_mut(|data| data.insert_temp(range_alert_id(), RangeNotice { title, message, ..Default::default() }));
    }
}

/// Leave the reference application's "Preferences" alert for a whole number typed past `lo` … `hi` (#25960): "An
/// integer between `lo` and `hi` is required. Closest value inserted.", with the error icon and one OK. A fraction
/// whose whole part is in the range (2.5 for Cache Levels) raises none: it was not measured, and the field rounds it
/// as before.
fn whole_range_alert(ui: &egui::Ui, typed: f64, lo: f64, hi: f64) {
    if (lo..=hi).contains(&typed.trunc()) {
        return;
    }
    let env = Env::of(ui);
    let (low, high) = (env.units().number_ungrouped(lo, 0..=0), env.units().number_ungrouped(hi, 0..=0));
    let message = env.words::<TextWords>().range_integer.fill(&[("low", low.as_str()), ("high", high.as_str())]);
    let title = env.words::<PreferencesWords>().title.as_str().to_owned().into();
    ui.data_mut(|data| data.insert_temp(range_alert_id(), RangeNotice { title, message, error_icon: true }));
}

/// Performance › History States and Cache Levels: whole numbers within their saved range. A value typed past it keeps
/// the closest end and leaves [`whole_range_alert`]'s message, as the reference application does (#25960). The arrow
/// after the field opens a slider over the same range (#25956).
fn performance_count_row(ui: &mut egui::Ui, draft: &mut SettingsDraft, key: &str) {
    let Some((lo, hi)) = prefs::range(key) else { return };
    let defaults = prefs::Performance::default();
    let (label, fallback, tip) = match key {
        HISTORY_STATES => (
            Word::keyed("setting.performance.historyStates", "History States:"),
            defaults.history_states,
            tl!("How many undo steps each document keeps in the History panel. Applies at once."),
        ),
        _ => (
            Word::keyed("setting.performance.cacheLevels", "Cache Levels:"),
            defaults.cache_levels,
            tl!("How far the Histogram panel may scale a large document down before counting it: higher is faster, lower is more exact. Applies at once."),
        ),
    };
    let stored: u32 = draft.get(key).unwrap_or(fallback);
    let codec = NumberCodec::new(Env::of(ui).units().reader(None), 0);
    let shown = NumberField::new(label, Bind::given(Some(f64::from(stored))))
        .range(lo..=hi)
        .step(1.0)
        .codec(codec)
        .whole_only(true)
        .popup_slider(lo..=hi)
        .popup_slider_focus_stop()
        .tooltip(tip)
        .show(ui);
    if let Some(next) = shown.edit.events.landed().copied().flatten()
        && next as u32 != stored
    {
        draft.set(key, &(next.clamp(lo, hi).round() as u32));
    }
    if let Some(alert) = &shown.out_of_range {
        whole_range_alert(ui, alert.typed, lo, hi);
    }
}

fn recent_fonts_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let Some((lo, hi)) = prefs::range(RECENT_FONTS) else { return };
    let stored: u32 = draft.get(RECENT_FONTS).unwrap_or_else(|| prefs::TypePrefs::default().recent_fonts);
    let env = Env::of(ui);
    let reader = env.units().reader(None);
    let mut codec = NumberCodec::new(reader.clone(), 0);
    if env.format().separators() == (',', Some('.')) {
        // This field drops grouping periods even when they precede fewer than three digits.
        codec = codec.parse_with(move |text| reader.read(&text.replace('.', ""), Some(f64::from(stored))).ok());
    }
    let label = Word::keyed("setting.type.recentFonts", "Number of Recent Fonts to Display");
    let shown = NumberField::new(label, Bind::given(Some(f64::from(stored))))
        .range(lo..=hi)
        .step(1.0)
        .codec(codec)
        .whole_only(true)
        .tooltip(tl!("How many of the fonts you used last the font menu lists at its top."))
        .show(ui);
    if let Some(next) = shown.edit.events.landed().copied().flatten()
        && next as u32 != stored
    {
        draft.set(RECENT_FONTS, &(next as u32));
    }
    if shown.out_of_range.is_some() {
        let (low, high) = (env.units().number(lo, 0..=0), env.units().number(hi, 0..=0));
        let message = env.words::<TextWords>().range_integer.fill(&[("low", low.as_str()), ("high", high.as_str())]);
        let title = env.words::<PreferencesWords>().title.as_str().to_owned().into();
        ui.data_mut(|data| data.insert_temp(range_alert_id(), RangeNotice { title, message, error_icon: true }));
    }
}

/// File Handling › Recent File List Contains (#25911): typing takes digits and a minus only. A number past the saved
/// range keeps the closest end and leaves [`whole_range_alert`]'s message; an emptied field, or a minus alone, gets its
/// previous value back and leaves the alert that says so.
fn recent_file_count_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let Some((lo, hi)) = prefs::range(RECENT_FILE_COUNT) else { return };
    let stored: u32 = draft.get(RECENT_FILE_COUNT).unwrap_or_else(|| prefs::FileHandling::default().recent_file_count);
    // Enter over text that is no number stays the field's, so the window waits under the alert below; over a number it
    // commits and goes on to OK, as in any field of the window.
    let unparsed_id = egui::Id::unique("photocraft.prefs.recent_file_count_unparsed");
    let holds_text = ui.data(|data| data.get_temp::<bool>(unparsed_id)).unwrap_or(false);
    // The value is a plain number, not an optional one: empty text is no value, so the field refuses it.
    let label = Word::keyed("setting.fileHandling.recentFileCount", "Recent File List Contains");
    let mut field = NumberField::named(label, Bind::given(f64::from(stored)))
        .range(lo..=hi)
        .step(1.0)
        .whole_only(true)
        .numeric_only(true)
        .refuse_typed_decimal(true)
        .invalid_entries();
    if holds_text {
        field = field.submits();
    }
    let shown = field.show(ui);
    ui.data_mut(|data| data.insert_temp(unparsed_id, shown.edit.unparsed));
    if let Some(next) = shown.edit.events.landed() {
        let next = next.round().clamp(lo, hi) as u32;
        if next != stored {
            draft.set(RECENT_FILE_COUNT, &next);
        }
    }
    if let Some(alert) = &shown.out_of_range {
        whole_range_alert(ui, alert.typed, lo, hi);
    } else if shown.invalid_entry.is_some() {
        let env = Env::of(ui);
        let (low, high) = (env.units().number_ungrouped(lo, 0..=0), env.units().number_ungrouped(hi, 0..=0));
        let message = env.words::<TextWords>().invalid_integer.fill(&[("low", low.as_str()), ("high", high.as_str())]);
        let title = env.words::<PreferencesWords>().title.as_str().to_owned().into();
        ui.data_mut(|data| data.insert_temp(range_alert_id(), RangeNotice { title, message, error_icon: true }));
    }
}

/// RAW Defaults › Resolution: whole numbers within [`prefs::RawDefaults::RESOLUTION`], as the reference application's
/// field takes them (#18027). A typed comma is dropped, so "72,5" is 725. A typed value past the range keeps the
/// closest end and leaves the message that says so under [`range_alert_id`].
fn raw_resolution_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let (lo, hi) = prefs::RawDefaults::RESOLUTION.into_inner();
    let (lo, hi) = (f64::from(lo), f64::from(hi));
    let stored: u32 = draft.get(RAW_RESOLUTION).unwrap_or_else(|| prefs::RawDefaults::default().resolution);
    let start = f64::from(stored);
    let env = Env::of(ui);
    // The reader's expressions and relative input stay; only the comma goes before it reads.
    let reader = env.units().reader(None);
    let codec = NumberCodec::new(reader.clone(), 0).parse_with(move |text| reader.read(&text.replace(',', ""), Some(start)).ok());
    let unit = draft.get::<prefs::RawResolutionUnit>(RAW_RESOLUTION_UNIT).unwrap_or_default();
    let units =
        [Entry::new(prefs::RawResolutionUnit::PixelsPerInch, tl!("pixels/inch")), Entry::new(prefs::RawResolutionUnit::PixelsPerCentimeter, tl!("pixels/cm"))];
    Row::new().show(ui, |ui, _| {
        let shown = NumberField::new(tl!("Resolution"), Bind::given(Some(start))).range(lo..=hi).step(1.0).codec(codec.clone()).show(ui);
        if let Some(next) = shown.edit.events.landed().cloned().flatten() {
            draft.set(RAW_RESOLUTION, &(next.round().clamp(lo, hi) as u32));
        }
        if shown.out_of_range.is_some() {
            // The sentence of a value with a unit: the reference words this field's alert with "A value".
            let (low, high) = (env.units().number(lo, 0..=0), env.units().number(hi, 0..=0));
            let message = env.words::<TextWords>().range_value.fill(&[("low", low.as_str()), ("high", high.as_str())]);
            ui.data_mut(|data| data.insert_temp(range_alert_id(), RangeNotice { title: "PhotoCraft".into(), message, ..Default::default() }));
        }
        let picked = Select::new(tl!("Resolution Unit"), Bind::given(unit), &units).sizing(Sizing::Content).show(ui);
        if let Some(next) = picked.events.committed() {
            draft.set(RAW_RESOLUTION_UNIT, next);
        }
    });
}

/// None is the saved off state. Show Screen as the disabled choice and start there when turned on.
fn raw_color_space_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    use prefs::RawColorSpace;
    let current: String = draft.get(RAW_COLOR_SPACE).unwrap_or_else(|| RawColorSpace::default().name().into_owned());
    let mut picked = current.clone();
    let builtin = [
        (RawColorSpace::AdobeRgb, tl!("Adobe RGB (1998) compatible")),
        (RawColorSpace::DisplayP3, tl!("Display P3")),
        (RawColorSpace::ProPhoto, tl!("ProPhoto RGB")),
        (RawColorSpace::Rec2020, tl!("Rec. 2020")),
        (RawColorSpace::Srgb, tl!("sRGB IEC61966-2.1")),
    ];
    let mut choices: Vec<_> = builtin.into_iter().map(|(space, label)| Entry::new(space.name().into_owned(), label.to_string())).collect();
    choices.push(Entry::separator());
    choices.push(Entry::new(RawColorSpace::Lab.name().into_owned(), tl!("Lab Color").to_string()));
    let installed = RawColorSpace::installed_rgb();
    let installed_cmyk = RawColorSpace::installed_cmyk();
    let missing = matches!(RawColorSpace::parse(&current), Some(RawColorSpace::Installed(path))
        if !installed.iter().chain(&installed_cmyk).any(|p| p.path == path));
    let entry = |profile: photocraft_engine::installed_profiles::InstalledProfile| {
        Entry::new(RawColorSpace::Installed(profile.path).name().into_owned(), profile.description)
    };
    if !installed.is_empty() {
        choices.push(Entry::separator());
    }
    choices.extend(installed.into_iter().map(entry));
    // The CMYK spaces follow the RGB and Lab groups: the built-in one, then the installed ones A-Z (#17772).
    choices.push(Entry::separator());
    choices.push(Entry::new(RawColorSpace::CoatedCmyk.name().into_owned(), tl!("Coated CMYK").to_string()));
    choices.extend(installed_cmyk.into_iter().map(entry));
    if missing {
        choices.push(Entry::separator());
        choices.push(Entry::new(current.clone(), tl!("Saved color profile unavailable").to_string()).enabled(false));
    }
    let label = tl!("Color space");
    Field::new(label.to_string()).show(ui, |ui, _| {
        Select::new(label.to_string(), Bind::bound(&mut picked), &choices).show(ui);
    });
    if picked != current {
        draft.set(RAW_COLOR_SPACE, &picked);
    }
}

/// Whether the draft's Color space is a CMYK one, which Intent and Simulate Paper & Ink apply to.
fn raw_space_is_cmyk(draft: &SettingsDraft) -> bool {
    let space: String = draft.get(RAW_COLOR_SPACE).unwrap_or_default();
    prefs::RawColorSpace::parse(&space).is_some_and(|space| space.is_cmyk())
}

/// Intent applies to a CMYK Color space only. With another space it is greyed and shows no intent, as the stored one
/// does not apply.
fn raw_intent_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let cmyk = raw_space_is_cmyk(draft);
    let stored: RawIntent = draft.get(RAW_INTENT).unwrap_or_default();
    // No entry names `None`, so for another space the face shows the empty placeholder.
    let options = [
        Entry::new(Some(RawIntent::Perceptual), tl!("Perceptual").to_string()),
        Entry::new(Some(RawIntent::Relative), tl!("Relative Colorimetric").to_string()),
    ];
    let mut shown = cmyk.then_some(stored);
    let label = tl!("Intent");
    Field::new(label.to_string()).show(ui, |ui, _| {
        Select::new(label.to_string(), Bind::bound(&mut shown), &options).placeholder("").enabled(cmyk).show(ui);
    });
    if let Some(next) = shown.filter(|next| cmyk && *next != stored) {
        draft.set(RAW_INTENT, &next);
    }
}

/// Simulate Paper & Ink applies to a CMYK Color space only. It is kept with the defaults, but the conversion is the same
/// with it on or off, which its tooltip says.
fn raw_simulate_paper_ink_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let cmyk = raw_space_is_cmyk(draft);
    let stored: bool = draft.get(RAW_SIMULATE_PAPER_INK).unwrap_or(false);
    let mut on = stored;
    Checkbox::new(Bind::bound(&mut on))
        .label(tl!("Simulate Paper & Ink"))
        .tooltip(tl!("Saved with the RAW defaults; it does not yet change how a raw is converted.").to_owned())
        .enabled(cmyk)
        .show(ui);
    if on != stored {
        draft.set(RAW_SIMULATE_PAPER_INK, &on);
    }
}

fn raw_sharpen_for_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let stored: RawSharpen = draft.get(RAW_SHARPEN_FOR).unwrap_or_default();
    let was_on = stored != RawSharpen::None;
    let mut on = was_on;
    let mut medium = if was_on { stored } else { RawSharpen::Screen };
    let options = [
        Entry::new(RawSharpen::Screen, tl!("Screen").to_string()),
        Entry::new(RawSharpen::Glossy, tl!("Glossy Paper").to_string()),
        Entry::new(RawSharpen::Matte, tl!("Matte Paper").to_string()),
    ];
    Row::new().show(ui, |ui, _| {
        Checkbox::new(Bind::bound(&mut on)).label(tl!("Sharpen For")).show(ui);
        Select::new(tl!("Output Medium").to_string(), Bind::bound(&mut medium), &options).enabled(on).show(ui);
    });
    let next = if on { medium } else { RawSharpen::None };
    if next != stored {
        draft.set(RAW_SHARPEN_FOR, &next);
    }
}

fn raw_sharpen_amount_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let on = draft.get::<RawSharpen>(RAW_SHARPEN_FOR).unwrap_or_default() != RawSharpen::None;
    let stored: RawSharpenAmount = draft.get(RAW_SHARPEN_AMOUNT).unwrap_or_default();
    let mut amount = stored;
    let options = [
        Entry::new(RawSharpenAmount::Low, tl!("Low").to_string()),
        Entry::new(RawSharpenAmount::Standard, tl!("Standard").to_string()),
        Entry::new(RawSharpenAmount::High, tl!("High").to_string()),
    ];
    let label = tl!("Amount");
    Field::new(label.to_string()).show(ui, |ui, _| {
        Select::new(label.to_string(), Bind::bound(&mut amount), &options).enabled(on).show(ui);
    });
    if amount != stored {
        draft.set(RAW_SHARPEN_AMOUNT, &amount);
    }
}

/// The grid field and its alert use the unit's precision. Only the alert pads trailing zeroes.
fn grid_decimals(unit: prefs::Unit) -> usize {
    match unit {
        prefs::Unit::Pixels | prefs::Unit::Millimeters => 3,
        prefs::Unit::Inches => 5,
        prefs::Unit::Centimeters => 4,
        prefs::Unit::Points => 1,
        prefs::Unit::Picas | prefs::Unit::Percent => 2,
    }
}

fn gridline_every_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let grid: prefs::GuidesGridAndSlices = draft.get("guidesGridAndSlices").unwrap_or_default();
    let range = prefs::gridline_range(grid.grid_unit);
    if let Some(value) = grid_number(ui, tl!("Gridline Every"), grid.gridline_every, range, grid_decimals(grid.grid_unit)) {
        draft.set(GRIDLINE_EVERY, &value);
    }
}

fn grid_unit_row(ui: &mut egui::Ui, draft: &mut SettingsDraft, lang: crate::i18n::Lang) {
    let grid: prefs::GuidesGridAndSlices = draft.get("guidesGridAndSlices").unwrap_or_default();
    let options: Vec<_> = choices_of(GRID_UNIT).into_iter().map(|(id, label)| (id, crate::i18n::tr(lang, &label).to_owned())).collect();
    let picked = choose(ui, tl!("Grid unit"), GRID_UNIT, grid.grid_unit.name().into(), &options);
    let Some(unit) = picked.as_deref().and_then(prefs::Unit::parse).filter(|unit| *unit != grid.grid_unit) else { return };
    let (lo, hi) = prefs::gridline_range(unit);
    let relative = |unit| matches!(unit, prefs::Unit::Pixels | prefs::Unit::Percent);
    let mut spacing = grid.gridline_every;
    if !relative(grid.grid_unit) && !relative(unit) {
        let point_size: prefs::PointSize = draft.get("unitsAndRulers.pointSize").unwrap_or_default();
        let ppi = point_size.per_inch();
        let inches = grid.grid_unit.to_px(spacing, 1.0, 1.0, ppi);
        spacing = unit.from_px(inches, 1.0, 1.0, ppi);
    }
    draft.set(GRID_UNIT, &unit);
    draft.set(GRIDLINE_EVERY, &spacing.clamp(lo, hi));
}

fn grid_subdivisions_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let grid: prefs::GuidesGridAndSlices = draft.get("guidesGridAndSlices").unwrap_or_default();
    let Some(range) = prefs::range(GRID_SUBDIVISIONS) else { return };
    if let Some(value) = grid_number(ui, tl!("Subdivisions"), f64::from(grid.subdivisions), range, 0) {
        draft.set(GRID_SUBDIVISIONS, &(value.round() as u32));
    }
}

/// New Document Preset Resolutions › Print or Screen Resolution: the number and the unit it is in (#26007). A new unit
/// keeps the number.
fn preset_resolution_row(ui: &mut egui::Ui, draft: &mut SettingsDraft, key: &str) {
    use prefs::PresetResolutionUnit;
    let Some(range) = prefs::range(key) else { return };
    let defaults = prefs::UnitsAndRulers::default();
    let (unit_key, label, unit_label, default, tip) = match key {
        PRINT_RESOLUTION => (
            PRINT_RESOLUTION_UNIT,
            tl!("Print Resolution"),
            tl!("Print Resolution Unit"),
            defaults.print_resolution,
            tl!("Set the resolution for new document presets destined for print"),
        ),
        _ => (
            SCREEN_RESOLUTION_UNIT,
            tl!("Screen Resolution"),
            tl!("Screen Resolution Unit"),
            defaults.screen_resolution,
            tl!("Set the resolution for new document presets destined for the screen"),
        ),
    };
    let stored = draft.get(key).unwrap_or(default);
    let unit: PresetResolutionUnit = draft.get(unit_key).unwrap_or_default();
    let entries =
        [Entry::new(PresetResolutionUnit::PixelsPerInch, tl!("Pixels/Inch")), Entry::new(PresetResolutionUnit::PixelsPerCentimeter, tl!("Pixels/Centimeter"))];
    Row::new().show(ui, |ui, _| {
        if let Some(value) = ranged_number(ui, label, stored, range, 3, 0..=3, Some(tip)) {
            let value = if value == 0.0 { 0.0 } else { value };
            draft.set(key, &value);
        }
        let picked = Select::new(unit_label, Bind::given(unit), &entries).sizing(Sizing::Content).tooltip(tip).show(ui);
        if let Some(next) = picked.events.committed() {
            draft.set(unit_key, next);
        }
    });
}

/// Column Size › Width or Gutter: the number in the field's own unit and the unit beside it (#26005). The stored value
/// stays in points and is the number as shown, so a new unit converts the number and rounds it to that unit's places.
fn column_size_row(ui: &mut egui::Ui, draft: &mut SettingsDraft, key: &str) {
    use prefs::ColumnUnit;
    let Some((min, max)) = prefs::range(key) else { return };
    let defaults = prefs::UnitsAndRulers::default();
    let (unit_key, label, unit_label, default, tip) = match key {
        COLUMN_WIDTH => (COLUMN_WIDTH_UNIT, tl!("Width"), tl!("Width Unit"), defaults.column_width, tl!("Column size used for Crop and Image Size")),
        _ => (GUTTER_UNIT, tl!("Gutter"), tl!("Gutter Unit"), defaults.gutter, tl!("Gutter width used for Crop and Image Size")),
    };
    let per_inch = draft.get::<prefs::PointSize>(POINT_SIZE).unwrap_or_default().per_inch();
    let unit: ColumnUnit = draft.get(unit_key).unwrap_or_default();
    let points = draft.get(key).unwrap_or(default);
    let shown_in = |unit: ColumnUnit, points: f64| {
        let scale = 10f64.powi(unit.unit().decimals() as i32);
        (unit.from_points(points, per_inch) * scale).round() / scale
    };
    let range_in = |unit: ColumnUnit| {
        // The limits of the stored points, as shown in the unit. Only Width has limits of its own for each unit.
        let (lo, hi) = (shown_in(unit, min), shown_in(unit, max));
        if key == COLUMN_WIDTH {
            let (width_lo, width_hi) = unit.width_range();
            (lo.max(width_lo), hi.min(width_hi))
        } else {
            (lo, hi)
        }
    };
    let store = |draft: &mut SettingsDraft, unit: ColumnUnit, value: f64| {
        let points = unit.to_points(value, per_inch).clamp(min, max);
        draft.set(key, &if points == 0.0 { 0.0 } else { points });
    };
    let entries = [
        Entry::new(ColumnUnit::Inches, tl!("Inches")),
        Entry::new(ColumnUnit::Centimeters, tl!("Centimeters")),
        Entry::new(ColumnUnit::Millimeters, tl!("Millimeters")),
        Entry::new(ColumnUnit::Points, tl!("Points")),
        Entry::new(ColumnUnit::Picas, tl!("Picas")),
    ];
    Row::new().show(ui, |ui, _| {
        let decimals = unit.unit().decimals();
        let mut value = shown_in(unit, points);
        if let Some(typed) = ranged_number(ui, label, value, range_in(unit), decimals, 0..=decimals, Some(tip)) {
            let scale = 10f64.powi(decimals as i32);
            value = (typed * scale).round() / scale;
            store(draft, unit, value);
        }
        let picked = Select::new(unit_label, Bind::given(unit), &entries).sizing(Sizing::Content).tooltip(tip).show(ui);
        if let Some(&next) = picked.events.committed()
            && next != unit
        {
            let (lo, hi) = range_in(next);
            let converted = shown_in(next, unit.to_points(value, per_inch)).clamp(lo, hi);
            draft.set(unit_key, &next);
            store(draft, next, converted);
            announce_number(ui, label, converted, next.unit().decimals());
        }
    });
}

/// Says a number that changed away from the focus.
fn announce_number(ui: &egui::Ui, label: &str, value: f64, decimals: usize) {
    let number = Env::of(ui).units().number(value, 0..=decimals);
    craft::ui::runtime::access::announce(ui.ctx(), format!("{label}: {number}"), craft::ui::runtime::access::Politeness::Polite);
}

/// Units & Rulers › Point/Pica Size (#26003): one radio button for each size, under the labels the dropdown had.
fn point_size_rows(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let mut size: prefs::PointSize = draft.get(POINT_SIZE).unwrap_or_default();
    let before = size;
    RadioGroup::new(tl!("Point/Pica Size"), Bind::bound(&mut size)).show(ui, |ui, _| {
        Stack::new().show(ui, |ui, _| {
            for (value, label) in [
                (prefs::PointSize::PostScript, Word::keyed("setting.unitsAndRulers.pointSize.postScript", "PostScript (72 points/inch)")),
                (prefs::PointSize::Traditional, Word::keyed("setting.unitsAndRulers.pointSize.traditional", "Traditional (72.27 points/inch)")),
            ] {
                Radio::new(value).label(label).tooltip(tl!("Pica size definition")).show(ui);
            }
        });
    });
    if size != before {
        draft.set(POINT_SIZE, &size);
        // The same points are another length now, which can be more than Width's unit allows.
        let unit: prefs::ColumnUnit = draft.get(COLUMN_WIDTH_UNIT).unwrap_or_default();
        let highest = unit.width_range().1;
        let highest_points = unit.to_points(highest, size.per_inch());
        if draft.get::<f64>(COLUMN_WIDTH).is_some_and(|points| points > highest_points) {
            draft.set(COLUMN_WIDTH, &highest_points);
            announce_number(ui, tl!("Width"), highest, unit.unit().decimals());
        }
    }
}

fn grid_number(ui: &mut egui::Ui, label: &str, value: f64, range: (f64, f64), decimals: usize) -> Option<f64> {
    ranged_number(ui, label, value, range, decimals, decimals..=decimals, None)
}

fn ranged_number(
    ui: &mut egui::Ui,
    label: &str,
    value: f64,
    (lo, hi): (f64, f64),
    decimals: usize,
    alert_decimals: std::ops::RangeInclusive<usize>,
    tip: Option<&str>,
) -> Option<f64> {
    let env = Env::of(ui);
    let units = env.units();
    let integer = decimals == 0;
    let field = NumberField::new(label.to_owned(), Bind::given(Some(value)))
        .range(lo..=hi)
        .step(1.0)
        .whole_only(integer)
        .codec(NumberCodec::new(units.reader(None), decimals));
    let field = match tip {
        Some(tip) => field.tooltip(tip.to_owned()),
        None => field,
    };
    let shown = field.show(ui);
    if shown.out_of_range.is_some() {
        let text = env.words::<TextWords>();
        let template = if integer { &text.range_integer } else { &text.range_number };
        let low = units.number_ungrouped(lo, alert_decimals.clone());
        let high = units.number_ungrouped(hi, alert_decimals);
        let message = template.fill(&[("low", &low), ("high", &high)]);
        ui.data_mut(|data| data.insert_temp(range_alert_id(), RangeNotice { title: tl!("Preferences").into(), message, ..Default::default() }));
    }
    shown.edit.events.landed().cloned().flatten()
}

/// The colours the two Hover layer bounds dropdowns list. `artboard_guides` keeps its own copy
/// private and adds Custom…, which Panel Color must not offer, so the list lives here too.
const HOVER_COLORS: [(&str, &str); 9] = [
    ("Light Blue", "#4a84ff"),
    ("Light Red", "#ff4a4a"),
    ("Green", "#4aff4a"),
    ("Medium Blue", "#4a4aff"),
    ("Yellow", "#ffff4a"),
    ("Magenta", "#ff4aff"),
    ("Cyan", "#4affff"),
    ("Light Gray", "#e6e6e6"),
    ("Black", "#000000"),
];

/// Hover layer bounds › width: the five values the reference's combo lists.
pub(crate) const HOVER_WIDTH_PRESETS: [f64; 5] = [0.5, 0.75, 1.0, 2.0, 3.0];

/// The colour choices of both Hover layer bounds dropdowns.
pub(crate) fn hover_color_entries(with_custom: bool) -> Vec<Entry<Option<&'static str>>> {
    let mut entries = Vec::new();
    if with_custom {
        entries.push(Entry::new(None, tl!("Custom…")));
        entries.push(Entry::separator());
    }
    entries.extend(HOVER_COLORS.iter().map(|(label, hex)| Entry::new(Some(*hex), tl!(label))));
    entries
}

/// Hover layer bounds › Line Color: the colour dropdown with Custom… and the current swatch.
fn hover_line_row(ui: &mut egui::Ui, draft: &mut SettingsDraft, pending: &Mutex<Option<ColorRequest>>) {
    let hex: String = draft.get(HOVER_LINE).unwrap_or_default();
    let rgb = prefs::parse_hex(&hex);
    let selected = HOVER_COLORS.iter().find(|(_, color)| prefs::parse_hex(color) == rgb).map(|(_, color)| *color);
    Row::new().show(ui, |ui, _| {
        let choice = Select::new(tl!("Line Color"), Bind::given(selected), &hover_color_entries(true)).id_salt(HOVER_LINE).show(ui).events.committed().cloned();
        if let Some(Some(color)) = choice {
            draft.set(HOVER_LINE, &color);
        }
        if let Some([r, g, b]) = rgb {
            let swatch = Swatch::new(tl!("Line Color"), craft::theme::Srgba::from(craft::theme::Rgba::rgb(r, g, b))).picker(HOVER_LINE).show(ui);
            // Custom… opens the picker at the current Line Color, as the swatch does.
            let request = swatch
                .pick_color
                .or_else(|| (choice == Some(None)).then(|| ColorRequest::new(HOVER_LINE, craft::theme::Srgba::from(craft::theme::Rgba::rgb(r, g, b)))));
            if let Some(request) = request {
                *pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(request);
            }
        }
    });
}

/// Hover layer bounds › Panel Color: the colour dropdown without Custom… and without a swatch.
fn hover_panel_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let hex: String = draft.get(HOVER_PANEL).unwrap_or_default();
    let rgb = prefs::parse_hex(&hex);
    let selected = HOVER_COLORS.iter().find(|(_, color)| prefs::parse_hex(color) == rgb).map(|(_, color)| *color);
    let entries = hover_color_entries(false);
    let choice = Select::new(tl!("Panel Color"), Bind::given(selected), &entries).id_salt(HOVER_PANEL).show(ui).events.committed().cloned();
    if let Some(Some(color)) = choice {
        draft.set(HOVER_PANEL, &color);
    }
}

/// Grid Colors entries in the reference order (#25986); `None` marks the two separators.
fn grid_color_entries() -> Vec<Entry<prefs::CheckerColors>> {
    use prefs::CheckerColors as C;
    [
        Some((C::Custom, tl!("Custom…"))),
        None,
        Some((C::Light, tl!("Light"))),
        Some((C::Medium, tl!("Medium"))),
        Some((C::Dark, tl!("Dark"))),
        None,
        Some((C::Red, tl!("Red"))),
        Some((C::Orange, tl!("Orange"))),
        Some((C::Green, tl!("Green"))),
        Some((C::Blue, tl!("Blue"))),
        Some((C::Purple, tl!("Purple"))),
    ]
    .into_iter()
    .map(|entry| entry.map_or_else(Entry::separator, |(value, label)| Entry::new(value, label)))
    .collect()
}

fn grid_settings(draft: &SettingsDraft) -> prefs::TransparencyAndGamut {
    let defaults = prefs::TransparencyAndGamut::default();
    prefs::TransparencyAndGamut {
        grid_size: draft.get("transparencyAndGamut.gridSize").unwrap_or(defaults.grid_size),
        grid_colors: draft.get(GRID_COLORS).unwrap_or_default(),
        custom_light: draft.get(GRID_CUSTOM_LIGHT).unwrap_or(defaults.custom_light),
        custom_dark: draft.get(GRID_CUSTOM_DARK).unwrap_or(defaults.custom_dark),
        ..defaults
    }
}

fn grid_srgba([r, g, b]: [u8; 3]) -> Srgba {
    Srgba::from(Rgba::rgb(r, g, b))
}

fn grid_picker(key: &str, color: [u8; 3]) -> ColorRequest {
    ColorRequest::new(key, grid_srgba(color)).title(tl!("Transparency Grid Color"))
}

/// Transparency & Gamut › Grid Colors (#25986): Custom…, a separator, Light / Medium / Dark, a
/// separator, and the five colour presets, each with a small checker icon in its two colours.
fn grid_colors_row(ui: &mut egui::Ui, draft: &mut SettingsDraft, pending: &Mutex<Option<ColorRequest>>) {
    let mut grid = grid_settings(draft);
    let pair = grid.colors();
    let custom = prefs::TransparencyAndGamut { grid_colors: prefs::CheckerColors::Custom, ..grid.clone() }.colors();
    let entries = grid_color_entries();
    let picked = Select::new(tl!("Grid Colors"), Bind::given(grid.grid_colors), &entries)
        .id_salt(GRID_COLORS)
        .enabled(grid.square().is_some())
        .tooltip(tl!("Colors to use for the transparency background"))
        .picture(move |choice, cx, rect| {
            let pair = if *choice == prefs::CheckerColors::Custom {
                custom
            } else {
                prefs::TransparencyAndGamut { grid_colors: *choice, ..Default::default() }.colors()
            };
            paint_checker_icon(cx, rect, pair);
        })
        .show(ui)
        .events
        .committed()
        .copied();
    if picked == Some(prefs::CheckerColors::Custom) {
        *pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(grid_picker(GRID_PICK_PAIR, pair[0]));
    } else if let Some(picked) = picked {
        draft.set(GRID_COLORS, &picked);
        grid.grid_colors = picked;
    }
    grid_samples(ui, &grid, pending);
}

/// Show the selected pair, keeping the two picker requests on the original custom colour keys.
fn grid_samples(ui: &mut egui::Ui, grid: &prefs::TransparencyAndGamut, pending: &Mutex<Option<ColorRequest>>) {
    use craft::ui::list::ThumbAspect;
    use craft::ui::primitives::Checker;
    use craft::ui::style::DataColor;

    const SWATCH: f32 = 42.0;
    const PREVIEW: f32 = 94.0;
    let [light, dark] = grid.colors();
    let square = grid.square();
    ui.horizontal_wrapped(|ui| {
        for (key, rgb, label) in
            [(GRID_CUSTOM_LIGHT, light, tl!("First transparency background color")), (GRID_CUSTOM_DARK, dark, tl!("Second transparency background color"))]
        {
            let [r, g, b] = rgb;
            let color = square.map(|_| craft::theme::Srgba::from(craft::theme::Rgba::rgb(r, g, b)));
            let (_, rect) = ui.allocate_space(egui::Vec2::splat(SWATCH));
            let swatch = Swatch::optional(label, color).id_salt(key).picker(key).enabled(color.is_some()).tooltip(label).show_at(ui, rect);
            if let Some(request) = swatch.pick_color {
                *pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(request.title(tl!("Transparency Grid Color")));
            }
        }
        let remaining = ui.available_size_before_wrap().x;
        if remaining.is_finite() && remaining > PREVIEW {
            ui.add_space((remaining - PREVIEW).floor());
        }
        let (_, rect) = ui.allocate_space(egui::Vec2::splat(PREVIEW));
        Picture::painter(tl!("Transparency preview"), ThumbAspect::SQUARE, |cx, rect| {
            if let Some(side) = square {
                let color = |[r, g, b]: [u8; 3]| DataColor::new(egui::Color32::from_rgb(r, g, b));
                cx.checker_with(&Checker::new().size(side).colors(color(light), color(dark)), rect, egui::CornerRadius::ZERO);
            } else {
                cx.data_shapes([egui::Shape::rect_filled(rect, 0.0, egui::Color32::WHITE)]);
            }
        })
        .checker(false)
        .show_at(ui, rect);
    });
}

/// The pair a picker for `key` starts from, when `key` is one of the grid's picker requests.
pub(super) fn grid_pair_for(draft: &SettingsDraft, key: &str) -> Option<[[u8; 3]; 2]> {
    matches!(key, GRID_PICK_PAIR | GRID_CUSTOM_LIGHT | GRID_CUSTOM_DARK).then(|| grid_settings(draft).colors())
}

/// An accepted edit on a preset copies `pair`, the colors shown when the edit began, into Custom and replaces the chosen
/// color. With Custom active the other color stays as it is now, so a newer change to it is kept.
/// The second picker, when requested, therefore starts from the other color of that same pair.
pub(super) fn grid_color_picked(ctx: &egui::Context, draft: &mut SettingsDraft, key: &str, pair: [[u8; 3]; 2], color: Srgba) -> Option<ColorRequest> {
    let now = grid_settings(draft);
    let [light, dark] = if now.grid_colors == prefs::CheckerColors::Custom {
        now.colors()
    } else {
        craft::ui::runtime::access::announce(ctx, tl!("Grid colors is now Custom."), craft::ui::runtime::access::Politeness::Polite);
        pair
    };
    let target = if key == GRID_CUSTOM_DARK { GRID_CUSTOM_DARK } else { GRID_CUSTOM_LIGHT };
    let [r, g, b] = light;
    draft.set(GRID_CUSTOM_LIGHT, &Rgba::rgb(r, g, b).to_hex());
    let [r, g, b] = dark;
    draft.set(GRID_CUSTOM_DARK, &Rgba::rgb(r, g, b).to_hex());
    draft.set(target, &crate::color_picker_ui::rgb_hex(color));
    draft.set(GRID_COLORS, &prefs::CheckerColors::Custom);
    (key == GRID_PICK_PAIR).then(|| grid_picker(GRID_CUSTOM_DARK, dark))
}

/// Paints a small checkerboard icon in `[light, dark]` inside `rect`, framed with the theme's well.
fn paint_checker_icon(cx: &craft::ui::primitives::ContentPainterCx<'_>, rect: egui::Rect, [light, dark]: [[u8; 3]; 2]) {
    let inner = cx.plot_frame(rect);
    if !inner.is_finite() || inner.width() <= 0.0 || inner.height() <= 0.0 {
        return;
    }
    const CELLS: usize = 4;
    let light = egui::Color32::from_rgb(light[0], light[1], light[2]);
    let dark = egui::Color32::from_rgb(dark[0], dark[1], dark[2]);
    let (w, h) = (inner.width() / CELLS as f32, inner.height() / CELLS as f32);
    let mut shapes = Vec::with_capacity(CELLS * CELLS);
    for row in 0..CELLS {
        for col in 0..CELLS {
            let x0 = inner.left() + col as f32 * w;
            let y0 = inner.top() + row as f32 * h;
            let x1 = if col + 1 == CELLS { inner.right() } else { x0 + w };
            let y1 = if row + 1 == CELLS { inner.bottom() } else { y0 + h };
            let color = if (row + col).is_multiple_of(2) { light } else { dark };
            shapes.push(egui::Shape::rect_filled(egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)), 0.0, color));
        }
    }
    cx.data_shapes(shapes);
}

/// One width end as the reference words it in the alert: "0.5000 Pixels".
fn hover_width_end(lang: crate::i18n::Lang, units: &craft::ui::runtime::env::Units, n: f64) -> String {
    format!("{} {}", units.number_ungrouped(n, 4..=4), crate::i18n::tr(lang, &choice_label("pixels")))
}

/// Hover layer bounds › width: the editable combo of the five measured values, held to 0.5-3 px. A
/// typed number outside the range lands on the closest end and says so; text that is no number
/// keeps the stored value and says that too.
fn hover_width_row(ui: &mut egui::Ui, draft: &mut SettingsDraft, lang: crate::i18n::Lang) {
    let (lo, hi) = prefs::HOVER_WIDTH_RANGE;
    let stored: f64 = draft.get(HOVER_WIDTH).unwrap_or_else(|| prefs::GuidesGridAndSlices::default().hover_line_width);
    let env = Env::of(ui);
    let units = env.units();
    let presets: Vec<Entry<craft::ui::text::NumberPick>> =
        HOVER_WIDTH_PRESETS.iter().map(|n| Entry::new(craft::ui::text::NumberPick::Number(*n), format!("{n} px"))).collect();
    // Enter over text that is no number stays the field's, which refuses it with the alert below (#20995); over a
    // number it commits and goes on to OK, as in any field of the window.
    let unparsed_id = egui::Id::unique("photocraft.prefs.hover_width_unparsed");
    let holds_text = ui.data(|data| data.get_temp::<bool>(unparsed_id)).unwrap_or(false);
    let mut field = NumberField::new(tl!("width"), Bind::given(Some(stored)))
        .range(lo..=hi)
        .step(0.25)
        .presets(&presets)
        .codec(NumberCodec::new(units.reader(None), 2))
        .unit(tl!("px"))
        .cancel_rejected_submit();
    if holds_text {
        field = field.submits();
    }
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let shown = field.show(ui);
    ui.data_mut(|data| data.insert_temp(unparsed_id, shown.edit.unparsed));
    // That Enter lets the text go (`cancel_rejected_submit`): the field shows the stored value again.
    let refused_enter = holds_text && enter && !shown.edit.unparsed && !shown.edit.text_lost_focus;
    if let Some(next) = shown.edit.events.landed().cloned().flatten() {
        draft.set(HOVER_WIDTH, &next.clamp(lo, hi));
    }
    let ends = || (hover_width_end(lang, &units, lo), hover_width_end(lang, &units, hi));
    if shown.out_of_range.is_some() {
        let (low, high) = ends();
        let message = env.words::<TextWords>().range_value.fill(&[("low", &low), ("high", &high)]);
        ui.data_mut(|data| data.insert_temp(range_alert_id(), RangeNotice { title: tl!("Preferences").into(), message, ..Default::default() }));
    } else {
        // Text that is no number ends with the field restoring the stored value, as the Angle field's
        // alert does: the pass that leaves the field reports the end, not the pass that typed.
        let id = shown.edit.response.id.with("hover_width_invalid_entry");
        let was_unparsed = ui.data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
        // A refused Enter has said so already: the focus loss its cancel brings says nothing more.
        ui.data_mut(|data| data.insert_temp(id, shown.edit.unparsed && !shown.rejected));
        // Enter on such text is refused (`rejected`): the field cancels the edit and shows the stored value again.
        if (was_unparsed && shown.edit.text_lost_focus) || (shown.edit.unparsed && shown.edit.submitted) || shown.rejected || refused_enter {
            let (low, high) = ends();
            let message = crate::i18n::fmt(
                tl!("Invalid numeric entry. A number between {low} and {high} is required. Restored last valid value."),
                &[("low", &low), ("high", &high)],
            );
            ui.data_mut(|data| data.insert_temp(range_alert_id(), RangeNotice { title: tl!("Preferences").into(), message, ..Default::default() }));
        }
    }
}

/// The smallest amount Performance › Let PhotoCraft Use takes, in MB.
const MEMORY_LEAST_MB: f64 = 96.0;

/// The amount in Let PhotoCraft Use between passes. The setting is a whole percent, so an amount between two percents
/// is only kept here, for as long as `percent` is the draft's.
#[derive(Clone, Copy, Default)]
struct MemoryAmount {
    percent: u32,
    mb: f64,
}

fn memory_amount_id() -> egui::Id {
    egui::Id::unique("photocraft.preferences.memory-amount")
}

/// Forgets the typed amount of Let PhotoCraft Use: a newly opened window, or a reset page, shows the amount of its
/// percent.
pub(super) fn forget_memory_amount(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove_temp::<MemoryAmount>(memory_amount_id()));
}

/// The whole MB of an amount. A step of a hundredth is no exact binary fraction, so a hair under a whole number is it.
fn whole_mb(mb: f64) -> f64 {
    (mb + 1e-6).floor()
}

/// The whole percent stored for `mb` of `available` MB: the highest whose own amount is not above it, at least 1.
fn memory_percent_of(mb: f64, available: f64) -> u32 {
    let reached = |percent: &u32| whole_mb(available * f64::from(*percent) / 100.0) <= whole_mb(mb);
    (1..=100).rev().find(reached).unwrap_or(1)
}

/// Performance › Memory Usage where the reachable memory is known (#25957): Available RAM, Ideal Range (55 % to 72 % of
/// it), then the one limit as an amount in MB with its percent, - and + buttons of 1 % and a bar over the whole range.
fn memory_share_rows(ui: &mut egui::Ui, draft: &mut SettingsDraft, available: f64) {
    let percent = draft.get::<u32>(MEMORY_PERCENT).unwrap_or_else(|| prefs::DEFAULT_MEMORY_USAGE_PERCENT.into()).clamp(1, 100);
    let kept = ui.data(|data| data.get_temp::<MemoryAmount>(memory_amount_id())).filter(|kept| kept.percent == percent);
    let stored = kept.map_or(available * f64::from(percent) / 100.0, |kept| kept.mb).clamp(MEMORY_LEAST_MB, available);
    let whole = |mb: f64| format!("{mb:.0}");
    Text::new(crate::i18n::fmt(tl!("Available RAM: {ram} MB"), &[("ram", &whole(available))])).show(ui);
    let (low, high) = (whole((available * 55.0 / 100.0).floor()), whole((available * 72.0 / 100.0).floor()));
    Text::new(crate::i18n::fmt(tl!("Ideal Range: {low}-{high} MB"), &[("low", &low), ("high", &high)])).show(ui);

    let label = tl!("Let PhotoCraft Use:");
    let tip = tl!(
        "The most memory PhotoCraft may use for open documents, their History and its caches. The oldest History states go when a document needs more. Applies at once; the memory is not reserved in advance."
    );
    let mut mb = stored;
    Text::new(label).show(ui);
    Row::new().show(ui, |ui, _| {
        let codec = NumberCodec::new(Env::of(ui).units().reader(None), 0);
        let shown = NumberField::new(label, Bind::given(Some(whole_mb(stored))))
            .range(MEMORY_LEAST_MB..=available)
            .step(1.0)
            .codec(codec)
            .whole_only(true)
            .tooltip(tip)
            .show(ui);
        if let Some(next) = shown.edit.events.landed().copied().flatten()
            && next != whole_mb(stored)
        {
            mb = next.clamp(MEMORY_LEAST_MB, available);
        }
        if let Some(alert) = &shown.out_of_range {
            whole_range_alert(ui, alert.typed, MEMORY_LEAST_MB, available);
        }
        Text::new(crate::i18n::fmt(tl!("MB ({percent}%)"), &[("percent", &percent.to_string())])).show(ui);
    });
    Row::new().show(ui, |ui, _| {
        let step = available / 100.0;
        let mut button = |ui: &mut egui::Ui, icon, name: &'static str, tip: &'static str, on: bool, by: f64| {
            if IconButton::new(IconId::new(icon)).label(name).tooltip(tip).enabled(on).show(ui).clicked() {
                mb = (stored + by).clamp(MEMORY_LEAST_MB, available);
                // The amount changes away from the focus.
                let now = [("mb", whole(whole_mb(mb))), ("percent", memory_percent_of(mb, available).to_string())];
                let text = crate::i18n::fmt(tl!("{mb} MB ({percent}%)"), &now.each_ref().map(|(key, value)| (*key, value.as_str())));
                craft::ui::runtime::access::announce(ui.ctx(), text, craft::ui::runtime::access::Politeness::Polite);
            }
        };
        button(ui, "minus", tl!("Use Less Memory"), tl!("Lowers the amount by 1% of the available RAM."), stored > MEMORY_LEAST_MB, -step);
        // The bar works in whole percents, so a key or wheel step moves the setting by exactly one, also from a typed
        // amount between two. The least amount is the stop before the first percent above it, or any further left.
        let first = (1..=100_u32).find(|p| available * f64::from(*p) / 100.0 > MEMORY_LEAST_MB).unwrap_or(100);
        let thumb = f64::from(if stored <= MEMORY_LEAST_MB { first - 1 } else { percent });
        let mut at = thumb;
        Slider::new(Bind::bound(&mut at), 0.0..=100.0).label(label).step(1.0).value_text(format!("{} MB", whole(whole_mb(stored)))).tooltip(tip).show(ui);
        button(ui, "plus", tl!("Use More Memory"), tl!("Raises the amount by 1% of the available RAM."), stored < available, step);
        let at = at.round();
        if at != thumb {
            mb = (available * at / 100.0).clamp(MEMORY_LEAST_MB, available);
        }
    });
    if mb != stored {
        let next = memory_percent_of(mb, available);
        ui.data_mut(|data| data.insert_temp(memory_amount_id(), MemoryAmount { percent: next, mb }));
        if next != percent {
            draft.set(MEMORY_PERCENT, &next);
        }
    }
}

/// Performance › Memory Usage's rows where PhotoCraft can reach `ram` bytes of memory. Where that is unknown, as in the
/// browser, the limit is an amount in MB.
fn memory_usage_rows(ui: &mut egui::Ui, draft: &mut SettingsDraft, ram: Option<u64>) {
    match ram.map(|ram| (ram >> 20) as f64).filter(|available| *available > MEMORY_LEAST_MB) {
        Some(available) => memory_share_rows(ui, draft, available),
        None => memory_mb_row(ui, draft),
    }
}

/// The per-document RAM limit in MB and its help.
fn memory_mb_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let stored: u64 = draft.get(MEMORY_MB).unwrap_or(8192);
    let mut mb = Some(stored as f64);
    let (lo, hi) = prefs::range(MEMORY_MB).unwrap_or((256.0, 1_048_576.0));
    let shown = NumberField::new(tl!("Per-document RAM limit (MB)"), Bind::bound(&mut mb))
        .range(lo..=hi)
        .unit(" MB")
        .tooltip(tl!("The most memory each open document may use for its pixels and History, in MB. Applies at once."))
        .show(ui);
    if let Some(alert) = &shown.out_of_range {
        whole_range_alert(ui, alert.typed, lo, hi);
    }
    let mb = mb.unwrap_or(stored as f64).clamp(lo, hi).round() as u64;
    if mb != stored {
        draft.set(MEMORY_MB, &mb);
    }
    help(ui, tl!("Limits each open document's pixels plus History. Oldest undo states are discarded when the limit is exceeded."));
    help(ui, tl!("Applies immediately when saved. Memory is not reserved in advance."));
    help(
        ui,
        tl!(
            "With GPU Memory set to Automatic, this also limits the GPU layer budget. That budget is capped at one quarter of installed RAM and, when known, three eighths of the graphics card's memory, with a 512 MB minimum. Raising this limit beyond those caps does not increase the GPU budget."
        ),
    );
}

impl PrefsCustom {
    /// Performance › Graphics Processor Settings (#25956): the graphics card's name, Use Graphics Processor and the
    /// button of the advanced settings. Off is Rendering Mode's CPU / Compatibility and on its Automatic; a stored `gpu`
    /// shows as on and stays until the box is clicked. A change also writes `useGpu`, which older builds read.
    fn graphics_processor_box(&self, ui: &mut egui::Ui, draft: &mut SettingsDraft) {
        GroupBox::new(tl!("Graphics Processor Settings"), None).show(ui, |ui, _| {
            Text::new(tl!("Detected Graphics Processor:")).show(ui);
            help(ui, if self.gpu_name.is_empty() { tl!("unknown") } else { &self.gpu_name });
            let was = rendering_mode_value(draft) != "cpu";
            let mut on = was;
            Checkbox::new(Bind::bound(&mut on))
                .label(tl!("Use Graphics Processor"))
                .tooltip(tl!(
                    "Draws the canvas on the graphics card when one works here, and on the processor otherwise. Applies at next launch; turning it off also moves RAW Develop to the processor at once."
                ))
                .show(ui);
            if on != was {
                draft.set(USE_GPU, &on);
                draft.set(RENDERING_MODE, &if on { "auto" } else { "cpu" });
            }
            // The web build picks its backends from the page's query string and never reads the backend preference.
            if !cfg!(target_arch = "wasm32") {
                let tip = TooltipSpec::new(tl!("Shows how the graphics card is used and chooses the graphics interface PhotoCraft draws through."))
                    .disabled_text(tl!("Turn on Use Graphics Processor to change these settings."));
                if Button::new(tl!("Advanced Settings…")).enabled(on).tooltip(tip).show(ui).clicked() {
                    let choice = GpuChoice {
                        backend: draft.get(GPU_BACKEND).filter(|backend: &String| backend != "cpu").unwrap_or_else(|| "auto".into()),
                        adapter: draft.get(GPU_ADAPTER).unwrap_or_default(),
                    };
                    ui.data_mut(|data| data.insert_temp(advanced_gpu_id(), AdvancedGpu { open: true, opened: choice.clone(), choice }));
                }
            }
            help(ui, tl!("Applies at next launch."));
        });
    }

    /// The Advanced Graphics Processor Settings dialog while it is open: the graphics card's details, then the backend
    /// and, on Linux, the adapter. OK puts the changed choices in the window's draft; Cancel drops them.
    fn advanced_gpu_dialog(&self, ui: &mut egui::Ui, draft: &mut SettingsDraft) {
        let Some(mut state) = ui.data(|data| data.get_temp::<AdvancedGpu>(advanced_gpu_id())).filter(|state| state.open) else { return };
        let shown = FormDialog::new(tl!("Advanced Graphics Processor Settings").to_string(), Bind::bound(&mut state.choice))
            .opened(Bind::bound(&mut state.open))
            .alt_resets(false)
            .show(ui, |ui, _, choice| {
                for line in &self.gpu_info {
                    Text::new(line.clone()).show(ui);
                }
                let tip = tl!("The graphics interface PhotoCraft draws through; Auto picks one that works here. Applies at next launch.");
                let options = backend_choices(&choice.backend);
                if let Some(next) = choose_with_tip(ui, tl!("GPU Backend"), "graphics-backend", choice.backend.clone(), &options, Some(tip)) {
                    choice.backend = next;
                }
                if !prefs::is_hidden(GPU_ADAPTER) {
                    self.adapter_row(ui, &mut choice.adapter);
                }
                help(ui, tl!("Applies at next launch."));
                true
            });
        if let Some(choice) = shown.accepted {
            // Only what was changed here: automation may have set the other one meanwhile.
            if choice.backend != state.opened.backend {
                draft.set(GPU_BACKEND, &choice.backend);
            }
            if choice.adapter != state.opened.adapter {
                draft.set(GPU_ADAPTER, &choice.adapter);
            }
        }
        ui.data_mut(|data| data.insert_temp(advanced_gpu_id(), state));
    }

    /// Which GPU draws on a machine with several. A saved adapter no listed one matches stays listed, marked ⚠, so
    /// opening the dialog doesn't change the choice. A saved name fragment ("nvidia") that matches one is not marked.
    fn adapter_row(&self, ui: &mut egui::Ui, chosen: &mut String) {
        let current = chosen.clone();
        let mut names = self.adapters.clone();
        let kept = !current.is_empty() && !names.contains(&current);
        let missing = kept && !names.iter().any(|n| prefs::gpu_adapter_matches(n, &current));
        if kept {
            names.push(current.clone());
        }
        let mut options = vec![(String::new(), tl!("Automatic").to_string())];
        options.extend(names.into_iter().map(|n| {
            let shown = if missing && n == current { format!("⚠ {n}") } else { n.clone() };
            (n, shown)
        }));
        let tip = tl!("Which graphics card draws the window and the canvas on a computer with more than one. Applies at next launch.");
        if let Some(next) = choose_with_tip(ui, tl!("GPU adapter"), "graphics-adapter", current, &options, Some(tip)) {
            *chosen = next;
        }
    }

    /// The count of a list and a Clear button.
    fn clear_row(&self, ui: &mut egui::Ui, key: &str, draft: &mut SettingsDraft) {
        let n = draft.get::<Vec<Value>>(key).map_or(0, |items| items.len());
        help(ui, &crate::i18n::trn(self.lang, n as u64, "{n} item", "{n} items"));
        if n > 0 && Button::new(tl!("Clear")).show(ui).clicked() {
            draft.set(key, &Vec::<String>::new());
        }
    }

    /// The shared Appearance group over the suite. Its selection goes into the draft's own keys, so OK and Apply commit
    /// it like any row and Cancel drops it; `Framework::sync_theme` sends the saved keys to the suite's choice, which
    /// every Craft app follows. So Apply to stays at All Apps, and what PhotoCraft can't do yet (a choice of its own,
    /// Contrast and Motion, importing or removing a theme file) leaves the draft alone and says so under the group.
    fn appearance_row(&self, ui: &mut egui::Ui, draft: &mut SettingsDraft) {
        let Some(view) = &self.suite else { return };
        let theme = |key: &str| draft.get::<String>(key).and_then(|s| ThemeId::parse(&s).ok());
        let mode = match draft.get::<String>(APPEARANCE_MODE).as_deref() {
            Some("light") => ModeChoice::Light,
            Some("dark") => ModeChoice::Dark,
            _ => ModeChoice::System,
        };
        let size = match draft.get::<String>(DENSITY).as_deref() {
            Some("comfortable") => Size::Comfortable,
            _ => Size::Compact,
        };
        let text_size = match draft.get::<String>(UI_FONT_SIZE).as_deref() {
            Some("tiny") => TextSize::Tiny,
            Some("medium") => TextSize::Medium,
            Some("large") => TextSize::Large,
            _ => TextSize::Small,
        };
        let shown = SelectionChange {
            mode: Some(mode),
            theme_light: theme(LIGHT_THEME),
            theme_dark: theme(DARK_THEME),
            size: Some(size),
            text_size: Some(text_size),
            ..Default::default()
        };
        let mut edit = AppearanceDraft { target: Target::AllApps, same_as_all_apps: false, change: shown.clone() };
        // The stars show PhotoCraft's favourites: the draft's.
        let favorites: BTreeSet<ThemeId> =
            draft.get::<Vec<String>>(FAVORITE_THEMES).unwrap_or_default().iter().filter_map(|s| ThemeId::parse(s).ok()).collect();
        let starred;
        let view = if view.snapshot.accepted.favorites == favorites {
            view
        } else {
            let mut snapshot = (*view.snapshot).clone();
            snapshot.accepted.favorites = favorites;
            starred = SuiteView { snapshot: Arc::new(snapshot), ..view.clone() };
            &starred
        };
        // UI Font Size is a Presentation row, as in the reference application, so the group leaves its own out (#26502).
        let out = AppearanceGroup::new(view, Bind::bound(&mut edit)).text_size(false).show(ui);
        let mut note = (edit.target != Target::AllApps || edit.same_as_all_apps).then_some(AppearanceNote::OwnChoice);
        let change = edit.change;
        if change.mode != shown.mode {
            let name = match change.mode {
                Some(ModeChoice::Light) => "light",
                Some(ModeChoice::Dark) => "dark",
                _ => "auto",
            };
            draft.set(APPEARANCE_MODE, &name);
        }
        if change.theme_light != shown.theme_light
            && let Some(id) = &change.theme_light
        {
            draft.set(LIGHT_THEME, &id.as_str());
        }
        if change.theme_dark != shown.theme_dark
            && let Some(id) = &change.theme_dark
        {
            draft.set(DARK_THEME, &id.as_str());
        }
        if change.size != shown.size
            && let Some(size) = change.size
        {
            draft.set(DENSITY, &if size == Size::Comfortable { "comfortable" } else { "compact" });
        }
        if change.contrast.is_some() || change.motion.is_some() {
            note = Some(AppearanceNote::ContrastMotion);
        }
        match out.action {
            Some(AppearanceAction::Favorite(id, on)) => {
                let mut saved: Vec<String> = draft.get(FAVORITE_THEMES).unwrap_or_default();
                saved.retain(|f| f != id.as_str());
                if on {
                    saved.push(id.as_str().to_owned());
                }
                draft.set(FAVORITE_THEMES, &saved);
            }
            Some(AppearanceAction::Import) => note = Some(AppearanceNote::Import),
            Some(AppearanceAction::Remove(_)) => note = Some(AppearanceNote::Remove),
            None => {}
        }
        let note_id = egui::Id::unique("photocraft.appearance.note");
        if let Some(note) = note {
            ui.data_mut(|data| data.insert_temp(note_id, note));
        } else if out.changed {
            ui.data_mut(|data| data.remove::<AppearanceNote>(note_id));
        }
        if let Some(note) = ui.data(|data| data.get_temp::<AppearanceNote>(note_id)) {
            let text = match note {
                AppearanceNote::OwnChoice => tl!("PhotoCraft can't keep an appearance of its own yet: these settings apply to all Craft apps."),
                AppearanceNote::ContrastMotion => tl!("PhotoCraft doesn't follow Contrast and Motion yet."),
                AppearanceNote::Import => tl!("PhotoCraft can't import theme files yet."),
                AppearanceNote::Remove => tl!("PhotoCraft can't remove theme files yet."),
            };
            Notice::new(Tone::Warn, Label::from(text.to_string())).layout(NoticeLayout::Inline).show(ui);
        }
    }
}

/// What the Appearance group asked for that PhotoCraft can't do yet, said under the group until the next change.
#[derive(Clone, Copy, Debug, PartialEq)]
enum AppearanceNote {
    /// Apply to: PhotoCraft, or Use the Same as All Apps.
    OwnChoice,
    /// A Contrast or Motion pick.
    ContrastMotion,
    /// Import Theme….
    Import,
    /// Remove… on an installed theme.
    Remove,
}

/// One user-facing choice; legacy flags remain compatible with older settings.
pub(super) fn rendering_mode_value(draft: &SettingsDraft) -> String {
    draft.get::<String>(RENDERING_MODE).unwrap_or_else(|| {
        if draft.get::<bool>(USE_GPU) == Some(false) || draft.get::<String>(GPU_BACKEND).as_deref() == Some("cpu") { "cpu".into() } else { "auto".into() }
    })
}

/// The backend and adapter Advanced Graphics Processor Settings chooses, by their stored values.
#[derive(Clone, Debug, Default, PartialEq)]
struct GpuChoice {
    backend: String,
    adapter: String,
}

/// The Advanced Graphics Processor Settings dialog between passes: whether it shows, what it showed when it
/// opened, and what it chooses so far.
#[derive(Clone, Default)]
struct AdvancedGpu {
    open: bool,
    opened: GpuChoice,
    choice: GpuChoice,
}

fn advanced_gpu_id() -> egui::Id {
    egui::Id::unique("photocraft.preferences.advanced-graphics-processor")
}

/// Forgets an unfinished Advanced Graphics Processor Settings dialog. Automation can close Preferences while it is
/// open, so a newly opened window starts without it.
pub(super) fn forget_advanced_gpu(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove_temp::<AdvancedGpu>(advanced_gpu_id()));
}

/// The save dialog History Log has asked for, and why the last one made no file. It is kept with the pass that last
/// drew the group, where the window can reach it: while a dialog is out Preferences takes no input
/// ([`PrefsCustom::nested_open`]), and [`drop_stray_log_file_pick`] forgets one whose group is gone.
#[derive(Clone, Default)]
struct LogFilePick {
    ticket: Option<craft::host::PickId>,
    failed: Option<String>,
    drawn: u64,
}

fn log_file_pick_id() -> egui::Id {
    egui::Id::unique("photocraft.prefs.history_log_file_pick")
}

fn log_file_pick(ctx: &egui::Context) -> LogFilePick {
    ctx.data(|data| data.get_temp::<LogFilePick>(log_file_pick_id())).unwrap_or_default()
}

/// Whether History Log's save dialog is out and unanswered.
fn log_file_pick_open(ctx: &egui::Context) -> bool {
    log_file_pick(ctx).ticket.is_some()
}

/// What a control client is told when it writes the draft while History Log's save dialog is out: the window takes
/// no input then, and neither does the draft, so the answer lands on the choice that asked for it.
pub(super) fn log_file_pick_refusal(ctx: &egui::Context) -> Option<&'static str> {
    log_file_pick_open(ctx).then(|| tl!("Close the save dialog first."))
}

/// Forgets History Log's save dialog once nothing can take its answer: Preferences closed or drawing another page
/// (`page_shown` false; automation can change the page or the search while the dialog is out), or the group stopped
/// being drawn. The file service then cancels the dialog and writes no file for it, and the group's notice goes with
/// it. `true` when a dialog was dropped unanswered: the caller puts a draft left without a file back to Metadata
/// ([`log_destination_needs_file`]).
pub(super) fn drop_stray_log_file_pick(ctx: &egui::Context, files: &dyn craft::host::Files, page_shown: bool) -> bool {
    let pick = log_file_pick(ctx);
    if pick.ticket.is_none() && pick.failed.is_none() {
        return false;
    }
    if page_shown && pick.drawn + 2 >= ctx.cumulative_pass_nr() {
        return false;
    }
    if let Some(ticket) = pick.ticket {
        files.forget(ticket);
    }
    ctx.data_mut(|data| data.remove_temp::<LogFilePick>(log_file_pick_id()));
    pick.ticket.is_some()
}

/// Puts the destination back to Metadata while no file is chosen, so a file destination never stays without a file:
/// after a save dialog's answer, and after one dropped unanswered.
pub(super) fn log_destination_needs_file(draft: &mut SettingsDraft) {
    if draft.get::<String>(HISTORY_LOG_FILE).unwrap_or_default().is_empty() {
        draft.set(HISTORY_LOG_DESTINATION, &"metadata".to_string());
    }
}

/// The save dialog for the History Log file (#25940): `PhotoCraft Edit Log.txt`, of type Log (*.txt), starting in the
/// last save folder while History Log has no folder of its own. The file service writes the empty file, after its
/// replace question for an existing one, so the chosen file is there and empty once the answer arrives.
fn log_file_request(files: &dyn craft::host::Files) -> craft::host::PickRequest {
    let name = crate::i18n::fmt(tl!("{app} Edit Log"), &[("app", "PhotoCraft")]);
    let request = craft::host::PickRequest::save("historyLog").file_name(format!("{name}.txt")).filter(tl!("Log (*.txt)"), &["txt"]).suggested_extension("txt");
    match files.last_folder("document") {
        Some(folder) => request.default_directory(folder),
        None => request,
    }
}

/// The Edit Log Items choices, labelled in the language the window is drawn in.
fn log_detail_options() -> Vec<(String, String)> {
    choices_of(HISTORY_LOG_DETAIL).into_iter().map(|(id, label)| (id, crate::i18n::t(&label).to_owned())).collect()
}

/// The labels [`history_log_group`] draws. The group stands in for the page's generated rows, so Search finds the page
/// by a setting only through these words (and its title). Keep them in step with the group; they are looked up by
/// their English text, as `tl!` does, so a translated query finds the page too.
pub(super) const HISTORY_LOG_SEARCH_WORDS: &[Word] = &[
    Word::plain("Save Log Items To"),
    Word::plain("Metadata"),
    Word::plain("Text File"),
    Word::plain("Both"),
    Word::plain("Choose…"),
    Word::plain("Edit Log Items"),
    Word::plain("Sessions only"),
    Word::plain("Concise"),
    Word::plain("Detailed"),
];

/// Preferences › History Log (#25940), the reference application's one group: its title is the History Log check box,
/// and inside it "Save Log Items To:" with the Metadata / Text File / Both radios, Choose… and the chosen path beside
/// them, a separator, and Edit Log Items. Off greys the whole body (the choices stay shown); Metadata greys Choose… and
/// the path. Text File or Both with no path asks for the file at once; with a path, only Choose… asks. While no path
/// is set, anything but a saved file the app can name puts the radio back to Metadata, so a file destination never
/// stays without a file; the reason shows under the radios unless the user cancelled. A host that can't pick paths
/// (the web build) offers Metadata only. The path is stored as the file service answered it.
fn history_log_group(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let was_on: bool = draft.get(HISTORY_LOG_ENABLED).unwrap_or(false);
    let mut on = was_on;
    GroupBox::new(tl!("History Log"), Some(Bind::bound(&mut on))).show(ui, |ui, cx| {
        let host = cx.env.host().cloned();
        let can_pick = host.as_ref().is_some_and(|host| host.files().can_pick());
        let mut pick = log_file_pick(ui.ctx());
        if let Some(ticket) = pick.ticket
            && let Some(answer) = cx.take_pick_answer(ticket)
        {
            pick.ticket = None;
            pick.failed = match answer {
                craft::host::Picked::Saved { path, .. } => match crate::file_open::path_text(&path, true) {
                    Ok(path) => {
                        draft.set(HISTORY_LOG_FILE, &path);
                        None
                    }
                    Err(unnamed) => Some(unnamed),
                },
                craft::host::Picked::Failed(error) | craft::host::Picked::Unavailable(error) => {
                    Some(crate::i18n::fmt(tl!("The log file could not be created: {error}"), &[("error", &error)]))
                }
                _ => None,
            };
            log_destination_needs_file(draft);
        }
        let destination: String = draft.get(HISTORY_LOG_DESTINATION).unwrap_or_else(|| "metadata".to_string());
        let path: String = draft.get(HISTORY_LOG_FILE).unwrap_or_default();
        let mut ask = false;
        Text::new(tl!("Save Log Items To:")).show(ui);
        Row::new().show(ui, |ui, _| {
            // The radios are one group of their own: a group that held Choose… would take it out of the Tab order. So
            // Choose… and the path stand beside the group, as far down as Text File is.
            let mut drop = 0.0;
            let group = RadioGroup::new(tl!("Save Log Items To"), Bind::given(destination.clone())).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    let first = Radio::new("metadata".to_string()).label(tl!("Metadata")).show(ui);
                    let second = Radio::new("textFile".to_string()).label(tl!("Text File")).enabled(can_pick).show(ui);
                    drop = second.rect.top() - first.rect.top();
                    Radio::new("both".to_string()).label(tl!("Both")).enabled(can_pick).show(ui);
                });
            });
            let mut shown = destination.clone();
            if let Some(picked) = group.output.value().cloned()
                && picked != destination
            {
                draft.set(HISTORY_LOG_DESTINATION, &picked);
                ask |= picked != "metadata" && path.is_empty();
                shown = picked;
            }
            Stack::new().gap(Gap::None).show(ui, |ui, _| {
                ui.add_space(drop);
                Row::new().enabled(can_pick && shown != "metadata").show(ui, |ui, _| {
                    ask |= Button::new(tl!("Choose…")).show(ui).clicked();
                    if !path.is_empty() {
                        Text::new(path.clone()).role(TypeRole::Caption).elide(Elide::Middle).show(ui);
                    }
                });
            });
        });
        if ask && let Some(host) = &host {
            let files = host.files();
            if let Some(old) = pick.ticket {
                files.forget(old);
            }
            pick.ticket = Some(files.save(log_file_request(files), Vec::new()));
            pick.failed = None;
        }
        if let Some(reason) = pick.failed.clone() {
            Notice::new(Tone::Bad, Label::from(reason)).layout(NoticeLayout::Inline).show(ui);
        }
        if pick.ticket.is_some() || pick.failed.is_some() {
            pick.drawn = ui.ctx().cumulative_pass_nr();
            ui.data_mut(|data| data.insert_temp(log_file_pick_id(), pick));
        } else {
            ui.data_mut(|data| data.remove_temp::<LogFilePick>(log_file_pick_id()));
        }
        Divider::horizontal().show(ui);
        let detail: String = draft.get(HISTORY_LOG_DETAIL).unwrap_or_else(|| "concise".to_string());
        if let Some(next) = choose(ui, tl!("Edit Log Items"), "history-log-detail", detail.clone(), &log_detail_options())
            && next != detail
        {
            draft.set(HISTORY_LOG_DETAIL, &next);
        }
    });
    if on != was_on {
        draft.set(HISTORY_LOG_ENABLED, &on);
    }
}

/// An enabled disk may be unticked only while another entry stays enabled, so spilling is not switched off by accident.
fn scratch_disk_may_untick(disks: &[Value]) -> bool {
    disks.iter().filter(|d| d.get("enabled").and_then(Value::as_bool).unwrap_or(false)).count() > 1
}

/// The scratch disk row picked for the move arrows (#25983), kept with the pass that last drew the page, so the page
/// opens with no row picked.
fn scratch_disk_selection(ui: &egui::Ui) -> Option<usize> {
    let pass = ui.ctx().cumulative_pass_nr();
    let (picked, drawn) = ui.data(|data| data.get_temp::<(Option<usize>, u64)>(scratch_disk_selection_id())).unwrap_or((None, 0));
    if drawn + 1 < pass { None } else { picked }
}

fn scratch_disk_selection_id() -> egui::Id {
    egui::Id::unique("photocraft.prefs.scratch_disk_selection")
}

/// Forgets the pick and the drives when Preferences opens, so a window opened again before the page is drawn starts with
/// no row picked and reads the drives anew.
pub(super) fn forget_scratch_disk_selection(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove_temp::<(Option<usize>, u64)>(scratch_disk_selection_id()));
    scratch_drives::forget(ctx);
}

fn set_scratch_disk_selection(ui: &egui::Ui, picked: Option<usize>) {
    let pass = ui.ctx().cumulative_pass_nr();
    ui.data_mut(|data| data.insert_temp(scratch_disk_selection_id(), (picked, pass)));
}

/// Moves the scratch disk at `from` one place up (`step` -1) or down (1) and returns where it went; past either end
/// it changes nothing.
fn move_scratch_disk(disks: &mut [Value], from: usize, step: isize) -> Option<usize> {
    let to = from.checked_add_signed(step).filter(|to| *to < disks.len() && from < disks.len())?;
    disks.swap(from, to);
    Some(to)
}

/// The drives in a table and below it the folders the user added, each with a numbered pick, a checkbox and a path; two
/// arrows right of them that move the picked disk, an Add disk button, and the warning when the scratch directory
/// reports no free space. The numbers are the order the disks are used in, over the table and the folders together.
pub(super) fn scratch_disks_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let disks: Vec<Value> = draft.get(SCRATCH_DISKS).unwrap_or_default();
    let places = scratch_drives::Places::of(ui, &disks);
    let picked = scratch_disk_selection(ui).filter(|i| *i < places.shown.len());
    let mut clicked = None;
    let mut ticked = None;
    let mut moved = None;
    Row::new().fill_width().show(ui, |ui, _| {
        Stack::new().fill_width().show(ui, |ui, _| {
            if places.has_drives() {
                let edit = scratch_drives::table(ui, &places, &disks, picked);
                (clicked, ticked) = (edit.picked, edit.ticked);
            }
            for (at, place) in places.shown.iter().enumerate() {
                let Some((i, disk)) = place.entry.and_then(|i| Some((i, disks.get(i)?))) else { continue };
                if place.drive.is_none() {
                    scratch_folder_row(ui, draft, (i, disk), at, picked, &mut clicked, &mut ticked);
                }
                // Which folder that names: on Linux a /tmp kept in memory gives way to one on disk. One line, cut in the
                // middle with the whole path in its tooltip: wrapped, a long path grew past the Disks field and put Add disk
                // out of reach.
                #[cfg(not(target_arch = "wasm32"))]
                if disk.get("path").and_then(Value::as_str).is_some_and(|path| path.trim() == SYSTEM_TEMP) {
                    let dir = photocraft_engine::system_temp_dir().display().to_string();
                    Text::new(crate::i18n::fmt(tl!("System temp folder: {path}"), &[("path", &dir)]))
                        .role(TypeRole::Caption)
                        .elide(craft::ui::display::Elide::Middle)
                        .show(ui);
                }
            }
        });
        // Right of the list: move the picked disk. Both stay greyed until a row is picked.
        Stack::new().show(ui, |ui, _| {
            for (icon, tip, step) in [("chevron_up", tl!("Move selected Scratch Disk up"), -1), ("chevron_down", tl!("Move selected Scratch Disk down"), 1)] {
                if IconButton::new(IconId::new(icon)).label(tip).tooltip(tip).enabled(picked.is_some()).show(ui).clicked() {
                    moved = picked.map(|from| (from, step));
                }
            }
        });
    });
    let added = Button::new(tl!("Add disk")).show(ui).clicked();
    // Judged on what the untick leaves on, with a path written earlier in this pass.
    let ticked =
        ticked.filter(|(at, on)| *on || scratch_disk_may_untick(&places.entries_for_untick(&draft.get::<Vec<Value>>(SCRATCH_DISKS).unwrap_or_default(), *at)));
    // Past either end nothing moves, and the draft stays as it is.
    let moved = moved.filter(|(from, step): &(usize, isize)| from.checked_add_signed(*step).is_some_and(|to| to < places.shown.len()));
    let mut to = None;
    // One write for all of it, since each reorders the entries the places stand for. A changed path alone reorders
    // nothing: a field commits when the mouse goes down elsewhere, and the row under that click would move away.
    if added || ticked.is_some() || moved.is_some() {
        places.write(ui, draft, |disks| {
            if let Some((at, on)) = ticked
                && let Some(disk) = disks.get_mut(at).and_then(Value::as_object_mut)
            {
                disk.insert("enabled".into(), json!(on));
            }
            if let Some((at, false)) = ticked {
                places.switch_off_rest(disks, at);
            }
            if let Some((from, step)) = moved {
                to = move_scratch_disk(disks, from, step);
            }
            if added {
                disks.push(json!({"enabled": true, "path": ""}));
            }
        });
    }
    set_scratch_disk_selection(ui, to.or(clicked).or(picked));
    let scratch = photocraft_raster::spill::stats();
    if scratch.free_space_unmeasured {
        let dir = scratch.dir.as_deref().map(|p| p.display().to_string()).unwrap_or_else(|| tl!("Unknown").into());
        let warning = crate::i18n::fmt(
            tl!(
                "The current scratch directory ({path}) doesn't report its free space, so PhotoCraft can't stop before it fills up, and large files get no extra room from it without a Scratch Size Limit. This warning applies to the current configuration; changes above take effect on Apply or OK. Set a limit or use a local disk."
            ),
            &[("path", &dir)],
        );
        Text::new(warning).tone(Tone::Warn).show(ui);
    }
}

/// A scratch folder that is no drive: the stored entry `disk`, `at` in the order the disks are used in. A click on its
/// Enabled box goes to `ticked`, as one in the table does.
fn scratch_folder_row(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    (i, disk): (usize, &Value),
    at: usize,
    picked: Option<usize>,
    clicked: &mut Option<usize>,
    ticked: &mut Option<(usize, bool)>,
) {
    let on = disk.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let path = disk.get("path").and_then(Value::as_str).unwrap_or("").to_string();
    let path_key = format!("{SCRATCH_DISKS}[{i}].path");
    Row::new().show(ui, |ui, _| {
        // The row's place in the list, which is its priority; picking it is what the arrows move. Each pick is
        // a group of its own around the radio alone: a group that held the whole row would take the Browse
        // button into its arrow-key group and out of the Tab order.
        let mut choice = if picked == Some(at) { at.to_string() } else { String::new() };
        RadioGroup::new(tl!("Scratch disk order"), Bind::bound(&mut choice)).show(ui, |ui, _| {
            Radio::new(at.to_string()).label((at + 1).to_string()).show(ui);
        });
        if choice == at.to_string() && picked != Some(at) {
            *clicked = Some(at);
        }
        let mut next = on;
        Checkbox::new(Bind::bound(&mut next)).label(tl!("Enabled")).id_salt(("disk-enabled", i)).show(ui);
        if next != on {
            *ticked = Some((at, next));
        }
        // The system's temporary folder is named, not browsed for.
        if path.trim() == SYSTEM_TEMP {
            let mut typed = path.clone();
            TextField::new(tl!("Path"), Bind::bound(&mut typed)).id_salt(("disk-path", i)).show(ui);
            if typed != path {
                draft.set(&path_key, &typed);
            }
        } else {
            PathSetting::new(tl!("Path"), &path_key, draft, craft::host::PickRequest::folder("scratch")).show(ui);
        }
    });
}

/// The note under the scratch disks about the window Ctrl+Alt opens at launch (#25984).
fn scratch_launch_hint(ui: &mut egui::Ui) {
    Row::new().show(ui, |ui, _| {
        Icon::new(IconSpec::svg(IconId::new("info"))).label(tl!("Info")).show(ui);
        Text::new(tl!("You can also change your scratch disks by holding control-alt when launching PhotoCraft.")).show(ui);
    });
}

/// The pen's pressure response.
fn pressure_curve_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let mut points: Vec<[f32; 2]> = draft.get("tools.pressureCurve").unwrap_or_default();
    let tips = crate::pressure_curve_ui::CurveTips {
        graph: tl!("How hard you press the pen maps to how strongly the brush paints. Drag the points to reshape the curve."),
        presets: [
            tl!("Brush strength follows pen pressure evenly."),
            tl!("A light touch already paints strongly."),
            tl!("It takes a firm press to paint at full strength."),
        ],
    };
    let events = crate::pressure_curve_ui::editor_with_tips(ui, tl!("Pressure Curve"), &mut points, Some(&tips));
    if let Some(next) = events.value() {
        draft.set("tools.pressureCurve", next);
    }
}

/// Would ⌘H Hides PhotoCraft put View › Extras on ⌃⌘H? Not when the user gave Extras a key of
/// their own or unbound it, or when another command has ⌃⌘H.
fn extras_moves_with_cmd_h(app: &PhotocraftApp) -> bool {
    const EXTRAS: &str = "view.extras";
    let mut prefs = app.session.prefs().clone();
    prefs.interface.cmd_h_hides_app = true;
    let default = crate::shortcuts::default_shortcut(EXTRAS);
    prefs.shortcut(EXTRAS, default.as_deref()) == prefs.interface.default_shortcut(EXTRAS, default.as_deref())
}

impl PrefsCustom {
    /// ⌘H Hides PhotoCraft, with a note naming the item that takes ⌃⌘H: Hide PhotoCraft while it is off, View ›
    /// Extras while it is on (unless Extras keeps a key of the user's). macOS only.
    fn cmd_h_hides_app_row(&self, ui: &mut egui::Ui, draft: &mut SettingsDraft) {
        let mut on: bool = draft.get(CMD_H_HIDES_APP).unwrap_or_default();
        let was = on;
        Checkbox::new(Bind::bound(&mut on)).label(tl!("⌘H Hides PhotoCraft")).show(ui);
        if on != was {
            draft.set(CMD_H_HIDES_APP, &on);
        }
        if !on {
            help(ui, tl!("Hide PhotoCraft uses ⌃⌘H."));
        } else if self.extras_moves {
            help(ui, tl!("View › Extras uses ⌃⌘H."));
        }
    }
}
const CURSOR_PAINTING: &str = "cursors.painting";
const CURSOR_OUTLINE: &str = "cursors.brushTipOutline";
const CURSOR_CROSSHAIR: &str = "cursors.showCrosshairInBrushTip";
const CURSOR_ONLY: &str = "cursors.showOnlyCrosshairWhilePainting";
const CURSOR_HIDE: &str = "cursors.noCursorWhilePainting";
const CURSOR_OTHER: &str = "cursors.other";
const CURSOR_COLOR: &str = "cursors.brushPreviewColor";
const CURSOR_LEASH: &str = "cursors.showBrushLeashWhileSmoothing";
const CURSOR_LEASH_COLOR: &str = "cursors.brushLeashColor";

/// The labels and help text [`cursors_rows`] draws. Cursors is a custom page, so the framework builds no rows for it
/// and Search finds it only through these words (and its title). Keep them in step with the rows; they are looked up
/// by their English text, as `tl!` does, so a translated query finds the page too.
pub(super) const CURSORS_SEARCH_WORDS: &[Word] = &[
    Word::plain("Painting Cursors"),
    Word::plain("Painting Cursor"),
    Word::plain("Standard"),
    Word::plain("Precise"),
    Word::plain("Normal Brush Tip"),
    Word::plain("Full Size Brush Tip"),
    Word::plain("Painting tools show their tool icon as the pointer."),
    Word::plain("Painting tools show a crosshair as the pointer."),
    Word::plain("The brush outline marks where the brush paints at half strength."),
    Word::plain("The brush outline marks the whole area the brush covers."),
    Word::plain("Brush Tip Outline"),
    Word::plain("Thin"),
    Word::plain("Normal"),
    Word::plain("Bold"),
    Word::plain("Extra Bold"),
    Word::plain("How thick the brush outline is drawn on the canvas."),
    Word::plain("Show Crosshair in Brush Tip"),
    Word::plain("Draws a crosshair at the center of the brush outline."),
    Word::plain("Show Only Crosshair While Painting"),
    Word::plain("Shows just a crosshair during a stroke, which keeps large brushes responsive."),
    Word::plain("No Cursor While Painting"),
    Word::plain("Hides the cursor during a stroke, which keeps large brushes responsive."),
    Word::plain("Show Brush Leash While Smoothing"),
    Word::plain("While smoothing makes the stroke trail behind the pointer, a line joins the stroke to the pointer."),
    Word::plain("Brush Leash Color"),
    Word::plain("The color of the line that joins a smoothed stroke to the pointer."),
    Word::plain("Other Cursors"),
    Word::plain("Other Cursor"),
    Word::plain("Other tools show their tool icon as the pointer."),
    Word::plain("Other tools show a crosshair as the pointer."),
    Word::plain("Brush Preview"),
    Word::plain("Brush Preview Color"),
    Word::plain("The color of the preview shown while you edit a brush."),
];

/// The settings [`cursors_rows`] draws, each in a `setting_row`, for the search's suggestions and results (#25898).
pub(super) fn cursors_settings() -> Vec<PageSetting> {
    let setting = |key: &str, label| PageSetting::new(key, Word::plain(label));
    let described = |key: &str, label, description| setting(key, label).description(Word::plain(description));
    vec![
        setting(CURSOR_PAINTING, "Painting Cursors"),
        described(CURSOR_OUTLINE, "Brush Tip Outline", "How thick the brush outline is drawn on the canvas."),
        described(CURSOR_CROSSHAIR, "Show Crosshair in Brush Tip", "Draws a crosshair at the center of the brush outline."),
        described(CURSOR_ONLY, "Show Only Crosshair While Painting", "Shows just a crosshair during a stroke, which keeps large brushes responsive."),
        described(CURSOR_HIDE, "No Cursor While Painting", "Hides the cursor during a stroke, which keeps large brushes responsive."),
        described(
            CURSOR_LEASH,
            "Show Brush Leash While Smoothing",
            "While smoothing makes the stroke trail behind the pointer, a line joins the stroke to the pointer.",
        ),
        described(CURSOR_LEASH_COLOR, "Brush Leash Color", "The color of the line that joins a smoothed stroke to the pointer."),
        setting(CURSOR_OTHER, "Other Cursors"),
        described(CURSOR_COLOR, "Brush Preview Color", "The color of the preview shown while you edit a brush."),
    ]
}

/// Draws only settings already implemented by the engine. Disabled/forced checks are presentation,
/// never writes to the stored crosshair preference when Standard or Precise is selected.
fn cursors_rows(ui: &mut egui::Ui, draft: &mut SettingsDraft, pending: &Mutex<Option<ColorRequest>>) {
    Row::new().show(ui, |ui, _| {
        GroupBox::new(tl!("Painting Cursors"), None).fill(false).show(ui, |ui, _| {
            let mut painting: String = draft.get(CURSOR_PAINTING).unwrap_or_else(|| "normalTip".into());
            cursor_preview(ui, painting_preview(draft), true);
            let before = painting.clone();
            setting_row(ui, CURSOR_PAINTING, |ui| {
                RadioGroup::new(tl!("Painting Cursor"), Bind::bound(&mut painting)).show(ui, |ui, _| {
                    Stack::new().show(ui, |ui, _| {
                        for (value, label, tooltip) in [
                            ("standard", tl!("Standard"), tl!("Painting tools show their tool icon as the pointer.")),
                            ("precise", tl!("Precise"), tl!("Painting tools show a crosshair as the pointer.")),
                            ("normalTip", tl!("Normal Brush Tip"), tl!("The brush outline marks where the brush paints at half strength.")),
                            ("fullSizeTip", tl!("Full Size Brush Tip"), tl!("The brush outline marks the whole area the brush covers.")),
                        ] {
                            Radio::new(value.to_string()).label(label).tooltip(tooltip).show(ui);
                        }
                    });
                });
            });
            if painting != before {
                draft.set(CURSOR_PAINTING, &painting);
            }
            setting_row(ui, CURSOR_OUTLINE, |ui| brush_tip_outline_row(ui, draft));
            let enabled = matches!(painting.as_str(), "normalTip" | "fullSizeTip");
            let stored: bool = draft.get(CURSOR_CROSSHAIR).unwrap_or(false);
            let mut checked = stored || painting == "precise";
            setting_row(ui, CURSOR_CROSSHAIR, |ui| {
                Checkbox::new(Bind::bound(&mut checked))
                    .label(tl!("Show Crosshair in Brush Tip"))
                    .tooltip(tl!("Draws a crosshair at the center of the brush outline."))
                    .enabled(enabled)
                    .show(ui);
            });
            if enabled && checked != stored {
                draft.set(CURSOR_CROSSHAIR, &checked);
            }
            // Only Crosshair and No Cursor grey each other out. An edited file can store both on: Only Crosshair
            // wins there as it does on the canvas, so No Cursor shows unchecked and greyed.
            let only: bool = draft.get(CURSOR_ONLY).unwrap_or(false);
            let hide = !only && draft.get::<bool>(CURSOR_HIDE).unwrap_or(false);
            let only_enabled = enabled && !hide;
            let mut checked = only;
            setting_row(ui, CURSOR_ONLY, |ui| {
                Checkbox::new(Bind::bound(&mut checked))
                    .label(tl!("Show Only Crosshair While Painting"))
                    .tooltip(tl!("Shows just a crosshair during a stroke, which keeps large brushes responsive."))
                    .enabled(only_enabled)
                    .show(ui);
            });
            if only_enabled && checked != only {
                draft.set(CURSOR_ONLY, &checked);
                if !checked {
                    // Drops a stale No Cursor from an edited file, so unchecking does not bring it back on.
                    draft.set(CURSOR_HIDE, &false);
                }
            }
            let hide_enabled = !only;
            let mut checked = hide;
            setting_row(ui, CURSOR_HIDE, |ui| {
                Checkbox::new(Bind::bound(&mut checked))
                    .label(tl!("No Cursor While Painting"))
                    .tooltip(tl!("Hides the cursor during a stroke, which keeps large brushes responsive."))
                    .enabled(hide_enabled)
                    .show(ui);
            });
            if hide_enabled && checked != hide {
                draft.set(CURSOR_HIDE, &checked);
            }
            // The leash and its colour apply under every painting cursor, and the swatch stays enabled while the
            // leash is off.
            let stored: bool = draft.get(CURSOR_LEASH).unwrap_or(false);
            let mut checked = stored;
            setting_row(ui, CURSOR_LEASH, |ui| {
                Checkbox::new(Bind::bound(&mut checked))
                    .label(tl!("Show Brush Leash While Smoothing"))
                    .tooltip(tl!("While smoothing makes the stroke trail behind the pointer, a line joins the stroke to the pointer."))
                    .show(ui);
            });
            if checked != stored {
                draft.set(CURSOR_LEASH, &checked);
            }
            let value: String = draft.get(CURSOR_LEASH_COLOR).unwrap_or_else(|| "#ff4aff".into());
            let color = craft::theme::Srgba::from_hex(&value).unwrap_or_else(|| craft::theme::Srgba::from(craft::theme::Rgba([255, 74, 255, 255])));
            setting_row(ui, CURSOR_LEASH_COLOR, |ui| {
                Row::new().show(ui, |ui, _| {
                    Text::new(tl!("Brush Leash Color:")).show(ui);
                    let shown = Swatch::new(tl!("Brush Leash Color"), color)
                        .picker(CURSOR_LEASH_COLOR)
                        .tooltip(tl!("The color of the line that joins a smoothed stroke to the pointer."))
                        .show(ui);
                    if let Some(request) = shown.pick_color {
                        *pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(request.title(tl!("Brush Leash Color")));
                    }
                });
            });
        });
        GroupBox::new(tl!("Other Cursors"), None).fill(false).show(ui, |ui, _| {
            let mut other: String = draft.get(CURSOR_OTHER).unwrap_or_else(|| "standard".into());
            cursor_preview(ui, other_preview(draft), false);
            let before = other.clone();
            setting_row(ui, CURSOR_OTHER, |ui| {
                RadioGroup::new(tl!("Other Cursor"), Bind::bound(&mut other)).show(ui, |ui, _| {
                    Stack::new().show(ui, |ui, _| {
                        Radio::new("standard".to_string()).label(tl!("Standard")).tooltip(tl!("Other tools show their tool icon as the pointer.")).show(ui);
                        Radio::new("precise".to_string()).label(tl!("Precise")).tooltip(tl!("Other tools show a crosshair as the pointer.")).show(ui);
                    });
                });
            });
            if other != before {
                draft.set(CURSOR_OTHER, &other);
            }
        });
        GroupBox::new(tl!("Brush Preview"), None).fill(false).show(ui, |ui, _| {
            let value: String = draft.get(CURSOR_COLOR).unwrap_or_else(|| "#ff0000".into());
            let color = craft::theme::Srgba::from_hex(&value).unwrap_or_else(|| craft::theme::Srgba::from(craft::theme::Rgba([255, 0, 0, 255])));
            setting_row(ui, CURSOR_COLOR, |ui| {
                Row::new().show(ui, |ui, _| {
                    Text::new(tl!("Color:")).show(ui);
                    let shown = Swatch::new(tl!("Brush Preview Color"), color)
                        .picker(CURSOR_COLOR)
                        .tooltip(tl!("The color of the preview shown while you edit a brush."))
                        .show(ui);
                    if let Some(request) = shown.pick_color {
                        *pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(request.title(tl!("Brush Preview Color")));
                    }
                });
            });
        });
    });
}

/// Brush Tip Outline: enabled under every Painting Cursors choice, as in the reference application, though only the
/// brush tip settings draw an outline.
fn brush_tip_outline_row(ui: &mut egui::Ui, draft: &mut SettingsDraft) {
    let stored: BrushTipOutlineWeight = draft.get(CURSOR_OUTLINE).unwrap_or_default();
    let mut weight = stored;
    let options = [
        Entry::new(BrushTipOutlineWeight::Thin, tl!("Thin").to_string()),
        Entry::new(BrushTipOutlineWeight::Normal, tl!("Normal").to_string()),
        Entry::new(BrushTipOutlineWeight::Bold, tl!("Bold").to_string()),
        Entry::new(BrushTipOutlineWeight::ExtraBold, tl!("Extra Bold").to_string()),
    ];
    let label = tl!("Brush Tip Outline");
    // The label goes above the dropdown: beside it, the row widens the group and squeezes the Brush Preview group.
    Field::new(label.to_string()).layout(FieldLayout::Above).show(ui, |ui, _| {
        Select::new(label.to_string(), Bind::bound(&mut weight), &options).tooltip(tl!("How thick the brush outline is drawn on the canvas.")).show(ui);
    });
    if weight != stored {
        draft.set(CURSOR_OUTLINE, &weight);
    }
}

// These previews read the radio choice and (for rings) the draft centre mark and outline weight.
// Painting-time cursor suppression and leash settings do not describe a preset preview.
fn painting_preview(draft: &SettingsDraft) -> PaintedCursor {
    let painting: String = draft.get(CURSOR_PAINTING).unwrap_or_else(|| "normalTip".into());
    let centre: bool = draft.get(CURSOR_CROSSHAIR).unwrap_or(false);
    let weight = crate::brush_cursor::outline_weight(draft.get::<BrushTipOutlineWeight>(CURSOR_OUTLINE).unwrap_or_default());
    match painting.as_str() {
        "standard" => PaintedCursor::tool(crate::icons::tool_icon(crate::state::Tool::Brush), egui::vec2(12.0, 12.0), None),
        "precise" => PaintedCursor::PreciseCrosshair,
        "fullSizeTip" => PaintedCursor::circle(10.0).marked(centre, None).weighted(weight),
        _ => PaintedCursor::circle(5.0).marked(centre, None).weighted(weight),
    }
}

fn other_preview(draft: &SettingsDraft) -> PaintedCursor {
    if draft.get::<String>(CURSOR_OTHER).as_deref() == Some("precise") {
        PaintedCursor::Crosshair
    } else {
        // The shared canvas eyedropper uses this icon and hotspot, rather than the toolbar icon.
        PaintedCursor::tool(IconId::new("eyedropper"), egui::vec2(2.0, 22.0), None)
    }
}

fn preview_scale(scale: f32) -> f32 {
    // Bound this tiny image independently of an unusually large display scale.
    if scale.is_finite() { scale.clamp(0.5, 8.0) } else { 1.0 }
}

fn cursor_preview(ui: &mut egui::Ui, cursor: PaintedCursor, painting: bool) {
    let scale = preview_scale(ui.ctx().pixels_per_point());
    let bitmap = painted_image(&Env::of(ui), &cursor, scale);
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (painting, scale.to_bits()).hash(&mut hash);
    if let Some(bitmap) = &bitmap {
        bitmap.size.hash(&mut hash);
        bitmap.hotspot.hash(&mut hash);
        bitmap.rgba.hash(&mut hash);
    }
    // Picture caches the result by content, including theme/direction-dependent cursor art.
    let image = || cursor_preview_image(bitmap.as_ref(), scale, painting);
    // Decorative within its named group: Picture uses a nonempty label as a tooltip.
    Picture::new("", hash.finish(), image).id_salt(("cursor-preview", painting)).extent(PictureSize::DevicePixels).checker(false).show(ui);
}

/// Original procedural sample strokes, overlaid with the same rasterised PaintedCursor art as
/// the canvas. Nothing is copied from a reference image. Stroke colours are sample artwork data;
/// the cursor's colours and outline thickness belong to the shared theme/rasterizer.
fn cursor_preview_image(bitmap: Option<&CursorBitmap>, scale: f32, painting: bool) -> egui::ColorImage {
    let scale = preview_scale(scale);
    let (width, height) = ((65.0 * scale).round() as usize, (38.0 * scale).round() as usize);
    let mut image = egui::ColorImage::filled([width, height], egui::Color32::TRANSPARENT);
    let end = if painting { egui::pos2(46.0, 19.0) } else { egui::pos2(42.0, 22.0) };
    let points = [egui::pos2(7.0, 28.0), egui::pos2(25.0, 21.0), end];
    let color = if painting { [255, 0, 0] } else { [0, 255, 255] };
    for (i, pixel) in image.pixels.iter_mut().enumerate() {
        let point = egui::pos2((i % width) as f32 / scale, (i / width) as f32 / scale);
        let mut distance = f32::INFINITY;
        for pair in points.windows(2) {
            let [start, finish] = pair else { continue };
            let line = *finish - *start;
            let t = ((point - *start).dot(line) / line.length_sq()).clamp(0.0, 1.0);
            distance = distance.min(point.distance(*start + line * t));
        }
        let alpha = ((2.5 + 0.5 / scale - distance) * scale).clamp(0.0, 1.0);
        *pixel = egui::Color32::from_rgba_unmultiplied(color[0], color[1], color[2], (alpha * 255.0).round() as u8);
    }
    if let Some(bitmap) = bitmap.filter(|bitmap| bitmap.size[0] > 0 && bitmap.size[1] > 0) {
        let bw = usize::from(bitmap.size[0]);
        let count = bw * usize::from(bitmap.size[1]);
        let origin = [(end.x * scale).round() as i32 - i32::from(bitmap.hotspot[0]), (end.y * scale).round() as i32 - i32::from(bitmap.hotspot[1])];
        for (i, rgba) in bitmap.rgba.as_chunks::<4>().0.iter().take(count).enumerate() {
            let (x, y) = (origin[0] + (i % bw) as i32, origin[1] + (i / bw) as i32);
            let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else { continue };
            if x >= width || y >= height {
                continue;
            }
            if let Some(pixel) = image.pixels.get_mut(y * width + x) {
                *pixel = pixel.blend(egui::Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]));
            }
        }
    }
    image
}

#[cfg(test)]
#[path = "../scratch_disks_drive_table_tests.rs"]
mod scratch_disks_drive_table_tests;
#[cfg(test)]
#[path = "../scratch_disks_last_active_tests.rs"]
mod scratch_disks_last_active_tests;
#[cfg(test)]
#[path = "../scratch_disks_launch_shortcut_tests.rs"]
mod scratch_disks_launch_shortcut_tests;
#[cfg(test)]
#[path = "../scratch_disks_reorder_tests.rs"]
mod scratch_disks_reorder_tests;

#[cfg(test)]
#[path = "cursors_preview_tests.rs"]
mod cursors_preview_tests;

#[cfg(test)]
#[path = "cursors_page_layout_tests.rs"]
mod cursors_page_layout_tests;

#[cfg(test)]
#[path = "cursors_search_tests.rs"]
mod cursors_search_tests;

#[cfg(test)]
mod raw_resolution_alert_tests;

#[cfg(test)]
#[path = "recent_fonts_range_tests.rs"]
mod recent_fonts_range_tests;

#[cfg(test)]
#[path = "recent_count_entry_tests.rs"]
mod recent_count_entry_tests;

#[cfg(test)]
#[path = "type_page_labels_tests.rs"]
mod type_page_labels_tests;

#[cfg(test)]
#[path = "performance_range_alert_tests.rs"]
mod performance_range_alert_tests;

#[cfg(test)]
#[path = "select_custom_canvas_color_tests.rs"]
mod select_custom_canvas_color_tests;

#[cfg(test)]
#[path = "screen_mode_canvas_tests.rs"]
mod screen_mode_canvas_tests;

#[cfg(test)]
#[path = "transparency_gamut_page_tests.rs"]
mod transparency_gamut_page_tests;

#[cfg(test)]
#[path = "performance_page_tests.rs"]
mod performance_page_tests;

#[cfg(test)]
#[path = "performance_memory_usage_tests.rs"]
mod performance_memory_usage_tests;

#[cfg(test)]
#[path = "history_log_page_tests.rs"]
mod history_log_page_tests;
