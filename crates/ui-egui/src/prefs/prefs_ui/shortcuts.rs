//! Edit › Keyboard Shortcuts and Menus: the framework's Keyboard Shortcuts dialog over a draft
//! keymap, with PhotoCraft's Menus tab beside it.
//!
//! The session holds everything the dialog edits: the draft keymap, the shortcut sets, the Menus
//! draft and the text of a set waiting to be reviewed. Cancel drops it and the runtime never saw
//! a change; OK writes the preferences once ([`save_keys`], then the menus), and the runtime's
//! keymap follows the new shortcut preferences (`shortcut_dispatch::overrides`).
//!
//! The Toolbar tab is not here: Edit › Toolbar opens Customize Toolbar.

use photocraft_engine::actions_cmds::ActionsExt;
use std::collections::{BTreeMap, BTreeSet};

use craft::keymap::import::kys;
use craft::keymap::{
    Binding, Builtins, CommandDef, CommandKind, CommandRef, ImportOptions, Keymap, NoneDefined, Overrides, Platform, Profiles, Scopes, reserved,
};
use craft::menu::Row;
use craft::menu::shortcuts::{
    Area, CellEdit, ConflictMode, DialogState, DialogTab, Format, Options, Outcome, ShortcutWords, ShortcutsDialog, UndoButtons, kys_error_text,
};
use craft::theme::Srgba;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::layout_components::Row as LayoutRow;
use craft::ui::pickers::Select;
use craft::ui::runtime::env::{Env, with_env};
use craft::ui::runtime::windows;
use craft::ui::text::TextField;
use photocraft_engine::keymap_defs;
use photocraft_engine::prefs::{MENU_COLORS, MenuCustomization, Preferences};
use photocraft_engine::shortcut_sets::DEFAULTS_NAME;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

/// The id of the `.kys` format in the dialog's import and export lists.
const KYS_FORMAT: &str = "kys";

/// The Shortcuts For category of the commands in the application's own menus.
pub(crate) const MENU_AREA: &str = "shortcutsFor.applicationMenus";
/// The Shortcuts For category of the commands that show and hide the panels.
pub(crate) const PANEL_AREA: &str = "shortcutsFor.panelMenus";
/// The Shortcuts For category of the toolbar tools.
pub(crate) const TOOL_AREA: &str = "shortcutsFor.tools";
/// The Shortcuts For category of the full-window workspaces.
pub(crate) const TASKSPACES_AREA: &str = "shortcutsFor.taskspaces";

/// Whether the command selects a tool.
fn is_tool(b: &craft::keymap::CommandDef) -> bool {
    matches!(b.kind, craft::keymap::CommandKind::Tool { .. })
}

/// The commands of the panels' own flyout menus, and the keys used inside a workspace: PhotoCraft has
/// no rows for either yet (#14447 brings the flyout rows, the taskspace rows of #14315 the keys used
/// inside a workspace), so these two categories are empty. The panel toggles and the commands that
/// open a workspace stay under Application Menus, in the menu that lists them.
const PANEL_ROWS: [&str; 0] = [];
const TASKSPACE_ROWS: [&str; 0] = [];

/// Whether the command is one of the panel flyout commands.
fn is_panel(b: &craft::keymap::CommandDef) -> bool {
    PANEL_ROWS.contains(&b.command.id.as_str())
}

/// Whether the command is a key used inside one of the workspaces.
fn is_taskspace(b: &craft::keymap::CommandDef) -> bool {
    TASKSPACE_ROWS.contains(&b.command.id.as_str())
}

/// Whether the command belongs to the tool rail: a tool, or one of its keys (the group's next tool,
/// a held tool, a smoothing digit).
fn on_the_tool_rail(b: &craft::keymap::CommandDef) -> bool {
    is_tool(b) || b.paths.iter().any(|path| path.first().is_some_and(|top| *top == "Tools"))
}

/// The Shortcuts For category a catalog row belongs to.
/// One row lands in one category: the tool rail wins over a menu path, then the panel commands, then
/// the workspaces. Application Menus is the last of the four and takes every other row, including a
/// command the menu catalog and the tool rail both leave out (`prefs.get`, `channel.list`, ...): with
/// only these four categories offered, a row without a home would be unreachable in the dialog.
/// `every_row_of_the_catalog_has_exactly_one_category` keeps it that way.
pub(crate) fn category_of(b: &craft::keymap::CommandDef) -> &'static str {
    if on_the_tool_rail(b) {
        TOOL_AREA
    } else if is_panel(b) {
        PANEL_AREA
    } else if is_taskspace(b) {
        TASKSPACES_AREA
    } else {
        // The application menus, and everything PhotoCraft has no menu row for.
        MENU_AREA
    }
}

