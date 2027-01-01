//! Window › Workspace over the framework's `WorkspaceSet`, Window › Modifier Keys, and the shell dialogs of View:
//! Save Pixel Aspect Ratio, Delete Pixel Aspect Ratio, Reset Pixel Aspect Ratios, Show Extras Options and 32-bit Preview Options.
//!
//! The set lives at `app.workspaces` and is written to `Preferences::workspace_set` by [`store`] after every change
//! of it; what a workspace captures beside its layout (shortcuts, menus, toolbar), its options bar's place and
//! whether that bar shows are in `Preferences::workspace_extras` by workspace id. [`ShellUi`] is the serialisable
//! shell state of `UiState`.

use std::collections::BTreeMap;

use craft::behavior::IconId;
use craft::behavior::dock::{NamedWorkspace, WorkspaceChrome, WorkspaceError, WorkspaceKeeps, WorkspaceSet};
use craft::keymap::{CommandRef, Mods};
use craft::ui::contract::overlay::{OverlayFit, ViewportShare};
use craft::ui::contract::{Bind, CommandSet as _, EnterConfirms, Entry};
use craft::ui::dialog::{Alert, ButtonPlace, DialogId, DialogResult, PromptAnswer, PromptChoice, StackDialog as _, StandardPrompt};
use craft::ui::docking::{WorkspaceAsk, WorkspaceCommands, run_workspace, workspace_states};
use craft::ui::patterns::dock::{HostedDeleteWorkspace, HostedNewWorkspace, NewWorkspace};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamLayout, ParamResult};
use craft::ui::runtime::commands::CommandState;
use craft::ui::runtime::env::Label;
use craft::ui::shell::OptionsBarPlace;
use craft::ui::value_drag::SliderScale;
use photocraft_doc::HdrPreview;
use photocraft_engine::prefs::{DEFAULT_TOOLBAR, Preferences, ToolbarCustomization};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use crate::panels::panel_docking;

/// A View › Pixel Aspect Ratio › Custom entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomPar {
    pub name: String,
    pub ratio: f32,
    /// What its menu id carries when that is not the name: another saved ratio had the name first, or this one was
    /// renamed. Kept with the entry, so no rename or deletion moves a shortcut to another ratio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl CustomPar {
    /// What follows [`SAVED_PAR`] in its menu id. No two entries share it.
    fn key(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.name)
    }
}

/// The shell's own state. Keys of earlier versions (`modifier_keys`, `sticky_*`, `dialog`) are ignored on load.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellUi {
    /// The modifiers the Modifier Keys panel holds down; `frame_input` passes them as `FrameInput::latched`.
    pub latched: Mods,
    /// Custom pixel aspect ratios (the active one is `ViewOptions::pixel_aspect` = `custom:<ratio>:<name>`).
    pub custom_pars: Vec<CustomPar>,
    /// The factory pixel aspect ratios the user deleted from View › Pixel Aspect Ratio, by id (never Square).
    pub deleted_pars: Vec<String>,
    /// The names the user gave factory pixel aspect ratios by saving their factor, by id (never Square).
    pub renamed_pars: BTreeMap<String, String>,
}

/// The workspaces of the app.
#[derive(Clone, Debug, Default, PartialEq, craft::ui::contract::PlainData)]
pub struct Workspaces {
    /// Built-in and saved workspaces, the current one, the lock.
    #[plain_data(assume = "craft-behavior workspace data: plain values and strings")]
    pub set: WorkspaceSet<String>,
    /// Where the current workspace's options bar sits: docked under the menu bar or floating over the document area.
    /// Each workspace keeps its own in `Preferences::workspace_extras` under [`OPTIONS_BAR`].
    #[plain_data(assume = "craft-ui shell data: two flags and an optional point")]
    pub options_place: OptionsBarPlace,
    /// The ids of the built-in workspaces the user deleted, here or in another running instance. `set` still holds them,
    /// so their names and ids stay taken; no list offers them and they cannot be chosen until Restore Default
    /// Workspaces. Another instance can delete the current one, which stays listed until it is left.
    pub deleted_builtin: Vec<String>,
}

impl Workspaces {
    /// Whether workspace `id` is deleted and not in use, so no list offers it and it cannot be chosen.
    pub(crate) fn is_hidden(&self, id: &str) -> bool {
        id != self.set.current && self.deleted_builtin.iter().any(|deleted| deleted == id)
    }

    /// The built-in workspaces the lists offer, in menu order: those not deleted, and the current one.
    pub(crate) fn listed_builtin(&self) -> impl Iterator<Item = &NamedWorkspace<String>> {
        self.set.builtin.iter().filter(|w| !self.is_hidden(&w.id))
    }

    /// The listed built-in workspaces sorted by name, as the switcher and Delete Workspace… show them.
    fn sorted_builtin(&self) -> Vec<&NamedWorkspace<String>> {
        let mut builtin: Vec<&NamedWorkspace<String>> = self.listed_builtin().collect();
        builtin.sort_by_cached_key(|w| w.name.to_lowercase());
        builtin
    }

    /// The set Delete Workspace… lists: the saved workspaces, then the built-in ones. The framework's dialog offers a
    /// set's saved workspaces, so this copy holds both there; it is never stored.
    fn deletable(&self) -> WorkspaceSet<String> {
        let mut set = self.set.clone();
        set.saved.extend(self.sorted_builtin().into_iter().cloned());
        set.builtin.clear();
        set
    }
}

/// The built-in workspaces as (id, English name), in menu order (the catalog's Window › Workspace rows).
const BUILTIN: [(&str, &str); 7] = [
    ("coreTools", "Core Tools"),
    ("essentials", "Essentials"),
    ("photography", "Photography"),
    ("painting", "Painting"),
    ("pixelArt", "Pixel Art"),
    ("graphicAndWeb", "Graphic and Web"),
    ("motion", "Motion"),
];

/// The id of the default workspace.
const ESSENTIALS: &str = "essentials";

/// The toolbar slots of Core Tools, each a group of tools in flyout order.
const CORE_TOOLS_TOOLBAR: &[&[&str]] = &[
    &["Move"],
    &["RectMarquee"],
    &["SelectionBrush", "Lasso"],
    &["Crop"],
    &["ObjectSelection", "QuickSelection"],
    &["Eyedropper"],
    &["Remove", "SpotHealing", "Healing"],
    &["Brush", "AdjustmentBrush"],
    &["CloneStamp"],
    &["Gradient"],
    &["Dodge", "Burn"],
    &["Pen"],
    &["Type"],
    &["Rectangle", "EllipseShape", "Triangle", "Polygon", "Star", "Line", "CustomShape"],
    &["Hand"],
    &["Zoom"],
];

/// The entry of `Preferences::workspace_extras` that holds the toolbar all workspaces without one of their own share,
/// while a workspace with its own toolbar is in use. Saved workspaces have lowercase ids, so none has this one.
const SHARED_TOOLBAR: &str = "sharedToolbar";

/// The key of a workspace's extras that holds its toolbar: the captured one of a saved workspace, or the one a
/// built-in workspace with its own toolbar was left with.
const TOOLBAR_KEY: &str = "toolbar";

/// The preference keys a workspace can capture beside its layout.
const EXTRAS: [&str; 3] = ["shortcuts", "menus", TOOLBAR_KEY];

/// The key of a workspace's extras that holds its options bar's place. Every workspace keeps it, whatever it captures.
const OPTIONS_BAR: &str = "optionsBar";

/// The key of a workspace's extras that says whether its options bar shows, written when the workspace is left or
/// saved. For the current workspace the live `Panels::options_bar` counts instead.
const OPTIONS_BAR_SHOWN: &str = "optionsBarShown";

/// The commands that float the options bar at a place and dock it under the menu bar again.
const FLOAT_OPTIONS_BAR: &str = "window.optionsBar.float";
const DOCK_OPTIONS_BAR: &str = "window.optionsBar.dock";

/// Preferences › Workspace › Restore Default Workspaces: lists every deleted built-in workspace again.
pub(crate) const RESTORE_DEFAULTS: &str = "workspace.restoreDefaults";

/// The dialog keys of the shell's parameter dialogs: the ids of the commands they answer.
const CUSTOM_PAR: &str = "view.pixelAspectRatio.custom";
const DELETE_PAR: &str = "view.pixelAspectRatio.delete";
const PREVIEW32: &str = "view.thirtyTwoBitPreviewOptions";
const EXTRAS_OPTIONS: &str = "view.show.showExtrasOptions";
/// View › Pixel Aspect Ratio › Reset Pixel Aspect Ratios…: a prompt, not a parameter dialog.
const RESET_PAR: &str = "view.pixelAspectRatio.reset";

const IDS: [&str; 10] = [
    "window.panel.modifierKeys",
    "window.workspace.select",
    CUSTOM_PAR,
    DELETE_PAR,
    RESET_PAR,
    EXTRAS_OPTIONS,
    PREVIEW32,
    FLOAT_OPTIONS_BAR,
    DOCK_OPTIONS_BAR,
    RESTORE_DEFAULTS,
];

/// View › Pixel Aspect Ratio items of saved custom ratios: `view.pixelAspectRatio.saved.<name>`.
/// An entry whose name another saved ratio had when it was saved has `<name>:<ratio>` there ([`CustomPar::id`]).
/// The id (and any shortcut or colour given to it) stays with its ratio when the entry is renamed or another one is deleted.
pub const SAVED_PAR: &str = "view.pixelAspectRatio.saved.";

/// Menu ids handled here (live menu items).
pub fn handles(id: &str) -> bool {
    IDS.contains(&id) || saved_par_name(id).is_some() || WorkspaceCommands::from_ref(&CommandRef::new(id)).is_some()
}

/// The name a saved pixel aspect ratio's menu id carries, which may be empty.
fn saved_par_name(id: &str) -> Option<&str> {
    id.strip_prefix(SAVED_PAR)
}

/// The listed factory entry that has the submenu's check: the one chosen, else the one for the factor in use.
pub(crate) fn factory_par_in_use(app: &PhotocraftApp) -> Option<&'static str> {
    let active = &app.ui.view.pixel_aspect;
    let mut listed = crate::view_cmds::FACTORY_PIXEL_ASPECTS.to_vec();
    listed.retain(|(id, _)| !app.ui.shell.deleted_pars.iter().any(|d| d == id));
    let chosen = listed.iter().find(|(id, _)| id == active).map(|&(id, _)| id);
    chosen.or_else(|| par_for_factor(&listed, crate::view_cmds::pixel_aspect_ratio(active)))
}

/// The first of `listed`, as (id, factor), whose label shows exactly `factor`, else the first that has it. So 0.91 is
/// D1/DV NTSC (0.91), also when that entry's own factor has more decimals.
pub(crate) fn par_for_factor<'a>(listed: &[(&'a str, f32)], factor: f32) -> Option<&'a str> {
    let shown = listed.iter().find(|&&(_, own)| short_factor(own).parse() == Ok(factor));
    shown.or_else(|| listed.iter().find(|&&(_, own)| own == factor)).map(|&(id, _)| id)
}

/// The check mark of a menu id of this module.
pub fn checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    match id {
        // Ticked as every panel's Window row is: while it is the front tab of its group (#19813).
        "window.panel.modifierKeys" => Some(panel_docking::window_menu_checked(app, "modifierKeys")),
        // Custom… takes the check while the ratio in use is none of the listed entries, a ratio not saved or one deleted
        // while in use, and no listed factory entry is for its factor.
        CUSTOM_PAR => {
            let active = &app.ui.view.pixel_aspect;
            Some(factory_par_in_use(app).is_none() && !pixel_aspect_entries(app).iter().any(|entry| entry.view_id == *active))
        }
        // One entry has the check, and a factory entry comes before the saved ones (#32409).
        i if saved_par_name(i).is_some() && factory_par_in_use(app).is_some() => Some(false),
        _ => saved_par_name(id).map(|name| {
            let active = &app.ui.view.pixel_aspect;
            app.ui.shell.custom_pars.iter().any(|c| c.key() == name && custom_view_id(c) == *active)
        }),
    }
}

/// Whether a menu id of this module is enabled; `None` when it is not ours.
pub fn is_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    Some(match id {
        PREVIEW32 => app.session.is_enabled(id),
        // Square is never deleted, so Delete… has something to do while any other entry is listed.
        DELETE_PAR => app.session.active().is_some() && pixel_aspect_entries(app).iter().any(|entry| entry.key != SQUARE),
        i if saved_par_name(i).is_some() => saved_par_name(i).is_some_and(|name| app.ui.shell.custom_pars.iter().any(|c| c.key() == name)),
        // Lock Workspace keeps a docked options bar docked; a floating one still moves.
        FLOAT_OPTIONS_BAR => !app.workspaces.set.locked || app.workspaces.options_place.floating,
        i if handles(i) => true,
        _ => return None,
    })
}

fn refused(error: WorkspaceError) -> String {
    format!("{error:?}")
}

// ---------------------------------------------------------------------------------------------------------------
// The workspace set.
// ---------------------------------------------------------------------------------------------------------------

/// Builds `app.workspaces` from the preferences: the built-ins from code, the saved part from
/// `workspace_set`. Saves of the earlier format (`workspaces`, `workspace_locked`, the current name in
/// `panel_layout`) move into the set once and are cleared.
static DEFAULT_BUILTIN_EN: std::sync::OnceLock<Vec<NamedWorkspace<String>>> = std::sync::OnceLock::new();

fn builtin_workspaces() -> Vec<NamedWorkspace<String>> {
    let build = || BUILTIN.iter().map(|&(id, english)| NamedWorkspace::new(id, tl!(english).to_string(), crate::panels::registry::preset(english))).collect();
    if crate::i18n::current().code() == "en" { DEFAULT_BUILTIN_EN.get_or_init(build).clone() } else { build() }
}

pub fn load(app: &mut PhotocraftApp) {
    restore_pars(app);
    let moved = load_set(app);
    read_deleted(app);
    // Only now: `store` writes the deleted list too, so it has to hold the one just read.
    if moved {
        store(app);
    }
}

/// Takes the deleted built-in workspaces from the preferences into the live list; ids of no built-in are left out.
fn read_deleted(app: &mut PhotocraftApp) {
    let set = &app.workspaces.set;
    let stored = &app.session.prefs().deleted_workspaces;
    let deleted: Vec<String> = set.builtin.iter().filter(|w| stored.get(&w.id) == Some(&true)).map(|w| w.id.clone()).collect();
    if app.workspaces.deleted_builtin != deleted {
        app.workspaces.deleted_builtin = deleted;
    }
    forget_deleted(app);
}

