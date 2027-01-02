//! Keyboard shortcut catalog and the one drain of fired commands (#127): every shortcut the menus
//! display fires.
//!
//! The menus show Photoshop's default shortcuts from [`crate::menu_catalog::CATALOG`], while
//! commands also declare their own (the engine's command table, [`crate::menus::UI_COMMANDS`]).
//! [`command_rows`] merges all of them into the app's command catalog; the runtime's keymap
//! binds the catalog's default keys and [`overrides`] carries the user's changes from Edit ›
//! Keyboard Shortcuts, so a shortcut printed next to a live menu item always reaches that item.
//! The runtime takes the keys and reports the commands they fired; [`run_fired`] runs them. A
//! shortcut whose command is disabled in the current state reports why on the status bar instead
//! of doing nothing silently, as the greyed menu item shows.

use photocraft_engine::actions_cmds::ActionsExt;
use photocraft_engine::keymap_defs::REMOVED_COMMANDS;
use std::collections::HashMap;

use rustc_hash::FxHashMap;

use craft::color_ui::ui::SwatchesCommand;
use craft::keymap::{Binding, Chord, CommandDef, CommandKind, Overrides, Scope};
use craft::layers::ui::panel::LayersPanelCommands;
use craft::ui::canvas::{MomentaryCommands, PickStep, ViewCommands, tool_pick};
use craft::ui::docking::WorkspaceCommands;
use craft::ui::patterns::presets::PresetItemCommands;
use craft::ui::rails::{LastUsed, RailTool};
use craft::ui::runtime::commands::{AppCatalog, ChromeCommand, CommandRef, CommandSet, EditCommands, FirePhase, FireSource, Fired};
use craft::ui::runtime::frame::ChromeToggle;
use craft::ui::shell::{ScreenModeCommands, ScreenModeSet};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// What a dispatched shortcut did (kept for tests and `ui.inspect`-style debugging).
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// The command ran.
    Ran,
    /// The command is disabled in the current state; the reason.
    Disabled(String),
    /// The command ran and failed; the message.
    Failed(String),
}

fn log_id() -> egui::Id {
    egui::Id::unique("pc-shortcut-log")
}

fn dry_run_id() -> egui::Id {
    egui::Id::unique("pc-shortcut-dry-run")
}

/// Tests: resolve and check shortcuts without running them (File › Exit, Open, browser links…).
pub fn set_dry_run(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(dry_run_id(), on));
}

/// The shortcuts dispatched since the last call (command id and outcome), oldest first.
pub fn take_log(ctx: &egui::Context) -> Vec<(String, Outcome)> {
    ctx.data_mut(|d| d.remove_temp::<Vec<(String, Outcome)>>(log_id())).unwrap_or_default()
}

/// The framework command a PhotoCraft command is: the runtime's own command carries out the row
/// (the chrome toggles, the canvas's view commands, the momentary tools), and the user's keys for the
/// PhotoCraft id bind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bridged {
    /// A command the document canvas runs on its view.
    View(ViewCommands),
    /// A window chrome toggle.
    Chrome(ChromeCommand),
    /// A tool in effect while its key is held.
    Momentary(MomentaryCommands),
    /// A framework edit command that owns the chord of a PhotoCraft action; PhotoCraft runs the action when it fires.
    Edit(EditCommands),
    /// A Layers panel stacking command that owns the chord of a `layer.arrange.*` action; PhotoCraft runs the
    /// action when it fires.
    Stack(LayersPanelCommands),
    /// A Swatches panel menu command under the id the engine's command of that name has; the panel runs it
    /// ([`crate::panels::swatches_ui::run_fired`]).
    Swatches(SwatchesCommand),
    /// A Window › Workspace command under its framework id; the shell runs it ([`crate::workspace_ui::run_fired`]).
    Workspace(WorkspaceCommands),
    /// A View › Screen Mode command: the window's shell takes it and writes `ui.view.screen_mode`, which it binds.
    ScreenMode(ScreenModeCommands),
}

impl Bridged {
    /// The framework command, as the runtime fires and reports it.
    pub(crate) fn command(self) -> CommandRef {
        match self {
            Bridged::View(command) => CommandRef::from(command),
            Bridged::Chrome(command) => CommandRef::from(command),
            Bridged::Momentary(command) => CommandRef::from(command),
            Bridged::Edit(command) => CommandRef::from(command),
            Bridged::Stack(command) => CommandRef::from(command),
            Bridged::Swatches(command) => CommandRef::from(command),
            Bridged::Workspace(command) => CommandRef::from(command),
            Bridged::ScreenMode(command) => CommandRef::from(command),
        }
    }
}

/// PhotoCraft's commands the craft runtime carries out, with the framework command each one is. Their
/// keys reach the runtime as keymap overrides ([`overrides`]) and the menu bar's rows fire them. App code (the menus
/// PhotoCraft runs, action steps, automation) asks the active document's canvas for a view row's command
/// (`actions::runner::run_view`), which journals it; the other rows it fires through [`fire_bridged`]. The action
/// recorder records the view commands a canvas ran from the runtime ([`record_view_commands`]). They are not rows of
/// [`catalog`]: the runtime defines them.
pub(crate) const RUNTIME_COMMANDS: &[(&str, Bridged)] = &[
    ("window.togglePanels", Bridged::Chrome(ChromeCommand::TogglePanels)),
    ("window.toggle.dock", Bridged::Chrome(ChromeCommand::TogglePanelsKeepTools)),
    ("view.zoomIn", Bridged::View(ViewCommands::ZoomIn)),
    ("view.zoomOut", Bridged::View(ViewCommands::ZoomOut)),
    ("view.fitOnScreen", Bridged::View(ViewCommands::FitOnScreen)),
    ("view.actualPixels", Bridged::View(ViewCommands::ActualPixels)),
    ("view.twoHundredPercent", Bridged::View(ViewCommands::TwoHundredPercent)),
    ("view.printSize", Bridged::View(ViewCommands::PrintSize)),
    ("view.fitArtboardOnScreen", Bridged::View(ViewCommands::FitArtboard)),
    ("view.fitLayersOnScreen", Bridged::View(ViewCommands::FitLayers)),
    ("view.fillScreen", Bridged::View(ViewCommands::FillScreen)),
    ("view.rotateLeft", Bridged::View(ViewCommands::RotateCounterclockwise)),
    ("view.rotateRight", Bridged::View(ViewCommands::RotateClockwise)),
    ("view.resetView", Bridged::View(ViewCommands::ResetRotation)),
    ("tools.temporary.hand", Bridged::Momentary(MomentaryCommands::Hand)),
    ("tools.temporary.zoomIn", Bridged::Momentary(MomentaryCommands::ZoomIn)),
    ("tools.temporary.zoomOut", Bridged::Momentary(MomentaryCommands::ZoomOut)),
    ("select.all", Bridged::Edit(EditCommands::SelectAll)),
    // The ids the framework's sets give these commands are PhotoCraft's own ids, so the engine's rows of the same
    // names are not catalog rows either.
    ("edit.undo", Bridged::Edit(EditCommands::Undo)),
    ("edit.redo", Bridged::Edit(EditCommands::Redo)),
    ("edit.cut", Bridged::Edit(EditCommands::Cut)),
    ("edit.copy", Bridged::Edit(EditCommands::Copy)),
    ("edit.paste", Bridged::Edit(EditCommands::Paste)),
    ("swatches.reset", Bridged::Swatches(SwatchesCommand::Reset)),
    ("swatches.import", Bridged::Swatches(SwatchesCommand::Import)),
    ("swatches.export", Bridged::Swatches(SwatchesCommand::Export)),
    ("workspace.new", Bridged::Workspace(WorkspaceCommands::New)),
    ("workspace.delete", Bridged::Workspace(WorkspaceCommands::Delete)),
    ("workspace.lock", Bridged::Workspace(WorkspaceCommands::Lock)),
    ("workspace.reset", Bridged::Workspace(WorkspaceCommands::Reset)),
    ("layer.arrange.bringForward", Bridged::Stack(LayersPanelCommands::MoveUp)),
    ("layer.arrange.sendBackward", Bridged::Stack(LayersPanelCommands::MoveDown)),
    ("layer.arrange.bringToFront", Bridged::Stack(LayersPanelCommands::MoveToTop)),
    ("layer.arrange.sendToBack", Bridged::Stack(LayersPanelCommands::MoveToBottom)),
    ("view.screenMode.standard", Bridged::ScreenMode(ScreenModeCommands::Standard)),
    ("view.screenMode.fullScreenWithMenuBar", Bridged::ScreenMode(ScreenModeCommands::FullScreenWithMenuBar)),
    ("view.screenMode.fullScreen", Bridged::ScreenMode(ScreenModeCommands::FullScreen)),
    ("view.screenMode.cycle", Bridged::ScreenMode(ScreenModeCommands::Cycle)),
    ("view.screenMode.cycleBack", Bridged::ScreenMode(ScreenModeCommands::CycleBack)),
];

/// The framework command of every row of [`RUNTIME_COMMANDS`], built once. `Bridged::command` allocates the
/// command's id, and the menu bar asks [`bridge_of`] for each of its items on every frame (the command gate's
/// [`screen_mode_row`]): building every row's command there cost about a tenth of the UI pass (#15493).
fn bridged_commands() -> &'static [(CommandRef, &'static str, Bridged)] {
    static TABLE: std::sync::OnceLock<Vec<(CommandRef, &'static str, Bridged)>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| RUNTIME_COMMANDS.iter().map(|(id, bridged)| (bridged.command(), *id, *bridged)).collect())
}

/// The PhotoCraft id and bridge row of a framework command, if a row bridges it.
fn bridge_of(command: &CommandRef) -> Option<(&'static str, Bridged)> {
    bridged_commands().iter().find(|(bridged, _, _)| bridged == command).map(|(_, id, bridged)| (*id, *bridged))
}

/// Runtime rows indexed by id, keeping the first row if an id appears more than once.
fn runtime_by_id() -> &'static FxHashMap<&'static str, Bridged> {
    static TABLE: std::sync::OnceLock<FxHashMap<&'static str, Bridged>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = FxHashMap::default();
        for &(id, bridged) in RUNTIME_COMMANDS {
            table.entry(id).or_insert(bridged);
        }
        table
    })
}

/// Whether the runtime defines command `id` (a row of [`RUNTIME_COMMANDS`]).
pub(crate) fn is_bridged(id: &str) -> bool {
    runtime_by_id().contains_key(id)
}

/// Whether `id` is a view row of [`RUNTIME_COMMANDS`]: a command the document canvas runs on its view.
pub(crate) fn is_view_command(id: &str) -> bool {
    view_command(id).is_some()
}

/// The canvas's view command a view row `id` of [`RUNTIME_COMMANDS`] is.
pub(crate) fn view_command(id: &str) -> Option<ViewCommands> {
    RUNTIME_COMMANDS.iter().find_map(|(row, bridged)| match bridged {
        Bridged::View(command) if *row == id => Some(*command),
        _ => None,
    })
}

/// Whether `id` is a screen-mode row of [`RUNTIME_COMMANDS`]: a command the window's shell runs.
pub(crate) fn is_screen_mode(id: &str) -> bool {
    RUNTIME_COMMANDS.iter().any(|(row, bridged)| *row == id && matches!(bridged, Bridged::ScreenMode(_)))
}

/// The PhotoCraft row of a screen-mode command of the shell: the command gate judges the framework command as the
/// menus judge that row.
pub(crate) fn screen_mode_row(command: &CommandRef) -> Option<&'static str> {
    // The command gate asks this for every command a pass resolves: only the screen-mode rows build their command.
    RUNTIME_COMMANDS.iter().find(|(_, bridged)| matches!(bridged, Bridged::ScreenMode(_)) && bridged.command() == *command).map(|(id, _)| *id)
}

/// The id of the command that steps a tool group to its next tool: the group is named by its key.
pub(crate) fn next_in_group_id(letter: char) -> String {
    format!("tools.nextInGroup.{}", letter.to_ascii_lowercase())
}

/// The tool key a [`next_in_group_id`] names, as `Tool::key` gives it (upper case).
fn next_in_group_letter(id: &str) -> Option<char> {
    let mut chars = id.strip_prefix("tools.nextInGroup.")?.chars();
    let letter = chars.next()?;
    chars.next().is_none().then_some(letter.to_ascii_uppercase())
}

/// A default binding from the text the tables write it in.
fn binding(text: &str) -> Option<Binding> {
    Binding::parse(text).ok()
}

/// The menu path of command `id`: its menu, then its label.
fn menu_path(id: &str) -> Option<Vec<String>> {
    let (menu, label) = menu_paths().get(id)?;
    Some(menu.iter().chain([label]).map(|part| (*part).to_string()).collect())
}

/// Each command's menu and label: the catalogue's first row of the command, else the first shell command of that id
/// that has a menu.
fn menu_paths() -> &'static HashMap<&'static str, (&'static [&'static str], &'static str)> {
    static PATHS: std::sync::OnceLock<HashMap<&'static str, (&'static [&'static str], &'static str)>> = std::sync::OnceLock::new();
    PATHS.get_or_init(|| {
        let mut paths = HashMap::new();
        for &(menu, label, _, id) in crate::menu_catalog::CATALOG {
            paths.entry(id).or_insert((menu, label));
        }
        for &(id, label, menu, _) in crate::menus::UI_COMMANDS.iter().filter(|c| !c.2.is_empty()) {
            paths.entry(id).or_insert((menu, label));
        }
        paths
    })
}

/// Adds `def` unless an earlier source gave its id or the runtime defines it. `index` holds each row's place in
/// `rows` by its id.
fn push_row(rows: &mut Vec<CommandDef>, index: &mut HashMap<String, usize>, def: CommandDef) {
    if !is_bridged(&def.command.id) && !index.contains_key(&def.command.id) {
        index.insert(def.command.id.clone(), rows.len());
        rows.push(def);
    }
}