/// The Shortcuts For categories, in the order the dialog lists them: the commands of the application's
/// menus, the panel commands, the tools, and the full-window workspaces.
pub(crate) fn shortcuts_for() -> Vec<Area> {
    vec![
        Area::new(MENU_AREA, tl!("Application Menus"), |b| category_of(b) == MENU_AREA),
        Area::new(PANEL_AREA, tl!("Panel Menus"), |b| category_of(b) == PANEL_AREA),
        Area::new(TOOL_AREA, tl!("Tools"), |b| category_of(b) == TOOL_AREA),
        Area::new(TASKSPACES_AREA, tl!("Taskspaces"), |b| category_of(b) == TASKSPACES_AREA),
    ]
}

/// The open Keyboard Shortcuts and Menus dialog, at `app.prefs_rt.shortcuts`.
pub(crate) struct ShortcutsSession {
    /// The dialog's state between passes.
    pub(crate) state: DialogState,
    /// The shortcut sets as the dialog edits them.
    pub(crate) profiles: Profiles,
    /// The draft the dialog edits in place: the rows the runtime catalog binds, with the
    /// preferences' bindings. The runtime's own keymap is not this one.
    pub(crate) keymap: Keymap,
    /// The Menus tab's draft.
    pub(crate) menus: MenusDraft,
    /// The Menus tab's search text and Match Case (#14339); not saved.
    pub(crate) menus_search: MenusSearch,
    /// The text of a set to review on the next pass, taken by that pass alone: a second pass of
    /// the same frame finds nothing to review.
    pub(crate) pending_import: Option<String>,
    /// The user's answers to earlier import questions, for the next import of this session.
    pub(crate) remembered: ImportAnswers,
    /// Use Legacy Channel Shortcuts as ticked in the dialog (#14325): stored on OK, dropped by Cancel.
    pub(crate) legacy_channel: bool,
    /// The Shortcuts For category the last dialog showed, applied on this session's first pass.
    pub(crate) pending_area: Option<String>,
}

/// The user's answers to an import's questions: the command of each foreign entry and the chord text of each key or
/// modifier code, `None` for "No equivalent".
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ImportAnswers {
    pub(crate) targets: BTreeMap<String, Option<CommandRef>>,
    pub(crate) codes: BTreeMap<String, Option<String>>,
}

/// What the Menus tab edits: the hidden items and the colour of each item, by command id.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MenusDraft {
    pub(crate) hidden: BTreeSet<String>,
    pub(crate) colors: BTreeMap<String, String>,
}

impl MenusDraft {
    fn of(menus: &MenuCustomization) -> Self {
        MenusDraft { hidden: menus.hidden.iter().cloned().collect(), colors: menus.colors.clone() }
    }
}

/// The Menus tab's search (#14339): each space-separated word must occur in the item's full path
/// ("Layer › New › Layer Via Copy"), in any order; case is ignored unless Match Case is ticked.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MenusSearch {
    pub(crate) text: String,
    pub(crate) match_case: bool,
}

impl MenusSearch {
    /// Whether the menu item `row` is listed: every word is in its path and label as shown, or in the English ones.
    pub(crate) fn finds(&self, row: &Row) -> bool {
        let words: Vec<&str> = self.text.split_whitespace().collect();
        if words.is_empty() {
            return true;
        }
        let lang = crate::i18n::current();
        let english = format!("{} › {}", row.path.join(" › "), row.label);
        let shown_path: Vec<&str> = row.path.iter().map(|p| crate::i18n::tr(lang, p)).collect();
        let shown = format!("{} › {}", shown_path.join(" › "), crate::i18n::tr_id(lang, row.command.id.as_str(), &row.label));
        let has_all = |text: &str| {
            if self.match_case {
                words.iter().all(|w| text.contains(*w))
            } else {
                let text = text.to_lowercase();
                words.iter().all(|w| text.contains(&w.to_lowercase()))
            }
        };
        has_all(&english) || has_all(&shown)
    }
}