/// After the settings store merged another instance's save, makes what that instance deleted the live list, so the menus
/// stop offering it and the next `store` does not write the old list over the merged one. The current workspace can be
/// among them: it stays in use until it is left. The other instance dropped what was kept of its options bar, so the
/// live one is written again: a restart or a restore before it is left finds it as it is.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn adopt_deleted(app: &mut PhotocraftApp) {
    read_deleted(app);
    let current = app.workspaces.set.current.clone();
    if app.workspaces.deleted_builtin.contains(&current) {
        let place = serde_json::to_value(app.workspaces.options_place).unwrap_or_default();
        set_extra(app, current.clone(), OPTIONS_BAR, place);
        keep_options_shown(app, current);
    }
}

/// Drops the changed layout of each deleted built-in workspace and what is kept for it, so that it comes back as it
/// was built. The current one keeps them until it is left: the [`store`] after that drops them. The stored set can hold
/// what another instance saved, so only these layouts are taken out of it.
fn forget_deleted(app: &mut PhotocraftApp) {
    let workspaces = &app.workspaces;
    let hidden: Vec<String> = workspaces.deleted_builtin.iter().filter(|id| workspaces.is_hidden(id)).cloned().collect();
    for id in &hidden {
        let set = &app.workspaces.set;
        if set.edited.contains_key(id) || set.overrides.contains_key(id) {
            app.workspaces.set.edited.remove(id);
            app.workspaces.set.overrides.remove(id);
        }
    }
    if hidden.iter().any(|id| app.session.prefs().workspace_extras.contains_key(id)) {
        app.session.prefs.edit(|p| p.workspace_extras.retain(|id, _| !hidden.contains(id)));
    }
    let layouts = ["edited", "overrides"];
    let stored = &app.session.prefs().workspace_set;
    if hidden.iter().any(|id| layouts.iter().any(|key| stored.get(key).and_then(|kept| kept.get(id)).is_some())) {
        app.session.prefs.edit(|p| {
            for key in layouts {
                if let Some(kept) = p.workspace_set.get_mut(key).and_then(Value::as_object_mut) {
                    kept.retain(|id, _| !hidden.contains(id));
                }
            }
        });
    }
}

/// Builds `app.workspaces` without its deleted list. True when saves of the earlier format moved into the set or a saved
/// workspace was renamed, which [`load`] then stores.
fn load_set(app: &mut PhotocraftApp) -> bool {
    let prefs = app.session.prefs();
    let mut set = WorkspaceSet::new(builtin_workspaces());
    // A new set starts on its first workspace, which is not the default one.
    ESSENTIALS.clone_into(&mut set.current);
    if prefs.workspace_set.is_null() && prefs.workspaces.is_empty() && !prefs.workspace_locked && prefs.panel_layout.get("workspace").is_none() {
        let options_place = options_place_of(prefs, &set.current);
        *app.workspaces = Workspaces { set, options_place, ..Default::default() };
        return false;
    }
    let prefs = prefs.clone();
    let stored = (!prefs.workspace_set.is_null()).then(|| serde_json::from_value::<WorkspaceSet<String>>(prefs.workspace_set.clone()).ok()).flatten();
    let moved = match stored {
        Some(stored) => {
            set.saved = stored.saved;
            set.locked = stored.locked;
            set.edited = stored.edited;
            if set.find(&stored.current).is_some() {
                set.current = stored.current;
            }
            // A workspace saved before a built-in took its name keeps its id, captures and place as current.
            let renamed = rename_taken_saved(&mut set);
            let options_place = options_place_of(&prefs, &set.current);
            *app.workspaces = Workspaces { set, options_place, ..Default::default() };
            renamed
        }
        None => {
            let moved = migrate(app, &prefs, &mut set);
            let options_place = options_place_of(app.session.prefs(), &set.current);
            *app.workspaces = Workspaces { set, options_place, ..Default::default() };
            moved
        }
    };
    let shared = app.session.prefs().toolbar != ToolbarCustomization::default();
    restore_own_toolbar(app, shared);
    moved
}

/// Whether a built-in workspace has `name` as its name, title or id, in any case; the names the framework refuses to save.
fn builtin_name(set: &WorkspaceSet<String>, name: &str) -> bool {
    let same = |other: &str| other.to_lowercase() == name.trim().to_lowercase();
    set.builtin.iter().any(|w| same(&w.name) || same(w.title()) || same(&w.id))
}

/// Whether `name` is a built-in's, a saved workspace other than `except` has it, or it is one of `reserved`, the names
/// of workspaces not yet in the set.
fn name_taken(set: &WorkspaceSet<String>, name: &str, except: &str, reserved: &[&str]) -> bool {
    let same = |other: &str| other.trim().to_lowercase() == name.trim().to_lowercase();
    builtin_name(set, name) || set.saved.iter().any(|w| w.id != except && same(&w.name)) || reserved.iter().any(|other| same(other))
}

/// `name` when it is free for a workspace saved under `except`, else `name (2)`, `name (3)`, and so on. `reserved`
/// holds the names of workspaces still to be added to the set, which a new name must not take either.
fn free_saved_name(set: &WorkspaceSet<String>, name: &str, except: &str, reserved: &[&str]) -> String {
    let mut candidate = name.to_owned();
    let mut n = 2_u32;
    while name_taken(set, &candidate, except, reserved) {
        candidate = format!("{name} ({n})");
        n += 1;
    }
    candidate
}

/// Gives each saved workspace whose name a built-in has taken a free one; true when one was renamed. The framework
/// refuses to save over or select by a built-in's name, so the saved one would be out of reach by name.
fn rename_taken_saved(set: &mut WorkspaceSet<String>) -> bool {
    let mut renamed = false;
    for i in 0..set.saved.len() {
        let (id, name) = (set.saved[i].id.clone(), set.saved[i].name.clone());
        if !builtin_name(set, &name) {
            continue;
        }
        let free = free_saved_name(set, name.trim(), &id, &[]);
        set.saved[i].name = free;
        renamed = true;
    }
    renamed
}

/// The toolbar kept for workspace `id`; `None` when nothing is kept or it does not read.
fn kept_toolbar(prefs: &Preferences, id: &str) -> Option<ToolbarCustomization> {
    let kept = prefs.workspace_extras.get(id)?.get(TOOLBAR_KEY)?;
    serde_json::from_value(kept.clone()).ok()
}

/// Shows the toolbar of the current workspace when it has one of its own and the live one is not it. Every save keeps
/// the two in step ([`sync_own_toolbar`]), so another live toolbar came from elsewhere: the default one from Reset
/// Preferences On Quit, any other from another window or an earlier build in a workspace that uses the shared toolbar.
/// `shared` says that the live one is such a shared toolbar; it then waits under [`SHARED_TOOLBAR`]. A workspace with
/// nothing kept (saved by a build that did not keep it) gets its own toolbar in place of the default one.
fn restore_own_toolbar(app: &mut PhotocraftApp, shared: bool) {
    let id = app.workspaces.set.current.clone();
    let Some(own) = own_toolbar(&id) else { return };
    let prefs = app.session.prefs();
    match kept_toolbar(prefs, &id) {
        Some(kept) if kept != prefs.toolbar => app.session.prefs.edit(|p| {
            let live = std::mem::replace(&mut p.toolbar, kept);
            if shared || !p.workspace_extras.contains_key(SHARED_TOOLBAR) {
                p.workspace_extras.insert(SHARED_TOOLBAR.to_owned(), serde_json::to_value(live).unwrap_or_default());
            }
        }),
        None if prefs.toolbar == ToolbarCustomization::default() => app.session.prefs.edit(|p| p.toolbar = own),
        _ => {}
    }
}

/// Puts the toolbars right after a save merged another window's preferences, which can be in another workspace: this
/// window stays in its own, so the merged live toolbar may belong to a workspace that is not current here. `before` is
/// the live toolbar before the merge.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn settle_merged_toolbar(app: &mut PhotocraftApp, before: ToolbarCustomization) {
    let current = &app.workspaces.set.current;
    let prefs = app.session.prefs();
    let changed = prefs.toolbar != before;
    if own_toolbar(current).is_some() {
        // Another window deleted this workspace and what was kept for it: it keeps its toolbar until it is left.
        if kept_toolbar(prefs, current).is_none() {
            let current = current.clone();
            set_extra(app, current, TOOLBAR_KEY, serde_json::to_value(&before).unwrap_or_default());
        }
        restore_own_toolbar(app, changed);
        return;
    }
    let foreign = changed && BUILTIN.iter().any(|(id, _)| own_toolbar(id).is_some() && kept_toolbar(prefs, id).as_ref() == Some(&prefs.toolbar));
    // A workspace that captured its toolbar leaves the shared one waiting; any other shows it.
    let shows_shared = !app.workspaces.set.find(current).is_some_and(|w| w.keeps.toolbar);
    let waiting = shows_shared && prefs.workspace_extras.contains_key(SHARED_TOOLBAR);
    if !foreign && !waiting {
        return;
    }
    app.session.prefs.edit(|p| {
        let shared = if waiting { p.workspace_extras.remove(SHARED_TOOLBAR) } else { None };
        if foreign {
            p.toolbar = shared.and_then(|value| serde_json::from_value(value).ok()).unwrap_or(before);
        }
    });
}

/// Keeps the toolbar of the current workspace in step with the live one while the workspace has a toolbar of its own,
/// so that [`restore_own_toolbar`] can tell a toolbar from elsewhere from one the user chose. Runs every frame
/// before the preferences are saved, and in each immediate save, the one at exit included, which comes before Reset
/// Preferences On Quit takes the toolbar away.
pub(crate) fn sync_own_toolbar(app: &mut PhotocraftApp) {
    let current = app.workspaces.set.current.clone();
    if own_toolbar(&current).is_none() {
        return;
    }
    let toolbar = serde_json::to_value(&app.session.prefs().toolbar).unwrap_or_default();
    set_extra(app, current, TOOLBAR_KEY, toolbar);
}

/// The options bar's place workspace `id` keeps; docked at the top when it keeps none or one that does not read.
fn options_place_of(prefs: &Preferences, id: &str) -> OptionsBarPlace {
    let stored = prefs.workspace_extras.get(id).and_then(|extras| extras.get(OPTIONS_BAR)).cloned();
    let place = stored.and_then(|value| serde_json::from_value::<OptionsBarPlace>(value).ok()).unwrap_or_default();
    // Only the top edge docks the bar; a non-finite corner counts as none.
    let at = place.at.filter(|at| at.iter().all(|coordinate| coordinate.is_finite()));
    OptionsBarPlace::new(false, place.floating, at)
}

/// Writes `place` as the current workspace's options bar place, live and in its extras, and returns it. The one writer
/// of the place: a grip drop, the two commands and Reset Workspace end here. Lock Workspace refuses pulling a docked
/// bar out; a floating bar still moves and docks under the lock. Only the top edge docks the bar, and a non-finite
/// corner is dropped.
pub(crate) fn set_options_place(app: &mut PhotocraftApp, place: OptionsBarPlace) -> Result<OptionsBarPlace, String> {
    let held = app.workspaces.options_place;
    if app.workspaces.set.locked && place.floating && !held.floating {
        return Err(tl!("The options bar cannot be undocked while the workspace is locked.").to_owned());
    }
    let at = place.at.filter(|at| at.iter().all(|coordinate| coordinate.is_finite()));
    let place = OptionsBarPlace::new(false, place.floating, at);
    if place != held {
        app.workspaces.options_place = place;
    }
    let current = app.workspaces.set.current.clone();
    set_extra(app, current, OPTIONS_BAR, serde_json::to_value(place).unwrap_or_default());
    Ok(place)
}

/// Writes `value` under `key` in the extras of workspace `id`, when it differs from the stored one.
fn set_extra(app: &mut PhotocraftApp, id: String, key: &str, value: Value) {
    if app.session.prefs().workspace_extras.get(&id).and_then(|extras| extras.get(key)) == Some(&value) {
        return;
    }
    app.session.prefs.edit(|p| {
        let extras = p.workspace_extras.entry(id).or_insert_with(|| Value::Object(Map::new()));
        if !extras.is_object() {
            *extras = Value::Object(Map::new());
        }
        if let Some(extras) = extras.as_object_mut() {
            extras.insert(key.to_owned(), value);
        }
    });
}

/// Whether workspace `id` was left or saved with its options bar showing; true when it keeps nothing that reads.
fn options_shown_of(prefs: &Preferences, id: &str) -> bool {
    prefs.workspace_extras.get(id).and_then(|extras| extras.get(OPTIONS_BAR_SHOWN)).and_then(Value::as_bool).unwrap_or(true)
}

/// Remembers for workspace `id`, which is being left, whether the options bar shows.
fn keep_options_shown(app: &mut PhotocraftApp, id: String) {
    let shown = app.ui.panels.options_bar;
    if options_shown_of(app.session.prefs(), &id) != shown {
        set_extra(app, id, OPTIONS_BAR_SHOWN, Value::Bool(shown));
    }
}

/// The options bar's place as `ui.inspect` and the commands report it: docked or floating, and the floating bar's
/// top-left corner relative to the document area (null while it was never moved).
pub(crate) fn options_place_json(place: OptionsBarPlace) -> Value {
    json!({"floating": place.floating, "at": place.at})
}

/// `window.optionsBar.float {x?, y?}`: floats the options bar with its top-left corner at `x`, `y` in the document area,
/// or where it last floated when they are not given.
fn float_options_bar(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    let coordinate = |key: &str| -> Result<Option<f32>, String> {
        match params.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => value.as_f64().map(|v| v as f32).filter(|v| v.is_finite()).map(Some).ok_or_else(|| format!("`{key}` must be a finite number")),
        }
    };
    let at = match (coordinate("x")?, coordinate("y")?) {
        (Some(x), Some(y)) => Some([x, y]),
        (None, None) => app.workspaces.options_place.at,
        _ => return Err("pass both `x` and `y`, or neither".to_owned()),
    };
    let place = set_options_place(app, OptionsBarPlace::new(false, true, at))?;
    Ok(options_place_json(place))
}

/// `window.optionsBar.dock`: docks the options bar under the menu bar; the floating corner is kept for the next float.
fn dock_options_bar(app: &mut PhotocraftApp) -> Result<Value, String> {
    let held = app.workspaces.options_place;
    let place = set_options_place(app, OptionsBarPlace::new(false, false, held.at))?;
    Ok(options_place_json(place))
}