/// Files the default colours and switch colours keys, which are in no menu, under Tools with their toolbar buttons'
/// icons (#27761).
fn file_color_key(def: &mut CommandDef) {
    let icon = match def.command.id.as_str() {
        "tools.defaultColors" => "fg-bg-colors",
        "tools.swapColors" => "colors-swap",
        _ => return,
    };
    def.icon = Some(icon.into());
    if def.paths.is_empty() {
        def.paths.push(vec!["Tools".into(), def.label.clone()]);
    }
}

/// Puts the default colours row before the switch colours row, each keeping the other's place among the rows between
/// them: the Tools list shows them in `rows` order, default colours first (#27761), while the engine declares the
/// switch first. A row that is missing, or that already comes first, changes nothing.
fn default_colors_first(rows: &mut [CommandDef], index: &mut HashMap<String, usize>) {
    let (Some(&swap), Some(&default)) = (index.get("tools.swapColors"), index.get("tools.defaultColors")) else { return };
    if swap < default {
        rows.swap(swap, default);
        index.insert("tools.swapColors".into(), default);
        index.insert("tools.defaultColors".into(), swap);
    }
}

/// Every row of the app's command catalog, one per command id, first source first: the tools and
/// the held keys, the engine's and shell's commands with their menu paths, the live menu items
/// with no command of their own, the recorded actions, and the alternate keys. Ids the runtime defines
/// ([`RUNTIME_COMMANDS`]) are not rows. The Keyboard Shortcuts dialog lists exactly these rows.
pub(crate) fn command_rows(app: &PhotocraftApp) -> Vec<CommandDef> {
    let mut rows: Vec<CommandDef> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let app_row = |id: &str, label: &str| CommandDef::new(CommandRef::new(id), label, Scope::app());

    // The tool letters, and the Shift+letter step of each group.
    for def in crate::tool_shortcuts::defs(app) {
        push_row(&mut rows, &mut index, def);
    }
    for (letter, first) in crate::tool_shortcuts::group_letters() {
        // A letter the user gave tools of another group names the tools it cycles now (#14208).
        let label = match crate::tool_shortcuts::first_with_letter(app, letter).unwrap_or(first) {
            now if now.key() != letter => format!("Next {} ({letter})", now.label()),
            now => format!("Next {}", now.label()),
        };
        let mut def = app_row(&next_in_group_id(letter), &label).with_path(vec!["Tools".into(), label.clone()]);
        def.defaults.extend(binding(&format!("Shift+{}", letter.to_ascii_uppercase())));
        push_row(&mut rows, &mut index, def);
    }
    // A letter the user gave several tools steps them with Shift+letter too (#14208). The key is set once every row
    // is in, as only a Shift+letter no other command holds is the row's default.
    let shared_letters = crate::tool_shortcuts::shared_letters(app);
    for &(letter, first) in &shared_letters {
        let label = format!("Next {} ({letter})", first.label());
        push_row(&mut rows, &mut index, app_row(&next_in_group_id(letter), &label).with_path(vec!["Tools".into(), label.clone()]));
    }
    // The held erase key is momentary; the hand and zoom keys are the runtime's.
    for &(id, label, key) in photocraft_engine::prefs::TEMPORARY_TOOLS {
        if is_bridged(id) {
            continue;
        }
        let mut def = app_row(id, label).with_kind(CommandKind::Momentary).with_path(vec!["Tools".into(), "Temporary".into(), label.into()]);
        def.defaults.extend(binding(key));
        push_row(&mut rows, &mut index, def);
    }
    // The held Toggle Preview Mode key (#18431).
    push_row(&mut rows, &mut index, crate::tool_shortcuts::preview_mode_def());
    // Alt+1 … Alt+0 set the brush smoothing (press only). The opacity and blend digits are command sets of the
    // framework (`OpacityDigit`, `BlendStep`, `BlendShortcut`), so they are no rows here.
    for digit in 1..=10u32 {
        let key = digit % 10;
        let label = format!("Brush Smoothing {}%", digit * 10);
        let mut def = app_row(&format!("tools.smoothing.{key}"), &label).with_path(vec!["Tools".into(), "Smoothing".into(), label.clone()]);
        def.defaults.extend(binding(&format!("Alt+{key}")));
        push_row(&mut rows, &mut index, def);
    }

    // The engine's and the shell's commands, with the menu paths the shell knows.
    // PLAN: `keymap_defs::command_defs` is top-w20's tp.PT25 row, assumed as `command_defs() -> Vec<CommandDef>`.
    for mut def in photocraft_engine::keymap_defs::command_defs() {
        if def.paths.is_empty() {
            def.paths.extend(menu_path(&def.command.id));
        }
        // The Move tool's boundary keys are in no menu; they are filed under Tools, as in Photoshop's list.
        if def.paths.is_empty() && crate::move_hover::boundary_command(&def.command.id).is_some() {
            def.paths.push(vec!["Tools".into(), def.label.clone()]);
        }
        // The one key for both type conversions is in no menu; it is filed under Type, beside them (#11645).
        if def.paths.is_empty() && def.command.id == "type.togglePointParagraph" {
            def.paths.push(vec!["Type".into(), def.label.clone()]);
        }
        file_color_key(&mut def);
        push_row(&mut rows, &mut index, def);
    }
    default_colors_first(&mut rows, &mut index);

    // Live menu items whose command has no row yet carry the catalogue's key.
    for &(_, label, shortcut, id) in crate::menu_catalog::CATALOG {
        // A Window panel item runs its shell command (`menus::panel_alias`), which has the row.
        let owner = crate::menus::panel_alias(id).filter(|alias| index.contains_key(*alias)).unwrap_or(id);
        if label == "---" || !crate::menus::is_live(id) {
            continue;
        }
        if let Some(&at) = index.get(owner) {
            // An engine row that names no key takes the catalogue's.
            if let Some(key) = shortcut.and_then(binding)
                && rows[at].defaults.is_empty()
            {
                rows[at].defaults.push(key);
            }
            continue;
        }
        let mut def = app_row(id, label.trim_end_matches('…'));
        def.paths.extend(menu_path(id));
        def.defaults.extend(shortcut.and_then(binding));
        push_row(&mut rows, &mut index, def);
    }
    // Keep these commands in the Keyboard Shortcuts dialog and in imports of existing sets.
    for &(id, label) in crate::view_cmds::OVERLAY_COMMANDS_WITHOUT_MENU_ROWS {
        let def = app_row(id, label).with_path(vec!["View".into(), "Show".into(), label.into()]);
        push_row(&mut rows, &mut index, def);
    }
    // Recorded actions run on their own key (the user's assignment is an override).
    let list = app.session.actions().list.actions();
    for (row, action) in list.iter().enumerate() {
        let Some(id) = crate::actions::shortcut_id(list, row) else { continue };
        push_row(&mut rows, &mut index, app_row(&id, &action.name).with_path(vec!["Actions".into(), action.name.clone()]));
    }

    // A command's alternate keys (#3665: F3 is Copy as well as ⌘C), after every main key.
    for &(id, key) in photocraft_engine::prefs::ALTERNATE_SHORTCUTS {
        let Some(alternate) = binding(key) else { continue };
        if let Some(&at) = index.get(id)
            && !rows[at].defaults.contains(&alternate)
        {
            rows[at].defaults.push(alternate);
        }
    }
    // Photoshop: ⌥ added to an adjustment's own key opens it at its last settings (⌥⌘L, ⌥⌘M, #8900); Layer › New › Layer's
    // key with ⌥ makes the layer at once (#4794).
    for def in &mut rows {
        if crate::adjust_dialog::has_dialog(&def.command.id) || def.command.id == crate::new_layer_ui::COMMAND {
            def.has_alt_variant = true;
        }
    }
    // Window › Arrange's layout entries show their layout (#16889) and Layer › Distribute's what they do (#30490); the
    // menu rows draw their command's icon.
    for &(id, icon) in crate::menu_catalog::ARRANGE_ICONS.iter().chain(crate::menu_catalog::DISTRIBUTE_ICONS) {
        if let Some(&at) = index.get(id) {
            rows[at].icon = Some(icon.into());
        }
    }
    // Smart Objects › Reveal in Finder names this platform's file manager, in the list as in the menu.
    if let Some(&at) = index.get("layer.smartObjects.revealInFinder") {
        rows[at].label = crate::menus::reveal_label().into();
    }
    // A shared letter's Shift+letter is its row's default only while no other command has that key in the shortcuts
    // in effect: Shift+F stays Cycle Screen Mode Backward when the user gives F to tools.
    if !shared_letters.is_empty() {
        let bridged = bridged_rows(app);
        for (letter, _) in shared_letters {
            let id = next_in_group_id(letter);
            let Some(key) = binding(&format!("Shift+{letter}")) else { continue };
            if !key_held_elsewhere(app, rows.iter().chain(&bridged), &id, &key)
                && let Some(&at) = index.get(&id)
            {
                rows[at].defaults.push(key);
            }
        }
    }
    add_panel_command_rows(app, &mut rows);
    rows
}

fn add_panel_command_rows(app: &PhotocraftApp, rows: &mut Vec<CommandDef>) {
    // Panel flyouts share commands with the menu bar. Keep a single definition per
    // canonical command key and give it the panel's path.
    let mut panel_keys = std::collections::HashSet::new();
    let mut index: HashMap<String, usize> = HashMap::with_capacity(rows.len());
    for (at, def) in rows.iter().enumerate() {
        index.entry(def.command.key()).or_insert(at);
    }
    for (panel, label, command) in crate::panels::panel_docking::shortcut_panel_rows(app) {
        let key = command.key();
        // Plain bridged commands are placed in the panel category in bridged_rows.
        if !panel_keys.insert(key.clone()) || (key == command.id && is_bridged(&command.id)) {
            continue;
        }
        let path = vec![panel, "Panel Menus".into(), label.clone()];
        // A row this loop adds is never looked up again: `panel_keys` lets each key through once.
        if let Some(def) = index.get(&key).and_then(|&at| rows.get_mut(at)) {
            if matches!(def.kind, CommandKind::Tool { .. }) || def.paths.iter().any(|path| path.first().is_some_and(|part| part == "Tools")) {
                continue;
            }
            def.import_paths.append(&mut def.paths);
            def.paths.push(path);
        } else {
            let mut def = CommandDef::new(command, label, Scope::app()).with_path(path);
            // A key the user gave another command stays that command's.
            if is_lock_layers_dialog(&def.command)
                && !lock_layers_key_taken(app)
                && let Some(key) = binding(LOCK_LAYERS_DIALOG_KEY)
            {
                def.defaults.push(key);
            }
            rows.push(def);
        }
    }
}

/// The key of the Lock Layers dialog (#28590). While type is edited the text editor has it, as Strikethrough.
const LOCK_LAYERS_DIALOG_KEY: &str = photocraft_engine::keymap_defs::LOCK_LAYERS_DIALOG.1;

/// Whether `command` is the Layers panel menu's Lock Layers…, which opens the dialog.
fn is_lock_layers_dialog(command: &CommandRef) -> bool {
    crate::layers_panel_ui::LayersMenuCommand::from_ref(command) == Some(crate::layers_panel_ui::LayersMenuCommand::LockLayersDialog)
}

fn last_key_press_id() -> egui::Id {
    egui::Id::unique("photocraft.last-key-press")
}

/// Notes the last key press of every window, as the key it typed and the key at its position on a US keyboard (egui's
/// `physical_key`, none when the platform reports none), for [`slash_from_another_key`]. The runtime's fired command
/// carries neither. It must be added ahead of the runtime's plugin (`app::framework::install`), whose input hook routes
/// the keys.
pub(crate) struct NoteKeyPress;

impl egui::Plugin for NoteKeyPress {
    fn debug_name(&self) -> &'static str {
        "photocraft.note_key_press"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let last = input.events.iter().rev().find_map(|event| match event {
            egui::Event::Key { key, physical_key, pressed: true, .. } => Some((*key, *physical_key)),
            _ => None,
        });
        if let Some(last) = last {
            ctx.data_mut(|d| d.insert_temp(last_key_press_id(), last));
        }
    }
}

/// Whether the last key press typed `/` with a key that is not where `/` is on a US keyboard: on a layout that types it
/// with Shift (German: Shift+7) the main-keyboard Ctrl+/ also holds Shift, so it is the chord Ctrl+Shift+/ of the Lock
/// Layers dialog, and Ctrl+/ must keep its own command (#28590). Without a physical key (none reported) it is the
/// chord pressed as it reads.
fn slash_from_another_key(ctx: &egui::Context) -> bool {
    let last = ctx.data(|d| d.get_temp::<(egui::Key, Option<egui::Key>)>(last_key_press_id()));
    last.is_some_and(|(typed, physical)| typed == egui::Key::Slash && physical.is_some_and(|at| !matches!(at, egui::Key::Slash | egui::Key::Questionmark)))
}

/// Whether the user gave the Lock Layers dialog's key to another command. The catalog rows depend on it: the dialog's
/// row has the key as its default only while this is false.
pub(crate) fn lock_layers_key_taken(app: &PhotocraftApp) -> bool {
    let own = CommandRef::from(crate::layers_panel_ui::LayersMenuCommand::LockLayersDialog);
    binding(LOCK_LAYERS_DIALOG_KEY).is_some_and(|key| key_held_elsewhere(app, std::iter::empty(), &own.id, &key))
}