/// The built-in sets: PhotoCraft's defaults.
fn builtins() -> [(&'static str, Overrides); 1] {
    [(DEFAULTS_NAME, Overrides::new())]
}

/// The saved sets of `prefs` as the dialog's `Profiles`. The defaults are the active set when the
/// preferences name none.
pub(crate) fn profiles_of(prefs: &Preferences) -> Profiles {
    let sets: Vec<Value> = prefs.shortcut_sets.iter().map(|(name, set)| json!({"name": name, "overrides": keymap_defs::set_overrides(set)})).collect();
    serde_json::from_value(json!({"active": prefs.shortcut_set, "sets": sets})).unwrap_or_default()
}

/// The keymap the dialog and the offer edit: the rows the runtime catalog binds, the platform the
/// runtime's keymap is built for, and the preferences' bindings as overrides.
pub(crate) fn draft_keymap(app: &PhotocraftApp) -> Keymap {
    let platform = windows::os_of(app.ctx());
    // The runtime catalog's held rows while they are current; built here before the first frame holds them.
    let rows = match app.framework.catalog_rows_at(app.session.actions().list.revision(), app.session.prefs.catalog_rev()) {
        Some(rows) => rows.to_vec(),
        None => crate::shortcut_dispatch::command_rows(app),
    };
    // The list shows the Type menu's one convert toggle, not the two engine convert commands behind it (#18338). They
    // stay in the runtime catalog, so a key saved for either keeps working, and the list shows one of them again while a
    // saved key (or a saved set's) is on it, so that key can be seen and cleared.
    let prefs = app.session.prefs();
    let saved = |id: &str| {
        prefs.shortcuts.contains_key(id)
            || prefs.alternate_shortcuts.contains_key(id)
            || prefs.shortcut_sets.values().any(|set| set.shortcuts.contains_key(id) || set.alternate_shortcuts.contains_key(id))
    };
    let mut rows: Vec<_> = rows
        .into_iter()
        .filter(|row| !matches!(row.command.id.as_str(), "type.convertToParagraphText" | "type.convertToPointText") || saved(row.command.id.as_str()))
        .chain(crate::shortcut_dispatch::bridged_rows())
        .collect();
    // The recent-file slots (`file.openRecent.N`) are positions, not commands: they are left out of the shortcut list.
    // The Menus tab reads the menu rows, which keep them, so a slot hidden earlier can be shown again.
    rows.retain(|row| !row.command.id.starts_with("file.openRecent."));
    // A run started with Use Legacy Undo Shortcuts lists the undo keys it uses as their defaults (#14319).
    crate::shortcut_dispatch::legacy_undo_defaults(&mut rows, app.session.prefs().legacy_undo_keys);
    Keymap::new(rows, Scopes::new(), platform).with_reserved(reserved::system(platform)).with_overrides(keymap_defs::prefs_overrides(app.session.prefs()))
}

/// How a `.kys` set is read for review and for the offer: rows without a key leave their command
/// alone, and the user's earlier answers come first.
pub(crate) fn import_options(answers: &ImportAnswers) -> ImportOptions {
    ImportOptions {
        remembered: answers.targets.clone(),
        codes: answers.codes.clone(),
        none_defined: NoneDefined::Keep,
        suggest: true,
        ..ImportOptions::default()
    }
}

/// The text of a set file's bytes, or why it is not one.
pub(crate) fn kys_text(name: &str, bytes: &[u8]) -> Result<String, String> {
    std::str::from_utf8(bytes).map(str::to_owned).map_err(|_| format!("{name}: not a keyboard shortcut set (.kys): not UTF-8"))
}

/// Opens the dialog (when it is not open) on tab `tab`: 0 Keyboard Shortcuts, 1 Menus.
pub fn open(app: &mut PhotocraftApp, tab: u64) {
    if app.prefs_rt.shortcuts.is_some() {
        return;
    }
    let prefs = app.session.prefs();
    let session = ShortcutsSession {
        state: if tab == 1 { DialogState::new().with_tab("menus") } else { DialogState::new() },
        profiles: profiles_of(prefs),
        keymap: draft_keymap(app),
        menus: MenusDraft::of(&prefs.menus),
        menus_search: MenusSearch::default(),
        pending_import: None,
        remembered: ImportAnswers::default(),
        legacy_channel: prefs.use_legacy_channel_shortcuts,
        // The category the last opening showed, Cancel or OK alike.
        pending_area: app.prefs_rt.shortcuts_area.clone(),
    };
    app.prefs_rt.shortcuts = Some(session);
}

/// Whether the dialog is open: the runtime's keys step aside for its modal.
pub fn shortcuts_open(app: &PhotocraftApp) -> bool {
    app.prefs_rt.shortcuts.is_some()
}

/// The id the control channel knows the dialog by: Edit › Keyboard Shortcuts and Edit › Menus reply with it,
/// `ui.inspect` lists the dialog under it, and `ui.dialog.cancel` closes it. The dialog draws outside the framework's
/// dialog host, which has no id for it (#15544).
pub(crate) const CONTROL_ID: &str = "shortcuts";

/// The reply of a command that opened the dialog.
pub(crate) fn control_reply() -> Value {
    json!({"dialog": CONTROL_ID})
}

/// The dialog as `ui.inspect` lists it among the dialogs while it is open, in the host's entry shape.
pub(crate) fn inspect(app: &PhotocraftApp) -> Option<Value> {
    shortcuts_open(app).then(|| json!({"id": CONTROL_ID, "key": "edit.keyboardShortcuts", "parent": null, "fields": {}}))
}

/// Cancel for a control client, as the dialog's Cancel: the session goes and nothing it edited is saved. False with
/// the dialog closed.
pub(crate) fn cancel(app: &mut PhotocraftApp) -> bool {
    app.prefs_rt.shortcuts.take().is_some()
}

/// Whether the dialog is recording a chord: the key goes to the recorder and runs nothing, and the
/// native menu bar pauses its key equivalents.
pub fn recording(app: &PhotocraftApp) -> bool {
    app.prefs_rt.shortcuts.as_ref().is_some_and(|session| session.state.is_recording())
}

/// Queues the text of a set for review on the dialog's next pass.
pub(crate) fn queue_import(app: &mut PhotocraftApp, text: String) {
    open(app, 0);
    if let Some(session) = app.prefs_rt.shortcuts.as_mut() {
        session.pending_import = Some(text);
    }
}

/// The dialog's options: Photoshop's Shortcuts For areas, the conflict bar, `.kys` files in and
/// out, the summary, one Undo button that steps the last change and turns into Redo (#14314), and
/// a pressed key that waits in its cell for Accept, with the instructions under the list while no
/// cell is being edited (#14310), and a Match Case box beside Search (#14317).
fn options() -> Options {
    let kys = Format::new(KYS_FORMAT, "Photoshop Keyboard Shortcuts (.kys)", &["kys", "psp"]);
    Options::default().with(|o| {
        o.title = Some(tl!("Keyboard Shortcuts and Menus").to_string());
        o.areas = shortcuts_for();
        // The Shortcuts For dropdown offers PhotoCraft's four categories and nothing else, and opens
        // on the first of them.
        o.own_areas = true;
        o.conflicts = ConflictMode::Ask;
        o.import_formats = vec![kys];
        o.export_formats = vec![kys];
        o.summary = true;
        o.match_case = true;
        o.undo = UndoButtons::Toggle;
        o.cell_edit = CellEdit::Pending;
        o.pending_note = Some(Box::new(|_, binding| action_key_note(binding)));
        o.accept = Some(Box::new(command_key));
        o.instructions = Some(
            tl!("To change a shortcut: choose the set to change, or make a copy with New Set. Click the command's shortcut, press the keys, then press Accept or Enter. OK saves the set.")
                .to_string(),
        );
    })
}

/// The dialog's rule for a key typed into a row: a tool takes only a letter A-Z ([`tool_key`]), a menu command needs
/// Ctrl or an F-key ([`menu_command_key`]).
fn command_key(def: &CommandDef, binding: &Binding) -> Result<(), String> {
    tool_key(def, binding)?;
    menu_command_key(def, binding)
}

/// A tool refuses any key but a letter A-Z, alone or with Shift, with the reference application's message, and keeps
/// its key (#14308): Ctrl, Cmd, Alt, F-keys, digits and punctuation. Held tools and the other rows filed under Tools
/// (D, X, the bracket keys) are not tools and keep today's handling.
pub(super) fn tool_key(def: &CommandDef, binding: &Binding) -> Result<(), String> {
    let chord = binding.trigger.chord;
    if !matches!(def.kind, CommandKind::Tool { .. }) || (chord.key.is_letter() && !chord.mods.cmd && !chord.mods.ctrl && !chord.mods.alt) {
        return Ok(());
    }
    let key = binding.trigger.display(Platform::current());
    Err(crate::i18n::fmt(tl!("{key} is an invalid shortcut.  You can only use A-Z for tool shortcuts."), &[("key", &key)]))
}

/// A menu command refuses a key with neither Ctrl (Cmd on macOS) nor an F-key, with the reference application's
/// message, and keeps its key (#14307). Tools, held tools, the rows filed under Tools or Actions and commands outside
/// the menus (Tab, D, X) keep any key, and so does a command's own default key (Quick Mask's Q).
pub(super) fn menu_command_key(def: &CommandDef, binding: &Binding) -> Result<(), String> {
    let in_menus = def.paths.first().and_then(|path| path.first()).is_some_and(|top| crate::menus::TOP_MENUS.contains(&top.as_str()));
    let chord = binding.trigger.chord;
    let allowed = chord.mods.cmd || chord.mods.ctrl || chord.is_function_key();
    if matches!(def.kind, CommandKind::Tool { .. } | CommandKind::Momentary)
        || !in_menus
        || allowed
        || def.defaults.iter().any(|d| d.trigger == binding.trigger)
    {
        return Ok(());
    }
    let key = binding.trigger.display(Platform::current());
    Err(crate::i18n::fmt(tl!("{key} is an invalid shortcut.  Menu commands must include Ctrl and/or an F-key in their shortcuts."), &[("key", &key)]))
}

/// The warning on a free function key with modifiers waiting in a shortcut cell: an action can be
/// given the same key, and the action's key then wins over the command's (#14310).
fn action_key_note(binding: &Binding) -> Option<String> {
    let chord = binding.trigger.chord;
    (chord.is_function_key() && !chord.mods.is_none() && !binding.trigger.is_hold())
        .then(|| tl!("This key is free, but an action can be given it too, and then the action runs instead of this command.").to_string())
}

/// The dialog over the session's parts for one pass.
fn dialog<'a>(keymap: &'a mut Keymap, profiles: &'a mut Profiles, builtins: &'a Builtins<'a>, options: &'a Options) -> ShortcutsDialog<'a> {
    ShortcutsDialog::new(keymap).sets(profiles, builtins).options(options)
}