/// The one-time move of the earlier format into `set`; true when something moved.
fn migrate(app: &mut PhotocraftApp, prefs: &Preferences, set: &mut WorkspaceSet<String>) -> bool {
    let current = prefs.panel_layout.get("workspace").and_then(Value::as_str).map(str::to_owned);
    if prefs.workspaces.is_empty() && !prefs.workspace_locked && current.is_none() {
        return false;
    }
    let mut extras = std::collections::BTreeMap::new();
    let mut renamed: Vec<(String, String)> = Vec::new();
    for (name, entry) in &prefs.workspaces {
        // The old entry's layout loads through the dock's own one-time move, into the live workspace and out again.
        let live = app.ui.docking.clone();
        panel_docking::load(app, entry);
        let layout = std::mem::replace(&mut app.ui.docking, live);
        let has = |key: &str| entry.get(key).is_some();
        let keeps = WorkspaceKeeps::new(has("shortcuts"), has("menus"), has("toolbar"));
        // A name a built-in has taken since is saved under a free one; the current workspace's name still finds it.
        // The names of the entries not yet moved, and of those already moved, are kept out of reach of the new name.
        let saved_name = if builtin_name(set, name) {
            let others: Vec<&str> = prefs.workspaces.keys().filter(|other| *other != name).map(String::as_str).collect();
            free_saved_name(set, name.trim(), "", &others)
        } else {
            name.clone()
        };
        let Ok(id) = set.save(&saved_name, std::sync::Arc::unwrap_or_clone(layout), WorkspaceChrome::default(), keeps) else { continue };
        if saved_name != *name {
            renamed.push((name.clone(), id.clone()));
        }
        let captured: Map<String, Value> = EXTRAS.iter().filter_map(|key| entry.get(*key).map(|value| ((*key).to_owned(), value.clone()))).collect();
        if !captured.is_empty() {
            extras.insert(id, Value::Object(captured));
        }
    }
    set.locked = prefs.workspace_locked;
    // A name an entry was renamed from can only have been that entry's: no built-in had it when it was saved.
    set.current = current
        .and_then(|name| {
            let moved = renamed.iter().find(|(old, _)| *old == name).map(|(_, id)| id.clone());
            moved.or_else(|| set.builtin.iter().chain(&set.saved).find(|w| w.name == name).map(|w| w.id.clone()))
        })
        .unwrap_or_else(|| ESSENTIALS.to_owned());
    app.session.prefs.edit(|p| {
        p.workspace_extras.extend(extras);
        p.workspaces.clear();
        p.workspace_locked = false;
    });
    true
}

/// Writes the set and the deleted built-in workspaces to the preferences: every change of either ends here. Besides it,
/// only [`forget_deleted`] takes layouts out of the stored set, and [`restore_defaults`] clears the stored deletions.
fn store(app: &mut PhotocraftApp) {
    forget_deleted(app);
    let value = serde_json::to_value(&app.workspaces.set).unwrap_or_default();
    let ids: Vec<String> = app.workspaces.set.builtin.iter().map(|w| w.id.clone()).collect();
    let deleted = app.workspaces.deleted_builtin.clone();
    app.session.prefs.edit(|p| {
        p.workspace_set = value;
        // Ids of no built-in stay: a newer version sharing these settings can have more of them.
        p.deleted_workspaces.retain(|id, _| !ids.contains(id));
        p.deleted_workspaces.extend(deleted.into_iter().map(|id| (id, true)));
    });
}

/// What `keeps` names, read from the preferences.
fn captured(prefs: &Preferences, keeps: WorkspaceKeeps) -> Map<String, Value> {
    let mut out = Map::new();
    if keeps.shortcuts {
        out.insert("shortcuts".into(), json!(prefs.shortcuts));
        out.insert("alternateShortcuts".into(), json!(prefs.alternate_shortcuts));
    }
    if keeps.menus {
        out.insert("menus".into(), serde_json::to_value(&prefs.menus).unwrap_or_default());
    }
    if keeps.toolbar {
        out.insert("toolbar".into(), serde_json::to_value(&prefs.toolbar).unwrap_or_default());
    }
    out
}

/// Restores the captured shortcuts, menus and toolbar of workspace `id`, as far as its keeps name them.
fn restore_extras(app: &mut PhotocraftApp, id: &str) {
    let Some(keeps) = app.workspaces.set.find(id).map(|w| w.keeps) else { return };
    let Some(extras) = app.session.prefs().workspace_extras.get(id).cloned() else { return };
    let take = |key: &str, on: bool| on.then(|| extras.get(key).cloned()).flatten();
    let (shortcuts, menus, toolbar) = (take("shortcuts", keeps.shortcuts), take("menus", keeps.menus), take("toolbar", keeps.toolbar));
    // Saved with the main keys; a workspace without them leaves the further keys alone.
    let alternates = take("alternateShortcuts", keeps.shortcuts);
    app.session.prefs.edit(|p| {
        if let Some(v) = shortcuts.and_then(|v| serde_json::from_value(v).ok()) {
            p.shortcuts = v;
        }
        if let Some(v) = alternates.and_then(|v| serde_json::from_value(v).ok()) {
            p.alternate_shortcuts = v;
        }
        if let Some(v) = menus.and_then(|v| serde_json::from_value(v).ok()) {
            p.menus = v;
        }
        if let Some(v) = toolbar.and_then(|v| serde_json::from_value(v).ok()) {
            p.toolbar = v;
        }
    });
}

/// The toolbar the built-in workspace `id` brings along: its slots, and every other tool in Extra Tools, grouped as in
/// the default toolbar. `None` for a workspace that uses the shared toolbar or captured one.
fn own_toolbar(id: &str) -> Option<ToolbarCustomization> {
    let slots = match id {
        "coreTools" => CORE_TOOLS_TOOLBAR,
        _ => return None,
    };
    let names = |tools: &[&str]| -> Vec<String> { tools.iter().map(|tool| (*tool).to_owned()).collect() };
    let extras = DEFAULT_TOOLBAR.iter().map(|group| group.iter().copied().filter(|tool| !slots.iter().any(|slot| slot.contains(tool))).collect::<Vec<_>>());
    Some(ToolbarCustomization {
        toolbar: Some(slots.iter().map(|slot| names(slot)).collect()),
        extras: Some(extras.filter(|group| !group.is_empty()).map(|group| names(&group)).collect()),
        ..ToolbarCustomization::default()
    })
}

/// Switches the toolbar from workspace `left` to workspace `id`, which is current now. A built-in workspace with its
/// own toolbar shows it as it was left; the shared toolbar waits under [`SHARED_TOOLBAR`] and comes back with the next
/// workspace that neither has nor captured a toolbar. A captured one is [`restore_extras`]' part.
fn switch_toolbar(app: &mut PhotocraftApp, left: &str, id: &str) {
    if left == id {
        return;
    }
    let leaves_own = own_toolbar(left).is_some();
    if leaves_own {
        let toolbar = serde_json::to_value(&app.session.prefs().toolbar).unwrap_or_default();
        set_extra(app, left.to_owned(), TOOLBAR_KEY, toolbar);
    }
    let read = |value: &Value| serde_json::from_value::<ToolbarCustomization>(value.clone()).ok();
    if let Some(own) = own_toolbar(id) {
        let stored = app.session.prefs().workspace_extras.get(id).and_then(|extras| extras.get(TOOLBAR_KEY)).and_then(read);
        app.session.prefs.edit(|p| {
            let shared = std::mem::replace(&mut p.toolbar, stored.unwrap_or(own));
            // A toolbar waiting already is the shared one: the live one came from a captured workspace.
            if !leaves_own && !p.workspace_extras.contains_key(SHARED_TOOLBAR) {
                p.workspace_extras.insert(SHARED_TOOLBAR.to_owned(), serde_json::to_value(shared).unwrap_or_default());
            }
        });
    } else if !app.workspaces.set.find(id).is_some_and(|w| w.keeps.toolbar) && app.session.prefs().workspace_extras.contains_key(SHARED_TOOLBAR) {
        app.session.prefs.edit(|p| {
            if let Some(shared) = p.workspace_extras.remove(SHARED_TOOLBAR) {
                p.toolbar = read(&shared).unwrap_or_default();
            }
        });
    }
}

/// Makes workspace `id` current: its layout replaces the live one, its captured extras are restored, the dock's
/// layout is remembered. The host's chrome flags (menu bar, rail) stay as the host has them. A built-in workspace
/// takes the toolbar's current width in tool columns over (#13045); a saved one keeps its own.
pub fn select(app: &mut PhotocraftApp, id: &str) -> Result<(), String> {
    if app.workspaces.is_hidden(id) {
        return Err(tl!("This workspace was deleted. Restore Default Workspaces in Preferences › Workspace brings it back.").to_owned());
    }
    let toolbar_steps = toolbar_steps(&app.ui.docking);
    let locked = app.workspaces.set.locked;
    let left = app.workspaces.set.current.clone();
    let before = app.ui.docking.clone();
    app.workspaces.set.select(id, std::sync::Arc::make_mut(&mut app.ui.docking)).map_err(refused)?;
    if let Some(steps) = toolbar_steps.filter(|_| app.workspaces.set.builtin.iter().any(|w| w.id == id)) {
        let action = craft::behavior::dock::Action::set_column_steps(crate::panels::registry::TOOLBAR.to_owned(), steps);
        // A workspace whose toolbar is closed or not in a column keeps its own toolbar.
        let _ = std::sync::Arc::make_mut(&mut app.ui.docking).apply(action, locked, |panel: &String| crate::panels::registry::permissions(panel));
    }
    switch_toolbar(app, &left, id);
    panel_docking::keep_layers_name(app, before);
    restore_extras(app, id);
    // Each workspace has its own options bar, shown or hidden and at its own place, whatever it captures.
    keep_options_shown(app, left);
    app.ui.panels.options_bar = options_shown_of(app.session.prefs(), id);
    let options_place = options_place_of(app.session.prefs(), id);
    if app.workspaces.options_place != options_place {
        app.workspaces.options_place = options_place;
    }
    crate::dock::persist(app);
    store(app);
    Ok(())
}

/// The toolbar's width in tool columns: the steps of its column; `None` while it is closed or has no column.
fn toolbar_steps(docking: &craft::behavior::dock::Workspace<String>) -> Option<u16> {
    let layout = docking.layout();
    layout.place(&crate::panels::registry::TOOLBAR.to_owned()).and_then(|place| layout.column(&place)).and_then(|column| column.steps)
}

/// Saves the live layout under `name` and makes it current; no extras are captured. Returns its id.
pub fn save(app: &mut PhotocraftApp, name: &str) -> Result<String, String> {
    save_keeping(app, name, WorkspaceKeeps::new(false, false, false))
}

fn save_keeping(app: &mut PhotocraftApp, name: &str, keeps: WorkspaceKeeps) -> Result<String, String> {
    let live = craft::behavior::dock::Workspace::clone(&app.ui.docking);
    let left = app.workspaces.set.current.clone();
    let id = app.workspaces.set.save(name, live, WorkspaceChrome::default(), keeps).map_err(refused)?;
    keep_options_shown(app, left.clone());
    let mut extras = captured(app.session.prefs(), keeps);
    // The new workspace takes the live options bar, its place and whether it shows, with the live layout.
    let options_place = app.workspaces.options_place;
    if options_place != OptionsBarPlace::default() {
        extras.insert(OPTIONS_BAR.to_owned(), serde_json::to_value(options_place).unwrap_or_default());
    }
    if !app.ui.panels.options_bar {
        extras.insert(OPTIONS_BAR_SHOWN.to_owned(), Value::Bool(false));
    }
    app.session.prefs.edit(|p| {
        if extras.is_empty() {
            p.workspace_extras.remove(&id);
        } else {
            p.workspace_extras.insert(id.clone(), Value::Object(extras));
        }
    });
    // A workspace saved from Core Tools without its toolbar uses the shared one.
    switch_toolbar(app, &left, &id);
    store(app);
    Ok(id)
}

/// Deletes the workspace named `name` (any case): a saved one, else a built-in one, which also answers to its id.
pub fn delete(app: &mut PhotocraftApp, name: &str) -> Result<(), String> {
    let wanted = name.trim().to_lowercase();
    let named = |w: &&NamedWorkspace<String>| w.name.to_lowercase() == wanted;
    let saved = app.workspaces.set.saved.iter().find(named);
    let found = saved.or_else(|| app.workspaces.listed_builtin().find(|w| named(w) || w.id.to_lowercase() == wanted));
    let id = found.map(|w| w.id.clone()).ok_or_else(|| format!("no workspace \"{name}\""))?;
    delete_id(app, &id)
}

/// Deletes workspace `id` with what it captured and its changed layout. A built-in one is only taken off the lists; it
/// comes back with its original layout.
fn delete_id(app: &mut PhotocraftApp, id: &str) -> Result<(), String> {
    if app.workspaces.listed_builtin().any(|w| w.id == id) {
        if app.workspaces.set.current == id {
            return Err(refused(WorkspaceError::CurrentCannotBeDeleted));
        }
        // `store` drops its changed layout.
        app.workspaces.deleted_builtin.push(id.to_owned());
    } else {
        app.workspaces.set.delete(id).map_err(refused)?;
    }
    app.session.prefs.edit(|p| {
        p.workspace_extras.remove(id);
    });
    store(app);
    Ok(())
}

/// `workspace.restoreDefaults`: lists every deleted built-in workspace again and replies with their ids. The saved
/// workspaces, the current one and changed layouts stay as they are, also what another instance saved that this one has
/// not adopted.
fn restore_defaults(app: &mut PhotocraftApp, params: &Value) -> Result<Value, String> {
    if !(params.is_null() || params.as_object().is_some_and(Map::is_empty)) {
        return Err(format!("`{RESTORE_DEFAULTS}` takes no parameters"));
    }
    if app.session.prefs().deleted_workspaces.is_empty() && app.workspaces.deleted_builtin.is_empty() {
        return Ok(json!({"restored": []}));
    }
    app.session.prefs.edit(|p| p.deleted_workspaces.clear());
    let restored = std::mem::take(&mut app.workspaces.deleted_builtin);
    // No `store`: the stored set can hold saved workspaces that another instance's save merged in and this one's live
    // set lacks, which writing the live set would drop. Nothing of the set changes here.
    Ok(json!({"restored": restored}))
}

/// The Restore Default Workspaces button: runs the command and says that it is done, over the Preferences window
/// `window` while that is open.
pub(crate) fn restore_defaults_clicked(app: &mut PhotocraftApp, ctx: &egui::Context, window: Option<DialogId>) {
    let message = match crate::menus::invoke(app, ctx, RESTORE_DEFAULTS, json!({})) {
        Ok(_) => tl!("Every built-in workspace is available again.").to_owned(),
        Err(error) => error,
    };
    crate::dialogs::alerts::show_under(app, Alert::new(tl!("Preferences"), message), window);
}

/// The question Delete Workspace… asks before it deletes a workspace.
pub(crate) struct DeleteAsk {
    id: String,
}

/// Opens Delete Workspace… with `chosen` picked, else on the first workspace it can delete; a message when there is
/// none.
fn open_delete(app: &mut PhotocraftApp, chosen: Option<&str>) -> DialogId {
    let set = app.workspaces.deletable();
    if set.saved.iter().all(|w| w.id == set.current) {
        return crate::dialogs::alerts::alert(app, tl!("There are no workspaces to delete. The current workspace cannot be deleted."));
    }
    let mut dialog = HostedDeleteWorkspace::new(&set);
    if let Some(chosen) = chosen {
        // Refused when it is gone meanwhile; the dialog then starts as it always does.
        let _ = dialog.set_json_field(app.ctx(), "name", json!(chosen));
    }
    app.framework.dialogs.open(dialog)
}