/// Whether a command other than `own` has `key` in the shortcuts in effect: a key the user gave it (the active
/// shortcut set's bindings), else one of its defaults among `rows`.
fn key_held_elsewhere<'a>(app: &PhotocraftApp, rows: impl Iterator<Item = &'a CommandDef>, own: &str, key: &Binding) -> bool {
    let prefs = app.session.prefs();
    let is_key = |text: &str| binding(text).as_ref() == Some(key);
    let assigned = user_keys(prefs).any(|(id, text)| id != own && is_key(text));
    assigned
        || rows.filter(|row| row.command.id != own).any(|row| {
            let id = row.command.id.as_str();
            // A changed main key leaves only the default alternates; changed alternates leave only the default main key.
            let main = usize::from(prefs.shortcuts.contains_key(id));
            let alternates = !prefs.alternate_shortcuts.contains_key(id);
            row.defaults.iter().enumerate().any(|(at, default)| default == key && at >= main && (at == 0 || alternates))
        })
}

/// The command of the runtime's keymap that menu row `id` runs: the framework command a row of [`RUNTIME_COMMANDS`]
/// bridges, the shell command a Window panel item runs (`menus::panel_alias`), else the row's own.
pub(crate) fn keymap_command(id: &str) -> CommandRef {
    if let Some(bridged) = runtime_by_id().get(id) {
        return bridged.command();
    }
    CommandRef::new(crate::menus::panel_alias(id).unwrap_or(id))
}

/// The rows of the commands the runtime defines ([`RUNTIME_COMMANDS`]) under their PhotoCraft ids, as the engine's
/// catalog gives them with their default keys. The Keyboard Shortcuts dialog and a `.kys` import edit them with the
/// rows of [`command_rows`]; the runtime's own catalog holds them under the framework commands.
pub(crate) fn bridged_rows(app: &PhotocraftApp) -> Vec<CommandDef> {
    let mut rows: Vec<_> = photocraft_engine::keymap_defs::command_defs()
        .into_iter()
        .map(|mut def| {
            if def.paths.is_empty() {
                def.paths.extend(menu_path(&def.command.id));
            }
            def
        })
        .filter(|def| is_bridged(&def.command.id))
        .collect();
    for (panel, label, command) in crate::panels::panel_docking::shortcut_panel_rows(app) {
        if !is_bridged(&command.id) || command.key() != command.id {
            continue;
        }
        let path = vec![panel, "Panel Menus".into(), label.clone()];
        if let Some(def) = rows.iter_mut().find(|def| def.command.key() == command.key()) {
            def.import_paths.append(&mut def.paths);
            def.paths.push(path);
        } else {
            rows.push(CommandDef::new(command, label, Scope::app()).with_path(path));
        }
    }
    rows
}

/// The app's command catalog over `rows` ([`command_rows`]). The runtime rebuilds its keymap when `generation`
/// changes, so the holder (`framework_before_input_with_repeat`) takes a new one only when it rebuilds the rows: when the actions
/// list's revision moved.
///
/// The tool rows join the one group of [`crate::panels::tool_commands::ToolCommand`], so tools of different default
/// groups that share a letter cycle and each shows it in its tooltip (#21295). The commands of the tools' further letters
/// join the rows.
pub(crate) fn catalog(mut rows: Vec<CommandDef>, generation: u64) -> Option<AppCatalog> {
    share_tool_keys(&mut rows);
    // First among the app's rows: a key the user gave a tool wins over another command's default, as the tool's main
    // key does on the tool's own command.
    rows.splice(0..0, crate::tool_shortcuts::pick_letter_defs().chain(crate::tool_shortcuts::select_only_defs()));
    // `command_rows` gives each id once and every row the app scope, the two things `new` refuses; a refusal leaves the
    // runtime with no app catalog.
    AppCatalog::new(rows, generation).ok()
}

/// Puts the toolbar's tools among `rows` in one group: any of them may share a letter, whatever their default groups
/// (#21295). The tools inside the workspaces keep their own groups.
pub(crate) fn share_tool_keys(rows: &mut [CommandDef]) {
    for row in rows.iter_mut().filter(|row| row.scope.is_app()) {
        if let CommandKind::Tool { group } = &mut row.kind {
            *group = Some("tools".into());
        }
    }
}

/// The user's bindings for the runtime's keymap: Edit › Keyboard Shortcuts changes (`prefs.shortcuts`,
/// `prefs.alternate_shortcuts`), the panel alias rule (#1272), and each row of [`RUNTIME_COMMANDS`] with its
/// effective keys, so the framework command carries PhotoCraft's keys. The pane moves stay unbound
/// (`app::framework`: PhotoCraft binds F6 and Shift+F6). `rows` are the app's catalog rows ([`command_rows`]).
pub(crate) fn overrides(app: &PhotocraftApp, rows: &[CommandDef]) -> Overrides {
    let prefs = app.session.prefs();
    // PLAN: `keymap_defs::prefs_overrides` is top-w20's tp.PT25 row, assumed as `prefs_overrides(&Preferences) -> Overrides`.
    let mut overrides = photocraft_engine::keymap_defs::prefs_overrides(prefs);
    // The Keyboard Shortcuts dialog lists Photoshop's Window › <panel> item (`window.panel.*`) in place of the
    // shell command it runs (`window.toggle.*`, see `menus::panel_alias`), so an edit to that row reassigns or
    // removes the shell command's default too (#1272).
    for key in prefs.shortcuts.keys() {
        let Some(id) = crate::menus::panel_alias(key) else { continue };
        if prefs.shortcuts.contains_key(id) {
            continue;
        }
        let default = crate::shortcuts::default_shortcut(id);
        if crate::menu_catalog::CATALOG.iter().any(|c| c.3 == key.as_str() && c.2.is_some() && c.2 == default.as_deref()) {
            overrides.insert(id, Vec::new());
        }
    }
    // A tool's key is bound on the rail's tool command (`panels::tool_commands`), which answers to the saved
    // `tools.select.<tool>` id: the saved entry is that command's too. A further letter, and any further key of a
    // tool whose letter is shared, is bound apart, below, as the fired command does not say which of the tool's keys
    // was pressed (#21295).
    let mut own_keys: Vec<(Tool, Vec<String>)> = Vec::new();
    for tool in Tool::ALL {
        let saved = crate::tool_shortcuts::id(tool);
        if let Some(mut keys) = overrides.get(&saved).map(<[String]>::to_vec) {
            keys.retain(|key| !crate::tool_shortcuts::is_further_letter(app, tool, key));
            let (own, keys): (Vec<String>, Vec<String>) = keys.into_iter().partition(|key| crate::tool_shortcuts::is_own_further_key(app, tool, key));
            if !own.is_empty() {
                own_keys.push((tool, own));
            }
            overrides.insert(saved.as_str(), keys.clone());
            overrides.insert(CommandRef::from(crate::panels::tool_commands::command_of(tool)).key(), keys);
        }
    }
    // A run started with Use Legacy Undo Shortcuts binds the undo keys it chose then (#14319); a user's own key wins.
    if prefs.legacy_undo_keys {
        for &(id, _) in photocraft_engine::prefs::LEGACY_UNDO_SHORTCUTS {
            if is_bridged(id) || prefs.shortcuts.contains_key(id) {
                continue;
            }
            let main = crate::shortcuts::effective_shortcut(app, id, crate::shortcuts::default_shortcut(id).as_deref());
            let mut keys: Vec<String> = main.iter().cloned().collect();
            keys.extend(prefs.alternates(id, main.as_deref()));
            overrides.insert(id, keys);
        }
    }
    let taken: Vec<Chord> =
        prefs.shortcuts.iter().filter(|(id, _)| id.starts_with(crate::actions::SHORTCUT_PREFIX)).filter_map(|(_, key)| normalized_chord(key)).collect();
    for (tool, mut keys) in own_keys {
        keys.retain(|key| !held_by_action(&taken, key));
        overrides.insert(crate::tool_shortcuts::select_only_id(tool), keys);
    }
    for letter in crate::tool_shortcuts::further_letters(app) {
        let key = letter.to_string();
        if !held_by_action(&taken, &key) {
            overrides.insert(crate::tool_shortcuts::pick_letter_id(letter), vec![key]);
        }
    }
    for (id, bridged) in RUNTIME_COMMANDS {
        let main = crate::shortcuts::effective_shortcut(app, id, crate::shortcuts::default_shortcut(id).as_deref());
        let mut keys: Vec<String> = main.iter().cloned().collect();
        keys.extend(prefs.alternates(id, main.as_deref()));
        // A command whose own key the user cleared has no Ctrl+Alt variant either.
        let cleared = main.is_none();
        keys.retain(|key| !held_by_action(&taken, key));
        // Ctrl+Alt with Zoom In / Zoom Out inverts Resize Windows to Fit for that one zoom (#18196). Each variant goes
        // with the key it varies, and gives way to a command the user gave that chord (#21635): neither shows in
        // Keyboard Shortcuts, so the editor could not warn of the clash.
        let extras: &[(&str, &str)] = match *id {
            _ if cleared => &[],
            "view.zoomIn" => &[("Cmd+Alt+=", "Cmd+="), ("Cmd+Alt++", "Cmd++")],
            "view.zoomOut" => &[("Cmd+Alt+-", "Cmd+-")],
            _ => &[],
        };
        let others = if extras.is_empty() { Vec::new() } else { user_chords_except(prefs, id) };
        let bound_chords: Vec<Chord> = keys.iter().filter_map(|key| Chord::parse(key).ok()).collect();
        for (key, base) in extras {
            let has_base = held_by_action(&bound_chords, base);
            if has_base && !keys.iter().any(|bound| bound == key) && !held_by_action(&taken, key) && !held_by_action(&others, key) {
                keys.push((*key).into());
            }
        }
        overrides.insert(bridged.command().key(), keys);
    }
    // A key an action holds is the action's alone (it is checked before every command's key, as in Photoshop): the
    // command that has it by default keeps its other keys.
    if !taken.is_empty() {
        for row in rows {
            let id = row.command.id.as_str();
            if id.starts_with(crate::actions::SHORTCUT_PREFIX) || is_bridged(id) {
                continue;
            }
            let main = crate::shortcuts::effective_shortcut(app, id, crate::shortcuts::default_shortcut(id).as_deref());
            let mut keys: Vec<String> = main.iter().cloned().collect();
            keys.extend(prefs.alternates(id, main.as_deref()));
            if keys.iter().any(|key| held_by_action(&taken, key)) {
                keys.retain(|key| !held_by_action(&taken, key));
                overrides.insert(id, keys);
            }
        }
    }
    load_keys_give_way(app, rows, &mut overrides);
    file_new_alternate_gives_way(app, rows, &mut overrides);
    legacy_channel_keys(app, rows, &taken, &mut overrides);
    // Disable Shortcuts for Hidden Toolbar Extras: an extra tool has no key, so its flyout row shows none (#12594).
    for tool in crate::tool_shortcuts::keys_off(app) {
        overrides.insert(crate::tool_shortcuts::id(tool), Vec::new());
        overrides.insert(crate::tool_shortcuts::select_only_id(tool), Vec::new());
        overrides.insert(CommandRef::from(crate::panels::tool_commands::command_of(tool)).key(), Vec::new());
    }
    overrides
}

/// The chord of a saved key as the overrides bind it (`keymap_defs::prefs_overrides`, `Preferences::alternates`):
/// `None` for a spelling `normalize_shortcut` refuses, though the chord parser reads it (`Ctrl + Alt + N`).
fn normalized_chord(key: &str) -> Option<Chord> {
    photocraft_engine::prefs::normalize_shortcut(key).and_then(|key| Chord::parse(&key).ok())
}

/// The chord a key saved for `id` binds, `None` if it stays unbound. That is [`normalized_chord`], except for a main
/// key that goes to the runtime as saved: one `overrides` already holds, or one [`legacy_channel_keys`] puts in later.
fn bound_chord(app: &PhotocraftApp, overrides: &Overrides, id: &str, key: &str) -> Option<Chord> {
    let held = match runtime_by_id().get(id) {
        Some(bridged) => overrides.get(&bridged.command().key()),
        None => overrides.get(id),
    };
    let legacy = || {
        app.session.prefs().shortcuts.get(id).is_some_and(|main| main == key)
            && legacy_channel_keys_on(app)
            && photocraft_engine::prefs::replaced_by_legacy_channel_keys(id)
    };
    if held.is_some_and(|keys| keys.iter().any(|held| held == key)) || legacy() { Chord::parse(key).ok() } else { normalized_chord(key) }
}

/// The chords the keys the user saved for the app's commands (main and further keys) bind, with the id each is saved
/// under: the chords a default key must give way to. A command with parameters is saved under its whole key, and a
/// Window › <panel> item under its own id, which runs the shell command that has the row (`menus::panel_alias`).
fn user_given_chords<'a>(app: &'a PhotocraftApp, rows: &[CommandDef], overrides: &Overrides) -> Vec<(&'a String, Chord)> {
    let prefs = app.session.prefs();
    let further_keys = prefs.alternate_shortcuts.iter().flat_map(|(id, keys)| keys.iter().map(move |key| (id, key)));
    let in_app = |id: &str| {
        let owner = crate::menus::panel_alias(id).unwrap_or(id);
        is_bridged(id) || rows.iter().any(|row| (id.starts_with(row.command.id.as_str()) && row.command.key() == id) || row.command.id == owner)
    };
    let saved = prefs.shortcuts.iter().chain(further_keys).filter(|(id, _)| in_app(id));
    saved.filter_map(|(id, key)| Some((id, bound_chord(app, overrides, id, key)?))).collect()
}