/// One pass of the dialog while it is open.
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    pass(app, ui, false);
}

/// One pass; with `press_ok` the pass presses OK first. The session is out of `app.prefs_rt`
/// during the pass, so nothing in the pass reads it through [`recording`].
fn pass(app: &mut PhotocraftApp, ui: &mut egui::Ui, press_ok: bool) {
    let Some(mut session) = app.prefs_rt.shortcuts.take() else { return };
    let rows = crate::menus::base_rows(app);
    let options = options();
    let builtins = builtins();
    let ShortcutsSession { state, profiles, keymap, menus, menus_search, pending_import, remembered, legacy_channel, pending_area } = &mut session;
    if let Some(key) = pending_area.take() {
        let _ = dialog(keymap, profiles, &builtins, &options).set_json_field(ui, state, "area", &json!(key));
    }
    if let Some(text) = pending_import.take() {
        review(ui, state, dialog(keymap, profiles, &builtins, &options), &text, remembered);
    }
    if press_ok {
        dialog(keymap, profiles, &builtins, &options).ok(ui, state);
    }
    let mut tabs = [menus_tab(&rows, menus, menus_search)];
    let was_legacy = app.session.prefs().use_legacy_undo_shortcuts;
    let mut legacy = was_legacy;
    let output = dialog(keymap, profiles, &builtins, &options)
        .tabs(&mut tabs)
        .under_sets(|ui| {
            legacy_undo_row(ui, &mut legacy);
            legacy_channel_row(ui, legacy_channel);
        })
        .show(ui, state);
    drop(tabs);
    if legacy != was_legacy {
        set_legacy_undo(app, legacy);
    }
    match output.outcome {
        Some(Outcome::Ok) => {
            if let Err(e) = save_keys(app, keymap, profiles).and_then(|_| save_menus(app, menus)).and_then(|_| save_legacy_channel(app, *legacy_channel)) {
                app.ui.status = crate::i18n::fmt(tl!("The keyboard shortcuts were not saved: {error}"), &[("error", &e)]);
                app.ui.status_error = true;
            }
        }
        Some(Outcome::Import { .. }) => ask_import(app, state),
        Some(Outcome::Export { name, json, .. }) => save_text(app, state, &format!("{name}.json"), json, false),
        Some(Outcome::ExportAs { format, name, keymap: exported, .. }) if format == KYS_FORMAT => {
            save_text(app, state, &format!("{name}.kys"), kys::write(&name, &exported), false);
        }
        Some(Outcome::Summary { name, html, .. }) => save_text(app, state, &format!("{name}.htm"), html, true),
        Some(Outcome::Remembered { targets, codes, .. }) => {
            remembered.targets.extend(targets);
            remembered.codes.extend(codes);
        }
        _ => {}
    }
    if let Some(snapshot) = state.snapshot(keymap) {
        // The category the dialog shows is the one the next opening starts on, Cancel and OK alike.
        app.prefs_rt.shortcuts_area = Some(snapshot.area);
    }
    if state.is_open() {
        app.prefs_rt.shortcuts = Some(session);
    }
}