/// Asks before workspace `id` is deleted.
fn ask_delete(app: &mut PhotocraftApp, id: String) {
    let name = app.workspaces.set.find(&id).map(|w| w.name.clone()).unwrap_or_default();
    let question = if app.workspaces.listed_builtin().any(|w| w.id == id) {
        tl!("Delete the workspace “{name}”? Changes to its layout are discarded. Restore Default Workspaces in Preferences › Workspace brings it back.")
    } else {
        tl!("Delete the workspace “{name}”? This cannot be undone.")
    };
    let prompt = StandardPrompt::custom(crate::i18n::fmt(question, &[("name", &name)]))
        .title(tl!("Delete Workspace").to_owned())
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .tag(DeleteAsk { id: id.clone() });
    if crate::dialogs::alerts::open_prompt(app, prompt).is_err() {
        open_delete(app, Some(&id));
        crate::dialogs::alerts::report_error(app, tl!("Answer the open question first."));
    }
}

/// The name New Workspace opens with: "Untitled-1", or the first numbered one no workspace has.
fn untitled(set: &WorkspaceSet<String>) -> String {
    let base = tl!("Untitled");
    (1..).map(|n| format!("{base}-{n}")).find(|name| matches!(set.check_name(name), Ok((_, None)))).unwrap_or_default()
}

/// The question New Workspace… asks before it replaces the saved workspace that has the name. Holds the dialog's answer.
pub(crate) struct ReplaceAsk(NewWorkspace);

/// Opens New Workspace… with `value` filled in.
fn open_new(app: &mut PhotocraftApp, value: NewWorkspace) -> DialogId {
    let dialog = HostedNewWorkspace::new(&app.workspaces.set).offered(WorkspaceKeeps::new(true, true, true)).value(value);
    app.framework.dialogs.open(dialog)
}

/// Whether saving under `name` would replace a saved workspace.
pub(crate) fn replaces_saved(app: &PhotocraftApp, name: &str) -> bool {
    matches!(app.workspaces.set.check_name(name), Ok((_, Some(_))))
}

/// Asks before `workspace` replaces the saved workspace of that name. With another question open the dialog comes back.
fn ask_replace(app: &mut PhotocraftApp, workspace: NewWorkspace) {
    let question = crate::i18n::fmt(tl!("Replace the saved workspace “{name}”? This cannot be undone."), &[("name", workspace.name.trim())]);
    let prompt = StandardPrompt::custom(question)
        .title(tl!("New Workspace").to_owned())
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .tag(ReplaceAsk(workspace.clone()));
    if crate::dialogs::alerts::open_prompt(app, prompt).is_err() {
        open_new(app, workspace);
        crate::dialogs::alerts::report_error(app, tl!("Answer the open question first."));
    }
}

/// The id of the workspace the open question `id` asks about, which may be deleted by now; `None` for another dialog.
fn asked_about(app: &PhotocraftApp, id: DialogId) -> Option<&str> {
    let ask = crate::dialogs::alerts::prompt_tag::<DeleteAsk>(app)?;
    (crate::dialogs::alerts::prompt_tagged::<DeleteAsk>(app) == Some(id)).then_some(ask.id.as_str())
}

/// The command and params Yes on the open question `id` is judged as by the automation policy; `None` for another
/// dialog.
pub(crate) fn delete_question_command(app: &PhotocraftApp, id: DialogId) -> Option<(String, Value)> {
    let asked = app.workspaces.set.find(asked_about(app, id)?);
    asked.map(|w| ("window.workspace.deleteWorkspace".to_owned(), json!({"name": w.name})))
}

/// Why Yes on the open question `id` cannot delete its workspace now. The control channel refuses the answer with it.
/// `None` for another dialog.
pub(crate) fn delete_question_refusal(app: &PhotocraftApp, id: DialogId) -> Option<String> {
    not_deletable(app, asked_about(app, id)?)
}

/// Why the workspace named `name`, chosen in an open Delete Workspace…, cannot be deleted now. The control channel
/// refuses its OK with it.
pub(crate) fn delete_choice_refusal(app: &PhotocraftApp, name: &str) -> Option<String> {
    let set = &app.workspaces.set;
    let id = set.saved.iter().chain(&set.builtin).find(|w| w.name == name).map_or("", |w| w.id.as_str());
    not_deletable(app, id)
}

/// Why workspace `id`, picked in a dialog, cannot be deleted any more: it became the current one, or it is deleted.
fn not_deletable(app: &PhotocraftApp, id: &str) -> Option<String> {
    if app.workspaces.set.current == id {
        Some(tl!("The current workspace cannot be deleted.").to_owned())
    } else if app.workspaces.is_hidden(id) || app.workspaces.set.find(id).is_none() {
        Some(tl!("This workspace was already deleted.").to_owned())
    } else {
        None
    }
}

/// Deletes the workspace a dialog picked; a refusal shows in the status.
fn delete_picked(app: &mut PhotocraftApp, id: &str) {
    if let Err(error) = not_deletable(app, id).map_or(Ok(()), Err).and_then(|()| delete_id(app, id)) {
        crate::dialogs::alerts::report_error(app, error);
    }
}

/// The `PROMPTS` row of the question: Yes deletes the workspace, No returns to Delete Workspace… with it still chosen.
/// `false` for another family's answer.
pub(crate) fn answer_delete(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(DeleteAsk { id }) = answer.take_tag::<DeleteAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        open_delete(app, Some(&id));
        return true;
    }
    // A Yes that automation gives with a synthetic key or click is judged as the deletion; a control request is judged
    // before it gets here. Refused, the question is asked again.
    let name = app.workspaces.set.find(&id).map(|w| w.name.clone()).unwrap_or_default();
    if app.automation_input
        && not_deletable(app, &id).is_none()
        && let Some(authorize) = app.services.automation_command.as_ref()
        && let Err(error) = authorize("window.workspace.deleteWorkspace", &json!({"name": name}))
    {
        crate::dialogs::alerts::report_error(app, error.to_string());
        ask_delete(app, id);
        return true;
    }
    delete_picked(app, &id);
    true
}

/// The command and params Yes on the open replace question is judged as by the automation policy; `None` while another
/// question or none is open.
pub(crate) fn replace_question_command(app: &PhotocraftApp) -> Option<(String, Value)> {
    crate::dialogs::alerts::prompt_tag::<ReplaceAsk>(app).map(|ask| replace_command(&ask.0))
}

fn replace_command(workspace: &NewWorkspace) -> (String, Value) {
    let keeps = workspace.keeps;
    let params = json!({"name": workspace.name, "keyboardShortcuts": keeps.shortcuts, "menus": keeps.menus, "toolbar": keeps.toolbar});
    ("window.workspace.newWorkspace".to_owned(), params)
}

/// The `PROMPTS` row of the replace question: Yes saves over the workspace, No returns to New Workspace… with its name
/// and boxes. `false` for another family's answer.
pub(crate) fn answer_replace(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ReplaceAsk(workspace)) = answer.take_tag::<ReplaceAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        open_new(app, workspace);
        return true;
    }
    // A Yes that automation gives with a synthetic key or click is judged here; a control request already was, and
    // answers without `automation_input` set, so it is not judged twice.
    let (command, params) = replace_command(&workspace);
    if app.automation_input
        && let Some(authorize) = app.services.automation_command.as_ref()
        && let Err(error) = authorize(&command, &params)
    {
        crate::dialogs::alerts::report_error(app, error.to_string());
        open_new(app, workspace);
        return true;
    }
    if let Err(error) = save_keeping(app, &workspace.name, workspace.keeps) {
        crate::dialogs::alerts::report_error(app, error);
    }
    true
}

/// Runs a workspace command. New and Delete without a name open their hosted dialog and return its id; Delete with
/// nothing to delete opens a message instead.
pub fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, command: WorkspaceCommands) -> Result<Value, String> {
    let before = app.ui.docking.clone();
    let ask = run_workspace(&mut app.workspaces.set, std::sync::Arc::make_mut(&mut app.ui.docking), command);
    panel_docking::keep_layers_name(app, before);
    match ask {
        Some(WorkspaceAsk::Name) => {
            let mut value = NewWorkspace::default();
            value.name = untitled(&app.workspaces.set);
            let id = open_new(app, value);
            return Ok(json!({"dialog": id.value().to_string()}));
        }
        Some(WorkspaceAsk::Which) => {
            let id = open_delete(app, None);
            return Ok(json!({"dialog": id.value().to_string()}));
        }
        Some(_) | None => {}
    }
    if command == WorkspaceCommands::Reset {
        let current = app.workspaces.set.current.clone();
        restore_extras(app, &current);
        if let Some(own) = own_toolbar(&current) {
            app.session.prefs.edit(|p| p.toolbar = own);
        }
        // The options bar is host chrome rather than a dock panel, so the workspace reset does not
        // restore it with the saved docking layout.
        app.ui.panels.options_bar = true;
        // Reset docks a floating options bar under the menu bar again.
        let held = app.workspaces.options_place;
        if held.floating {
            set_options_place(app, OptionsBarPlace::new(false, false, held.at))?;
        }
        crate::dock::persist(app);
    }
    store(app);
    Ok(if command == WorkspaceCommands::Lock { json!({"locked": app.workspaces.set.locked}) } else { json!({"workspace": app.workspaces.set.current}) })
}

/// Refuses a `name` that is there but is not a string: read as missing, it would open the command's dialog.
fn check_name_type(params: &Value) -> Result<(), String> {
    match params.get("name") {
        Some(name) if !name.is_string() => Err("`name` must be a string".into()),
        _ => Ok(()),
    }
}

/// Refuses a New Workspace field it does not know, a `name` that is not a string and a capture flag that is not a
/// boolean.
fn check_new_params(params: &Value) -> Result<(), String> {
    for (key, value) in params.as_object().into_iter().flatten() {
        match key.as_str() {
            "name" => check_name_type(params)?,
            "keyboardShortcuts" | "menus" | "toolbar" if value.is_boolean() => {}
            "keyboardShortcuts" | "menus" | "toolbar" => return Err(format!("`{key}` must be true or false")),
            _ => return Err(format!("unknown field `{key}`")),
        }
    }
    Ok(())
}

/// Runs the workspace command `command` and says what it did; `None` when it is not a workspace command. New and
/// Delete with a `name` param act on it at once (the control protocol's form); without one they ask. Wrong params of
/// either are refused before anything runs.
pub(crate) fn run_command(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> Option<Result<Value, String>> {
    let parsed = WorkspaceCommands::from_ref(command)?;
    let checked = match parsed {
        WorkspaceCommands::New | WorkspaceCommands::Delete if !(command.params.is_object() || command.params.is_null()) => {
            Err("params must be a JSON object".into())
        }
        WorkspaceCommands::New => check_new_params(&command.params),
        WorkspaceCommands::Delete => check_name_type(&command.params),
        _ => Ok(()),
    };
    if let Err(message) = checked {
        return Some(Err(message));
    }
    let name = command.params.get("name").and_then(Value::as_str).map(str::to_owned);
    let flag = |key: &str| command.params.get(key).and_then(Value::as_bool).unwrap_or(false);
    Some(match (parsed, name) {
        (WorkspaceCommands::New, Some(name)) => {
            let keeps = WorkspaceKeeps::new(flag("keyboardShortcuts"), flag("menus"), flag("toolbar"));
            save_keeping(app, &name, keeps).map(|id| json!({"workspace": id}))
        }
        (WorkspaceCommands::Delete, Some(name)) => delete(app, &name).map(|()| json!({"deleted": name})),
        (parsed, _) => run(app, ctx, parsed),
    })
}

/// The `run` of the workspace command source: a fired `WorkspaceCommands` row or key. A refusal shows in the status.
pub(crate) fn run_fired(app: &mut PhotocraftApp, ctx: &egui::Context, command: &CommandRef) -> bool {
    let Some(result) = run_command(app, ctx, command) else { return false };
    if let Err(message) = result {
        app.ui.status = message;
        app.ui.status_error = true;
    }
    true
}

/// A `TAKERS` row: the answers of the hosted New and Delete Workspace dialogs.
pub fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    while let Some(result) = app.framework.dialogs.take::<HostedNewWorkspace<String>>() {
        let DialogResult::Ok(workspace) = result else { continue };
        if replaces_saved(app, &workspace.name) {
            ask_replace(app, workspace);
        } else {
            // `confirm` refused what `check_name` refuses, so a refusal here has nothing to reopen.
            let _ = save_keeping(app, &workspace.name, workspace.keeps);
        }
    }
    while let Some(result) = app.framework.dialogs.take::<HostedDeleteWorkspace<String>>() {
        if let DialogResult::Ok(id) = result {
            match not_deletable(app, &id) {
                Some(refusal) => crate::dialogs::alerts::report_error(app, refusal),
                None => ask_delete(app, id),
            }
        }
    }
}

/// A row of the options bar's workspace switcher. Each runs the Window › Workspace command of the same row.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SwitcherPick {
    /// Make workspace `id` current (`window.workspace.<id>`).
    Workspace(String),
    /// Reset the current workspace (`workspace.reset`).
    Reset,
    /// New Workspace… (`workspace.new`).
    New,
    /// Delete Workspace… (`workspace.delete`).
    Delete,
}

impl SwitcherPick {
    /// The id of the Window › Workspace command the row runs.
    pub(crate) fn command(&self) -> String {
        match self {
            SwitcherPick::Workspace(id) => format!("window.workspace.{id}"),
            SwitcherPick::Reset => "workspace.reset".into(),
            SwitcherPick::New => "workspace.new".into(),
            SwitcherPick::Delete => "workspace.delete".into(),
        }
    }
}

/// The saved workspaces in the order both workspace lists show them: by name, ignoring case. Display only.
pub(crate) fn saved_by_name(set: &WorkspaceSet<String>) -> Vec<&NamedWorkspace<String>> {
    let mut saved: Vec<&NamedWorkspace<String>> = set.saved.iter().collect();
    saved.sort_by_cached_key(|w| w.name.to_lowercase());
    saved
}