/// The default ⌥⌘-digit keys of the channel load commands (#27554) give way to a chord the user assigned to another
/// command of the app, as the generated keys of [`legacy_channel_keys`] and the zoom variants do: without this both
/// commands hold the chord and the keymap runs the first in catalog order, so the user's own binding would stop firing.
/// A chord inside a workspace, such as Hide Sampling Area's, takes nothing away. A load command the user gave a main
/// key of its own keeps it, and its further keys stay as `overrides` has them.
fn load_keys_give_way(app: &PhotocraftApp, rows: &[CommandDef], overrides: &mut Overrides) {
    let prefs = app.session.prefs();
    let given = user_given_chords(app, rows, overrides);
    for row in rows {
        let id = row.command.id.as_str();
        if !id.starts_with("channel.load.slot") || prefs.shortcuts.contains_key(id) {
            continue;
        }
        let Some(main) = crate::shortcuts::effective_shortcut(app, id, crate::shortcuts::default_shortcut(id).as_deref()) else { continue };
        let Ok(chord) = Chord::parse(&main) else { continue };
        if !given.iter().any(|(other, key)| other.as_str() != id && *key == chord) {
            continue;
        }
        let mut keys = overrides.get(id).map_or_else(|| prefs.alternates(id, Some(&main)), <[String]>::to_vec);
        keys.retain(|key| *key != main);
        overrides.insert(id, keys);
    }
}

/// File New's default further key (⌥⌘N, #31075) gives way to a chord the user's saved keys bind to another command of
/// the app, as a main or a further key. The comparison uses the keymap's platform modifiers: File New comes before File Open in
/// the catalog and would take a chord both hold. New keeps its primary key and any further keys the user saved for it.
fn file_new_alternate_gives_way(app: &PhotocraftApp, rows: &[CommandDef], overrides: &mut Overrides) {
    const ID: &str = "file.new";
    let prefs = app.session.prefs();
    if prefs.alternate_shortcuts.contains_key(ID) || !rows.iter().any(|row| row.command.id == ID) {
        return;
    }
    let platform = craft::ui::runtime::windows::os_of(app.ctx());
    let effective_chord = |key: &str| Chord::parse(key).ok().map(|chord| chord.effective(platform));
    let given = user_given_chords(app, rows, overrides);
    let conflicts: Vec<_> = photocraft_engine::prefs::default_alternates(ID)
        .filter_map(effective_chord)
        .filter(|&chord| given.iter().any(|(other, held)| other.as_str() != ID && held.effective(platform) == chord))
        .collect();
    if conflicts.is_empty() {
        return;
    }
    let main = crate::shortcuts::effective_shortcut(app, ID, crate::shortcuts::default_shortcut(ID).as_deref());
    let mut keys = overrides.get(ID).map_or_else(|| main.iter().cloned().chain(prefs.alternates(ID, main.as_deref())).collect(), <[String]>::to_vec);
    let mut primary = main.as_deref().and_then(photocraft_engine::prefs::normalize_shortcut).and_then(|key| Chord::parse(&key).ok());
    keys.retain(|key| {
        // The overrides put the primary key first, with its spelling normalized.
        let primary = primary.take();
        Chord::parse(key).ok().is_none_or(|chord| Some(chord) == primary || !conflicts.contains(&chord.effective(platform)))
    });
    overrides.insert(ID, keys);
}

/// The layout Use Legacy Channel Shortcuts gives the active document's channel keys now: `None` while it is off, with
/// no document, or in a mode the reference application wasn't measured in (#14325, #18436). CMYK, Lab and Grayscale
/// were measured at 8 bits with no layer mask selected; at 16 or 32 bits or with a layer mask selected they keep the
/// default keys, as before #18436. RGB keeps the legacy keys in every case, as since #14325.
pub(crate) fn legacy_channel_layout(app: &PhotocraftApp) -> Option<photocraft_engine::prefs::LegacyChannelLayout> {
    if !app.session.prefs().use_legacy_channel_shortcuts {
        return None;
    }
    let st = app.session.active()?;
    let mask_selected = app.ui.mask_target && st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|layer| layer.mask.is_some());
    let measured = st.doc.mode == photocraft_doc::ColorMode::Rgb || (st.doc.depth == photocraft_color::SampleType::U8 && !mask_selected);
    photocraft_engine::prefs::legacy_channel_layout(st.doc.mode).filter(|_| measured)
}

/// Whether Use Legacy Channel Shortcuts applies now ([`legacy_channel_layout`]).
pub(crate) fn legacy_channel_keys_on(app: &PhotocraftApp) -> bool {
    legacy_channel_layout(app).is_some()
}

/// Use Legacy Channel Shortcuts (#14325, #18436): ⌘` and ⌘1…⌘9 target the channels of an RGB, CMYK, Lab or Grayscale
/// document and ⌥ with them loads them ([`photocraft_engine::prefs::legacy_channel_shortcuts`]). They take the default
/// ⌘-digit and ⌥⌘-digit keys of 100%, the composite, Load Luminosity and the channel slots, never a key the user gave a
/// command or an action holds; ⌥⌘0 still zooms to 100%. Only the keymap changes: the menus ([`crate::menus::items`])
/// and Edit › Keyboard Shortcuts show the commands' own keys, as the reference application does.
fn legacy_channel_keys(app: &PhotocraftApp, rows: &[CommandDef], taken: &[Chord], overrides: &mut Overrides) {
    use photocraft_engine::prefs::{legacy_channel_shortcuts, replaced_by_legacy_channel_keys};
    let Some(layout) = legacy_channel_layout(app) else { return };
    let table = legacy_channel_shortcuts(layout);
    let prefs = app.session.prefs();
    let chord = |key: &str| Chord::parse(key).ok();
    // The keys the table owns: every ⌘-digit and ⌥⌘-digit key, and ⌘` / ⌥⌘`.
    let digits: Vec<Chord> = ["`", "1", "2", "3", "4", "5", "6", "7", "8", "9"]
        .iter()
        .flat_map(|key| [format!("Cmd+{key}"), format!("Cmd+Alt+{key}")])
        .filter_map(|key| chord(&key))
        .collect();
    // A key the user gave the command (main or further) is theirs, not a default the table replaces.
    let explicit = |id: &str, key: &str| {
        let key = chord(key);
        prefs.shortcuts.get(id).is_some_and(|k| chord(k) == key) || prefs.alternate_shortcuts.get(id).is_some_and(|keys| keys.iter().any(|k| chord(k) == key))
    };
    // The keys the system takes, as ⌘` on a Mac (it switches windows). The keymap can't bind one, and a command given
    // no other key would keep its default: the composite its ⌘2, which is Green's here.
    let reserved = craft::keymap::reserved::system(craft::ui::runtime::windows::os_of(app.ctx()));
    // Every key the user assigned: the table never takes one of them from its command.
    let user: Vec<Chord> = user_keys(prefs).filter_map(|(_, key)| chord(key)).collect();
    let ids = RUNTIME_COMMANDS.iter().map(|(id, _)| *id).chain(rows.iter().map(|row| row.command.id.as_str()));
    for id in ids.filter(|id| replaced_by_legacy_channel_keys(id)) {
        let main = crate::shortcuts::effective_shortcut(app, id, crate::shortcuts::default_shortcut(id).as_deref());
        let mut keys: Vec<String> = main.iter().cloned().collect();
        keys.extend(prefs.alternates(id, main.as_deref()));
        keys.retain(|key| !held_by_action(taken, key) && (explicit(id, key) || !chord(key).is_some_and(|c| digits.contains(&c))));
        // A command the user left without a key stays without one.
        let cleared = prefs.shortcuts.get(id).is_some_and(String::is_empty);
        for (key, _) in table.iter().filter(|(_, command)| *command == id) {
            if !cleared && !held_by_action(taken, key) && !chord(key).is_some_and(|c| user.contains(&c)) && !keys.contains(key) {
                keys.push(key.clone());
            }
        }
        keys.retain(|key| !held_by_action(&reserved, key));
        match runtime_by_id().get(id) {
            Some(bridged) => overrides.insert(bridged.command().key(), keys),
            None => overrides.insert(id, keys),
        };
    }
}

/// The commands a legacy ⌥⌘ channel key runs: they warn when the channel they loaded leaves no pixel more than half
/// selected (#18436).
pub(crate) fn loads_channel_by_key(id: &str) -> bool {
    id == "select.loadLuminosity" || id.starts_with("channel.load.slot")
}

/// After a channel load by key ([`loads_channel_by_key`]) whose `result` reports no pixel more than half selected:
/// the reference application's warning, after the step was recorded (#18436).
pub(crate) fn warn_weak_channel_load(app: &mut PhotocraftApp, id: &str, result: &serde_json::Value) {
    if loads_channel_by_key(id) {
        warn_weak_load(app, result);
    }
}

/// The warning itself, when the `result` of a channel load reports no pixel more than half selected, or none at all.
pub(crate) fn warn_weak_load(app: &mut PhotocraftApp, result: &serde_json::Value) {
    let is = |field: &str, value: bool| result.get(field).and_then(serde_json::Value::as_bool) == Some(value);
    if is("noPixelsAbove50Percent", true) || is("selected", false) {
        crate::dialogs::alerts::alert(app, tl!("No pixels are more than 50% selected. The selection edges will not be visible."));
    }
}

/// With `legacy` (a run started with Use Legacy Undo Shortcuts, #14319), the undo rows take that run's keys as their
/// defaults: the legacy main key, then the command's default further keys.
pub(crate) fn legacy_undo_defaults(rows: &mut [CommandDef], legacy: bool) {
    if !legacy {
        return;
    }
    for row in rows {
        let Some(&(id, key)) = photocraft_engine::prefs::LEGACY_UNDO_SHORTCUTS.iter().find(|(id, _)| *id == row.command.id.as_str()) else { continue };
        let parse = |text: &str| photocraft_engine::prefs::normalize_shortcut(text).and_then(|text| binding(&text));
        let main = key.and_then(parse);
        let further = photocraft_engine::prefs::default_alternates(id).filter(|alt| Some(*alt) != key).filter_map(parse);
        row.defaults = main.into_iter().chain(further).collect();
    }
}

/// Whether `key` is one of the chords the actions hold.
/// The saved keys (main and alternate) as (command id, key), without those of [`REMOVED_COMMANDS`].
fn user_keys(prefs: &photocraft_engine::prefs::Preferences) -> impl Iterator<Item = (&str, &str)> {
    let main = prefs.shortcuts.iter().map(|(id, key)| (id.as_str(), key.as_str()));
    let alternates = prefs.alternate_shortcuts.iter().flat_map(|(id, keys)| keys.iter().map(move |key| (id.as_str(), key.as_str())));
    main.chain(alternates).filter(|(id, _)| !REMOVED_COMMANDS.contains(id))
}

/// The chords the user bound in Keyboard Shortcuts (main and alternate keys) to any command but `id`.
fn user_chords_except(prefs: &photocraft_engine::prefs::Preferences, id: &str) -> Vec<Chord> {
    user_keys(prefs).filter(|(other, _)| *other != id).filter_map(|(_, key)| Chord::parse(key).ok()).collect()
}

fn held_by_action(taken: &[Chord], key: &str) -> bool {
    Chord::parse(key).is_ok_and(|chord| taken.contains(&chord))
}

/// Delete's key (Delete / Backspace) with nothing selected deletes the selected layers, of any
/// kind, as in Photoshop (#1077): Edit › Clear only clears pixel layers, so on an adjustment, fill,
/// type or shape layer the key did nothing. A selection or a single channel keeps Clear, also in Quick Mask;
/// with nothing selected there, its row active and a layer active, the layer is deleted too (#28363).
/// With the active layer's mask targeted the key edits the mask, never the layer's pixels: a
/// selection is filled with the background colour in the mask (Photoshop's Delete on a mask), and
/// with no selection the mask itself is deleted, as Layer › Layer Mask › Delete, unless several
/// layers are selected: then they are deleted.
pub(crate) fn delete_key_command(app: &PhotocraftApp, id: String) -> String {
    if id != "edit.clear" {
        return id;
    }
    let Some(st) = app.session.active() else { return id };
    // A targeted filter mask (FILE-215-3) takes a selection's Delete as a layer mask does: the
    // selection fills with the background colour there. With no selection Photoshop deletes the
    // layer, as below.
    if app.filter_mask_targeted() && st.doc.selection.is_some() {
        return "edit.fillBackground".into();
    }
    let composite = st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::Composite && !st.channel_view.quick_mask_takes_composite(&st.doc);
    let has_mask = st.active_layer.and_then(|l| st.doc.layer(l)).is_some_and(|l| l.mask.is_some());
    let colors_off = st.channel_view.visible_colors(photocraft_engine::channel_cmds::color_count(&st.doc)) == 0;
    let alpha_on = (0..st.doc.channels.len()).any(|i| st.channel_view.alpha_shown(i));
    let solo_mask = colors_off && has_mask && !alpha_on && st.doc.quick_mask.is_none();
    let layer_mask = st.channel_view.target == photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
    let mask = (app.ui.mask_target || solo_mask || layer_mask) && has_mask;
    // Several selected layers outrank the active one's targeted mask (#4025): a new adjustment
    // layer targets its mask, so the first press used to delete only that mask.
    let several = st.selected_layers().len() > 1;
    if mask && (composite || layer_mask) && !(several && composite && st.doc.selection.is_none()) {
        let cmd = if st.doc.selection.is_some() { "edit.fillBackground" } else { "layer.layerMask.delete" };
        return cmd.into();
    }
    // Selection on the Background opens Fill (Content-Aware) instead of clearing at once (#18438).
    // Edit › Clear keeps `edit.clear` because it never goes through this remapping. Indexed Color and Bitmap documents,
    // where `edit.fill` refuses Content-Aware, keep clearing to the background colour.
    // The path tools own Delete: it deletes the selected path or anchors, so it never opens Fill under them.
    if st.doc.selection.is_some()
        && composite
        && !path_tool_owns_delete(app.ui.tool)
        && !photocraft_engine::fill_cmds::greyed_contents(st.doc.mode).contains(&"contentAware")
        && st.active_layer.and_then(|lid| st.doc.layer(lid)).is_some_and(|l| crate::doc_props_ui::is_background(&st.doc, l))
    {
        return crate::fill_ui::COMMAND.into();
    }
    // A smart filter's selected row leaves the key with Clear in Quick Mask, so neither the filter nor its layer goes.
    // So does Multichannel, whose picture is its inks, and a document with no active layer (Select › Deselect Layers),
    // where `layer.delete` is not available and Clear still wipes the mask.
    let active_layer = st.active_layer.is_some_and(|layer| st.doc.layer(layer).is_some());
    let quick_mask = st.channel_view.quick_mask_targeted(&st.doc)
        && active_layer
        && st.doc.mode != photocraft_doc::ColorMode::Multichannel
        && crate::panels::listed_filter(app).is_none();
    if st.doc.selection.is_some() || !(composite || quick_mask) {
        return id;
    }
    "layer.delete".into()
}