/// The alert ticking Use Legacy Undo Shortcuts shows.
pub(crate) const LEGACY_UNDO_NOTE: &str = "This change will take effect the next time you start PhotoCraft.";

/// Use Legacy Undo Shortcuts (#14319), under the Set row. The keys of this run were chosen when it started, so the
/// list and the set don't change.
fn legacy_undo_row(ui: &mut egui::Ui, on: &mut bool) {
    let shown = Checkbox::new(Bind::given(*on)).label(tl!("Use Legacy Undo Shortcuts").to_string()).show(ui);
    if let Some(&value) = shown.events.value() {
        *on = value;
    }
}

/// Use Legacy Channel Shortcuts (#14325), below Use Legacy Undo Shortcuts. No message; the list and the set don't
/// change (100% still shows ⌘1): only the key dispatch follows it ([`crate::shortcut_dispatch::overrides`]).
fn legacy_channel_row(ui: &mut egui::Ui, on: &mut bool) {
    let shown = Checkbox::new(Bind::given(*on)).label(tl!("Use Legacy Channel Shortcuts").to_string()).show(ui);
    if let Some(&value) = shown.events.value() {
        *on = value;
    }
}

/// OK stores the dialog's Use Legacy Channel Shortcuts; it takes effect at once.
fn save_legacy_channel(app: &mut PhotocraftApp, on: bool) -> Result<Value, String> {
    if app.session.prefs().use_legacy_channel_shortcuts == on {
        return Ok(Value::Null);
    }
    app.run("prefs.set", json!({"path": "useLegacyChannelShortcuts", "value": on})).map_err(|e| e.to_string())
}