/// The rows of the options bar's workspace switcher: the saved workspaces and a separator, as Window › Workspace lists
/// them, the built-in workspaces sorted by name, then Reset with the current workspace's name, New Workspace… and
/// Delete Workspace…. The current workspace is checked. Lock Workspace and Keyboard Shortcuts stay in the Window menu.
pub(crate) fn switcher_entries(workspaces: &Workspaces) -> Vec<Entry<SwitcherPick>> {
    let set = &workspaces.set;
    let row = |w: &NamedWorkspace<String>| Entry::new(SwitcherPick::Workspace(w.id.clone()), w.name.clone()).checked(set.current == w.id);
    let builtin = workspaces.sorted_builtin();
    let mut rows: Vec<Entry<SwitcherPick>> = saved_by_name(set).into_iter().map(row).collect();
    if !rows.is_empty() && !builtin.is_empty() {
        rows.push(Entry::separator());
    }
    rows.extend(builtin.into_iter().map(row));
    rows.push(Entry::separator());
    let current = set.find(&set.current).map_or("", |w| w.name.as_str());
    rows.push(Entry::new(SwitcherPick::Reset, tl!("Reset {}").replacen("{}", current, 1)));
    rows.push(Entry::new(SwitcherPick::New, tl!("New Workspace…").to_owned()));
    rows.push(Entry::new(SwitcherPick::Delete, tl!("Delete Workspace…").to_owned()));
    rows
}

/// Window › Workspace's reset entry: the English label with the active built-in workspace's name (#27190). `None` for a
/// saved workspace, whose name in the entry was not measured: the entry keeps "Reset Workspace".
pub(crate) fn reset_label(set: &WorkspaceSet<String>) -> Option<String> {
    reset_name(set).map(|name| format!("Reset {name}"))
}

/// The English name of the active workspace when it is a built-in one, which Window › Workspace's reset entry names. The
/// menu translates it when it is built, so a change of language shows in the entry.
pub(crate) fn reset_name(set: &WorkspaceSet<String>) -> Option<&'static str> {
    BUILTIN.iter().find(|(id, _)| *id == set.current).map(|&(_, english)| english)
}

/// The state of each workspace command, for the command source. Reset stays enabled on an unchanged layout, where
/// the shared state would grey it.
pub fn states(app: &PhotocraftApp) -> Vec<(CommandRef, CommandState)> {
    workspace_states(&app.workspaces.set)
        .into_iter()
        .map(|(command, state)| {
            // Delete stays enabled: with nothing to delete, running it says why.
            let state = if matches!(command, WorkspaceCommands::Reset | WorkspaceCommands::Delete) { CommandState::new() } else { state };
            (CommandRef::from(command), state)
        })
        .collect()
}

/// [`states`], derived from the workspaces.
pub fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    crate::app::framework::derived_states(app, name, &app.workspaces, || states(app))
}

// ---------------------------------------------------------------------------------------------------------------
// Menu commands.
// ---------------------------------------------------------------------------------------------------------------

fn no_params(p: &Value) -> bool {
    p.as_object().is_none_or(|o| o.is_empty())
}

/// Whether `key` is the key of one of the shell's parameter dialogs, for the `PARAM_FAMILIES` row.
pub(crate) fn owns_param(key: &str) -> bool {
    [CUSTOM_PAR, DELETE_PAR, PREVIEW32, EXTRAS_OPTIONS].contains(&key)
}

/// A shell parameter dialog's OK: runs its command with the fields; an error goes to the status line.
pub(crate) fn run_param(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    // 32-bit Preview Options showed its values on the document it opened on: OK gives them to that one only.
    let opened_on = crate::dialogs::params::captured(app, &result.key).get("document").and_then(Value::as_u64);
    if result.key == PREVIEW32 && opened_on != app.session.active().map(|st| st.doc.id.0) {
        app.ui.status = "the document the dialog was opened in is no longer the active one".into();
        app.ui.status_error = true;
        return;
    }
    let params = serde_json::to_value(&result.fields).unwrap_or_default();
    if let Err(message) = crate::menus::invoke(app, ctx, &result.key, params) {
        app.ui.status = message;
        app.ui.status_error = true;
    }
}

/// Opens the parameter dialog `key` over `fields`; the reply names its id.
fn open_form(app: &mut PhotocraftApp, key: &'static str, title: &'static str, fields: DialogFields, params: Vec<Param>) -> Result<Value, String> {
    // PLAN: assumed dialogs-w2 `params::open_param(app, key, fields, captured: Value, build) -> DialogId`.
    let build = form_builder(key, title, params);
    // Show Extras Options opens on the active document's own Show flags (#18534): remembered values from
    // another document would load over them, and OK would apply them here.
    let id = if key == EXTRAS_OPTIONS {
        crate::dialogs::params::open_param_unsaved(app, key, fields, Value::Null, build)
    } else if key == PREVIEW32 {
        // 32-bit Preview Options opens on the active document's values and previews on that document (#27387):
        // remembered values would load over the ones the document has, also after Undo.
        let captured = json!({"document": app.session.active().map(|st| st.doc.id.0)});
        crate::dialogs::params::open_param_unsaved(app, key, fields, captured, build)
    } else {
        crate::dialogs::params::open_param(app, key, fields, Value::Null, build)
    };
    Ok(json!({"dialog": id.value().to_string()}))
}

/// The stacked form [`open_form`] shows for `key`.
fn form_builder(key: &'static str, title: &'static str, params: Vec<Param>) -> impl for<'b> Fn(&'b mut DialogFields) -> ParamDialog<'b> + Send + 'static {
    // A dialog is at least as wide as its content needs, but the layer is placed within 0.8 of the window's width: on a
    // narrow window it was placed by that cap, not by its width, and ran past the window's edge, taking OK and Cancel
    // along (#9950). Let it take the window's width, as it does its height.
    move |fields| {
        let mut form = ParamDialog::new(key, tl!(title), params.clone()).values(Bind::bound(fields)).layout(ParamLayout::Stacked);
        if key == EXTRAS_OPTIONS {
            // A click on a box moves the focus to it, so Space and Tab go on from there (#31973).
            form = form.env(|values| {
                values.set(EnterConfirms::new(true));
            });
        }
        // The Preview check box, on at every opening: the canvas shows the form's values while it is on (#27387).
        form = form.previews(key == PREVIEW32);
        form.shaped(move |dialog| {
            let dialog = dialog.overlay(|overlay| overlay.fit(OverlayFit::ContentCapped(ViewportShare::new(1.0, 0.9))));
            // Save Pixel Aspect Ratio stands OK and Cancel beside its fields; the other forms keep them at the foot.
            if key == CUSTOM_PAR { dialog.button_place(ButtonPlace::Side) } else { dialog }
        })
    }
}

fn open_custom_par(app: &mut PhotocraftApp) -> Result<Value, String> {
    let name = tl!("Untitled").to_string();
    let fields = DialogFields::from_pairs([("name", FieldValue::Text(name)), ("ratio", FieldValue::Number(1.0))]);
    // No factor holds OK back: one past the range is its nearest end, and text that is no number is the lowest.
    let factor = ParamKind::number(Some(0.1), Some(10.0), 1.0, 0.1, 3);
    let factor = Param::new("ratio", tl!("Factor:"), factor).refuse_letters().clamp_quietly().unreadable_as(0.1);
    let params = vec![Param::new("name", tl!("Name:"), ParamKind::text("")).select_on_focus(), factor];
    let build = form_builder(CUSTOM_PAR, "Save Pixel Aspect Ratio", params);
    // Unsaved, so every open starts from the defaults, with the name selected to be typed over.
    let id = crate::dialogs::params::open_param_unsaved(app, CUSTOM_PAR, fields, Value::Null, move |fields| build(fields).opens_on_field(true));
    Ok(json!({"dialog": id.value().to_string()}))
}

fn open_extras(app: &mut PhotocraftApp) -> Result<Value, String> {
    app.sync_document_show();
    let show = serde_json::to_value(app.ui.view.show).unwrap_or_default();
    let mut fields = DialogFields::new();
    let mut params = Vec::new();
    for (key, label) in extras_options() {
        let on = show.get(key).and_then(Value::as_bool).unwrap_or(false);
        fields.set(key, FieldValue::Bool(on));
        params.push(Param::new(key, label, ParamKind::bool(on)));
    }
    open_form(app, EXTRAS_OPTIONS, "Show Extras Options", fields, params)
}

fn open_preview32(app: &mut PhotocraftApp) -> Option<Result<Value, String>> {
    let h = app.session.active()?.doc.hdr_preview;
    let method = if h.highlight_compression { "highlightCompression" } else { "exposureGamma" };
    let fields = DialogFields::from_pairs([
        ("method", FieldValue::Text(method.into())),
        ("exposure", FieldValue::Number(f64::from(h.exposure))),
        ("gamma", FieldValue::Number(f64::from(h.gamma))),
    ]);
    let methods =
        vec![("exposureGamma".to_owned(), tl!("Exposure and Gamma").into()), ("highlightCompression".to_owned(), tl!("Highlight Compression").into())];
    let params = vec![
        Param::new("method", tl!("Mode"), ParamKind::choice(methods, Some("exposureGamma".into()))),
        Param::new("exposure", tl!("Exposure:"), ParamKind::range(-20.0, 20.0, 0.0, SliderScale::Linear)).enabled_when("method", "exposureGamma"),
        Param::new("gamma", tl!("Gamma:"), ParamKind::range(0.1, 9.99, 1.0, SliderScale::Linear)).enabled_when("method", "exposureGamma"),
    ];
    Some(open_form(app, PREVIEW32, "32-bit Preview Options", fields, params))
}

/// The open 32-bit Preview Options dialog's values, while its Preview box is on and not held down and `doc` is the
/// document it was opened on. Nothing is written before OK, so Cancel, Escape and Preview off show the document's own.
fn preview32_live(app: &PhotocraftApp, doc: &photocraft_doc::Document) -> Option<HdrPreview> {
    let dialogs = &app.framework.dialogs;
    let dialog = dialogs.stack().ids().filter_map(|id| dialogs.get_by_id::<HostedParamDialog>(id)).find(|dialog| dialog.key() == Some(PREVIEW32))?;
    if !dialog.is_previewing() || dialog.is_comparing() {
        return None;
    }
    let captured = crate::dialogs::params::captured(app, PREVIEW32);
    if captured.get("document").and_then(Value::as_u64) != Some(doc.id.0) {
        return None;
    }
    // The limits and the methods are the command's (`view.thirtyTwoBitPreviewOptions`): the canvas shows what OK gives.
    let fields = dialog.fields();
    let stored = doc.hdr_preview;
    let number = |key: &str| fields.number(key).filter(|v| v.is_finite());
    Some(HdrPreview {
        highlight_compression: match fields.text("method") {
            Some("highlightCompression") => true,
            Some("exposureGamma" | "exposureAndGamma") => false,
            _ => stored.highlight_compression,
        },
        exposure: number("exposure").map_or(stored.exposure, |v| (v as f32).clamp(-20.0, 20.0)),
        gamma: number("gamma").map_or(stored.gamma, |v| (v as f32).clamp(0.1, 9.99)),
    })
}

/// The 32-bit preview the canvas shows for `doc`: the open dialog's values while it previews on this document
/// (#27387), else the document's own; `None` where nothing is adjusted (not 32-bit, Highlight Compression, 0 and 1).
pub(crate) fn preview32_shown(app: &PhotocraftApp, doc: &photocraft_doc::Document) -> Option<HdrPreview> {
    if doc.depth != photocraft_doc::SampleType::F32 {
        return None;
    }
    Some(preview32_live(app, doc).unwrap_or(doc.hdr_preview)).filter(|h| !h.is_identity())
}

/// Changes with the values the open 32-bit Preview Options dialog shows on the active document's canvas, which no
/// input to the canvas changes; `None` while it shows none.
pub(crate) fn preview32_canvas_key(app: &PhotocraftApp) -> Option<(bool, u32, u32)> {
    let h = preview32_live(app, &app.session.active()?.doc)?;
    Some((h.highlight_compression, h.exposure.to_bits(), h.gamma.to_bits()))
}

/// Run a shell command, or open its dialog. `None` when `id` isn't ours.
pub fn menu(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id == PREVIEW32 && no_params(params) {
        return open_preview32(app);
    }
    if !handles(id) {
        return None;
    }
    Some(match id {
        "window.panel.modifierKeys" => {
            let latched = &mut app.ui.shell.latched;
            for (key, slot) in [("shift", &mut latched.shift), ("command", &mut latched.cmd), ("alt", &mut latched.alt)] {
                if let Some(v) = params.get(key).and_then(Value::as_bool) {
                    *slot = v;
                }
            }
            let latched = app.ui.shell.latched;
            let shown = panel_docking::show_panel(app, "modifierKeys", params.get("show").and_then(Value::as_bool));
            shown.map(|visible| json!({"visible": visible, "shift": latched.shift, "command": latched.cmd, "alt": latched.alt}))
        }
        // A saved workspace called "Select" has this command's own id, so its entry arrives here with no params.
        "window.workspace.select"
            if (params.is_null() || params.as_object().is_some_and(Map::is_empty)) && app.workspaces.set.saved.iter().any(|w| w.id == "select") =>
        {
            select(app, "select").map(|()| json!({"workspace": app.workspaces.set.current}))
        }
        "window.workspace.select" => {
            let name = params.get("name").and_then(Value::as_str).ok_or("pass `name`");
            name.map_err(String::from).and_then(|name| {
                let id = app.workspaces.set.builtin.iter().chain(&app.workspaces.set.saved).find(|w| w.name == name || w.id == name).map(|w| w.id.clone());
                let id = id.ok_or_else(|| format!("no workspace \"{name}\""))?;
                select(app, &id)?;
                Ok(json!({"workspace": name}))
            })
        }
        FLOAT_OPTIONS_BAR => float_options_bar(app, params),
        DOCK_OPTIONS_BAR => dock_options_bar(app),
        RESTORE_DEFAULTS => restore_defaults(app, params),
        CUSTOM_PAR if no_params(params) => open_custom_par(app),
        CUSTOM_PAR => custom_par(app, params),
        // Greyed with no document, as the rest of the submenu; the list it edits is every document's.
        DELETE_PAR if app.session.active().is_none() => Err(tl!("No document is open.").into()),
        DELETE_PAR if no_params(params) => open_delete_par(app),
        DELETE_PAR => delete_par(app, params),
        id if saved_par_name(id).is_some() => {
            // The id alone counts, not a name: a shortcut of a deleted entry must not select another ratio.
            let entry = pixel_aspect_entries(app).into_iter().find(|entry| entry.command == id);
            entry.map(|entry| select_par(app, entry)).ok_or_else(|| format!("no pixel aspect ratio has the menu id \"{id}\""))
        }
        // Only no params at all asks; anything else must name a mode.
        RESET_PAR if params.is_null() || params.as_object().is_some_and(Map::is_empty) => open_reset_par(app),
        RESET_PAR => reset_par(app, params),
        EXTRAS_OPTIONS if no_params(params) => open_extras(app),
        EXTRAS_OPTIONS => {
            app.sync_document_show();
            let mut show = serde_json::to_value(app.ui.view.show).unwrap_or_default();
            if let (Some(o), Some(p)) = (show.as_object_mut(), params.as_object()) {
                for (k, v) in p {
                    if !o.contains_key(k) || !v.is_boolean() {
                        return Some(Err(format!("unknown Show item `{k}` ({})", o.keys().cloned().collect::<Vec<_>>().join("|"))));
                    }
                    o.insert(k.clone(), v.clone());
                }
            }
            app.ui.view.show = serde_json::from_value(show.clone()).map_err(|e| e.to_string()).ok()?;
            if let Some(p) = params.as_object() {
                if p.contains_key("smart_guides") {
                    app.ui.document_show.defaults.smart_guides = app.ui.view.show.smart_guides;
                }
                if p.contains_key("canvas_guides") {
                    app.ui.document_show.defaults.canvas_guides = app.ui.view.show.canvas_guides;
                }
                if p.contains_key("artboard_guides") {
                    app.ui.document_show.defaults.artboard_guides = app.ui.view.show.artboard_guides;
                }
                if p.contains_key("canvas_guides") || p.contains_key("artboard_guides") {
                    app.ui.extras.guides = app.ui.view.show.canvas_guides || app.ui.view.show.artboard_guides;
                }
            }
            Ok(show)
        }
        _ => return None,
    })
}