/// Whether the Delete key deletes one selected group at once, as one layer (#30498): with the focus on the canvas, or
/// nowhere. The reference application was not measured with the focus in a panel, nor on an artboard: there the
/// group question still comes first.
fn deletes_group_at_once(app: &PhotocraftApp, ctx: &egui::Context) -> bool {
    use craft::ui::runtime::focus;
    if focus::has_any(ctx) && !focus::document_focused(ctx) {
        return false;
    }
    app.session
        .active()
        .is_some_and(|st| st.selected_layers().len() <= 1 && st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(crate::layer_menu_ui::plain_group))
}

/// The document's only layer is the Background, which can't be deleted.
fn only_background(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| matches!(st.doc.layers.as_slice(), [layer] if st.doc.is_background(layer.id)))
}

/// Whether `tool` is a path tool, whose Delete and Backspace act on the path or its anchors rather than the pixels.
fn path_tool_owns_delete(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen | Tool::AddAnchorPoint | Tool::DeleteAnchorPoint | Tool::PathSelection | Tool::DirectSelection
    )
}

/// Create Clipping Mask's key (⌥⌘G) releases when there is nothing left to clip, as in Photoshop,
/// whose Layer menu has one item that reads Create or Release Clipping Mask with the same
/// shortcut: pressing it again takes the clip off. That is when the layers Create Clipping Mask
/// would clip are all clipped already: the selected layer, or with several selected, every one
/// above the lowest.
pub(crate) fn clip_key_releases(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let selected = st.selected_layers();
    let clips = match selected {
        [] => return false,
        [one] => std::slice::from_ref(one),
        [_lowest, above @ ..] => above,
    };
    clips.iter().all(|id| st.doc.layer(*id).is_some_and(|l| l.clipped))
}

/// `id`, or Release Clipping Mask when Create Clipping Mask's key finds nothing left to clip.
pub(crate) fn clip_key_command(app: &PhotocraftApp, id: String) -> String {
    if id == "layer.createClippingMask" && clip_key_releases(app) { "layer.releaseClippingMask".into() } else { id }
}

/// Why File › Revert is greyed for a document without a change to take back (#29981).
const REVERT_NOTHING: &str = "the document has no changes since it was opened or saved";

/// Why `id` can't run now (the engine's reason when it has one).
pub fn disabled_reason(app: &PhotocraftApp, id: &str) -> String {
    if crate::transform_tool::greys_layer_menu(app, id) {
        return crate::transform_tool::COMMIT_FIRST.into();
    }
    if crate::retouch_ui::wait::blocks(app, id) {
        return crate::retouch_ui::wait::ANSWER_FIRST.into();
    }
    if id == crate::cas_transform::COMMAND
        && let Some(reason) = crate::cas_transform::disabled_reason(app)
    {
        return reason;
    }
    if crate::crop_ui::blocks(app, id) {
        return crate::crop_ui::COMMIT_FIRST.into();
    }
    if crate::enable_rules::pin_warp_blocks_edit(app, id) {
        return crate::enable_rules::PIN_WARP_FIRST.into();
    }
    // The engine knows an installed plug-in's entry as `plugin.run`.
    // Select and Mask… is the engine's `select.refineEdge`, so its refusal (the unsupported colour mode included) is that command's.
    let command = if id == "select.selectAndMask" { "select.refineEdge" } else { crate::plugin_ui::engine_id(id) };
    photocraft_engine::commands::find(command)
        .and_then(|_| app.session.disabled_reason_with(command, &app.with_mask_target(command, serde_json::Value::Null)))
        .unwrap_or_else(|| match id {
            _ if locked_filter(app, id) => LAYER_LOCKED.into(),
            _ if crate::enable_rules::deletes_every_layer(app, id) => "a document must keep at least one layer".into(),
            "tools.decreaseBrushHardness" | "tools.increaseBrushHardness" => "the current tool has no brush tip".into(),
            "file.revert" if crate::menus::revert_changes_nothing(app) => REVERT_NOTHING.into(),
            _ if app.session.active().is_none() => "no document open".into(),
            _ if crate::view_cmds::nothing_to_correct(app, id) => "the pixels are square, so there is nothing to correct".into(),
            "file.closeOthers" if app.session.documents().len() == 1 => "only one document is open".into(),
            "file.save" if crate::menus::nothing_to_save(app, || crate::menus::own_file_moved_on(app)) => NOTHING_TO_SAVE.into(),
            _ if crate::enable_rules::layer_mask_menu_blocks(app, id) => "the Layer Mask menu needs one selected layer without Lock All".into(),
            // Only the menu's rows are greyed then, so this is the reason when nothing else stops the command (#30411).
            _ if crate::menus::image_menu_greyed_by_type_edit(app, id) && crate::menus::can_run(app, id) => {
                "the Image menu is unavailable while type is being edited, except Canvas Size".into()
            }
            _ => "not available in the current state".into(),
        })
}

/// The reason a filter greyed on a locked layer gives; the status bar shows it translated
/// ([`crate::app::translated_refusal`]) and automation gets it in English.
pub(crate) const LAYER_LOCKED: &str = "the layer is locked";

/// A filter greyed because the active layer's pixels are locked (`enable_rules::locked_layer_blocks`).
fn locked_filter(app: &PhotocraftApp, id: &str) -> bool {
    let Some(st) = app.session.active() else { return false };
    let target = crate::canvas::paint_target(app);
    st.active_layer.and_then(|a| st.doc.layer(a)).is_some_and(|l| crate::enable_rules::locked_layer_blocks(id, l, &target))
}

fn label(id: &str) -> String {
    crate::menu_catalog::CATALOG
        .iter()
        .find(|c| c.3 == id)
        .map(|c| c.1)
        .or_else(|| crate::menus::UI_COMMANDS.iter().find(|c| c.0 == id).map(|c| c.1))
        .or_else(|| crate::view_cmds::OVERLAY_COMMANDS_WITHOUT_MENU_ROWS.iter().find(|c| c.0 == id).map(|c| c.1))
        .or_else(|| photocraft_engine::commands::find(id).map(|c| c.label))
        .or_else(|| crate::tool_shortcuts::tool(id).map(|tool| tool.label()))
        .unwrap_or(id)
        .trim_end_matches('…')
        .to_string()
}

/// With document windows in play, unfocused View shortcuts in the main window use the active
/// document's canvas. The runtime still prefers the actual focused component.
pub(crate) fn update_view_shortcut_target(app: &PhotocraftApp, ctx: &egui::Context) {
    use crate::canvas::document_display::CanvasHost;

    let target = app
        .session
        .active_index()
        .filter(|_| !app.ui.document_windows.floating.is_empty())
        .map(|index| CanvasHost::primary(app, index))
        .map_or(egui::Id::NULL, CanvasHost::canvas_id);
    craft::ui::runtime::commands::note_page_root(ctx, egui::ViewportId::ROOT, target);
}

/// The runtime's command for the row `id` of [`RUNTIME_COMMANDS`], fired as its chord fires it: `None` for any
/// other id, else whether the runtime took it (a canvas will run a view command).
pub(crate) fn fire_bridged(ctx: &egui::Context, id: &str) -> Option<bool> {
    let (_, bridged) = RUNTIME_COMMANDS.iter().find(|(row, _)| *row == id)?;
    Some(craft::ui::runtime::commands::fire(ctx, bridged.command(), FireSource::Menu))
}

/// The instances of the "window" command scope PhotoCraft's parts were last shown in. The main shell is one, and so is
/// every floating window that can be moved or resized; only the main shell carries out screen mode commands.
#[derive(Default)]
pub(crate) struct WindowInstances {
    main: Option<egui::Id>,
    /// The window each panel and bar was last shown in: the main one while it is docked.
    parts: std::collections::BTreeMap<String, egui::Id>,
    /// The document windows shown this pass. They are noted anew in each pass, so a closed one leaves nothing behind.
    documents: Vec<egui::Id>,
}

impl WindowInstances {
    fn around(ui: &egui::Ui) -> Option<egui::Id> {
        craft::ui::runtime::env::Env::of(ui).view().command_chain().innermost(ScreenModeCommands::SCOPE.name())
    }

    /// Notes the main shell's instance, from inside its body.
    pub(crate) fn note_main(&mut self, ui: &egui::Ui) {
        self.main = Self::around(ui);
    }

    /// Notes a floating document window, from inside it.
    pub(crate) fn note_document(&mut self, ui: &egui::Ui) {
        self.documents.extend(Self::around(ui));
    }

    /// Notes the window `part` shows in, from inside the part.
    pub(crate) fn note(&mut self, part: &str, ui: &egui::Ui) {
        let Some(id) = Self::around(ui) else { return };
        match self.parts.get_mut(part) {
            Some(held) => *held = id,
            None => {
                self.parts.insert(part.to_owned(), id);
            }
        }
    }
}

/// Runs the screen mode commands the runtime routed to a floating window, on the application's screen mode. The runtime
/// sends a window command to the window around the focus, so after a click in a floating panel F, the menu rows and
/// automation reach that panel's window, which has no screen mode of its own (#27051).
pub(crate) fn run_floating_screen_modes(app: &mut PhotocraftApp, ctx: &egui::Context) {
    use craft::ui::runtime::commands::{CommandChain, take_around};

    let WindowInstances { main, parts, documents } = &mut app.framework.windows;
    let floating: Vec<egui::Id> = parts.values().copied().chain(documents.drain(..)).filter(|id| Some(*id) != *main).collect();
    for window in floating {
        // A window that closed is no instance any more, and holds no command.
        while let Some((command, fired)) = take_around::<ScreenModeCommands>(ctx, window, &CommandChain::default()) {
            if fired.source == FireSource::Menu && crate::dialogs::full_screen_notice::native_selection(app, &fired.command) {
                continue;
            }
            app.ui.view.screen_mode = command.apply(app.ui.view.screen_mode, ScreenModeSet::Panels);
            ctx.request_repaint();
        }
    }
}

/// Records each view row of [`RUNTIME_COMMANDS`] a canvas ran from the runtime since the last frame, by its chord or its
/// menu-bar row, as PhotoCraft's view command: an action being recorded gets `view.fitOnScreen` for ⌘0 and for the menu
/// item alike. The ones app code asked for (`run_view`) never reach the runtime and are journaled when asked.
/// The screen-mode rows the shell ran go to the shortcut log only.
pub(crate) fn record_view_commands(app: &mut PhotocraftApp) {
    for fired in std::mem::take(&mut app.framework.delivered) {
        match bridge_of(&fired.command) {
            Some((id, Bridged::View(_))) => {
                crate::panels::actions::journal_view(app, id, json!({}));
                record(app.ctx(), id, Outcome::Ran);
            }
            Some((id, Bridged::ScreenMode(_))) if fired.phase == FirePhase::Press => record(app.ctx(), id, Outcome::Ran),
            _ => {}
        }
    }
}

/// Records each chrome toggle a key ran since the last frame as its row of [`RUNTIME_COMMANDS`]: the runtime runs a key's
/// toggle in its key stage and fires no command for it, and the window's shell hides its panels.
pub(crate) fn record_chrome_toggles(ctx: &egui::Context, toggles: &[(egui::ViewportId, ChromeToggle)]) {
    for (_, toggle) in toggles {
        let row = RUNTIME_COMMANDS.iter().find(|(_, bridged)| matches!(bridged, Bridged::Chrome(command) if command.toggle() == *toggle));
        if let Some((id, _)) = row {
            record(ctx, id, Outcome::Ran);
        }
    }
}

/// During Perspective Warp, consume L and W without selecting a tool behind the session.
fn perspective_mode_key(app: &mut PhotocraftApp, ctx: &egui::Context, f: &Fired) -> bool {
    if app.distort.perspective.is_none() || f.source != FireSource::Key {
        return false;
    }
    let id = bridge_of(&f.command).map_or(f.command.id.as_str(), |(id, _)| id);
    let tool =
        crate::tool_shortcuts::tool(id).or_else(|| crate::panels::tool_commands::ToolCommand::from_ref(&f.command).map(crate::panels::tool_commands::tool_of));
    let Some(letter @ ('L' | 'W')) = tool.and_then(|tool| crate::tool_shortcuts::fired_letter(app, tool)) else { return false };
    // A user binding can share a default tool command. Let the entire group handle that letter.
    if crate::tool_shortcuts::tools_for_letter(app, letter).into_iter().any(|t| t.key() != letter || !crate::tool_shortcuts::uses_default(app, t)) {
        return false;
    }
    match f.phase {
        FirePhase::Press if !menu_open(ctx) => crate::perspective_ui::mode_key(app, letter),
        FirePhase::Release => crate::spring_tools::command_released(app, id, letter, f.time),
        _ => {}
    }
    true
}