/// Stores Use Legacy Undo Shortcuts at once, outside the dialog's OK and Cancel: it is read at the next launch.
/// Ticking it says so in an alert with OK; unticking says nothing.
fn set_legacy_undo(app: &mut PhotocraftApp, on: bool) {
    if let Err(e) = app.run("prefs.set", json!({"path": "useLegacyUndoShortcuts", "value": on})) {
        app.ui.status = e.to_string();
        app.ui.status_error = true;
        return;
    }
    if on {
        crate::dialogs::alerts::alert(app, tl!(LEGACY_UNDO_NOTE));
    }
}

/// Opens the review of the set `text` holds (a `.kys` file, or craft-keymap JSON), or shows why it
/// cannot be read.
fn review(ui: &egui::Ui, state: &mut DialogState, dialog: ShortcutsDialog<'_>, text: &str, remembered: &ImportAnswers) {
    if text.trim_start().starts_with(['{', '[']) {
        if let Err(e) = dialog.import_json(ui, state, text) {
            state.show_error(e.to_string());
        }
        return;
    }
    match kys::read(text) {
        Ok(set) => dialog.review_import(ui, state, set, import_options(remembered)),
        Err(e) => state.show_error(kys_error_text(&e, &Env::of(ui).words::<ShortcutWords>())),
    }
}

/// Import…: ask for the file; the text is reviewed on the pass after it arrives.
fn ask_import(app: &mut PhotocraftApp, state: &mut DialogState) {
    let picked = app.pick_file_bytes_filtered(&["kys", "psp", "json"], |app, name, bytes| {
        let text = kys_text(&name, &bytes)?;
        queue_import(app, text);
        Ok(control_reply())
    });
    if let Err(e) = picked {
        state.show_error(e);
    }
}

/// Saves `text` through the save dialog under the suggested file name.
fn save_text(app: &mut PhotocraftApp, state: &mut DialogState, suggested: &str, text: String, open_after: bool) {
    if let Err(e) = save_file(app, suggested, text, open_after) {
        state.show_error(e);
    }
}

/// [`save_text`] without the dialog; with `open_after` the saved file opens in the default application.
pub(super) fn save_file(app: &mut PhotocraftApp, suggested: &str, text: String, open_after: bool) -> Result<Value, String> {
    // A set name can hold characters a file name can't.
    let name: String = suggested.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect();
    app.pick_save(&name, move |app, path| {
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, text.as_bytes())?;
        if open_after {
            crate::links::open_file(app, &path);
        }
        Ok(json!({"path": path}))
    })
}