/// The saved ratio a `{name, ratio}` request names, or why it names none.
fn parse_custom_par(p: &Value) -> Result<CustomPar, String> {
    // An empty name is a name; one of only spaces is refused.
    let name = p.get("name").and_then(Value::as_str).filter(|n| n.is_empty() || !n.trim().is_empty()).ok_or("pass `name`")?.trim().to_string();
    let ratio = p.get("ratio").and_then(Value::as_f64).ok_or("pass `ratio`")? as f32;
    if !(0.1..=10.0).contains(&ratio) {
        return Err("the ratio must be between 0.100 and 10.000".into());
    }
    Ok(CustomPar { name, ratio, id: None })
}

/// Judges a shell parameter dialog's OK before it closes: the Custom Pixel Aspect Ratio needs a ratio in range.
pub(crate) fn check_param(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), craft::ui::runtime::env::Label> {
    let fields = serde_json::to_value(&result.fields).unwrap_or_default();
    if result.key == CUSTOM_PAR {
        parse_custom_par(&fields).map_err(craft::ui::runtime::env::Label::from)?;
    }
    if result.key == DELETE_PAR {
        deletable_par(app, &fields).map_err(craft::ui::runtime::env::Label::from)?;
    }
    Ok(())
}

/// Custom Pixel Aspect Ratio: `{name, ratio}` saves ([`save_par`]) and selects, a factor of 1 as Square; `{delete: name}`
/// removes (a view that uses it keeps its ratio, as Delete Pixel Aspect Ratio does); `{select: name}` selects. Both take
/// the name or the [`ParEntry::key`] of an entry the user named, a renamed factory one included; a name counts before a
/// key, one that several entries have is refused, and `byKey: true` reads the string as a key only, so no name hides an
/// entry.
fn custom_par(app: &mut PhotocraftApp, p: &Value) -> Result<Value, String> {
    let by_key = p.get("byKey").map_or(Ok(false), |v| v.as_bool().ok_or("`byKey` must be true or false"))?;
    let named = |app: &PhotocraftApp, n: &str| {
        let entries = pixel_aspect_entries(app);
        let keyed = || entries.iter().find(|e| e.saved.is_some() && e.key == n);
        if by_key {
            return keyed().cloned().ok_or_else(|| format!("no custom pixel aspect ratio has the key \"{n}\""));
        }
        // A name wins, as it did before keys were taken: a ratio named `saved.Cinema` is that one, not the key of
        // `Cinema`. One that several entries have is refused even when it is a key too: it may have meant either.
        let by_name = saved_par(&entries, n).map_err(|refused| format!("{refused} with \"byKey\": true"))?;
        by_name.or_else(keyed).cloned().ok_or_else(|| format!("no custom pixel aspect ratio \"{n}\""))
    };
    if let Some(n) = p.get("delete").and_then(Value::as_str) {
        let entry = named(app, n)?;
        remove_par(app, &entry);
        return Ok(json!({"deleted": n}));
    }
    if let Some(n) = p.get("select").and_then(Value::as_str) {
        let entry = named(app, n)?;
        return Ok(select_par(app, entry));
    }
    let mut c = parse_custom_par(p)?;
    let entered_ratio = c.ratio;
    if let Some(ratio) = p.get("ratio").and_then(Value::as_f64) {
        c.ratio = ((ratio * 1000.0).round() / 1000.0) as f32;
    }
    let name = c.name.clone();
    let view_id = save_par(&mut app.ui.shell, c, entered_ratio);
    store_pars(app);
    let ratio = crate::view_cmds::pixel_aspect_ratio(&view_id);
    crate::view_cmds::choose_pixel_aspect(app, view_id);
    Ok(json!({"pixelAspectRatio": ratio, "name": name}))
}

/// Gives the view the ratio of `entry`, one the user named.
fn select_par(app: &mut PhotocraftApp, entry: ParEntry) -> Value {
    let ratio = crate::view_cmds::pixel_aspect_ratio(&entry.view_id);
    crate::view_cmds::choose_pixel_aspect(app, entry.view_id);
    json!({"pixelAspectRatio": ratio, "name": entry.saved.unwrap_or_default()})
}

/// Puts `c` on the list, which is keyed by factor, and returns the `ViewOptions::pixel_aspect` that selects it. A factor
/// already listed gives that entry, factory ones included, the new name in its place; a new one goes at the end. Square
/// keeps its name and the check: its factor adds an entry of its own (#27908).
fn save_par(shell: &mut ShellUi, mut c: CustomPar, entered_ratio: f32) -> String {
    // Match existing entries at their saved precision and reuse an exact match for the rounded value.
    let same = |ratio: f32| (ratio - entered_ratio).abs() < SAME_RATIO || ratio == c.ratio;
    let square = same(1.0);
    // A list of an earlier version can hold a factor twice: the entry that has the name already is the one meant,
    // else the first one listed.
    let mut at = shell.custom_pars.iter().position(|x| same(x.ratio) && x.name == c.name);
    if at.is_none() && !square {
        let factory = crate::view_cmds::FACTORY_PIXEL_ASPECTS.iter().find(|&&(id, ratio)| same(ratio) && !shell.deleted_pars.iter().any(|d| d == id));
        if let Some(&(id, _)) = factory {
            shell.renamed_pars.insert(id.to_owned(), c.name);
            return id.to_owned();
        }
        at = shell.custom_pars.iter().position(|x| same(x.ratio));
    }
    let at = match at {
        Some(at) => {
            let entry = &mut shell.custom_pars[at];
            if entry.name != c.name {
                entry.id = Some(entry.key().to_owned());
                entry.name = c.name;
            }
            at
        }
        None => {
            let shared = shell.custom_pars.iter().any(|x| x.name == c.name);
            c.id = free_par_id(&shell.custom_pars, &c, shared);
            shell.custom_pars.push(c);
            shell.custom_pars.len() - 1
        }
    };
    if square { SQUARE.to_owned() } else { custom_view_id(&shell.custom_pars[at]) }
}

/// The [`CustomPar::id`] of `par` beside `others`: `None` while its name can be its menu id, never for a `shared` name.
fn free_par_id(others: &[CustomPar], par: &CustomPar, shared: bool) -> Option<String> {
    let taken = |key: &str| others.iter().any(|c| c.key() == key);
    if !shared && !taken(&par.name) {
        return None;
    }
    let mut id = format!("{}:{}", par.name, par.ratio);
    while taken(&id) {
        id.push('+');
    }
    Some(id)
}

// ---------------------------------------------------------------------------------------------------------------
// The pixel aspect ratio list: View › Pixel Aspect Ratio's entries and Delete Pixel Aspect Ratio.
// ---------------------------------------------------------------------------------------------------------------

/// The factory entry that is never deleted.
const SQUARE: &str = "square";

/// The preferences section the list's changes are kept in across restarts.
const PAR_SECTION: &str = photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_SECTION;

/// The same list once more, where an older build leaves it alone ([`merge_older_pars`]).
const PAR_COPY_SECTION: &str = photocraft_engine::prefs::PIXEL_ASPECT_RATIOS_COPY_SECTION;

/// One entry of View › Pixel Aspect Ratio's list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ParEntry {
    /// What names it in `view.pixelAspectRatio.delete`'s `preset`: a factory id, or `saved.` and [`CustomPar::key`].
    pub key: String,
    /// Its menu id: `view.pixelAspectRatio.<key>`.
    pub command: String,
    /// Its English menu label: the catalog's for a factory entry, `Name (factor)` for one the user named.
    pub label: String,
    /// The `ViewOptions::pixel_aspect` that selects it.
    pub view_id: String,
    /// The name the user gave it: a saved ratio's, or a renamed factory entry's.
    pub saved: Option<String>,
}

/// The `ViewOptions::pixel_aspect` of the saved ratio `c`.
fn custom_view_id(c: &CustomPar) -> String {
    format!("custom:{}:{}", c.ratio, c.name)
}

/// A factor as the submenu's labels show it: at most two decimals, without trailing zeros (`1.5`, `2`).
fn short_factor(factor: f32) -> String {
    let text = format!("{factor:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The factor of the entry named `name`, as its label shows it: [`short_factor`], unless another of the `named` entries
/// (`(name, factor)` of each) has the same name and the same short factor. Then it is the shortest text that reads back
/// as the factor, which no other factor shares.
pub(crate) fn label_factor<'a>(name: &str, factor: f32, named: impl IntoIterator<Item = (&'a str, f32)>) -> String {
    let short = short_factor(factor);
    let clash = named.into_iter().any(|(other, f)| other == name && f.to_bits() != factor.to_bits() && short_factor(f) == short);
    if clash { factor.to_string() } else { short }
}

/// `shown`, a View › Pixel Aspect Ratio label, with the factor as the region writes numbers. `english` is the same label
/// before translation; it and the command ids keep the dot.
pub(crate) fn region_par_label(app: &PhotocraftApp, english: &str, mut shown: String) -> String {
    let factor = english.strip_suffix(')').and_then(|label| label.rsplit_once('(')).and_then(|(_, factor)| factor.split_once('.'));
    let Some((whole, decimals)) = factor else { return shown };
    let Some(format) = app.framework.host().i18n().map(|i18n| i18n.format()) else { return shown };
    let Ok(value) = format!("{whole}.{decimals}").parse::<f64>() else { return shown };
    // A translation may write the factor with a comma. The last occurrence counts: a saved ratio's name can hold the
    // same digits. Digits and decimal mark both come from the number format, so a region with its own digits gets no mix.
    let written = ['.', ','].map(|mark| format!("{whole}{mark}{decimals}"));
    if let Some((at, len)) = written.iter().filter_map(|text| shown.rfind(text.as_str()).map(|at| (at, text.len()))).max() {
        shown.replace_range(at..at + len, &format.number_ungrouped(value, decimals.len()));
    }
    shown
}

/// The submenu's label of the entry with the menu id `command`, from its English label and its translation: a name the
/// user gave a factory entry is shown as it is, not as the translation of the factory name.
pub(crate) fn shown_par_label(app: &PhotocraftApp, command: &str, english: &str, translated: String) -> String {
    let renamed = command.strip_prefix("view.pixelAspectRatio.").is_some_and(|id| app.ui.shell.renamed_pars.contains_key(id));
    region_par_label(app, english, if renamed { english.to_owned() } else { translated })
}

/// The Delete dialog's Preset choices: each entry's key and its label as the submenu shows it.
pub(crate) fn delete_par_options(app: &PhotocraftApp, entries: &[ParEntry]) -> Vec<(String, String)> {
    let lang = crate::i18n::current();
    entries
        .iter()
        .map(|e| {
            let shown = match (e.key.as_str(), &e.saved) {
                (SQUARE, _) => tl!("Square Pixels").to_owned(),
                (_, Some(_)) => region_par_label(app, &e.label, e.label.clone()),
                (_, None) => region_par_label(app, &e.label, crate::i18n::tr_id(lang, &e.command, &e.label).to_owned()),
            };
            (e.key.clone(), shown)
        })
        .collect()
}

/// The catalog's label of the factory entry `id`.
fn factory_label(id: &str) -> String {
    let command = format!("view.pixelAspectRatio.{id}");
    crate::menu_catalog::CATALOG.iter().find(|row| row.3 == command).map_or_else(|| id.to_owned(), |row| row.1.to_owned())
}

/// View › Pixel Aspect Ratio's entries in submenu order: Square, the factory entries not deleted, then the saved
/// ratios.
pub(crate) fn pixel_aspect_entries(app: &PhotocraftApp) -> Vec<ParEntry> {
    let shell = &app.ui.shell;
    let listed = |id: &str| id == SQUARE || !shell.deleted_pars.iter().any(|d| d == id);
    let renamed = crate::view_cmds::FACTORY_PIXEL_ASPECTS
        .iter()
        .filter(|(id, _)| listed(id))
        .filter_map(|&(id, factor)| Some((shell.renamed_pars.get(id)?.as_str(), factor)));
    let named: Vec<(&str, f32)> = renamed.chain(shell.custom_pars.iter().map(|c| (c.name.as_str(), c.ratio))).collect();
    let factory = crate::view_cmds::FACTORY_PIXEL_ASPECTS.iter().filter(|(id, _)| listed(id)).map(|&(id, factor)| {
        let saved = shell.renamed_pars.get(id).cloned();
        let label = saved.as_ref().map_or_else(|| factory_label(id), |name| format!("{name} ({})", label_factor(name, factor, named.iter().copied())));
        ParEntry { key: id.to_owned(), command: format!("view.pixelAspectRatio.{id}"), label, view_id: id.to_owned(), saved }
    });
    let saved = shell.custom_pars.iter().map(|c| ParEntry {
        key: format!("saved.{}", c.key()),
        command: format!("{SAVED_PAR}{}", c.key()),
        label: format!("{} ({})", c.name, label_factor(&c.name, c.ratio, named.iter().copied())),
        view_id: custom_view_id(c),
        saved: Some(c.name.clone()),
    });
    factory.chain(saved).collect()
}

/// A fixed-size value that moves whenever the list changes, for the menu facts.
pub(crate) fn pixel_aspect_list_key(app: &PhotocraftApp) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    app.ui.shell.deleted_pars.hash(&mut hasher);
    app.ui.shell.renamed_pars.hash(&mut hasher);
    for c in &app.ui.shell.custom_pars {
        (&c.name, &c.id, c.ratio.to_bits()).hash(&mut hasher);
    }
    hasher.finish()
}