/// Runs the commands the runtime's keys and surfaces fired, in the order they fired. The caller passes the
/// commands of its own pass only (`shortcuts::handle` takes them from the framework state), so a second pass in
/// one frame applies no command twice.
///
/// Erase, opacity, blend and tool letters keep their own phase rules. Brush-tip steps also run on
/// key repeat while a brush tool is active. Other commands run on the press.
/// A framework command goes to [`crate::app::framework::run_command`], a PhotoCraft id to [`dispatch_as`].
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, fired: &[Fired]) {
    // A fired command is a command run, as `menus::invoke` counts one: many of these (the opacity and blend keys, the
    // Artboard, Slice and panel commands) change what a settled region shows without going through `invoke`. A key's
    // repeats change only what has a revision or a tool option (brush size, a nudge, a mode step), so a held key
    // doesn't run every region at the repeat rate. A release neither: what it changes (the tool springing back, the
    // held erase key, a tool option) is in the versions of the regions that show it.
    // A view command (the canvas runs it) changes only what the view's regions hold in their versions.
    let counts = |f: &&Fired| bridge_of(&f.command).is_none_or(|(id, _)| !crate::panels::region_versions::changes_only_the_view(app, id));
    if fired.iter().filter(|f| f.target.is_none() && f.phase == FirePhase::Press && !held_by_canvas(app, f)).any(|f| counts(&f)) {
        app.commands_run += 1;
        ctx.request_repaint();
    }
    for f in fired {
        if f.target.is_some() || held_by_canvas(app, f) {
            continue;
        }
        if perspective_mode_key(app, ctx, f) {
            continue;
        }
        if preset_browser_menu_command_is_handled(f) {
            continue;
        }
        // The chrome toggles come back as the framework's command; the canvas runs its view commands itself.
        // The Swatches and Workspace commands run through their sets' handlers (`run_pressed`).
        if let Some((id, bridged)) = bridge_of(&f.command).filter(|(_, bridged)| !matches!(bridged, Bridged::Swatches(_) | Bridged::Workspace(_))) {
            // An edit command the focused Find and Replace Text field did not take stays with it (#18268).
            let field_owns = matches!(bridged, Bridged::Edit(_)) && crate::dialogs::find_replace_ui::field_focused(app);
            if matches!(bridged, Bridged::Chrome(_) | Bridged::Edit(_) | Bridged::Stack(_)) && f.phase == FirePhase::Press && !field_owns {
                let home_paste = id == "edit.paste"
                    && f.source == FireSource::Key
                    && app.session.active().is_none()
                    && app.services.clipboard_get_image.is_some()
                    && !app.automation_input
                    && !ctx.data(|d| d.get_temp::<bool>(dry_run_id()).unwrap_or(false))
                    && !text_input_owns_focus(ctx);
                if home_paste {
                    paste_home_clipboard_image(app, ctx);
                } else {
                    dispatch(app, ctx, id);
                }
            }
            continue;
        }
        let id = f.command.id.as_str();
        if id == crate::tool_shortcuts::PREVIEW_MODE {
            crate::tool_shortcuts::preview_mode_key(app, f.phase);
            continue;
        }
        if id == crate::hold_keys::ERASE {
            // PLAN: `hold_keys::erase_key(app, phase)` is top-w26's tp.PT21, assumed.
            crate::hold_keys::erase_key(app, f.phase);
            // Like the tool keys below, a plain press acts on nothing behind an open menu (#20022).
            if f.phase == FirePhase::Press && !menu_open(ctx) && crate::hold_keys::erase_key_toggles_colors(app) {
                dispatch(app, ctx, crate::hold_keys::TOGGLE_COLORS);
            }
            continue;
        }
        // PLAN: `opacity_keys::fired` and `blend_keys::fired` are top-w25's tp.PT14 rows, assumed.
        if crate::opacity_keys::fired(app, f) || crate::blend_keys::fired(app, f) {
            continue;
        }
        // A tool command a key fired: its letter picks within the group; a click or a menu row selects the tool itself.
        let keyed_tool = || (f.source == FireSource::Key).then(|| crate::panels::tool_commands::ToolCommand::from_ref(&f.command)).flatten();
        // The tool does not change while a menu is open: a letter none of its rows takes (a greyed one) picks no tool
        // behind it (#20022).
        let further_letter = crate::tool_shortcuts::pick_letter(id);
        let only = crate::tool_shortcuts::select_only(id);
        let tool_key = f.source == FireSource::Key
            && (crate::tool_shortcuts::tool(id).is_some()
                || keyed_tool().is_some()
                || next_in_group_letter(id).is_some()
                || further_letter.is_some()
                || only.is_some());
        if tool_key && f.phase == FirePhase::Press && menu_open(ctx) {
            continue;
        }
        if let Some(tool) = crate::tool_shortcuts::tool(id).or_else(|| keyed_tool().map(crate::panels::tool_commands::tool_of)) {
            match f.phase {
                // A key the user gave this tool alone selects exactly it (#4086); a letter tools share picks
                // within them (#14208, #21295). A pick from Edit › Search or a menu names one tool, so it
                // selects exactly that tool (#32777).
                FirePhase::Press if f.source == FireSource::Key => match crate::tool_shortcuts::fired_letter(app, tool) {
                    Some(letter) => {
                        let step = tool_step(app, f);
                        pick_tool(app, letter, step, true, f.time, f.source);
                        crate::spring_tools::held_by(app, id, letter);
                    }
                    // L, W and H stay with an open Perspective Warp, also when the user gave one to a tool alone. The
                    // command holds only that main key here: the tool's non-letter further keys are bound on
                    // `selectOnly` ([`is_own_further_key`]), so they still ask.
                    None if tool_key
                        && crate::tool_shortcuts::main_letter(app, tool).is_some_and(|letter| crate::perspective_ui::keeps_letter(app, letter)) => {}
                    None if !tool_key || !crate::perspective_ui::ask(app, Some(tool)) => crate::tool_memory::select(app, tool),
                    None => {}
                },
                FirePhase::Press => crate::tool_memory::select(app, tool),
                FirePhase::Release => {
                    crate::spring_tools::command_released(app, id, crate::tool_shortcuts::fired_letter(app, tool).unwrap_or(tool.key()), f.time)
                }
                FirePhase::Repeat => {}
            }
            continue;
        }
        if let Some(tool) = only {
            if f.phase == FirePhase::Press && (!tool_key || !crate::perspective_ui::ask(app, Some(tool))) {
                crate::tool_memory::select(app, tool);
            }
            continue;
        }
        if let Some(letter) = further_letter {
            match f.phase {
                FirePhase::Press if crate::tool_shortcuts::tools_for_letter(app, letter).is_empty() => {
                    if let Some(tool) = crate::tool_shortcuts::holder(app, letter)
                        && !(tool_key && crate::perspective_ui::keeps_letter(app, letter))
                        && (!tool_key || !crate::perspective_ui::ask(app, Some(tool)))
                    {
                        crate::tool_memory::select(app, tool);
                    }
                }
                FirePhase::Press => {
                    let step = tool_step(app, f);
                    pick_tool(app, letter, step, true, f.time, f.source);
                    crate::spring_tools::held_by(app, id, letter);
                }
                FirePhase::Release => crate::spring_tools::command_released(app, id, letter, f.time),
                FirePhase::Repeat => {}
            }
            continue;
        }
        if let Some(letter) = next_in_group_letter(id) {
            if f.phase == FirePhase::Press {
                pick_tool(app, letter, PickStep::Next, false, f.time, f.source);
            }
            continue;
        }
        let brush_repeat = f.phase == FirePhase::Repeat && f.source == FireSource::Key && brush_tip_step(id) && app.ui.tool.is_brushlike();
        if f.phase == FirePhase::Press || brush_repeat {
            run_pressed(app, ctx, f);
        }
    }
}

/// The preset browser applies these target-bearing events (or starts inline rename) while it handles its menu row.
/// Its menu also reports the command id so the app can bind shortcuts; that second, app-scope report has no preset
/// target and must not be dispatched as a second command.
fn preset_browser_menu_command_is_handled(fired: &Fired) -> bool {
    const COMMANDS: [PresetItemCommands; 4] =
        [PresetItemCommands::Delete, PresetItemCommands::DeleteGroup, PresetItemCommands::Rename, PresetItemCommands::RenameGroup];
    fired.source == FireSource::Menu && fired.target.is_none() && COMMANDS.iter().any(|command| command.id() == fired.command.id)
}

/// Whether a menu is open: one of the bar's, or any menu the keyboard is in.
fn menu_open(ctx: &egui::Context) -> bool {
    craft::ui::menu::bar::is_open(ctx) || craft::ui::runtime::focus::keyboard_in_menu(ctx)
}

const BRUSH_TIP_STEPS: [&str; 4] = ["tools.decreaseBrushSize", "tools.increaseBrushSize", "tools.decreaseBrushHardness", "tools.increaseBrushHardness"];

fn brush_tip_step(id: &str) -> bool {
    BRUSH_TIP_STEPS.contains(&id)
}

/// Whether the runtime should let a key repeat run a command on this input pass. The runtime reads the flag
/// one pass late, and the first OS repeat comes after idle passes, so the flag stays on from the press of a
/// brush-tip step key until that key is released, another key is pressed, focus leaves the window or the tool
/// stops being a brush. The runtime still decides whether focus, a dialog, or a conflicting binding gets the key.
pub(crate) fn brush_shortcut_repeats(app: &mut PhotocraftApp, input: &egui::RawInput) -> bool {
    if !app.ui.tool.is_brushlike() {
        app.framework.brush_step_held = None;
        return false;
    }
    let mut held = app.framework.brush_step_held;
    if held.is_some() || input.events.iter().any(|event| matches!(event, egui::Event::Key { pressed: true, .. })) {
        let mut bindings = Vec::new();
        for command in BRUSH_TIP_STEPS {
            let default = crate::shortcuts::default_shortcut(command);
            let main = crate::shortcuts::effective_shortcut(app, command, default.as_deref());
            let alternates = app.session.prefs().alternates(command, main.as_deref());
            bindings.extend(main.into_iter().chain(alternates).filter_map(|text| crate::shortcuts::parse(&text)));
        }
        // The same chord as the binding: Alt and Shift exactly, so Alt+[ (a layer command) is not a brush step.
        let same_chord = |modifiers: egui::Modifiers, binding: egui::Modifiers| {
            let command = |m: egui::Modifiers| m.ctrl || m.command || m.mac_cmd;
            modifiers.alt == binding.alt && modifiers.shift == binding.shift && command(modifiers) == command(binding)
        };
        for event in &input.events {
            match event {
                egui::Event::Key { key, modifiers, pressed: true, .. } => {
                    let step = bindings.iter().any(|binding| *key == binding.logical_key && same_chord(*modifiers, binding.modifiers));
                    held = step.then_some(*key);
                }
                egui::Event::Key { key, pressed: false, .. } if held == Some(*key) => held = None,
                egui::Event::WindowFocused(false) => held = None,
                _ => {}
            }
        }
    }
    app.framework.brush_step_held = held;
    held.is_some()
}

/// A letter a focused options-bar field would not type (the marquee Feather field, #18133) as the tool key it is
/// outside the field: a tap (press and release at `at`) of the command the key fires there. That is the tool the user
/// gave the key, else the letter's group (cycling when its tools share the letter), or with ⇧ the group's next tool.
/// Nothing for a letter no tool has. The field took the press, so the shortcut runtime never fires it itself.
pub(crate) fn tap_tool_letter(app: &mut PhotocraftApp, letter: char, shift: bool, at: f64) {
    let letter = letter.to_ascii_uppercase();
    // The letter's own command, as a further letter fires it: it picks within the letter's group, or selects the one
    // tool that has the letter (#23820, #21295).
    let command = if shift && !crate::tool_shortcuts::tools_for_letter(app, letter).is_empty() {
        next_in_group_id(letter)
    } else if !shift && crate::tool_shortcuts::holder(app, letter).is_some() {
        crate::tool_shortcuts::pick_letter_id(letter)
    } else {
        return;
    };
    for phase in [FirePhase::Press, FirePhase::Release] {
        app.framework.fired.push(Fired::new(CommandRef::new(command.clone()), FireSource::Key, phase, at));
    }
}

/// The step a tool letter takes: with Preferences › Tools › Use Shift Key for Tool Switch the plain letter keeps the
/// group's current tool (Shift+letter is [`next_in_group_id`]'s row); with it off the plain letter cycles a group
/// whose tools share the letter.
fn tool_step(app: &PhotocraftApp, fired: &Fired) -> PickStep {
    // Not `Fired::cycle`: it is unset for a further letter's command, which stands for its whole group, and for a
    // letter that a command other than a tool has too.
    if fired.source == FireSource::Key && !app.session.prefs().tools.use_shift_key_for_tool_switch { PickStep::Next } else { PickStep::Last }
}

/// Whether unfinished work on the canvas takes a key's command, which then runs nothing.
fn held_by_canvas(app: &PhotocraftApp, f: &Fired) -> bool {
    held_by_perspective_crop(app, f) || held_by_dropped_patch(app, f) || held_by_remove_strokes(app, f) || held_by_drawing(app, f)
}

/// A pending Perspective Crop quad takes Undo's key and the tool letters (plain or with their Shift step) and runs
/// nothing for them, as in Photoshop (#11807): the history and the tool stay until the quad is applied or cancelled.
/// Only a finished quad does, not corners still being clicked; Redo, the menus and a key the user gave a tool run as
/// before.
fn held_by_perspective_crop(app: &PhotocraftApp, f: &Fired) -> bool {
    if f.source != FireSource::Key || app.ui.tool != Tool::PerspectiveCrop || crate::perspective_crop_ui::quad(app).is_none() {
        return false;
    }
    let id = bridge_of(&f.command).map_or(f.command.id.as_str(), |(id, _)| id);
    id == "edit.undo" || is_tool_letter(app, f)
}

/// The transform box of a patch the Content-Aware Move tool dropped takes the tool letters as a pending Perspective Crop
/// does, as in the reference application (#33347): a tool switch would discard the move. A key-up still runs, so a letter
/// held since before the drop is let go.
fn held_by_dropped_patch(app: &PhotocraftApp, f: &Fired) -> bool {
    f.source == FireSource::Key
        && f.phase != FirePhase::Release
        && app.ui.tool == Tool::ContentAwareMove
        && crate::cam_transform::active(app)
        && is_tool_letter(app, f)
}