/// Writes the bindings and sets of the dialog (or of an import) to the preferences in one
/// `edit.keyboardShortcuts` call: the one writer of the shortcut preferences. An action's function
/// key belongs to the action, not to a set, so the preferences' own stay whatever set was chosen.
pub(crate) fn save_keys(app: &mut PhotocraftApp, keymap: &Keymap, profiles: &Profiles) -> Result<Value, String> {
    let (mut set, mut alternates) = keymap_defs::overrides_to_prefs(keymap.overrides());
    let prefs = app.session.prefs();
    let is_action = |id: &String| id.starts_with(photocraft_engine::actions_cmds::PLAY_SHORTCUT_PREFIX);
    set.retain(|id, _| !is_action(id));
    alternates.retain(|id, _| !is_action(id));
    set.extend(prefs.shortcuts.iter().filter(|(id, _)| is_action(id)).map(|(id, key)| (id.clone(), key.clone())));
    alternates.extend(prefs.alternate_shortcuts.iter().filter(|(id, _)| is_action(id)).map(|(id, keys)| (id.clone(), keys.clone())));
    let builtins = builtins();
    let active = profiles.active_name(&builtins);
    // OK saves the dialog's bindings into the set in use.
    let sets: Map<String, Value> = profiles
        .sets()
        .iter()
        .map(|(name, overrides)| {
            let overrides = if name.as_str() == active { keymap.overrides() } else { overrides };
            let (mut shortcuts, mut alternate_shortcuts) = keymap_defs::overrides_to_prefs(overrides);
            shortcuts.retain(|id, _| !is_action(id));
            alternate_shortcuts.retain(|id, _| !is_action(id));
            (name.clone(), json!({"shortcuts": shortcuts, "alternateShortcuts": alternate_shortcuts}))
        })
        .collect();
    let active = if active == DEFAULTS_NAME { "" } else { active };
    // The dialog refused a menu command's bare key as it was typed (#14307); an imported set keeps its keys.
    let call = json!({"reset": true, "set": set, "alternates": alternates, "sets": sets, "activeSet": active, "allowUnknown": true, "removeConflicts": false, "checkMenuKeys": false});
    app.run("edit.keyboardShortcuts", call).map_err(|e| e.to_string())
}

/// Writes the Menus tab's draft to the preferences.
fn save_menus(app: &mut PhotocraftApp, menus: &MenusDraft) -> Result<Value, String> {
    let call = json!({"values": {"menus": {"hidden": menus.hidden, "colors": menus.colors}}});
    app.run("prefs.set", call).map_err(|e| e.to_string())
}

/// The Menus tab: a search row, then a row per menu item with a Visible check and a colour.
fn menus_tab<'a>(rows: &'a [Row], draft: &'a mut MenusDraft, search: &'a mut MenusSearch) -> DialogTab<'a> {
    DialogTab::new("menus", tl!("Menus").to_string(), move |ui| menus_body(ui, rows, &mut *draft, &mut *search))
}

/// The Menus tab's body; true when the draft changed. `rows` are the menu items before the
/// customization, so a hidden item is listed here to be shown again.
fn menus_body(ui: &mut egui::Ui, rows: &[Row], draft: &mut MenusDraft, search: &mut MenusSearch) -> bool {
    let before = draft.clone();
    LayoutRow::new().show(ui, |ui, _| {
        TextField::search(tl!("Search").to_string(), Bind::bound(&mut search.text)).placeholder(tl!("Search in Application Menus").to_string()).show(ui);
        let ticked = Checkbox::new(Bind::given(search.match_case)).label(tl!("Match Case").to_string()).show(ui);
        if let Some(&on) = ticked.events.value() {
            search.match_case = on;
        }
    });
    if ui.button(tl!("Show All Menu Items")).clicked() {
        draft.hidden.clear();
    }
    let items: Vec<&Row> = rows.iter().filter(|row| row.label != "---" && search.finds(row)).collect();
    let colors = menu_color_entries();
    let height = ui.spacing().interact_size.y;
    // PLAN: the framework `Table` draws a value in each cell and cannot hold a Checkbox or a Select, so the rows are laid out by hand.
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, height, items.len(), |ui, range| {
        for row in &items[range] {
            let id = row.command.id.as_str();
            with_env(
                ui,
                |set| set.id_salt = Some(egui::Id::unique(id)),
                |ui| {
                    LayoutRow::new().show(ui, |ui, _| {
                        Text::new(format!("{} › {}", row.path.join(" › "), row.label)).show(ui);
                        // Items that can't be hidden (File › Close, Save…, Edit › Menus…) have no visibility
                        // control at all, as in the reference application (#5096, #14335).
                        if MenuCustomization::hideable(id) {
                            let visible = !draft.hidden.contains(id);
                            let shown = Checkbox::new(Bind::given(visible)).label(tl!("Visible").to_string()).show(ui);
                            match shown.events.value() {
                                Some(&true) => {
                                    draft.hidden.remove(id);
                                }
                                Some(&false) => {
                                    draft.hidden.insert(id.to_owned());
                                }
                                None => {}
                            }
                        }
                        let current = draft.colors.get(id).map_or("none", String::as_str).to_owned();
                        let current = MENU_COLORS.iter().copied().find(|c| *c == current).unwrap_or("none");
                        let picked = Select::new(tl!("Color").to_string(), Bind::given(current), &colors).show(ui);
                        if let Some(&color) = picked.events.value() {
                            if color == "none" {
                                draft.colors.remove(id);
                            } else {
                                draft.colors.insert(id.to_owned(), color.to_owned());
                            }
                        }
                    });
                },
            );
        }
    });
    *draft != before
}