/// Keeps the list's changes in the preferences: the deleted factory ids, the renamed ones and the saved ratios, in
/// [`PAR_SECTION`] and its copy. An unchanged list keeps neither.
fn store_pars(app: &mut PhotocraftApp) {
    let shell = &app.ui.shell;
    let changed = !shell.deleted_pars.is_empty() || !shell.renamed_pars.is_empty() || !shell.custom_pars.is_empty();
    let value = changed.then(|| json!({"deleted": shell.deleted_pars, "renamed": shell.renamed_pars, "saved": shell.custom_pars}));
    let keys = [PAR_SECTION, PAR_COPY_SECTION];
    if keys.iter().all(|key| app.session.prefs().sections.get(*key) == value.as_ref()) {
        return;
    }
    app.session.prefs.edit(|p| {
        for key in keys {
            match &value {
                Some(value) => p.sections.insert(key.into(), value.clone()),
                None => p.sections.remove(key),
            };
        }
    });
}

/// The list after an older build wrote `older` over the one `copy` still holds. That build reads only the first saved
/// ratio of a name, and writes no ids and no names of factory entries. What it read follows what it did (a new factor, a
/// deletion, a new entry); what it could not read comes back from `copy`, unless that build gave another entry its name
/// and factor (the two would share a view id, so they are one) or removed the name, which takes every entry of it.
///
/// Its Reset leaves no mark of its own. A factory entry listed again shows one: then the factory names are back, and no
/// hidden ratio a factory entry gives returns. A list that holds none of the names in `copy`, with no factory entry still
/// deleted, is taken as it is: Replace leaves that, and so does deleting each of them there, which looks the same.
fn merge_older_pars(older: &Value, copy: &Value) -> Value {
    let saved = |section: &Value| section.get("saved").and_then(Value::as_array).cloned().unwrap_or_default();
    let parsed = |section: &Value| saved(section).iter().filter_map(|c| parse_custom_par(c).ok()).collect::<Vec<_>>();
    let theirs = parsed(older);
    let had_name = |name: &str| theirs.iter().any(|t| t.name == name);
    let deleted = copy.get("deleted").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    let deleted: Vec<&str> = deleted.filter(|id| *id != SQUARE && crate::view_cmds::is_factory_pixel_aspect(id)).collect();
    // Only a Reset lists a deleted factory entry again.
    let reset = older.get("deleted").and_then(Value::as_array).is_some_and(|now| deleted.iter().any(|id| !now.iter().any(|n| n == id)));
    let ours = parsed(copy);
    if !ours.is_empty() && !ours.iter().any(|c| had_name(&c.name)) && (deleted.is_empty() || reset) {
        return older.clone();
    }
    // The names met so far, with the factor of the entry the older build read.
    let mut read: Vec<(String, f32)> = Vec::new();
    let mut merged: Vec<Value> = Vec::new();
    for mut entry in saved(copy) {
        let Ok(c) = parse_custom_par(&entry) else { continue };
        let now = theirs.iter().find(|t| t.name == c.name);
        let Some(&(_, first)) = read.iter().find(|(name, _)| *name == c.name) else {
            if let (Some(now), Some(fields)) = (now, entry.as_object_mut()) {
                fields.insert("ratio".into(), json!(now.ratio));
                merged.push(entry);
            }
            read.push((c.name, c.ratio));
            continue;
        };
        let given = reset && factory_gives(c.ratio);
        let keep = match now {
            Some(now) => !given && now.ratio.to_bits() != c.ratio.to_bits(),
            // A Reset's Append takes a ratio a factory entry gives, not the others of its name.
            None => !given && reset && factory_gives(first),
        };
        if keep {
            merged.push(entry);
        }
    }
    merged.extend(theirs.iter().filter(|t| !read.iter().any(|(name, _)| *name == t.name)).map(|t| json!(t)));
    let renamed = copy.get("renamed").filter(|_| !reset);
    json!({"deleted": older.get("deleted"), "renamed": renamed, "saved": merged})
}

/// Reads the list back at launch. A hand-edited section can't break it: ids that are not deletable factory entries
/// and saved ratios out of range are left out. A list merged with an older build's is written back.
fn restore_pars(app: &mut PhotocraftApp) {
    let sections = &app.session.prefs().sections;
    let copy = sections.get(PAR_COPY_SECTION);
    let Some(section) = sections.get(PAR_SECTION) else {
        // An older build removed the list, as its Reset does: the copy goes too, so nothing comes back later.
        if copy.is_some() {
            app.session.prefs.edit(|p| {
                p.sections.remove(PAR_COPY_SECTION);
            });
        }
        return;
    };
    // Only an older build writes no `renamed`.
    let older = section.get("renamed").is_none();
    let merged = older && copy.is_some();
    let (section, once_per_ratio) = match copy {
        Some(copy) if older => (merge_older_pars(section, copy), false),
        _ => (section.clone(), older),
    };
    let deleted = section.get("deleted").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    let mut deleted_pars: Vec<String> = Vec::new();
    for id in deleted {
        if id != SQUARE && crate::view_cmds::is_factory_pixel_aspect(id) && !deleted_pars.iter().any(|d| d == id) {
            deleted_pars.push(id.to_owned());
        }
    }
    // A renamed entry is read as the saved ratio it would be, so both take the same names.
    let renamed = section.get("renamed").and_then(Value::as_object).into_iter().flatten();
    let renamed_pars = renamed
        .filter(|(id, _)| *id != SQUARE && crate::view_cmds::is_factory_pixel_aspect(id) && !deleted_pars.contains(id))
        .filter_map(|(id, name)| Some((id.clone(), parse_custom_par(&json!({"name": name, "ratio": 1.0})).ok()?.name)))
        .collect();
    let mut custom_pars: Vec<CustomPar> = Vec::new();
    for saved in section.get("saved").and_then(Value::as_array).into_iter().flatten() {
        let Ok(mut c) = parse_custom_par(saved) else { continue };
        let id = saved.get("id").and_then(Value::as_str).filter(|id| !custom_pars.iter().any(|x| x.key() == *id));
        // The same name and factor twice is dropped from a list of an earlier version only: this one's can hold such
        // a pair, with or without ids, after renames to a name a neighbour in factor already had.
        if once_per_ratio && custom_pars.iter().any(|x| x.name == c.name && (x.ratio - c.ratio).abs() < SAME_RATIO) {
            continue;
        }
        c.id = id.map_or_else(|| free_par_id(&custom_pars, &c, false), |id| Some(id.to_owned()));
        custom_pars.push(c);
    }
    app.ui.shell.deleted_pars = deleted_pars;
    app.ui.shell.renamed_pars = renamed_pars;
    app.ui.shell.custom_pars = custom_pars;
    // So an id the merge gave stays with its entry when the older build changes that entry again.
    if merged {
        store_pars(app);
    }
}

/// The entry the user named `name`. A name several entries have is refused with their keys: it does not say which one.
fn saved_par<'a>(entries: &'a [ParEntry], name: &str) -> Result<Option<&'a ParEntry>, String> {
    let named: Vec<&ParEntry> = entries.iter().filter(|e| e.saved.as_deref() == Some(name)).collect();
    if named.len() > 1 {
        let keys: Vec<&str> = named.iter().map(|e| e.key.as_str()).collect();
        return Err(format!("several pixel aspect ratios are named \"{name}\"; pass one of {}", keys.join(", ")));
    }
    Ok(named.first().copied())
}

/// The entry `name` names: an entry key (`d1DvNtsc`, `saved.Cinema`), then a name the user gave ([`saved_par`]), then an
/// English menu label.
fn find_par<'a>(entries: &'a [ParEntry], name: &str) -> Result<Option<&'a ParEntry>, String> {
    if let Some(entry) = entries.iter().find(|e| e.key == name) {
        return Ok(Some(entry));
    }
    let labelled = || entries.iter().find(|e| e.label == name || (e.key == SQUARE && name == "Square Pixels"));
    Ok(saved_par(entries, name)?.or_else(labelled))
}

/// The entry a `{preset}` request may delete, or why it may not.
fn deletable_par(app: &PhotocraftApp, p: &Value) -> Result<ParEntry, String> {
    let preset = p.get("preset").ok_or("pass `preset`: an entry of View › Pixel Aspect Ratio")?;
    let name = preset.as_str().ok_or("`preset` must be a string")?;
    let entries = pixel_aspect_entries(app);
    let entry = find_par(&entries, name)?.ok_or_else(|| format!("no pixel aspect ratio \"{name}\""))?;
    if entry.key == SQUARE {
        return Err(tl!("Square Pixels cannot be deleted.").into());
    }
    Ok(entry.clone())
}

/// Delete Pixel Aspect Ratio with `{preset}`: removes the entry from the list at once. The documents and the view
/// keep their ratio, so no history state is added; a view that used the entry shows Custom… checked,
/// unless a listed factory entry is for the same factor.
fn delete_par(app: &mut PhotocraftApp, p: &Value) -> Result<Value, String> {
    let entry = deletable_par(app, p)?;
    remove_par(app, &entry);
    Ok(json!({"deleted": entry.key}))
}

/// Takes `entry`, never Square, off the list. A factory entry loses the name the user gave it too.
fn remove_par(app: &mut PhotocraftApp, entry: &ParEntry) {
    let shell = &mut app.ui.shell;
    if let Some(key) = entry.command.strip_prefix(SAVED_PAR) {
        shell.custom_pars.retain(|c| c.key() != key);
    } else {
        shell.renamed_pars.remove(&entry.key);
        shell.deleted_pars.push(entry.key.clone());
    }
    store_pars(app);
}

/// Opens Delete Pixel Aspect Ratio: a Preset choice over the list with Square Pixels greyed, on the first entry that
/// can be deleted whatever ratio the view uses, and Delete as the default button. It remembers no pick.
fn open_delete_par(app: &mut PhotocraftApp) -> Result<Value, String> {
    let entries = pixel_aspect_entries(app);
    let first = entries.iter().find(|e| e.key != SQUARE).map(|e| e.key.clone()).ok_or_else(|| tl!("Only Square Pixels is left.").to_owned())?;
    let options: Vec<(String, Label)> = delete_par_options(app, &entries).into_iter().map(|(key, shown)| (key, Label::from(shown))).collect();
    let fields = DialogFields::from_pairs([("preset", FieldValue::Text(first.clone()))]);
    let params = vec![Param::new("preset", tl!("Preset:"), ParamKind::choice(options, Some(first))).disabled_options([SQUARE]).choice_submits_on_enter(true)];
    let id = crate::dialogs::params::open_param_unsaved(app, DELETE_PAR, fields, Value::Null, move |fields| {
        ParamDialog::new(DELETE_PAR, tl!("Delete Pixel Aspect Ratio"), params.clone())
            .values(Bind::bound(fields))
            .layout(ParamLayout::Stacked)
            .ok_label(Label::from(tl!("Delete")))
            .shaped(|dialog| dialog.button_place(ButtonPlace::Side))
    });
    Ok(json!({"dialog": id.value().to_string()}))
}

/// The tag of the Reset Pixel Aspect Ratios… prompt.
struct ParReset;

/// Two ratios closer than this are the same entry: the Custom dialog keeps three decimals.
const SAME_RATIO: f32 = 0.0005;