/// Whether a key's command is a default tool letter or any letter's Shift step. A plain key the user gave a tool is none.
fn is_tool_letter(app: &PhotocraftApp, f: &Fired) -> bool {
    let id = f.command.id.as_str();
    if next_in_group_letter(id).is_some() {
        return true;
    }
    if let Some(letter) = crate::tool_shortcuts::pick_letter(id) {
        // Outside the options-bar fields only a user's further letter fires it; a field fires it for every letter.
        return Tool::ALL.into_iter().any(|tool| tool.key() == letter && crate::tool_shortcuts::uses_default(app, tool));
    }
    let keyed = crate::panels::tool_commands::ToolCommand::from_ref(&f.command).map(crate::panels::tool_commands::tool_of);
    crate::tool_shortcuts::tool(id).or(keyed).is_some_and(|tool| crate::tool_shortcuts::uses_default(app, tool))
}

/// Waiting Remove strokes take the tool keys and run nothing for them, as in the reference application: another tool
/// would drop the strokes (#33029). A key-up still runs, so a tool letter held since before the strokes is let go. The other
/// commands go through [`crate::menus::is_enabled`], which knows the strokes.
fn held_by_remove_strokes(app: &PhotocraftApp, f: &Fired) -> bool {
    let id = f.command.id.as_str();
    let picks_tool = || {
        crate::tool_shortcuts::tool(id).is_some()
            || crate::tool_shortcuts::pick_letter(id).is_some()
            || crate::tool_shortcuts::select_only(id).is_some()
            || next_in_group_letter(id).is_some()
            || crate::panels::tool_commands::ToolCommand::from_ref(&f.command).is_some()
    };
    f.source == FireSource::Key && f.phase != FirePhase::Release && crate::retouch_ui::bar::strokes_wait(app) && picks_tool()
}

/// A painting stroke being drawn takes the command keys and runs nothing for them, as in the reference application
/// (#31184): run now, Delete, Undo or Merge Down would change the layer under the stroke, which then lands on another
/// one. A Lasso outline takes them too ([`held_by_lasso`]). A key-up still runs, so a tool letter or the erase key held
/// since before the stroke is let go. Escape is the canvas's own key, and the brush size and hardness steps have their
/// own rule in a stroke ([`run_pressed`]).
fn held_by_drawing(app: &PhotocraftApp, f: &Fired) -> bool {
    f.source == FireSource::Key
        && f.phase != FirePhase::Release
        && ((!brush_tip_step(f.command.id.as_str()) && crate::canvas::tools::stroke_held(app)) || held_by_lasso(app, f))
}

/// A Lasso outline drawn with the button held takes every command key that runs here, and one that Alt keeps open between
/// straight segments takes the Undo keys, as in the reference application (#34063). With Alt down, Undo's key is Toggle
/// Last State's, or Step Backward's with the legacy undo keys. The canvas runs its view keys (zoom, fit, rotate) itself.
fn held_by_lasso(app: &PhotocraftApp, f: &Fired) -> bool {
    if app.ui.tool != Tool::Lasso || !app.canvas_tools.selection.lasso_open() {
        return false;
    }
    let id = bridge_of(&f.command).map_or(f.command.id.as_str(), |(id, _)| id);
    crate::canvas::tools::gesture_held(app) || matches!(id, "edit.undo" | "edit.toggleLastState" | "history.stepBackward")
}

/// Selects the tool the key `letter` picks. The group is the tools that have that letter ([`crate::tool_shortcuts::picks`]), in the
/// toolbar layout's order across slots (Edit › Toolbar); the rail's last-used memory is `app.ui.group_tools`, with the group's index among the letters as
/// the slot. `plain` is a letter press with no Shift step: only those spring (#2672). `at` is the press's input time.
///
/// While Disable Shortcuts for Hidden Toolbar Extras is on, the letter picks only visible tools. As in the reference
/// application, a plain letter pressed from outside the group does nothing when the group's last-used tool is hidden, and
/// from a hidden tool of the group the letter returns to the last visible one. A press that cycles (Shift+letter, or the
/// plain letter with Use Shift Key for Tool Switch off) goes to the first visible one instead (#12594).
fn pick_tool(app: &mut PhotocraftApp, letter: char, step: PickStep, plain: bool, at: f64, source: FireSource) {
    let mut group = crate::tool_shortcuts::tools_for_letter(app, letter);
    let before = app.ui.tool;
    let leaving = crate::tool_memory::given_up(app);
    let hidden = crate::tool_shortcuts::keys_off(app);
    let from_hidden = group.contains(&before) && hidden.contains(&before);
    let last_hidden = || app.ui.group_tools.iter().find(|t| group.contains(t)).is_some_and(|t| hidden.contains(t));
    if plain && !group.contains(&before) && last_hidden() {
        return;
    }
    group.retain(|t| !hidden.contains(t));
    let tools: Vec<RailTool<Tool>> = group.iter().map(|t| RailTool::new(*t, crate::panels::tool_commands::command_of(*t))).collect();
    let refs: Vec<&RailTool<Tool>> = tools.iter().collect();
    let slot = 0;
    let mut last = LastUsed::default();
    if from_hidden && step == PickStep::Next {
        // The step after an extra tool wraps to the first visible one.
    } else if let Some(remembered) = app.ui.group_tools.iter().copied().find(|t| group.contains(t)) {
        last.set(slot, remembered);
    }
    let Some(picked) = tool_pick(&refs, slot, &before, &last, step, |_| true).map(|t| t.id) else { return };
    if source == FireSource::Key
        && app.distort.perspective.is_some()
        && (crate::perspective_ui::keeps_letter(app, letter) || crate::perspective_ui::ask(app, Some(picked)))
    {
        return;
    }
    // A tool switch forgets the Shift-click stroke anchor, as `tool_memory::select` does (#17669).
    if picked != before {
        app.last_stroke_end = None;
        crate::panels::options_bar::fill::commit_bucket_mode(app);
    }
    crate::tool_memory::set_tool_and_sync_stroke(app, picked);
    // A letter already held decided whether the Pencil's reset is due; a ⇧ or ⌥ press makes its tool permanent.
    let recorded = app.ui.spring.as_ref().is_some_and(|s| s.commits_pencil_normal);
    crate::spring_tools::pressed(app, letter, before, leaving, plain, at);
    if app.ui.spring.is_none() {
        // Permanent key choices own the tool; held-key switches keep the pen marker.
        app.stylus.tool_before_eraser = None;
        if before != picked {
            crate::tool_memory::switch_stands(app, picked);
        }
        // A held letter may still spring back to the Pencil: `spring_tools::tick` commits once a tap stands.
        crate::brush_mode_menu::commit_pencil_switch(app, leaving, picked, recorded);
        crate::dialogs::canvas_input::tool_chosen(app);
    }
    // Before the highlight is asked about: a comparison this ends hands the held letter the tool from before it, not
    // its Hand or Zoom. It also keeps a second letter in the same frame from bringing the comparison back.
    crate::canvas::compare_split::settle(app);
    crate::tool_memory::ended_by_tool(app);
}