/// The Menus tab's Color list (#14336), as the reference application has it: None, a separator,
/// then the eleven colours with their names capitalised and a swatch each (the colour a menu row
/// takes on a light menu, as measured).
fn menu_color_entries() -> Vec<Entry<&'static str>> {
    let mut entries = Vec::with_capacity(MENU_COLORS.len() + 1);
    for c in MENU_COLORS {
        let mut name = c.to_owned();
        if let Some(first) = name.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        let entry = Entry::new(c, tl!(&name).to_string());
        entries.push(match menu_color_swatch(c) {
            Some([r, g, b]) => entry.swatch(Srgba::rgb(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0)),
            None => entry,
        });
        if c == "none" {
            entries.push(Entry::separator());
        }
    }
    entries
}

/// The swatch of an Edit › Menus colour: a light menu row's colour in the reference application.
fn menu_color_swatch(c: &str) -> Option<[u8; 3]> {
    Some(match c {
        "red" => [243, 197, 198],
        "orange" => [243, 223, 197],
        "yellow" => [237, 243, 197],
        "green" => [198, 243, 197],
        "seafoam" => [205, 255, 252],
        "blue" => [197, 217, 243],
        "indigo" => [183, 185, 247],
        "magenta" => [233, 161, 193],
        "fuchsia" => [221, 172, 221],
        "violet" => [218, 197, 243],
        "gray" => [221, 221, 221],
        _ => return None,
    })
}

/// Test hook: adds `binding` to `command` in the open dialog's draft keymap, as the dialog's own edit does.
#[cfg(test)]
pub(crate) fn assign(
    app: &mut PhotocraftApp,
    command: &CommandRef,
    binding: craft::keymap::Binding,
    policy: craft::keymap::Policy,
) -> Result<craft::keymap::Assigned, craft::keymap::AssignError> {
    let session = app.prefs_rt.shortcuts.as_mut().ok_or(craft::keymap::AssignError::UnknownCommand)?;
    session.keymap.assign(command, binding, policy)
}

/// Test hook: makes `binding` the only binding of `command` in the open dialog's draft keymap, as recording over its
/// key in the dialog does.
#[cfg(test)]
pub(crate) fn rebind(
    app: &mut PhotocraftApp,
    command: &CommandRef,
    binding: craft::keymap::Binding,
    policy: craft::keymap::Policy,
) -> Result<craft::keymap::Assigned, craft::keymap::AssignError> {
    let session = app.prefs_rt.shortcuts.as_mut().ok_or(craft::keymap::AssignError::UnknownCommand)?;
    session.keymap.set_bindings(command, vec![binding], policy)
}

/// Test hook: sets a dialog field, as the user editing it would: `area` picks the Shortcuts For
/// category, `search` types in the search field.
#[cfg(test)]
pub(crate) fn set_field(app: &mut PhotocraftApp, ctx: &egui::Context, field: &str, value: serde_json::Value) -> Result<(), String> {
    let Some(mut session) = app.prefs_rt.shortcuts.take() else { return Err("the dialog is closed".to_owned()) };
    let options = options();
    let builtins = builtins();
    let mut out = Err("the dialog drew no pass".to_owned());
    crate::testing::run_ui(ctx, Default::default(), |ui| {
        let ShortcutsSession { state, profiles, keymap, .. } = &mut session;
        out = dialog(keymap, profiles, &builtins, &options).set_json_field(ui, state, field, &value);
    });
    app.prefs_rt.shortcuts = Some(session);
    out
}

/// Test hook: picks the Shortcuts For category `key`, as the dropdown does.
#[cfg(test)]
pub(crate) fn set_area(app: &mut PhotocraftApp, ctx: &egui::Context, key: &str) -> Result<(), String> {
    set_field(app, ctx, "area", json!(key))
}

/// Test hook: types `text` in the dialog's search field.
#[cfg(test)]
pub(crate) fn search(app: &mut PhotocraftApp, ctx: &egui::Context, text: &str) -> Result<(), String> {
    set_field(app, ctx, "search", json!(text))
}

/// Test hook: presses OK in the open dialog and handles the outcome, in one pass on `ctx`.
#[cfg(test)]
pub(crate) fn press_ok(app: &mut PhotocraftApp, ctx: &egui::Context) {
    crate::testing::run_ui(ctx, Default::default(), |ui| pass(app, ui, true));
}