/// Reset Pixel Aspect Ratios…: asks whether the factory list replaces the saved ratios (OK) or the saved ones stay
/// after it (Append). Another open question is answered first.
fn open_reset_par(app: &mut PhotocraftApp) -> Result<Value, String> {
    let prompt = StandardPrompt::custom(tl!("Replace current pixel aspect ratios with the default values?").to_owned())
        .title(tl!("PhotoCraft").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .button(PromptChoice::Alternate, tl!("Append").to_owned())
        .tag(ParReset);
    match crate::dialogs::alerts::open_prompt(app, prompt) {
        Ok(id) => Ok(json!({"dialog": id.value()})),
        Err(_) => Err(tl!("Answer the open question first.").into()),
    }
}

/// Reset Pixel Aspect Ratios without the prompt: `{mode: "replace"}` (OK) or `{mode: "append"}` (Append).
fn reset_par(app: &mut PhotocraftApp, p: &Value) -> Result<Value, String> {
    let o = p.as_object().ok_or("pass `mode`: \"replace\" or \"append\"")?;
    if let Some(key) = o.keys().find(|k| *k != "mode") {
        return Err(format!("unknown parameter `{key}` (mode)"));
    }
    let append = match o.get("mode").and_then(Value::as_str) {
        Some("replace") => false,
        Some("append") => true,
        _ => return Err("pass `mode`: \"replace\" or \"append\"".into()),
    };
    Ok(reset_pars(app, append))
}

/// Whether a factory entry has the factor `ratio`.
fn factory_gives(ratio: f32) -> bool {
    crate::view_cmds::FACTORY_PIXEL_ASPECTS.iter().any(|&(_, f)| (f - ratio).abs() < SAME_RATIO)
}

/// Replace empties the saved ratios; Append keeps them in order but drops each one a factory entry already gives. Both
/// bring back the factory entries Delete Pixel Aspect Ratio removed and the names of the renamed ones.
/// Neither touches the active ratio, a document or its history.
fn reset_pars(app: &mut PhotocraftApp, append: bool) -> Value {
    let shell = &mut app.ui.shell;
    shell.deleted_pars.clear();
    shell.renamed_pars.clear();
    if append {
        shell.custom_pars.retain(|c| !factory_gives(c.ratio));
    } else {
        shell.custom_pars.clear();
    }
    let custom: Vec<String> = shell.custom_pars.iter().map(|c| c.name.clone()).collect();
    store_pars(app);
    json!({"mode": if append { "append" } else { "replace" }, "custom": custom})
}

/// The `PROMPTS` row of Reset Pixel Aspect Ratios…: OK replaces, Append appends, Cancel changes nothing. `false` for
/// another family's answer.
pub(crate) fn answer_reset_par(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if answer.take_tag::<ParReset>().is_none() {
        return false;
    }
    match answer.choice {
        PromptChoice::Proceed => {
            reset_pars(app, false);
        }
        PromptChoice::Alternate => {
            reset_pars(app, true);
        }
        _ => {}
    }
    true
}

/// The Show Extras Options… checkboxes as (field, label). The fields are the serialized
/// [`crate::view_cmds::Show`] names, the keys the dialog is seeded with and its command accepts.
fn extras_options() -> [(&'static str, &'static str); 13] {
    [
        ("layer_edges", tl!("Layer Edges")),
        ("selection_edges", tl!("Selection Edges")),
        ("target_path", tl!("Target Path")),
        ("notes", tl!("Notes")),
        ("pixel_grid", tl!("Pixel Grid")),
        ("slices", tl!("Slices")),
        ("count", tl!("Count")),
        ("smart_guides", tl!("Smart Guides")),
        ("brush_preview", tl!("Brush Preview")),
        ("mesh", tl!("Mesh")),
        ("edit_pins", tl!("Edit Pins")),
        ("canvas_guides", tl!("Canvas Guides")),
        ("artboard_guides", tl!("Artboard Guides")),
    ]
}

#[cfg(test)]
#[path = "preview32_live_preview_tests.rs"]
mod preview32_live_preview_tests;

#[cfg(test)]
#[path = "workspace_reset_captured_toolbar_tests.rs"]
mod workspace_reset_captured_toolbar_tests;

#[cfg(test)]
#[path = "workspace_automation_params_tests.rs"]
mod workspace_automation_params_tests;

#[cfg(test)]
#[path = "workspace_core_tools_tests.rs"]
mod workspace_core_tools_tests;

#[cfg(test)]
#[path = "workspace_id_clash_tests.rs"]
mod workspace_id_clash_tests;

#[cfg(test)]
#[path = "workspace_default_name_tests.rs"]
mod workspace_default_name_tests;

#[cfg(test)]
#[path = "workspace_replace_question_tests.rs"]
mod workspace_replace_question_tests;

#[cfg(test)]
#[path = "show_extras_options_click_focus_tests.rs"]
mod show_extras_options_click_focus_tests;

#[cfg(test)]
#[path = "delete_workspace_nothing_left_tests.rs"]
mod delete_workspace_nothing_left_tests;

#[cfg(test)]
#[path = "delete_workspace_confirm_tests.rs"]
mod delete_workspace_confirm_tests;

#[cfg(test)]
#[path = "restore_default_workspaces_tests.rs"]
mod restore_default_workspaces_tests;

#[cfg(test)]
#[path = "workspace_command_replies_tests.rs"]
mod workspace_command_replies_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// View › Pixel Aspect Ratio › Reset Pixel Aspect Ratios… (the file sits beside this one).
    mod pixel_aspect_reset_tests {
        include!("pixel_aspect_reset_tests.rs");
    }

    fn app() -> (Box<PhotocraftApp>, egui::Context) {
        let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        (app, ctx)
    }

    fn shown(app: &PhotocraftApp, panel: &str) -> bool {
        panel_docking::is_shown(app, panel)
    }

    #[test]
    fn saved_workspaces_preserve_host_chrome_on_select_and_reset() {
        for menu_bar in [false, true] {
            let (mut app, ctx) = app();
            panel_docking::show_panel(&mut app, "character", Some(true)).unwrap();
            panel_docking::show_panel(&mut app, "paragraph", Some(true)).unwrap();
            let id = save(&mut app, "Host layout").unwrap();
            app.ui.panels.menu_bar = menu_bar;
            select(&mut app, "painting").unwrap();
            assert!(!shown(&app, "character"));
            select(&mut app, &id).unwrap();
            assert_eq!(app.ui.panels.menu_bar, menu_bar, "select");
            assert!(shown(&app, "character") && shown(&app, "paragraph"));
            app.ui.panels.menu_bar = !menu_bar;
            panel_docking::show_panel(&mut app, "character", Some(false)).unwrap();
            run(&mut app, &ctx, WorkspaceCommands::Reset).unwrap();
            assert_eq!(app.ui.panels.menu_bar, !menu_bar, "reset");
            assert!(shown(&app, "character") && shown(&app, "paragraph"), "reset restores the saved layout");
        }
    }

    #[test]
    fn reset_is_enabled_on_an_unchanged_layout() {
        let (mut app, ctx) = app();
        select(&mut app, "painting").unwrap();
        let reset = CommandRef::from(WorkspaceCommands::Reset);
        let state = states(&app).into_iter().find(|(command, _)| *command == reset).map(|(_, state)| state);
        assert_eq!(state, Some(CommandState::new()));
        let before = app.ui.docking.layout().clone();
        run(&mut app, &ctx, WorkspaceCommands::Reset).unwrap();
        assert_eq!(*app.ui.docking.layout(), before);
        assert_eq!(app.workspaces.set.current, "painting");
    }

    #[test]
    fn new_select_delete_workspaces() {
        let (mut app, _ctx) = app();
        panel_docking::show_panel(&mut app, "character", Some(true)).unwrap();
        app.session.prefs.edit(|p| {
            p.shortcuts.insert("filter.blur.gaussian".into(), "Cmd+Alt+G".into());
        });
        let id = save_keeping(&mut app, "Retouch", WorkspaceKeeps::new(true, false, false)).unwrap();
        assert_eq!(app.workspaces.set.current, id);
        assert!(app.session.prefs().workspace_extras.contains_key(&id), "the Capture boxes are stored");
        select(&mut app, "painting").unwrap();
        app.session.prefs.edit(|p| p.shortcuts.clear());
        select(&mut app, &id).unwrap();
        assert!(shown(&app, "character"));
        assert_eq!(app.session.prefs().shortcuts.get("filter.blur.gaussian").map(String::as_str), Some("Cmd+Alt+G"));
        // The set persists in the preferences.
        let stored: WorkspaceSet<String> = serde_json::from_value(app.session.prefs().workspace_set.clone()).unwrap();
        assert_eq!((stored.current.as_str(), stored.saved.len()), (id.as_str(), 1));
        // The current workspace cannot be deleted; another can, and its extras go with it.
        assert!(delete(&mut app, "retouch").is_err());
        select(&mut app, "essentials").unwrap();
        delete(&mut app, "RETOUCH").unwrap();
        assert!(app.workspaces.set.saved.is_empty());
        assert!(!app.session.prefs().workspace_extras.contains_key(&id));
        // An earlier save's map moves into the set once.
        app.session.prefs.edit(|p| {
            p.workspace_set = Value::Null;
            p.workspaces.insert("Old".into(), json!({"shortcuts": {"a": "b"}}));
        });
        load(&mut app);
        let old = app.workspaces.set.saved.iter().find(|w| w.name == "Old").expect("moved");
        assert!(old.keeps.shortcuts);
        assert!(app.session.prefs().workspaces.is_empty());
        let old_id = old.id.clone();
        assert!(app.session.prefs().workspace_extras.contains_key(&old_id));
    }

    #[test]
    fn shell_view_commands_take_their_params() {
        let (mut app, _ctx) = app();
        let ok = |app: &mut PhotocraftApp, id: &str, p: Value| menu(app, id, &p).expect("handled").unwrap();
        let err = |app: &mut PhotocraftApp, id: &str, p: Value| menu(app, id, &p).expect("handled").unwrap_err();

        ok(&mut app, CUSTOM_PAR, json!({"name": "Cinema", "ratio": 1.25}));
        assert_eq!(crate::view_cmds::pixel_aspect_ratio(&app.ui.view.pixel_aspect), 1.25);
        // The saved ratio is listed, so its own item carries the check rather than Custom….
        assert_eq!((checked(&app, "view.pixelAspectRatio.saved.Cinema"), checked(&app, CUSTOM_PAR)), (Some(true), Some(false)));
        err(&mut app, CUSTOM_PAR, json!({"name": "x", "ratio": 50}));
        err(&mut app, CUSTOM_PAR, json!({"name": "x", "ratio": 0.05}));
        app.ui.view.pixel_aspect = "square".into();
        ok(&mut app, CUSTOM_PAR, json!({"select": "Cinema"}));
        assert_eq!(crate::view_cmds::pixel_aspect_ratio(&app.ui.view.pixel_aspect), 1.25);
        ok(&mut app, CUSTOM_PAR, json!({"delete": "Cinema"}));
        // The view keeps the deleted ratio, and Custom… takes the check.
        assert_eq!(crate::view_cmds::pixel_aspect_ratio(&app.ui.view.pixel_aspect), 1.25);
        assert_eq!(checked(&app, CUSTOM_PAR), Some(true));

        // Every Show key reaches its flag; an unknown key is refused.
        let before = serde_json::to_value(app.ui.view.show).unwrap();
        let flipped: Map<String, Value> = extras_options().iter().map(|(k, _)| ((*k).to_owned(), json!(!before[*k].as_bool().unwrap()))).collect();
        ok(&mut app, EXTRAS_OPTIONS, Value::Object(flipped));
        let after = serde_json::to_value(app.ui.view.show).unwrap();
        for (k, _) in extras_options() {
            assert_eq!(after[k].as_bool(), before[k].as_bool().map(|b| !b), "{k}");
        }
        err(&mut app, EXTRAS_OPTIONS, json!({"bogus": true}));
    }

    #[test]
    fn thirty_two_bit_preview_dialog() {
        let (mut app, ctx) = app();
        app.run("file.new", json!({"width": 20, "height": 20, "depth": 32})).unwrap();
        menu(&mut app, PREVIEW32, &json!({})).expect("handled").unwrap();
        let id = app.framework.dialogs.open_dialogs().last().expect("the dialog is open").id;
        for (field, value) in [("exposure", json!(1.5)), ("gamma", json!(1.5))] {
            app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
        }
        crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
        let h = app.session.active().unwrap().doc.hdr_preview;
        assert_eq!((h.exposure, h.gamma), (1.5, 1.5));

        // Highlight Compression disables the two ranges.
        menu(&mut app, PREVIEW32, &json!({})).expect("handled").unwrap();
        let id = app.framework.dialogs.open_dialogs().last().unwrap().id;
        app.framework.dialogs.set_json_field(&ctx, id, "method", json!("highlightCompression")).unwrap();
        assert!(app.framework.dialogs.set_json_field(&ctx, id, "exposure", json!(2.0)).is_err());
        assert!(app.framework.dialogs.set_json_field(&ctx, id, "gamma", json!(2.0)).is_err());
    }

    /// #9950: the Factor slider filled the auto-sized window, which then grew every frame until
    /// it was wider than the screen, pushing OK and Cancel off it.
    #[test]
    fn custom_pixel_aspect_ratio_window_fits_and_stops_growing() {
        use egui::accesskit::Role;
        use egui::vec2;
        use egui_kittest::{Harness, kittest::Queryable};

        for (size, scale) in [(vec2(760.0, 480.0), 1.0), (vec2(1600.0, 900.0), 1.0), (vec2(420.0, 360.0), 2.0)] {
            for theme in crate::theme::AppTheme::all() {
                let id = theme.id().as_str().to_owned();
                let mut h = Harness::builder().with_size(size).with_pixels_per_point(scale).with_max_steps(64).build_eframe(move |cc| {
                    PhotocraftApp::setup_context(&cc.egui_ctx, theme.clone());
                    let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
                    app.background_jobs = false;
                    app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
                    app
                });
                h.run_steps(3);
                let ctx = h.ctx.clone();
                crate::menus::invoke(h.state_mut(), &ctx, "view.pixelAspectRatio.custom", json!({})).unwrap();
                h.run_steps(4);
                let window = |h: &Harness<'static, Box<PhotocraftApp>>| {
                    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
                    h.ctx.layer_id_at(ok.center()).and_then(|layer| h.ctx.memory(|m| m.area_rect(layer.id))).expect("the dialog's window")
                };
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let first = window(&h);
                h.run_steps(20);
                let last = window(&h);
                assert!(screen.contains_rect(last), "{id} at {size:?}: dialog {last:?} must fit");
                assert!((last.width() - first.width()).abs() < 1.0, "{id}: width grew from {first:?} to {last:?}");
                for label in ["Name", "Factor", "OK", "Cancel"] {
                    let node = h.query_all_by_label_contains(label).next().unwrap_or_else(|| panic!("{label} in the dialog"));
                    let rect = node.rect();
                    assert!(last.contains_rect(rect) && screen.contains_rect(rect), "{label} must remain visible: {rect:?}");
                }
            }
        }
    }

    /// #9950: a saved custom ratio was never offered again. View › Pixel Aspect Ratio lists the
    /// saved ratios after the presets, checks the one in use and selects one when chosen.
    #[test]
    fn saved_pixel_aspect_ratios_are_listed_checked_and_selectable() {
        let (mut app, ctx) = app();
        app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
        let par_items = |app: &PhotocraftApp| {
            crate::menus::menu_rows(app)
                .into_iter()
                .filter(|i| i.path == ["View", "Pixel Aspect Ratio"] && i.command.id.starts_with("view.pixelAspectRatio."))
                .collect::<Vec<_>>()
        };
        assert!(!par_items(&app).iter().any(|i| i.command.id.starts_with(SAVED_PAR)));
        crate::menus::invoke(&mut app, &ctx, "view.pixelAspectRatio.custom", json!({"name": "Cinema", "ratio": 1.25})).unwrap();
        crate::menus::invoke(&mut app, &ctx, "view.pixelAspectRatio.custom", json!({"name": "Scope", "ratio": 2.4})).unwrap();
        let items = par_items(&app);
        let last_preset = items.iter().position(|i| i.command.id == "view.pixelAspectRatio.dvcproHd1080").unwrap();
        // The menu and Delete dialog use the same uninterrupted list of ratios.
        let menu_keys: Vec<_> = crate::menus::menu_rows(&app)
            .into_iter()
            .filter(|r| r.path == ["View", "Pixel Aspect Ratio"])
            .skip_while(|r| r.command.id != "view.pixelAspectRatio.square")
            .map(|r| r.command.id)
            .collect();
        let dialog_keys: Vec<_> = pixel_aspect_entries(&app).into_iter().map(|e| e.command).collect();
        assert_eq!(menu_keys, dialog_keys);
        let saved: Vec<(&str, Option<bool>, bool)> = items[last_preset + 1..].iter().map(|i| (i.label.as_str(), i.kind.checked(), i.enabled)).collect();
        assert_eq!(saved, [("Cinema (1.25)", Some(false), true), ("Scope (2.4)", Some(true), true)]);
        assert!(crate::menus::is_live(&format!("{SAVED_PAR}Cinema")));
        crate::menus::invoke(&mut app, &ctx, "view.pixelAspectRatio.square", json!({})).unwrap();
        let cinema = par_items(&app).into_iter().find(|i| i.label == "Cinema (1.25)").unwrap();
        crate::menus::invoke(&mut app, &ctx, &cinema.command.id, json!({})).unwrap();
        assert_eq!(crate::view_cmds::pixel_aspect_ratio(&app.ui.view.pixel_aspect), 1.25);
        assert_eq!(checked(&app, &cinema.command.id), Some(true));
        assert_eq!(crate::menus::state::checked(&app, "view.pixelAspectRatio.square"), Some(false));
        // Deleting a ratio leaves the others' items with their own ratios; a deleted one's item
        // is an error, not another ratio.
        let scope = par_items(&app).into_iter().find(|i| i.label == "Scope (2.4)").unwrap();
        crate::menus::invoke(&mut app, &ctx, "view.pixelAspectRatio.custom", json!({"delete": "Cinema"})).unwrap();
        assert!(crate::menus::invoke(&mut app, &ctx, &cinema.command.id, json!({})).is_err());
        assert_eq!(par_items(&app).into_iter().find(|i| i.label == "Scope (2.4)").map(|i| i.command.id), Some(scope.command.id.clone()));
        crate::menus::invoke(&mut app, &ctx, &scope.command.id, json!({})).unwrap();
        assert_eq!(crate::view_cmds::pixel_aspect_ratio(&app.ui.view.pixel_aspect), 2.4);
    }
}