/// Runs the press of a command that is not a tool key: the framework's command sources first, else PhotoCraft's own
/// through [`dispatch_as`].
fn run_pressed(app: &mut PhotocraftApp, ctx: &egui::Context, f: &Fired) {
    let id = f.command.id.as_str();
    if pastes_text_attributes(app, f) {
        paste_text_attributes(app, ctx);
        return;
    }
    let delete = id == EditCommands::Delete.id();
    // A held primary stroke takes the brush size and hardness keys without modifying the stored tip.
    if f.source == FireSource::Key
        && brush_tip_step(id)
        && crate::canvas::paint_tool::stroking(app).is_some_and(|stroke| matches!(stroke.tool, Tool::Brush | Tool::Pencil | Tool::Eraser | Tool::MixerBrush))
        && ctx.input(|input| input.pointer.primary_down() && !input.pointer.button_down(egui::PointerButton::Secondary))
    {
        return;
    }
    if f.source == FireSource::Key
        && id == crate::panels::QUICK_MASK
        && app.ui.transform.as_ref().is_some_and(|transform| {
            !transform.selection
                && transform.content_aware.is_none()
                && transform.session.warp().is_none()
                && matches!(transform.session.current_mode(), craft::behavior::geometry::TransformMode::Free | craft::behavior::geometry::TransformMode::Scale)
        })
    {
        return;
    }
    // The Lock Layers dialog's key follows the Layer menu's item, which knows an open transform and the
    // other states the panel's own row does not (#28590).
    if f.source == FireSource::Key && is_lock_layers_dialog(&f.command) {
        let item = CommandRef::new(crate::layers_panel_ui::LOCK_LAYERS);
        // A Ctrl+/ pressed on a layout that types / with Shift is Ctrl+/, whose command is the menu item's.
        if slash_from_another_key(ctx) {
            let mut slash = f.clone();
            slash.command = item;
            run_pressed(app, ctx, &slash);
            return;
        }
        if !crate::menus::can_run(app, &item.id) {
            dispatch_as(app, ctx, &item, false);
            return;
        }
        if !crate::menus::allows(app, &item) {
            return;
        }
    }
    // The Magnetic Lasso's bracket keys step its detection width, not the brush (#11688), until an outline is open.
    if app.ui.tool == Tool::MagneticLasso && !app.canvas_tools.selection.outline_open() {
        let step = match id {
            "tools.decreaseBrushSize" => Some((-1, false)),
            "tools.increaseBrushSize" => Some((1, false)),
            "tools.decreaseBrushHardness" => Some((-1, true)),
            "tools.increaseBrushHardness" => Some((1, true)),
            _ => None,
        };
        if let Some((by, shift)) = step {
            app.ui.tool_options.magnetic.step_width(by, shift);
            return;
        }
    }
    // With the Move tool the bracket keys step the rollover outline through the layers under the pointer (#18432).
    if let Some(boundary) = crate::move_hover::bracket_command(app, id) {
        dispatch(app, ctx, boundary);
        return;
    }
    // With the Gradient tool the Next Brush key steps the gradient layer's preset, not the brush (#32956).
    const NEXT_PRESET: &str = "gradient.fill.nextPreset";
    if f.source == FireSource::Key && (id == NEXT_PRESET || id == "tools.nextBrush" && app.ui.tool == Tool::Gradient) {
        // Not in the middle of a drag, whose release writes the layer.
        if !ctx.input(|input| input.pointer.primary_down()) {
            // The step follows the folders as the Gradients panel draws them, which the user can reorder.
            let params = json!({"groupOrder": crate::panels::preset_browser::gradient_group_order(app)});
            dispatch_as(app, ctx, &CommandRef::with_params(NEXT_PRESET, params), false);
        }
        return;
    }
    // The Eraser's Block mode ignores the brush size and hardness keys (#17695).
    if crate::eraser_ui::block_mode_ignores_key(app, id) {
        return;
    }
    if delete {
        // The anchor a Curvature Pen click just added is selected without having the keyboard (#33124).
        match crate::vector_ui::delete_key_curvature_anchors(app) {
            Some(crate::vector_ui::CurvatureDelete::Anchors(path, anchors)) => {
                crate::direct_select::edits::delete_anchors(app, path, &anchors, true);
                return;
            }
            Some(crate::vector_ui::CurvatureDelete::Command(command, params)) => {
                if let Err(e) = app.run(command, params) {
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
                return;
            }
            Some(crate::vector_ui::CurvatureDelete::Refused(why)) => {
                app.ui.status = why.into();
                app.ui.status_error = true;
                return;
            }
            // The whole Work Path goes, or the active shape layer by its own ID: the generic Delete below would pick
            // a pixel selection's Clear (refused on a shape layer), a targeted mask, or every selected layer.
            Some(crate::vector_ui::CurvatureDelete::Whole(whole)) => {
                let (command, params) = match whole {
                    crate::direct_select::PathRef::Layer(id) => ("layer.delete", json!({"layer": id})),
                    _ => ("path.delete", json!({"name": "work"})),
                };
                if let Err(e) = app.run(command, params) {
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
                return;
            }
            None => {}
        }
        // A finished work path shown by a Pen or Path Selection, the path a shape tool drew in Path mode (#33236), or
        // the path or segment Direct Selection or an anchor tool targets:
        // ⌫/Delete edits the path, as in Photoshop (#5702, #12695, #13203), never Edit › Clear on the pixels under it.
        if let Some((path, anchors)) = crate::vector_ui::delete_key_deletes_anchors(app) {
            crate::direct_select::edits::delete_anchors(app, path, &anchors, true);
            return;
        }
        if let Some((command, params)) = crate::vector_ui::delete_key_edits_path(app) {
            if command == "path.deleteSegment" {
                crate::direct_select::edits::delete_segment(app, params);
            } else if let Err(e) = app.run(command, params) {
                app.ui.status = e;
                app.ui.status_error = true;
            }
            return;
        }
        // The anchor the Add Anchor Point tool just added, Convert Point converted, or a first Delete Anchor Point
        // click selected, goes with its segments, not the layer (#33039, #33113, #33484).
        if let Some((path, anchors)) = crate::direct_select::delete_key_added_anchors(app) {
            crate::direct_select::edits::delete_anchors(app, path, &anchors, true);
            return;
        }
        // A selected smart filter row: ⌫/Delete removes the filter, not its smart object (#4751).
        if crate::smart_ui::keys(app) {
            return;
        }
    }
    if crate::app::framework::run_command(app, ctx, &f.command) {
        record(ctx, id, Outcome::Ran);
        return;
    }
    // A shortcut assigned to Edit › Clear follows the menu. The Delete command has its own target handling.
    let command = if delete { delete_key_command(app, "edit.clear".into()) } else { id.to_string() };
    let quick_mask = delete && command == "layer.delete" && app.session.active().is_some_and(|st| st.doc.quick_mask.is_some());
    // Alone in Quick Mask, the Background stays and the key is quiet (#28363).
    if quick_mask && only_background(app) {
        return;
    }
    // Lock All, a layer's own or its group's, keeps the layer and the key is quiet (#30489).
    if delete
        && command == "layer.delete"
        && app.session.active().is_some_and(|st| st.active_layer.is_some())
        && photocraft_engine::commands::delete_refusal(&app.session, &json!({})).is_err()
    {
        return;
    }
    let id = clip_key_command(app, command);
    // A key that runs another command (Delete, the clip keys) runs it without the fired command's parameters.
    let mut command = if id == f.command.id { f.command.clone() } else { CommandRef::new(id) };
    if f.source == FireSource::Key
        && command.id == crate::layers_panel_ui::LOCK_LAYERS
        && crate::layers_panel_ui::background_selected_alone(app)
        && crate::menus::can_run(app, &command.id)
    {
        let why = tl!("Lock Layers is not available from this shortcut on the Background.");
        app.ui.status = why.to_owned();
        app.ui.status_error = true;
        record(ctx, &command.id, Outcome::Disabled(why.to_owned()));
        return;
    }
    // Only when the Quick Mask row was the active one: later deletions keep the eyes as they are.
    if quick_mask && app.session.active().is_some_and(|st| st.channel_view.quick_mask_targeted(&st.doc)) {
        command.params = json!({ "targetColors": true });
    }
    if f.source == FireSource::Menu
        && let Some(params) = crate::delete_layer_prompt::picked_in_menu(&command.id)
    {
        command.params = params;
    }
    if delete && command.id == "layer.delete" && deletes_group_at_once(app, ctx) {
        if command.params.is_null() {
            command.params = json!({});
        }
        command.params["deleteKey"] = json!(true);
    }
    if delete && command.id == crate::fill_ui::COMMAND {
        // Delete on the Background opens Fill with its own starting values (#18438).
        crate::fill_ui::opened_by_delete_key(ctx, || dispatch_as(app, ctx, &command, f.alt_variant));
        return;
    }
    dispatch_fired(app, ctx, &command, f.alt_variant, f.source == FireSource::Key);
}

/// Whether `f` is ⌥⌘V while it is Paste Text Attributes. The filter's menu row still opens the filter.
fn pastes_text_attributes(app: &PhotocraftApp, f: &Fired) -> bool {
    f.source == FireSource::Key && f.command.id == super::shortcuts::TEXT_ATTRIBUTES_KEY_OWNER && super::shortcuts::text_attributes_key(app)
}

/// Runs Paste Text Attributes for its key; nothing behind an open menu or dialog.
fn paste_text_attributes(app: &mut PhotocraftApp, ctx: &egui::Context) {
    use crate::canvas_tool_menu::{PASTE_TEXT_ATTRIBUTES, paste_text_attributes_key};
    if menu_open(ctx) || app.dialog_open() {
        return;
    }
    let dry_run = ctx.data(|d| d.get_temp::<bool>(dry_run_id())).unwrap_or(false);
    let outcome = match if dry_run { Ok(()) } else { paste_text_attributes_key(app, ctx) } {
        Ok(()) => Outcome::Ran,
        Err(e) => {
            app.ui.status = crate::app::refusal_status(&e);
            app.ui.status_error = true;
            Outcome::Failed(e)
        }
    };
    record(ctx, PASTE_TEXT_ATTRIBUTES, outcome);
}

/// Says on the status bar why each key press the runtime declined ran nothing, as a greyed menu row's shortcut does
/// ([`dispatch_as`], which runs a greyed row's command that still runs directly, [`crate::menus::can_run`]). A command
/// the menus still enable is left alone: it runs only through its fired press. The greyed filter's key still pastes text
/// attributes while type is being edited ([`pastes_text_attributes`]).
pub(crate) fn report_declined(app: &mut PhotocraftApp, ctx: &egui::Context, declined: &[Fired]) {
    for f in declined {
        if held_by_drawing(app, f) {
            continue;
        }
        let command = if is_lock_layers_dialog(&f.command) {
            CommandRef::new(crate::layers_panel_ui::LOCK_LAYERS)
        } else {
            bridge_of(&f.command).map_or_else(|| f.command.clone(), |(id, _)| CommandRef::new(id))
        };
        let id = command.id.as_str();
        let command_id = if id.starts_with(crate::actions::SHORTCUT_PREFIX) { "actions.play" } else { id };
        if !crate::menus::is_enabled(app, command_id) {
            // The filter is greyed (its document's mode, say), but the key is not the filter's now.
            if pastes_text_attributes(app, f) {
                if f.phase == FirePhase::Press {
                    app.commands_run += 1;
                    ctx.request_repaint();
                    paste_text_attributes(app, ctx);
                }
                continue;
            }
            dispatch_as(app, ctx, &command, f.alt_variant);
        }
    }
}

/// Run a shortcut's command like its menu item (dialogs included), or say why it can't run.
pub fn dispatch(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) {
    dispatch_as(app, ctx, &CommandRef::new(id), false);
}

/// A keyboard Paste on Home opens a document only when a valid image is actually on the OS clipboard.
fn paste_home_clipboard_image(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let result = (|| -> Result<(), String> {
        // This result distinguishes a valid unchanged image from an old signature retained after a failed read.
        if !app.import_os_clipboard_with_presence()? {
            return Ok(());
        }
        app.clip_read_for_paste = true;
        app.run_typed("file.newFromClipboard", json!({})).map(|_| ()).map_err(|error| error.to_string())
    })();
    let outcome = match result {
        Ok(()) => Outcome::Ran,
        Err(error) => {
            app.ui.status = crate::app::refusal_status(&error);
            app.ui.status_error = true;
            Outcome::Failed(error)
        }
    };
    record(ctx, "edit.paste", outcome);
}

/// Whether a focused text control owns Paste, so the shortcut does not open a document over its input.
fn text_input_owns_focus(ctx: &egui::Context) -> bool {
    craft::ui::runtime::focus::focused_rec(ctx).is_some_and(|rec| rec.stop.text && !rec.stop.host)
}
const NOTHING_TO_SAVE: &str = "the document has no unsaved changes";

/// [`dispatch`] of a fired command, its parameters included (an Appearance or Language row's choice); with `last`, an
/// adjustment dialog opens at its last confirmed settings and New Layer makes the layer without its dialog.
fn dispatch_as(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef, last: bool) {
    dispatch_fired(app, ctx, command, last, false);
}

fn dispatch_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef, last: bool, from_key: bool) {
    let id = command.id.as_str();
    let action =
        id.starts_with(crate::actions::SHORTCUT_PREFIX).then(|| photocraft_engine::actions_cmds::play_shortcut_row(app.session.actions().list.actions(), id));
    let command_id = if action.is_some() { "actions.play" } else { id };
    // A key saved for an action that was since deleted or renamed names no action.
    let missing = action.is_some_and(|row| row.is_none());
    let action = action.flatten();
    // Save's row is greyed with nothing to save, and its key asks the disk again (#29977).
    let saved = command_id == "file.save" && crate::menus::nothing_to_save(app, || app.own_file_moved_on());
    let outcome = if missing || saved || !crate::menus::can_run(app, command_id) {
        let why = if missing {
            "The Action no longer exists".into()
        } else if saved {
            NOTHING_TO_SAVE.into()
        } else {
            disabled_reason(app, command_id)
        };
        // Revert greyed for want of a change is quiet only while its file is there: a file that is gone is named, as the
        // refusal of an enabled Revert names it (#30124). The disk is read only for this key press, and for one that
        // automation injects only when its policy lets it revert.
        let may_look = || !app.automation_input || app.services.automation_command.as_ref().is_none_or(|authorize| authorize(command_id, &json!({})).is_ok());
        let look = command_id == "file.revert" && why == REVERT_NOTHING && may_look();
        let file_gone = look.then(|| photocraft_engine::file_cmds::revert_refusal(&app.session)).flatten();
        let names_file = file_gone.is_some();
        let why = file_gone.unwrap_or(why);
        // With no document, Paste is quiet. A focused text editor handles its own Paste. With one document, Close
        // Others has nothing to close and is quiet too (#29985). Save is quiet with nothing to save. So is Revert
        // without a change to take back (#29981).
        let quiet = match command_id {
            "edit.paste" => app.session.active().is_none(),
            "file.closeOthers" => app.session.documents().len() == 1,
            "file.revert" => why == REVERT_NOTHING,
            _ => saved,
        };
        if names_file {
            app.ui.status = why.clone();
            app.ui.status_error = true;
        } else if !quiet {
            let template = "{label} is not available: {reason}";
            app.ui.status = crate::i18n::fmt(
                tl!(template),
                &[
                    ("label", crate::i18n::tr_id(crate::i18n::current(), id, &label(id))),
                    ("reason", &crate::app::translated_refusal(&why).unwrap_or_else(|| tl!(&why).to_string())),
                ],
            );
            app.ui.status_error = true;
        }
        Outcome::Disabled(why)
    } else if ctx.data(|d| d.get_temp::<bool>(dry_run_id())).unwrap_or(false) {
        Outcome::Ran
    } else {
        let reported = std::cell::Cell::new(false);
        let r = if let Some(row) = action {
            // Use the normal command path: synthetic input and every nested action
            // step must still pass the automation authorizer. The key plays its own action's row.
            crate::menus::invoke(app, ctx, "actions.play", json!({"action": row})).and_then(|v| {
                crate::actions::report_play(app, &v);
                if v.get("failed").is_some_and(|f| f.is_object()) {
                    reported.set(true);
                    Err(app.ui.status.clone())
                } else {
                    Ok(v)
                }
            })
        } else if from_key && id == crate::layers_panel_ui::LOCK_LAYERS {
            let params = if command.params.is_null() { json!({}) } else { command.params.clone() };
            crate::menus::invoke::invoke_lock_shortcut(app, ctx, params)
        } else if last && id == crate::new_layer_ui::COMMAND {
            // The plain shortcut asks with the New Layer dialog first, like the menu item; ⌥ makes the layer at once
            // (#4794).
            app.run(id, json!({}))
        } else if crate::adjust_dialog::has_dialog(id) {
            let opened = if last { crate::adjust_dialog::open_last(app, id) } else { crate::adjust_dialog::open(app, id) };
            opened.map(|_| serde_json::Value::Null)
        } else {
            // A command that may stop the layer being type ends a running edit first, as the type menu's
            // rows do; otherwise the edit stays open over a layer its session no longer owns.
            let mut params = if command.params.is_null() { json!({}) } else { command.params.clone() };
            let ends_edit = crate::canvas_tool_menu::ENDS_TYPE_EDIT.contains(&id);
            let edit = app.ui.text_edit.as_ref().map(|e| (e.layer, e.mask, e.session.clone()));
            match &edit {
                // A Type Mask edit stays open: committing it turns the glyphs into a selection and deletes its
                // working layer, which leaves the command nothing to act on. The command joins the session's
                // history state, so Cancel still undoes the session and removes the working layer.
                Some((_, true, session)) if ends_edit && params.get("coalesce").is_none() => params["coalesce"] = json!(session),
                // The command acts on the edited layer. Ending the edit deletes a new layer left empty and selects
                // a neighbour, so name the layer now: the command then refuses instead of changing the neighbour.
                Some((layer, false, _)) if ends_edit && params.get("layer").is_none() => params["layer"] = json!(layer),
                _ => {}
            }
            let commits = ends_edit && edit.as_ref().is_some_and(|(_, mask, _)| !mask);
            // Injected input asks the host's automation policy before the edit ends, so a refused key leaves the
            // edit open; `invoke` asks again, as for every other caller.
            let allowed = match app.services.automation_command.as_ref() {
                Some(authorize) if commits && app.automation_input => authorize(id, &params).map_err(|e| e.to_string()),
                _ => Ok(()),
            };
            allowed.and_then(|()| {
                if commits {
                    crate::type_tool::commit(app);
                }
                crate::menus::invoke(app, ctx, id, params)
            })
        };
        match r {
            Ok(_) => Outcome::Ran,
            Err(e) => {
                // A played action's failed step is already in the status (`report_play`), as its "Step N (id) failed" line;
                // any other error (a refusal, the automation gate) is shown in the interface language.
                app.ui.status = if reported.get() { e.clone() } else { crate::app::refusal_status(&e) };
                app.ui.status_error = true;
                Outcome::Failed(e)
            }
        }
    };
    record(ctx, id, outcome);
}

/// Notes in the run log that command `id` ended as `outcome`.
fn record(ctx: &egui::Context, id: &str, outcome: Outcome) {
    ctx.data_mut(|d| {
        let log = d.get_temp_mut_or_default::<Vec<(String, Outcome)>>(log_id());
        if log.len() >= 64 {
            log.remove(0);
        }
        log.push((id.to_string(), outcome));
    });
}

/// The whole-app key harness the key tests of this module share (`app_harness`, `tap`).
#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
#[path = "delete_key_background_fill_tests.rs"]
mod delete_key_background_fill_tests;

#[cfg(test)]
#[path = "layer_delete_key_group_tests.rs"]
mod layer_delete_key_group_tests;

#[cfg(test)]
#[path = "quick_mask_delete_key_tests.rs"]
mod quick_mask_delete_key_tests;

#[cfg(test)]
#[path = "quick_mask_free_transform_tests.rs"]
mod quick_mask_free_transform_tests;

#[cfg(test)]
#[path = "size_keys_during_stroke_tests.rs"]
mod size_keys_during_stroke_tests;

#[cfg(test)]
#[path = "legacy_channel_keys_mac_tests.rs"]
mod legacy_channel_keys_mac_tests;

#[cfg(test)]
#[path = "command_keys_during_stroke_tests.rs"]
mod command_keys_during_stroke_tests;
