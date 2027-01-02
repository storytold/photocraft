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

use craft::behavior::IconId;
use craft::keymap::import::kys;
use craft::keymap::{
    Binding, Builtins, CommandDef, CommandKind, CommandRef, ImportOptions, Keymap, NoneDefined, Overrides, Platform, Profiles, Scopes, reserved,
};
use craft::menu::Row;
use craft::menu::shortcuts::{
    Area, CellEdit, ConflictMode, DialogState, DialogTab, Format, Options, Outcome, ShortcutWords, ShortcutsDialog, UndoButtons, kys_error_text,
};
use craft::theme::Srgba;
use craft::theme::Variant;
use craft::ui::buttons::{IconButton, ToggleButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _};
use craft::ui::controls::disclosure::Disclosure;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::display::Text;
use craft::ui::layout_components::Row as LayoutRow;
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Env, with_env};
use craft::ui::runtime::windows;
use craft::ui::text::TextField;
use photocraft_engine::keymap_defs;
use photocraft_engine::menu_sets::{self, MenuSet};
use photocraft_engine::prefs::taskspaces;
use photocraft_engine::prefs::{MENU_COLORS, MenuCustomization, Preferences};
use photocraft_engine::shortcut_sets::{DEFAULTS_NAME, set_name};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

use crate::PhotocraftApp;
use crate::dialogs::alerts;

/// The id of the `.kys` format in the dialog's import and export lists.
const KYS_FORMAT: &str = "kys";

/// The Shortcuts For category of the commands in the application's own menus.
pub(crate) const MENU_AREA: &str = "shortcutsFor.applicationMenus";
/// The Shortcuts For category of commands in panel flyout menus.
pub(crate) const PANEL_AREA: &str = "shortcutsFor.panelMenus";
/// The Shortcuts For category of the toolbar tools.
pub(crate) const TOOL_AREA: &str = "shortcutsFor.tools";
/// The Shortcuts For category of the full-window workspaces.
pub(crate) const TASKSPACES_AREA: &str = "shortcutsFor.taskspaces";

/// Whether the command selects a tool.
fn is_tool(b: &craft::keymap::CommandDef) -> bool {
    matches!(b.kind, craft::keymap::CommandKind::Tool { .. })
}

/// The panel title and command label from a catalog-authored flyout path.
fn panel_path(row: &CommandDef) -> Option<(&str, &str)> {
    row.paths.iter().find_map(|path| match path.as_slice() {
        [title, category, label] if category == "Panel Menus" => Some((title.as_str(), label.as_str())),
        _ => None,
    })
}

/// Whether the command is a key used inside one of the workspaces (Select and Mask, Content-Aware Fill, #25170).
fn is_taskspace(b: &craft::keymap::CommandDef) -> bool {
    taskspaces::taskspace_key(&b.command.id).is_some()
}

/// Whether the command belongs to the tool rail: a tool, or one of its keys (the group's next tool,
/// a held tool, a smoothing digit).
fn on_the_tool_rail(b: &craft::keymap::CommandDef) -> bool {
    is_tool(b) || b.paths.iter().any(|path| path.first().is_some_and(|top| *top == "Tools"))
}

/// A Tools row's place in the list: a tool's place in the default toolbar (#25168). The rail's other keys (fill keys,
/// a group's next tool, held tools, brush smoothing and the default and switch colours commands (#27761)) have none
/// and follow in catalog order; `command_rows` lists default colours before switch colours.
fn toolbar_rank(b: &craft::keymap::CommandDef) -> Option<usize> {
    crate::tool_shortcuts::tool(&b.command.id).map(crate::panels::toolbar::toolbar_position).filter(|p| *p != usize::MAX)
}

/// The Shortcuts For category a catalog row belongs to.
/// One row lands in one category: a workspace's keys (its tools too) are the workspace's, then the tool rail wins
/// over a menu path, then the panel commands. Application Menus is the last of the four and takes every other row, including a
/// command the menu catalog and the tool rail both leave out (`prefs.get`, `channel.list`, ...): with
/// only these four categories offered, a row without a home would be unreachable in the dialog.
/// `every_row_of_the_catalog_has_exactly_one_category` keeps it that way.
pub(crate) fn category_of(b: &craft::keymap::CommandDef) -> &'static str {
    if is_taskspace(b) {
        TASKSPACES_AREA
    } else if on_the_tool_rail(b) {
        TOOL_AREA
    } else if panel_path(b).is_some() {
        PANEL_AREA
    } else {
        // The application menus, and everything PhotoCraft has no menu row for.
        MENU_AREA
    }
}

/// A command's place in the menu bar: its row in the menu catalog, so the Application Menus tree lists each menu's
/// commands and submenus in menu order. A command the catalog has no row for comes after them.
fn menu_rank(def: &CommandDef) -> usize {
    static RANKS: std::sync::LazyLock<std::collections::HashMap<&'static str, usize>> = std::sync::LazyLock::new(|| {
        let mut ranks = std::collections::HashMap::new();
        for (at, (_, _, _, id)) in crate::menu_catalog::CATALOG.iter().enumerate() {
            ranks.entry(*id).or_insert(at);
        }
        ranks
    });
    RANKS.get(def.command.id.as_str()).copied().unwrap_or(usize::MAX)
}

/// The Shortcuts For categories, in the order the dialog lists them: the commands of the application's
/// menus, the panel commands, the tools, and the full-window workspaces. Each names the command column
/// after itself and says where the search field searches (#14315).
pub(crate) fn shortcuts_for() -> Vec<Area> {
    vec![
        Area::new(MENU_AREA, tl!("Application Menus"), |b| category_of(b) == MENU_AREA)
            .heading(tl!("Application Menu Command"))
            .search_hint(tl!("Search in Application Menus"))
            // As measured: the menus as a tree that opens closed, and a second key on its own row (#25167).
            .tree_order(&crate::menus::TOP_MENUS)
            .tree_rank(menu_rank)
            .key_rows(),
        Area::new(PANEL_AREA, tl!("Panel Menus"), |b| category_of(b) == PANEL_AREA)
            .heading(tl!("Panel Menu Command"))
            .search_hint(tl!("Search in Panel Menus")),
        Area::new(TOOL_AREA, tl!("Tools"), |b| category_of(b) == TOOL_AREA)
            .heading(tl!("Tool Panel Command"))
            .search_hint(tl!("Search in Tools"))
            .order_by(toolbar_rank)
            .with_icons(),
        Area::new(TASKSPACES_AREA, tl!("Taskspaces"), |b| category_of(b) == TASKSPACES_AREA)
            .heading(tl!("Taskspace Command"))
            .search_hint(tl!("Search in Taskspaces")),
    ]
}

/// The Set row's two questions (#14450). The switch question's text says "shortcuts" on the Menus
/// tab too, as measured, double space and all; the Delete question names the set in its place.
const SWITCH_ASK: &str = "Selecting a different set will result in a loss of all unsaved shortcuts.  Save your changes before switching sets?";
const DELETE_ASK: &str = "Are you sure you want to send {name} to the recycle bin?";

/// Both boxes carry the dialog's own name as their title, as measured for the switch question. The
/// Delete box's title is not measured, and this is the title the reference gives the box next to it.
const BOX_TITLE: &str = "Keyboard Shortcuts and Menus";

/// The number the next dialog session takes: a fresh one for every `open`. See
/// [`ShortcutsSession::id`].
static NEXT_SESSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The open Keyboard Shortcuts and Menus dialog, at `app.prefs_rt.shortcuts`.
pub(crate) struct ShortcutsSession {
    /// Which opening of the dialog this draft belongs to. The dialog's Cancel and `ui.dialog.cancel`
    /// take the draft away and leave an open question standing, and the next `open` starts a fresh
    /// draft of the preferences. A question, and a Save dialog it asked for a name through, names
    /// the session it was opened on, so an answer that arrives late cannot move a draft that never
    /// saw it (#14450).
    pub(crate) id: u64,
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
    /// The Menus tab's open nodes and selected row (#14338): OK keeps them for the next opening.
    pub(crate) menus_tree: MenusTree,
    /// The Menus tab's Menu For choice (#14447): kept for the next opening, Cancel and OK alike.
    pub(crate) menus_for: MenusFor,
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

/// What the Menus tab edits: the hidden items and the colour of each item, by command id, plus the
/// named sets the Set row keeps (#14450) and the one in use ("" is the built-in set).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MenusDraft {
    pub(crate) hidden: BTreeSet<String>,
    pub(crate) colors: BTreeMap<String, String>,
    /// The saved sets as the dialog edits them, keyed by name; the same shape the preferences keep.
    pub(crate) sets: BTreeMap<String, MenuSet>,
    /// Copies before the first edit, including sets found only on disk. A refused write keeps this copy.
    original_sets: BTreeMap<String, Option<MenuSet>>,
    /// Scan errors by set name, including the discovered path. Save cannot safely infer the
    /// contents of these files from a preferences copy.
    unreadable: BTreeMap<String, String>,
    /// Unreadable sets deleted in this session whose corrupt file has not yet been trashed at OK.
    /// While still absent from `sets`, each reserves a slot against `menu_sets::MAX_SETS` so a
    /// failed trash at OK can still restore its saved preferences copy without exceeding the cap.
    unreadable_deletes: BTreeSet<String>,
    /// The set the row names as the one in use; "" is the built-in set.
    pub(crate) set: String,
    /// Set by Save on the built-in set and by New: the pass asks the file service for a name once.
    pub(crate) ask_name: bool,
    /// Set by Save on the built-in set or by New when `sets` is already at the engine's cap: the
    /// pass shows the engine's cap line instead of asking the file service for a name.
    pub(crate) cap_refused: bool,
    /// Set by anything that changed `sets` or `set`: OK writes them through `edit.menus`.
    pub(crate) sets_changed: bool,
    /// Set by picking another entry while the rows differ from the set in use: the pass asks the
    /// switch question before anything moves (#14450).
    pub(crate) ask_switch: Option<String>,
    /// Set by a Delete click: the pass asks the Delete question before the set goes (#14450).
    pub(crate) ask_delete: bool,
    /// Set with `ask_name` by Yes of the switch question, when the set in use has no saved copy to
    /// write (the built-in set, or a name the engine refuses): the picked target, applied once the
    /// Save dialog has answered. `ask_new_name` clears it, so a later Save or New cannot pick it up.
    pub(crate) switch_target: Option<String>,
    /// Set by the row's Save on a saved set and by Yes of the switch question on one: OK writes that
    /// set's `.mnu` file, which is where the reference application keeps a set it has saved (#14450).
    /// The value is the file the Save dialog chose, when there was one, or `None` for the set's own
    /// file; a set that never picked one goes to the menu-sets folder, and one the folder was found
    /// holding goes back to that file (`file_paths`). A re-save of a set keeps the destination it
    /// already has rather than replacing it.
    pub(crate) file_write: BTreeMap<String, Option<String>>,
    /// Set when the menu-sets folder is read at open: the file each discovered set was found in, as
    /// the folder lists it. Save and Delete of such a set take that file, because the set's own name
    /// does not always reproduce it — a folder that lists `Darkroom.mnu` has that file, not the
    /// `Darkroom.MNU` `menu_sets::path_of` would name (#14450).
    pub(crate) file_paths: BTreeMap<String, PathBuf>,
    /// Set by Yes of the Delete question: OK takes that set's `.mnu` file away too, so the folder does
    /// not offer the set back on the next open (#14450). Each entry holds every file target confirmed
    /// for that name — the one its Save dialog had chosen, or the one the folder scan found it in,
    /// or `None` for the menu-sets folder's own name for the set — so deleting, recreating elsewhere,
    /// and deleting again before OK still trashes the earlier file too.
    pub(crate) file_delete: BTreeMap<String, Vec<Option<PathBuf>>>,
}

impl MenusDraft {
    fn of(menus: &MenuCustomization) -> Self {
        MenusDraft { hidden: menus.hidden.iter().cloned().collect(), colors: menus.colors.clone(), ..Default::default() }
    }

    /// The draft the Menus tab starts from: the menus in use, the saved sets, and the set in use.
    fn of_prefs(prefs: &Preferences) -> Self {
        MenusDraft { sets: prefs.menu_sets.clone(), set: prefs.menu_set.clone(), ..MenusDraft::of(&prefs.menus) }
    }

    /// The draft's menus as a set: what Save stores.
    fn menus(&self) -> MenuSet {
        MenuSet { hidden: self.hidden.iter().cloned().collect(), colors: self.colors.clone() }
    }

    /// Do the draft's menus differ from the saved copy of the set in use? The row's "(modified)"
    /// and Save's enablement read this; the engine compares the same way (`menu_sets::differs`).
    fn modified(&self) -> bool {
        menu_sets::differs(&self.sets, &self.set, &self.menus())
    }

    /// The set in use as the row shows it: the built-in set's name for "", with "(modified)" while
    /// the menus differ from it. The first edit renames it in place, as measured (#14450).
    fn shown_name(&self) -> String {
        let base = if self.set.is_empty() { DEFAULTS_NAME.to_string() } else { self.set.clone() };
        if self.modified() { format!("{base} (modified)") } else { base }
    }

    /// The Save dialog's default name: the shown name plus " Copy", ending in the extension the
    /// set's name drops ("<defaults> (modified) Copy.MNU", "<defaults> Copy.MNU"), as measured
    /// (#14450). The extension is part of the name: a set named `Web.v2` would otherwise come back
    /// from `file_stem()` as `Web` and replace an existing `Web` set.
    fn copy_name(&self) -> String {
        format!("{} Copy.MNU", self.shown_name())
    }

    /// Whether Save can store the menus as they stand: the set is modified, and its name is one the
    /// engine would take. A name from a hand-edited settings file may not be, and Save could not
    /// write it; the built-in set needs a name from the Save dialog, so it has nothing to check.
    fn can_save(&self) -> bool {
        self.modified() && (self.set.is_empty() || set_name(&self.set).is_ok())
    }

    /// Whether `sets` (plus slots reserved for pending unreadable-set deletions that may need to
    /// roll back at OK) is already at the engine's cap (`menu_sets::MAX_SETS`).
    fn at_set_cap(&self) -> bool {
        let reserved = self.unreadable_deletes.iter().filter(|name| !self.sets.contains_key(name.as_str())).count();
        self.sets.len() + reserved >= menu_sets::MAX_SETS
    }

    /// Ask the Save dialog for a new set's name, unless `sets` already holds as many sets as the
    /// engine stores (`menu_sets::MAX_SETS`): a 65th name could only produce sets the engine
    /// refuses to write, so the pass shows the engine's cap line and the dialog stays open.
    fn ask_new_name(&mut self) {
        // A Save or New click is its own ask: it never carries a switch the row did not finish.
        self.switch_target = None;
        if self.at_set_cap() {
            self.cap_refused = true;
        } else {
            self.ask_name = true;
        }
    }

    /// Choose the set `name` ("" or the built-in name: the built-in set) and load its menus into
    /// the rows, dropping unsaved edits: what the switch question's "No" does, and what a pick of an
    /// unmodified set does without asking (#14450).
    fn choose(&mut self, name: &str) {
        // The built-in entry's value is ""; a hand-edited settings file can also hold a set named
        // like the built-in one, and the built-in entry still gives the built-in menus.
        let built_in = name.is_empty() || name.eq_ignore_ascii_case(DEFAULTS_NAME);
        // `set_entries` builds every saved entry out of `sets`, so a picked name that is not the
        // built-in one is one of them; anything else reads as the built-in set rather than guessing.
        let loaded = if built_in { None } else { self.sets.get(name).cloned() };
        let set = loaded.unwrap_or_default();
        self.hidden = set.hidden.iter().cloned().collect();
        self.colors = set.colors.clone();
        self.set = if built_in { String::new() } else { name.to_string() };
        self.sets_changed = true;
    }

    /// Store the menus as they now stand in the set `name` and use it: Save on a saved set, and
    /// what a name from the Save dialog becomes.
    fn store(&mut self, name: &str) {
        self.original_sets.entry(name.to_owned()).or_insert_with(|| self.sets.get(name).cloned());
        self.sets.insert(name.to_owned(), self.menus());
        self.set = name.to_owned();
        self.sets_changed = true;
    }

    /// Delete the saved set in use and move the row back to the built-in set; the menus on screen
    /// stay, as the engine's `deleteSet` leaves them (#14450).
    fn delete(&mut self) {
        self.sets.remove(&self.set);
        self.set.clear();
        self.sets_changed = true;
    }

    /// Yes of the switch question: save the rows as they stand, then switch to `target`. A saved set
    /// takes the write straight away — the measured rule that Save on a saved set overwrites it
    /// without a dialog — while the built-in set, and a name from a hand-edited settings file that
    /// the engine would refuse, can only get their name from the Save dialog: there the switch waits
    /// on `switch_target`, and a cancelled name dialog leaves the row on its set and its edits
    /// (#14450, and #14326's measurement of the same box on the other tab).
    fn save_then_switch(&mut self, target: &str) {
        if !self.set.is_empty() && set_name(&self.set).is_ok() {
            let name = self.set.clone();
            self.store(&name);
            // Yes saves the set the way its Save button does, and the set's file with it. A file the
            // Save dialog already chose for that set stays its file: only a set with no chosen file
            // is queued to the menu-sets folder, so a re-save cannot send one elsewhere back.
            self.file_write.entry(name).or_insert(None);
            self.choose(target);
        } else if self.at_set_cap() {
            // The save could only name a set the engine refuses to store: the cap line the row's
            // own New shows, and the row does not move.
            self.cap_refused = true;
        } else {
            self.ask_name = true;
            self.switch_target = Some(target.to_owned());
        }
    }

    /// The file of a set, as the draft knows it at this moment: the one its Save dialog answered
    /// with, or the one the folder scan found it in. `None` leaves it to the folder's own name for
    /// the set.
    fn set_file_of(&self, name: &str) -> Option<PathBuf> {
        match self.file_write.get(name) {
            Some(Some(path)) => Some(PathBuf::from(path)),
            _ => self.file_paths.get(name).cloned(),
        }
    }

    /// Yes of the Delete question: the set it named, if that is still the set in use. The set's file
    /// goes with it, since the folder is where a saved set lives (#14450). The file is taken here,
    /// at the moment the Delete was confirmed: a later Save of the same name can send that name to
    /// another file, and the delete still answers for the file it was made for.
    fn delete_named(&mut self, name: &str) {
        if self.set == name {
            self.original_sets.entry(name.to_owned()).or_insert_with(|| self.sets.get(name).cloned());
            self.delete();
            let target = self.set_file_of(name);
            let targets = self.file_delete.entry(name.to_owned()).or_default();
            if !targets.contains(&target) {
                targets.push(target);
            }
            if self.unreadable.remove(name).is_some() {
                self.unreadable_deletes.insert(name.to_owned());
            }
        }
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
        // The "›" of a typed path only separates its parts.
        let words: Vec<&str> = self.text.split_whitespace().filter(|word| *word != "›").collect();
        if words.is_empty() {
            return true;
        }
        let lang = crate::i18n::current();
        let path = row.path.iter().map(|part| (&**part, crate::i18n::tr(lang, part)));
        let (english, shown): (Vec<&str>, Vec<&str>) = path.chain(label_parts(lang, row)).unzip();
        let turkic = craft::i18n::Folder::new(lang.code()).turkic();
        let has_all = |parts: &[&str]| {
            words.iter().all(|word| {
                parts.iter().zip(&english).any(|(part, source)| {
                    if self.match_case {
                        return part.contains(word);
                    }
                    let finds = |text: &str, turkic: bool| lower(text, turkic).contains(&lower(word, turkic));
                    // English text keeps the English rules: a part without a translation, and a word of the English
                    // name that the translation keeps ("DICOM").
                    let kept = |name: &&str| part.split_whitespace().any(|shown| shown == *name);
                    finds(part, turkic && part != source) || source.split_whitespace().filter(kept).any(|name| finds(name, false))
                })
            })
        };
        has_all(&english) || has_all(&shown)
    }
}

/// The parts of a row's label, each in English and as `lang` shows it. A row with its own English name is a panel's:
/// its label is the one the flyout shows, "Submenu › Item" for an item of a submenu.
fn label_parts(lang: crate::i18n::Lang, row: &Row) -> Vec<(&str, &str)> {
    match &row.english {
        Some(english) => {
            let parts = english.split(" › ").zip(row.label.split(" › "));
            parts.map(|(part, shown)| (part, if shown == part { crate::i18n::tr(lang, part) } else { shown })).collect()
        }
        None => vec![(row.label.as_str(), crate::i18n::tr_id(lang, row.command.id.as_str(), &row.label))],
    }
}

/// A row's label as `lang` shows it.
fn shown_label(lang: crate::i18n::Lang, row: &Row) -> String {
    label_parts(lang, row).into_iter().map(|(_, shown)| shown).collect::<Vec<_>>().join(" › ")
}

/// `text` in lower case, with `İ` as `i` however it is typed; by the Turkic rule, `I` is the capital of `ı`.
fn lower(text: &str, turkic: bool) -> String {
    let text = text.replace("I\u{307}", "i").replace("i\u{307}", "i").replace('İ', "i");
    if turkic { text.replace('I', "ı").to_lowercase() } else { text.to_lowercase() }
}

/// The Menus tab's question about unsaved edits, asked when the row picks another set while the
/// rows differ from the set in use (#14450). Its tag names the set the row picked and the session
/// it was asked on: the switch, and the draft it belongs to.
pub(crate) struct SetSwitch {
    target: String,
    /// The [`ShortcutsSession::id`] of the dialog this box was opened for.
    session: u64,
}

/// The Menus tab's Delete question (#14450): "Are you sure you want to send <name> to the recycle
/// bin?". Its tag names the set whose Delete was clicked and the session it was asked on, so an
/// answer only deletes that set, and only in the draft that asked.
pub(crate) struct SetDelete {
    name: String,
    /// The [`ShortcutsSession::id`] of the dialog this box was opened for.
    session: u64,
}

/// The switch question's "Don't show again", kept under `Preferences::dialogs` with the other
/// prompts' (`alerts::dismissed` / `alerts::remember_skip`). The reference asks it on both tabs of
/// this dialog, so one key covers the question; the Delete question has no such box.
pub const SWITCH_PREF: &str = "edit.menus.switchSet";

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
    draft_keymap_listing(app, false)
}

/// The keymap the Keyboard Shortcuts dialog lists. It shows the Type menu's one convert toggle, not the two engine
/// convert commands behind it (#18338). Those stay in the keymap, so the dialog's own `.kys` import still binds a set's
/// keys for them (#25224): their menu paths move to `import_paths`, which only import matching reads, and
/// [`listed_in_dialog`] leaves them out of the list. The list shows one of them again while a real key is saved on it
/// (in the preferences or a saved set), so that key can be seen and cleared.
pub(crate) fn dialog_keymap(app: &PhotocraftApp) -> Keymap {
    draft_keymap_listing(app, true)
}

/// The engine convert commands behind the Type menu's one convert toggle (#18338).
const ENGINE_CONVERTS: [&str; 2] = ["type.convertToParagraphText", "type.convertToPointText"];

/// Whether the dialog lists `def`: an engine convert command [`dialog_keymap`] took the menu path from is there for
/// import matching only.
pub(crate) fn listed_in_dialog(def: &CommandDef) -> bool {
    !(ENGINE_CONVERTS.contains(&def.command.id.as_str()) && def.paths.is_empty())
}

fn draft_keymap_listing(app: &PhotocraftApp, hide_unsaved_converts: bool) -> Keymap {
    let platform = windows::os_of(app.ctx());
    // The runtime catalog's held rows while they are current; built here before the first frame holds them.
    let language = crate::i18n::Lang::from_pref(&app.session.prefs().interface.language);
    let rows = match app.framework.catalog_rows_at(app.session.actions().list.revision(), app.session.prefs.catalog_rev(), language) {
        Some(rows) => rows.to_vec(),
        None => crate::shortcut_dispatch::command_rows(app),
    };
    let mut rows: Vec<_> = rows.into_iter().chain(crate::shortcut_dispatch::bridged_rows(app)).collect();
    if hide_unsaved_converts {
        let prefs = app.session.prefs();
        let keyed = |overrides: craft::keymap::Overrides, id: &str| overrides.get(id).is_some_and(|keys| keys.iter().any(|k| !k.is_empty()));
        let saved =
            |id: &str| keyed(keymap_defs::prefs_overrides(prefs), id) || prefs.shortcut_sets.values().any(|set| keyed(keymap_defs::set_overrides(set), id));
        for row in rows.iter_mut().filter(|row| ENGINE_CONVERTS.contains(&row.command.id.as_str()) && !saved(row.command.id.as_str())) {
            row.import_paths.append(&mut row.paths);
        }
        // A deleted built-in workspace cannot be chosen; it stays listed only with a key, to see and clear it.
        rows.retain(|row| {
            let id = row.command.id.as_str();
            !id.strip_prefix("window.workspace.").is_some_and(|workspace| app.workspaces.is_hidden(workspace)) || saved(id)
        });
    }
    // The recent-file slots (`file.openRecent.N`) are positions, not commands: they are left out of the shortcut list,
    // as [`pass`] leaves them out of the Menus tab.
    rows.retain(|row| !row.command.id.starts_with("file.openRecent."));
    // A run started with Use Legacy Undo Shortcuts lists the undo keys it uses as their defaults (#14319).
    crate::shortcut_dispatch::legacy_undo_defaults(&mut rows, app.session.prefs().legacy_undo_keys);
    if app.session.prefs().legacy_undo_keys {
        legacy_undo_rows(&mut rows);
    }
    // Any toolbar tools may share a letter, as the runtime cycles them (#21295).
    crate::shortcut_dispatch::share_tool_keys(&mut rows);
    // The keys used inside the workspaces, each in its workspace's scope, so a key given there clashes only with the
    // same workspace's keys (#25170).
    rows.extend(keymap_defs::taskspace_defs());
    // Panel rows come from several catalogs. Group them by panel title while retaining the order within
    // each panel and the original order of all other commands.
    if hide_unsaved_converts {
        for row in rows.iter_mut().filter(|row| category_of(row) == PANEL_AREA) {
            if let Some((_, label)) = panel_path(row) {
                row.label = label.to_owned();
            }
        }
        rows.sort_by_cached_key(|row| {
            let panel = (category_of(row) == PANEL_AREA).then(|| panel_path(row).map(|(title, _)| title.to_owned())).flatten();
            (panel.is_some(), panel)
        });
    }
    Keymap::new(rows, keymap_defs::taskspace_scopes(Scopes::new()), platform)
        .with_reserved(reserved::system(platform))
        .with_overrides(keymap_defs::prefs_overrides(app.session.prefs()))
}

/// A run started with Use Legacy Undo Shortcuts lists, under Edit, ⌘Z's command as Undo/Redo, then Step Forward and
/// Step Backward, as the Edit menu shows them (#18435). The paths they had stay for import matching.
fn legacy_undo_rows(rows: &mut Vec<CommandDef>) {
    let mut steps = Vec::new();
    for (id, label) in [("history.stepForward", "Step Forward"), ("history.stepBackward", "Step Backward")] {
        if let Some(at) = rows.iter().position(|row| row.command.id == id) {
            steps.push(edit_row(rows.remove(at), label));
        }
    }
    let Some(at) = rows.iter().position(|row| row.command.id == "edit.toggleLastState") else { return };
    rows[at] = edit_row(rows[at].clone(), "Undo/Redo");
    rows.splice(at + 1..at + 1, steps);
}

/// `row` listed under Edit as `label`.
fn edit_row(mut row: CommandDef, label: &str) -> CommandDef {
    row.import_paths.append(&mut row.paths);
    row.paths = vec![vec!["Edit".into(), label.into()]];
    row.label = label.into();
    row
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
        id: NEXT_SESSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        state: if tab == 1 { DialogState::new().with_tab("menus") } else { DialogState::new() },
        profiles: profiles_of(prefs),
        keymap: dialog_keymap(app),
        menus: MenusDraft::of_prefs(prefs),
        menus_search: MenusSearch::default(),
        // The tree as the last OK left it; a Cancel left it collapsed (#14338).
        menus_tree: app.prefs_rt.menus_tree.clone(),
        menus_for: app.prefs_rt.menus_for,
        pending_import: None,
        remembered: ImportAnswers::default(),
        legacy_channel: prefs.use_legacy_channel_shortcuts,
        // The category the last opening showed, Cancel or OK alike.
        pending_area: app.prefs_rt.shortcuts_area.clone(),
    };
    app.prefs_rt.shortcuts = Some(session);
    // The sets the menu-sets folder holds join the row: in the reference application the folder is
    // where a set lives, so a file is the set of that name, and a set the folder has no file for keeps
    // the copy the preferences hold. A file speaks only for the items its rows number: the row's set
    // is that file merged with the preferences' copy, which keeps every item the file has no row for
    // (`menu_sets::merged_with_prefs`). Reading the file whole instead would empty a set whose changes
    // are on items we have no measured number for - the file of such a set holds no rows at all. A
    // file that does not read is said out loud, not skipped in silence (#14450).
    let mut unreadable = BTreeMap::new();
    let mut unreadable_paths = BTreeMap::new();
    let (from_files, errors) = sets_folder(app).map_or_else(Default::default, |dir| {
        menu_sets::read_sets_with_failures(&dir, |name, path, error| {
            unreadable_paths.insert(name.clone(), path);
            unreadable.insert(name, error);
        })
    });
    if let Some(session) = app.prefs_rt.shortcuts.as_mut() {
        session.menus.unreadable = unreadable;
        session.menus.file_paths.extend(unreadable_paths);
        for file in from_files {
            let held = session.menus.sets.get(&file.name).cloned();
            if held.is_none() && session.menus.sets.len() >= menu_sets::MAX_SETS {
                // The folder holds more sets than the engine stores. An entry past the cap could only
                // make OK's `edit.menus` replacement be refused - and then nothing the Menus tab
                // carried would be written - so it never reaches the row, and the engine's own cap
                // line says why. The sets the preferences hold are never the ones dropped.
                session.menus.cap_refused = true;
                continue;
            }
            // The file the folder was found holding IS that set's file: Save and Delete go to it,
            // rather than to the file the set's name would suggest and which a folder spelling the
            // extension differently does not hold.
            session.menus.file_paths.insert(file.name.clone(), file.path);
            session.menus.sets.insert(file.name.clone(), menu_sets::merged_with_prefs(&file.set, held.as_ref()));
        }
    }
    if !errors.is_empty() {
        set_lines(app, tl!("A menu set file was not read: {error}"), &errors);
    }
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
    let open = app.prefs_rt.shortcuts.take().is_some();
    if open {
        // As the dialog's Cancel: the next opening shows the tree collapsed (#14338).
        app.prefs_rt.menus_tree = MenusTree::default();
    }
    open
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
fn options(apply_to_all: bool, keymap: &Keymap) -> Options {
    let platform = keymap.platform();
    let kys = Format::new(KYS_FORMAT, "Photoshop Keyboard Shortcuts (.kys)", &["kys", "psp"]);
    Options::default().with(|o| {
        o.title = Some(tl!("Keyboard Shortcuts and Menus").to_string());
        o.areas = shortcuts_for();
        // The Shortcuts For dropdown offers PhotoCraft's four categories and nothing else, and opens
        // on the first of them. A category without rows yet stays in it, and the list says so (#14315).
        o.own_areas = true;
        o.visible = Some(listed_in_dialog);
        o.keep_empty_areas = true;
        o.area_label = Some(tl!("Shortcuts For:").to_string());
        o.conflicts = ConflictMode::Ask;
        o.import_formats = vec![kys];
        o.export_formats = vec![kys];
        o.summary = true;
        o.match_case = true;
        o.undo = UndoButtons::Toggle;
        o.cell_edit = CellEdit::Pending;
        // A free key: the workspace keys Apply to All Commands takes, else the function key's action warning (#25170).
        let note = taskspace_note(apply_to_all, keymap);
        let free = note.clone();
        o.pending_note = Some(Box::new(move |def, binding| free(def, binding).or_else(|| action_key_note(binding))));
        o.conflict_note = Some(Box::new(move |def, binding| note(def, binding)));
        if apply_to_all {
            o.after_edit = Some(Box::new(give_to_taskspaces));
        }
        o.accept = Some(Box::new(move |def, binding| command_key(def, binding, platform)));
        o.stored_key = Some(Box::new(tool_stored_key));
        o.instructions = Some(
            tl!("To change a shortcut: choose the set to change, or make a copy with New Set. Click the command's shortcut, press the keys, then press Accept or Enter. OK saves the set.")
                .to_string(),
        );
    })
}

/// The dialog's rule for a key typed into a row: a tool takes only a letter A-Z ([`tool_key`]), a menu command needs
/// Ctrl or an F-key ([`menu_command_key`]).
fn command_key(def: &CommandDef, binding: &Binding, platform: Platform) -> Result<(), String> {
    tool_key(def, binding)?;
    menu_command_key(def, binding, platform)
}

/// A tool refuses any key but a letter A-Z, alone or with Shift, with the reference application's message, and keeps
/// its key (#14308): Ctrl, Cmd, Alt, F-keys, digits and punctuation. Held tools and the other rows filed under Tools
/// (D, X, the bracket keys) are not tools and keep today's handling.
pub(super) fn tool_key(def: &CommandDef, binding: &Binding) -> Result<(), String> {
    let letter = binding.trigger.chord().is_some_and(|c| c.key.is_letter() && !c.mods.cmd && !c.mods.ctrl && !c.mods.alt);
    if !matches!(def.kind, CommandKind::Tool { .. }) || letter {
        return Ok(());
    }
    let key = binding.trigger.display(Platform::current());
    Err(crate::i18n::fmt(tl!("{key} is an invalid shortcut.  You can only use A-Z for tool shortcuts."), &[("key", &key)]))
}

/// A tool stores Shift with a letter as the letter alone, as the reference application does (#14308); every other
/// chord, and every chord of a row that is not a tool, is stored as pressed.
pub(super) fn tool_stored_key(def: &CommandDef, mut binding: Binding) -> Binding {
    let craft::keymap::Trigger::Keys { chord, .. } = &mut binding.trigger else { return binding };
    if matches!(def.kind, CommandKind::Tool { .. }) && chord.key.is_letter() && chord.mods.shift && !chord.mods.cmd && !chord.mods.ctrl && !chord.mods.alt {
        chord.mods.shift = false;
    }
    binding
}

/// A menu command refuses a key with neither Ctrl (Cmd on macOS) nor an F-key, with the reference application's
/// message, and keeps its key (#14307). Tools, held tools, the rows filed under Tools or Actions and commands outside
/// the menus (Tab, D, X) keep any key, and so does a command's own default key (Quick Mask's Q).
pub(super) fn menu_command_key(def: &CommandDef, binding: &Binding, platform: Platform) -> Result<(), String> {
    let in_menus = def.paths.first().and_then(|path| path.first()).is_some_and(|top| crate::menus::TOP_MENUS.contains(&top.as_str()))
        || (panel_path(def).is_some() && def.command.key() == def.command.id && photocraft_engine::prefs::is_menu_command(&def.command.id));
    let allowed = binding.trigger.chord().is_some_and(|c| c.mods.cmd || c.mods.ctrl || c.is_function_key());
    if matches!(def.kind, CommandKind::Tool { .. } | CommandKind::Momentary)
        || !in_menus
        || allowed
        || def.defaults.iter().any(|d| d.trigger == binding.trigger)
    {
        return Ok(());
    }
    let key = binding.trigger.display(platform);
    Err(crate::i18n::fmt(tl!("{key} is an invalid shortcut.  Menu commands must include Ctrl and/or an F-key in their shortcuts."), &[("key", &key)]))
}

/// The tooltip of Apply to All Commands (#25170).
const APPLY_TO_ALL_TIP: &str = "Update shortcuts for shared commands across tools and taskspaces";

/// Whether `def` is one of the toolbar's tools, the rows Apply to All Commands shares with the workspaces.
fn is_toolbar_tool(def: &CommandDef) -> bool {
    matches!(def.kind, CommandKind::Tool { .. }) && def.scope.is_app()
}

/// A note on a key waiting in a shortcut cell, shared by the free-key and the conflict warnings.
type KeyNote = std::sync::Arc<dyn Fn(&CommandDef, &Binding) -> Option<String> + Send + Sync>;

/// The workspace keys a toolbar tool's key would take with Apply to All Commands on, as the reference application
/// warns of them (#25170): "If you continue, you will change these shortcuts already in use:" and a line per command,
/// "- Taskspaces > Select and Mask > Black & White". The dialog shows it for a free key and under the conflict
/// message of a key other commands hold. Off, it says nothing.
fn taskspace_note(apply_to_all: bool, keymap: &Keymap) -> KeyNote {
    // The workspaces' other commands with their keys as this pass starts: (scope, place, triggers).
    let held: Vec<(String, String, Vec<craft::keymap::Trigger>)> = if apply_to_all {
        taskspaces::TASKSPACE_KEYS
            .iter()
            .filter(|k| !k.is_tool())
            .map(|k| (k.scope.to_owned(), k.place(), keymap.bindings(&CommandRef::new(k.id)).into_iter().map(|b| b.trigger).collect()))
            .collect()
    } else {
        Vec::new()
    };
    std::sync::Arc::new(move |def, binding| {
        if !is_toolbar_tool(def) {
            return None;
        }
        let scopes: Vec<&str> = taskspaces::same_tool(&def.label).map(|k| k.scope).collect();
        let lines: String = held
            .iter()
            .filter(|(scope, _, keys)| scopes.contains(&scope.as_str()) && keys.contains(&binding.trigger))
            .map(|(_, place, _)| format!("\n- {place}"))
            .collect();
        (!lines.is_empty()).then(|| format!("{}{lines}", tl!("If you continue, you will change these shortcuts already in use:")))
    })
}

/// Apply to All Commands (#25170): the edit of a toolbar tool's keys is made to the same tool in every workspace too.
/// The keys the edit gave the tool go to the workspace's tool, taken from the workspace's other commands that held them
/// (the keys the waiting key's warning names), and the keys it took from the tool leave it. Keys the edit left alone
/// stay as each workspace has them. It runs inside the edit, so one Undo takes both back.
fn give_to_taskspaces(keymap: &mut Keymap, command: &CommandRef, before: &Keymap) {
    let Some(def) = keymap.bindable(command).filter(|def| is_toolbar_tool(def)) else { return };
    let (now, was) = (keymap.bindings(command), before.bindings(command));
    let added: Vec<Binding> = now.iter().filter(|key| !was.contains(key)).cloned().collect();
    let removed: Vec<Binding> = was.iter().filter(|key| !now.contains(key)).cloned().collect();
    if added.is_empty() && removed.is_empty() {
        return;
    }
    let twins: Vec<CommandRef> = taskspaces::same_tool(&def.label).map(|k| CommandRef::new(k.id)).collect();
    for twin in &twins {
        let mut keys: Vec<Binding> = keymap.bindings(twin).into_iter().filter(|key| !removed.contains(key)).collect();
        for key in &added {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
        // A tool keeps one main key and at most MAX_ALTERNATES further ones, as the engine's save takes it: a twin that
        // would get more stays as it was, so the whole edit is not refused when OK saves it.
        if keys.len() > 1 + photocraft_engine::prefs::MAX_ALTERNATES {
            continue;
        }
        // A key the workspace cannot take leaves that workspace's tool as it was.
        let _ = keymap.set_bindings(twin, keys, craft::keymap::Policy::Steal);
    }
}

/// Apply to All Commands, under the legacy rows while Tools or Taskspaces is shown (#25170).
fn apply_to_all_row(ui: &mut egui::Ui, on: &mut bool) {
    let shown = Checkbox::new(Bind::given(*on)).label(tl!("Apply to All Commands").to_string()).tooltip(tl!(APPLY_TO_ALL_TIP).to_string()).show(ui);
    if let Some(&value) = shown.events.value() {
        *on = value;
    }
}

/// The warning on a free function key with modifiers waiting in a shortcut cell: an action can be
/// given the same key, and the action's key then wins over the command's (#14310).
fn action_key_note(binding: &Binding) -> Option<String> {
    let function_key = binding.trigger.chord().is_some_and(|c| c.is_function_key() && !c.mods.is_none());
    (function_key && !binding.trigger.is_hold())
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
    // The session this pass belongs to: the question and the Save dialog it opens can be answered
    // after this draft is gone and another `open` made a new one.
    let session_id = session.id;
    let mut rows = crate::menus::base_rows(app);
    // A recent file's id names its place in the list, not the file, so it is no item to hide or colour (#27031).
    rows.retain(|row| !row.command.id.starts_with("file.openRecent."));
    let panel_rows = panel_menu_rows(app, ui.ctx());
    let mut apply_to_all = app.prefs_rt.apply_to_all_commands;
    let options = options(apply_to_all, &session.keymap);
    let builtins = builtins();
    let ShortcutsSession {
        id: _,
        state,
        profiles,
        keymap,
        menus,
        menus_search,
        menus_tree,
        menus_for,
        pending_import,
        remembered,
        legacy_channel,
        pending_area,
    } = &mut session;
    if let Some(key) = pending_area.take() {
        let _ = dialog(keymap, profiles, &builtins, &options).set_json_field(ui, state, "area", &json!(key));
    }
    let mut dropped_tool_keys = Vec::new();
    if let Some(text) = pending_import.take() {
        // The tool rows are read from the draft as it stands before the review.
        let draft = keymap.clone();
        dropped_tool_keys = review(ui, state, &draft, dialog(keymap, profiles, &builtins, &options), &text, remembered);
    }
    if press_ok {
        dialog(keymap, profiles, &builtins, &options).ok(ui, state);
    }
    let lists = MenusLists { application: &rows, panels: &panel_rows };
    let mut tabs = [menus_tab(lists, menus, menus_search, menus_tree, menus_for)];
    let was_legacy = app.session.prefs().use_legacy_undo_shortcuts;
    let mut legacy = was_legacy;
    // Apply to All Commands is offered only for Tools and Taskspaces (#25170).
    let shown_area = state.snapshot(keymap).map(|snapshot| snapshot.area);
    let tools_shown = shown_area.as_deref().is_some_and(|area| area == TOOL_AREA || area == TASKSPACES_AREA);
    let output = dialog(keymap, profiles, &builtins, &options)
        .tabs(&mut tabs)
        .under_sets(|ui| {
            legacy_undo_row(ui, &mut legacy);
            legacy_channel_row(ui, legacy_channel);
            if tools_shown {
                apply_to_all_row(ui, &mut apply_to_all);
            }
        })
        .show(ui, state);
    drop(tabs);
    // The tick is there again on the next opening, Cancel and OK alike (#25170).
    app.prefs_rt.apply_to_all_commands = apply_to_all;
    // The Menu For choice is there again on the next opening, Cancel and OK alike (#14447).
    app.prefs_rt.menus_for = *menus_for;
    if legacy != was_legacy {
        set_legacy_undo(app, legacy);
    }
    say_dropped_tool_keys(app, &dropped_tool_keys);
    let pressed_ok = matches!(output.outcome, Some(Outcome::Ok));
    match output.outcome {
        Some(Outcome::Ok) => {
            // The failure line names the write that failed: shortcuts and menus are separate
            // subjects, and each of them is written whatever the other one did. A refused
            // `edit.keyboardShortcuts` says its line, but it does not take the Menus tab's sets,
            // hidden items, colours and staged set files down with it - the rule slice 2 set for a
            // stale set entry and for a file that could not be written is that OK says what it could
            // not do rather than skipping the rest of its writes.
            let keys_failure = save_keys(app, keymap, profiles)
                .and_then(|_| save_legacy_channel(app, *legacy_channel))
                .err()
                .map(|e| (tl!("The keyboard shortcuts were not saved: {error}"), e));
            let menus_failure = save_menus(app, menus).err().map(|e| (tl!("The menus were not saved: {error}"), e));
            // The tree's open nodes and selected row are there again on the next opening (#14338).
            app.prefs_rt.menus_tree = menus_tree.clone();
            if let Some((subject, e)) = keys_failure.or(menus_failure) {
                app.ui.status = crate::i18n::fmt(subject, &[("error", &e)]);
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
    if menus.ask_name {
        menus.ask_name = false;
        ask_set_name(app, state, &suggested_set_file(app, menus), session_id);
    }
    // The two questions the Set row raises are opened here, beside the pass's own Save-dialog ask:
    // the row has been drawn and its draft state is settled, and the host draws the box over the
    // dialog in this same frame. The draft is left where it was: only the answer moves the row.
    if let Some(target) = menus.ask_switch.take() {
        if alerts::dismissed(app, SWITCH_PREF) {
            // The box was silenced by a ticked "Don't show again": the switch goes ahead, and its
            // unsaved edits go with it, as the reference's "No" does them.
            menus.choose(&target);
        } else {
            ask_switch_set(app, &target, session_id);
        }
    }
    if menus.ask_delete {
        menus.ask_delete = false;
        // Delete is greyed for the built-in set, so there is a saved set to ask about.
        if !menus.set.is_empty() {
            ask_delete_set(app, &menus.set, session_id);
        }
    }
    if menus.cap_refused {
        menus.cap_refused = false;
        // The framework's in-dialog bars are drawn only on its own tab, so the Menus tab's refusal
        // lines go to the app's status line, named by the engine's own cap message.
        let cap = format!("at most {} menu sets", menu_sets::MAX_SETS);
        app.ui.status = crate::i18n::fmt(tl!("The menu set was not saved: {error}"), &[("error", &cap)]);
        app.ui.status_error = true;
    }
    if state.is_open() {
        app.prefs_rt.shortcuts = Some(session);
    } else if !pressed_ok {
        // Cancel and Escape: the next opening shows the tree collapsed again, as measured (#14338).
        app.prefs_rt.menus_tree = MenusTree::default();
    }
}

/// The alert ticking Use Legacy Undo Shortcuts shows, and unticking it in a run that started with it on.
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
/// Ticking it says so in an alert with OK, and so does unticking it in a run that started with it on (#18435);
/// unticking it in the run that ticked it says nothing.
fn set_legacy_undo(app: &mut PhotocraftApp, on: bool) {
    if let Err(e) = app.run("prefs.set", json!({"path": "useLegacyUndoShortcuts", "value": on})) {
        app.ui.status = e.to_string();
        app.ui.status_error = true;
        return;
    }
    if on || app.session.prefs().legacy_undo_keys {
        crate::dialogs::alerts::alert(app, tl!(LEGACY_UNDO_NOTE));
    }
}

/// Opens the review of the set `text` holds (a `.kys` file, or craft-keymap JSON), or shows why it
/// cannot be read.
/// Returns the tool keys of a `.kys` set it left out, as `<item>: <key>`: a tool takes only a letter A-Z (#14308).
fn review(ui: &egui::Ui, state: &mut DialogState, draft: &Keymap, dialog: ShortcutsDialog<'_>, text: &str, remembered: &ImportAnswers) -> Vec<String> {
    if text.trim_start().starts_with(['{', '[']) {
        if let Err(e) = dialog.import_json(ui, state, text) {
            state.show_error(e.to_string());
        }
        return Vec::new();
    }
    match kys::read(text) {
        Ok(mut set) => {
            let options = import_options(remembered);
            let dropped = photocraft_engine::prefs::drop_invalid_tool_keys(&mut set, draft, &options);
            dialog.review_import(ui, state, set, options);
            dropped
        }
        Err(e) => {
            state.show_error(kys_error_text(&e, &Env::of(ui).words::<ShortcutWords>()));
            Vec::new()
        }
    }
}

/// The status line for the tool keys an imported set gave that were left out (#14308).
pub(crate) fn say_dropped_tool_keys(app: &mut PhotocraftApp, dropped: &[String]) {
    if dropped.is_empty() {
        return;
    }
    app.ui.status = crate::i18n::fmt(tl!("These tool shortcuts were ignored, because tools can only use A-Z: {keys}"), &[("keys", &dropped.join(", "))]);
    app.ui.status_error = true;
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

/// Writes the Menus tab's draft to the preferences: the menus in use as the tab has always written
/// them, and, once the Set row touched them, the saved sets and the one in use through `edit.menus`
/// — the params slice 1 added, which check the set names, colours and hideable ids.
fn save_menus(app: &mut PhotocraftApp, menus: &mut MenusDraft) -> Result<Value, String> {
    // Resolve file operations before committing the saved sets. The live menus still reflect
    // the user's edits, so a failed Save reopens as modified and can be retried.
    let errors = write_set_files(app, menus);
    if menus.sets_changed {
        // OK sends only what the engine would store: a set whose name it refuses is left out, and
        // inside a set only items it lets be hidden and colours it knows. Since `sets` replaces
        // every saved set, an entry a stale settings file holds is repaired out of the file;
        // sending it whole, as this did, let one un-storable entry refuse the call, skip both
        // menus writes, and close the dialog on the lost session.
        let sets: Map<String, Value> = menus
            .sets
            .iter()
            .filter_map(|(name, set)| {
                let name = set_name(name).ok()?;
                let hidden: Vec<&String> = set.hidden.iter().filter(|id| MenuCustomization::hideable(id)).collect();
                let colors: Map<String, Value> =
                    set.colors.iter().filter(|(_, c)| MENU_COLORS.contains(&c.as_str())).map(|(id, c)| (id.clone(), json!(c))).collect();
                Some((name, json!({"hidden": hidden, "colors": colors})))
            })
            .collect();
        // The set in use, likewise: "" unless the engine would keep both the name and that set.
        let active = set_name(&menus.set).ok().filter(|name| sets.contains_key(name)).unwrap_or_default();
        app.run("edit.menus", json!({"sets": sets, "activeSet": active})).map_err(|e| e.to_string())?;
    }
    let call = json!({"values": {"menus": {"hidden": menus.hidden, "colors": menus.colors}}});
    let written = app.run("prefs.set", call).map_err(|e| e.to_string())?;
    if !errors.is_empty() {
        app.ui.status = errors;
        app.ui.status_error = true;
    }
    Ok(written)
}

/// Apply the queued file changes at OK, keeping the previous saved copy for failed operations.
fn write_set_files(app: &mut PhotocraftApp, menus: &mut MenusDraft) -> String {
    let Some(dir) = sets_folder(app) else { return String::new() };
    let mut refused_write = Vec::new();
    // The two queues carry no order of their own, so they are resolved at OK. The writes are
    // resolved on what the draft ends with: a name whose set is gone - deleted, and not made again
    // before the dialog closed - keeps its write skipped, since there is no set left to write. A
    // write is recorded by what came back, not by what it was aimed at: a save that LANDED records
    // the path it landed in, and a save that was refused - a name with no file to write to, or a
    // path that refused the write - records only that that name's save failed. The queued deletes
    // below step aside for a failed save of their name, and for the very path a landed save wrote.
    let mut saved_at: BTreeMap<&str, PathBuf> = BTreeMap::new();
    let mut failed: BTreeSet<&str> = BTreeSet::new();
    for name in menus.file_write.keys() {
        let Some(set) = menus.sets.get(name) else { continue };
        if let Some(error) = menus.unreadable.get(name) {
            failed.insert(name.as_str());
            refused_write.push(error.clone());
            continue;
        }
        // Where the write goes: the set's own file, or - spelling out what `write_set` would do -
        // the menu-sets folder's own name for the set.
        let to = match menus.set_file_of(name) {
            Some(path) => Ok(path),
            None => menu_sets::path_of(&dir, name),
        };
        match &to {
            // The result decides what is recorded: the path only for a file that really was written,
            // the name alone when the write came back refused.
            Ok(path) => match menu_sets::write_set_at(path, name, set) {
                Ok(()) => {
                    saved_at.insert(name.as_str(), path.clone());
                }
                Err(e) => {
                    failed.insert(name.as_str());
                    refused_write.push(e);
                }
            },
            Err(e) => {
                // The name has no file it could be written to, so there is nothing to land.
                failed.insert(name.as_str());
                refused_write.push(e.clone());
            }
        }
    }
    let mut refused_delete = Vec::new();
    // A queued delete steps aside in two cases, and only in those. A Save of that name that wrote the
    // very file the delete was made for - the file it stood in when the Delete question was answered,
    // taken then and not here - rewrote that file, so it is the set's file and not a leftover. A Save
    // of that name that was refused leaves the file the delete was made for as the one copy of the set
    // the disk holds: taking it away after a replacement that never landed would leave the set in the
    // preferences with no file anywhere, and the user would have lost it. A Save that landed
    // ELSEWHERE spares nothing, and the old file goes with the set that moved: a file left standing in
    // the folder would offer the deleted set back at the next open (#14450).
    for (name, targets) in &menus.file_delete {
        if failed.contains(name.as_str()) {
            // The set's replacement never reached the disk: the file this delete was made for is the
            // only copy of it the folder holds, and it stays for the next open to read. Said by the
            // refused-save line above, so this delete adds no line of its own.
            continue;
        }
        let mut seen: Vec<PathBuf> = Vec::new();
        for target in targets {
            let path = match target {
                Some(path) => path.clone(),
                None => match menu_sets::path_of(&dir, name) {
                    Ok(path) => path,
                    Err(e) => {
                        failed.insert(name.as_str());
                        refused_delete.push(e);
                        continue;
                    }
                },
            };
            if seen.iter().any(|prior| same_file(prior, &path)) {
                continue;
            }
            seen.push(path.clone());
            if saved_at.get(name.as_str()).is_some_and(|written| same_file(written, &path)) {
                continue;
            }
            if let Err(e) = take_set_file(app, &path) {
                failed.insert(name.as_str());
                refused_delete.push(e);
            }
        }
    }
    // Unreadable sets come back first: each holds a slot reserved for it (`at_set_cap`), and a
    // readable set restored before it could take that slot and leave it without one, losing the
    // only preferences copy of a set whose corrupt file cannot restore it.
    let (reserved, others): (Vec<&str>, Vec<&str>) = failed.into_iter().partition(|name| menus.unreadable_deletes.contains(*name));
    for name in reserved.into_iter().chain(others) {
        // A replacement that landed stays saved: only the cleanup of its old file failed, which
        // the delete line says.
        if saved_at.contains_key(name) {
            continue;
        }
        if let Some(Some(original)) = menus.original_sets.remove(name) {
            // A set whose delete failed comes back, but never past the engine's limit (a set made in
            // its freed slot is already saved): its file still stands and offers it at the next open.
            if menus.sets.contains_key(name) || menus.sets.len() < menu_sets::MAX_SETS {
                menus.sets.insert(name.to_owned(), original);
            }
        } else {
            menus.sets.remove(name);
        }
    }
    // One status line for both kinds of failure: the delete line must not hide the save line.
    let said: Vec<String> = [
        set_lines_text(tl!("The menu set was not saved: {error}"), &refused_write),
        set_lines_text(tl!("The menu set was not deleted: {error}"), &refused_delete),
    ]
    .into_iter()
    .flatten()
    .collect();
    said.join(" ")
}

/// Takes a deleted set's file away as the Delete question says: to the system's trash, where the user
/// can put it back. Without a trash service (tests that install none) the file is removed. A file
/// that is already gone is no failure.
fn take_set_file(app: &mut PhotocraftApp, path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    match (path.to_str(), app.services.trash.as_mut()) {
        (Some(text), Some(trash)) => trash(text).map_err(|e| format!("{}: {e}", path.display())),
        _ => menu_sets::delete_set_at(path),
    }
}

/// Where a saved set lives as a file: the menu-sets folder of the settings directory
/// (`menu_sets::folder`), which is where the reference application keeps its sets. `None` where the
/// app has no settings folder at all — the web build, whose `Services` holds no store, and tests that
/// open the dialog without one. Without it the row keeps its sets in the preferences only.
#[cfg(target_arch = "wasm32")]
fn sets_folder(_: &PhotocraftApp) -> Option<std::path::PathBuf> {
    None
}

/// The same on the desktop: the folder of the opened settings store, `menu_sets::SETS_DIR` inside it.
#[cfg(not(target_arch = "wasm32"))]
fn sets_folder(app: &PhotocraftApp) -> Option<std::path::PathBuf> {
    app.services.settings.as_ref().and_then(|(store, _)| store.dir()).map(menu_sets::folder)
}

/// A Menus-tab set line for the app's status line. The framework draws its in-dialog bars only on its
/// own tab, so the Menus tab's set problems are said there, as slice 2 established.
fn set_line(app: &mut PhotocraftApp, subject: &str, error: &str) {
    app.ui.status = crate::i18n::fmt(subject, &[("error", error)]);
    app.ui.status_error = true;
}

/// The same line for several set problems at once: the first one in full, and how many more there
/// were. One problem is said as before; none at all says nothing.
fn set_lines(app: &mut PhotocraftApp, subject: &str, errors: &[String]) {
    if let Some(said) = set_lines_text(subject, errors) {
        app.ui.status = said;
        app.ui.status_error = true;
    }
}

/// The text of [`set_lines`]: `None` when there is no problem to say.
fn set_lines_text(subject: &str, errors: &[String]) -> Option<String> {
    let (first, rest) = errors.split_first()?;
    let said = if rest.is_empty() { first.clone() } else { crate::i18n::fmt(tl!("{error} and {n} more"), &[("error", first), ("n", &rest.len().to_string())]) };
    Some(crate::i18n::fmt(subject, &[("error", &said)]))
}

/// The name the Save dialog is given: the measured "<current set name> Copy.MNU", inside the
/// menu-sets folder when the app has one, so the dialog starts there as measured (#14450). The
/// extension is part of the name: `ask_set_name` takes the stem, so only `.MNU` is stripped and a
/// dotted set name (`Web.v2 Copy`) keeps its dots.
fn suggested_set_file(app: &PhotocraftApp, draft: &MenusDraft) -> String {
    let name = draft.copy_name();
    match sets_folder(app) {
        Some(dir) => dir.join(&name).to_string_lossy().into_owned(),
        None => name,
    }
}

/// Save on the built-in set and New ask for the set's name through the system Save dialog, which
/// suggests `suggested` — the menu-sets folder of the settings directory, the "Menu Customization
/// (*.MNU)" type and the default name "<current set name> Copy.MNU", all as measured. The chosen
/// file's name without its extension names the set, and the file itself is written there: a saved set
/// lives as a `.mnu` file, so a set the dialog answered with is stored with the preferences and in
/// that file (#14450).
fn ask_set_name(app: &mut PhotocraftApp, state: &mut DialogState, suggested: &str, session: u64) {
    let asked = app.pick_save(suggested, move |app, path| {
        let stem = Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        // The engine's own name rules: a name it would refuse (empty, overlong, the built-in one)
        // is an error line, not a set the row could never select; the dialog stays open either way.
        // Its bars belong to the framework's own tab, so the line goes to the app's status line.
        let dir = sets_folder(app);
        let refused = match app.prefs_rt.shortcuts.as_mut().filter(|draft| draft.id == session) {
            Some(session) => match set_name(&stem) {
                // A file of that name in another folder has no file the picker could warn about, yet
                // it names a set the row already has: storing it would replace that set, and a switch
                // waiting on this save would load the replacement instead of the set picked.
                Ok(name)
                    if session.menus.sets.contains_key(&name)
                        && session
                            .menus
                            .set_file_of(&name)
                            .or_else(|| dir.as_deref().and_then(|dir| menu_sets::path_of(dir, &name).ok()))
                            .is_some_and(|own| !same_file(&own, Path::new(&path))) =>
                {
                    Some(crate::i18n::fmt(tl!("a menu set named {name} already exists"), &[("name", &name)]))
                }
                Ok(name) => {
                    session.menus.store(&name);
                    // The file the dialog chose is the set's file, and OK writes it: the dialog
                    // started in the menu-sets folder, so that is where it lands unless the user went
                    // elsewhere. A cancelled name dialog never reaches here, and writes nothing.
                    session.menus.file_write.insert(name, Some(path.clone()));
                    // Yes of the switch question was waiting on this name: the save is in, so the
                    // switch it promised goes ahead. The next Save or New clears the target.
                    if let Some(target) = session.menus.switch_target.take() {
                        session.menus.choose(&target);
                    }
                    None
                }
                Err(e) => Some(e),
            },
            // The dialog went away with the session, or another one opened since: the name belongs
            // to the draft that asked, so nothing is named and nothing is written.
            None => None,
        };
        if let Some(e) = refused {
            set_line(app, tl!("The menu set was not saved: {error}"), &e);
        }
        Ok(control_reply())
    });
    if let Err(e) = asked {
        state.show_error(e);
    }
}

/// Whether `a` and `b` name the same file: the same path, or, where both exist, the same file after
/// the file system resolves them (case and links).
fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The switch question the Menus tab holds a pick of another set behind (#14450): the measured
/// title, text (it says "shortcuts" on this tab too) and Yes / No / Cancel, with the measured
/// "Don't show again" box. Its tag names the picked set, so the answer applies the switch that was
/// held back; the row stays on its own set while the box waits.
///
/// The buttons carry the roles the framework's own Yes / No / Cancel question gives them (`unsaved.rs`
/// in `storytold/craft-libs`): `Proceed` is Yes and is the default button Enter answers, `Cancel` is
/// the box's Cancel and answers Escape and the close action, and `Alternate` is No. The footer places
/// its buttons by role, so Windows stands them Yes, Cancel, No: the reference's literal Yes, No,
/// Cancel order is not expressible through a hosted `StandardPrompt` (see the PR text).
fn ask_switch_set(app: &mut PhotocraftApp, target: &str, session: u64) {
    let prompt = StandardPrompt::custom(tl!(SWITCH_ASK).to_owned())
        .title(tl!(BOX_TITLE).to_owned())
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Alternate, tl!("No").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .dont_show_again()
        .tag(SetSwitch { target: target.to_owned(), session });
    // An `Err` is a question already open (this one or another family's): the row keeps its set and
    // the next pick asks again.
    let _ = alerts::open_prompt(app, prompt);
}

/// The Delete question for the set `name` (#14450): the measured text naming the set, [Yes] [No].
/// Yes removes the set, No (and Escape, and the close action) keeps it. The reference shows no
/// "Don't show again" box here, so this question has none.
fn ask_delete_set(app: &mut PhotocraftApp, name: &str, session: u64) {
    let message = crate::i18n::fmt(tl!(DELETE_ASK), &[("name", name)]);
    let prompt = StandardPrompt::custom(message)
        .title(tl!(BOX_TITLE).to_owned())
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .tag(SetDelete { name: name.to_owned(), session });
    let _ = alerts::open_prompt(app, prompt);
}

/// The `PROMPTS` row for the Menus tab's two questions. The switch question: Yes saves the rows as
/// they stand and then loads the picked set, No loads it and drops the unsaved edits, and its Cancel
/// keeps set and edits; a ticked "Don't show again" goes to the dialog preferences. The Delete
/// question: Yes removes the set it named, anything else keeps it. `false` for another family's
/// answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    if let Some(SetSwitch { target, session: asked }) = answer.take_tag::<SetSwitch>() {
        let (choice, skip) = (answer.choice, answer.skip);
        // The dialog can have closed while the box waited (its Cancel, `ui.dialog.cancel`): the
        // answer then writes nothing, since the draft it belongs to is gone. A dialog opened again
        // is another session with a fresh draft, so the answer has to name the session the box was
        // opened on before it writes into the draft standing now.
        if let Some(session) = app.prefs_rt.shortcuts.as_mut().filter(|current| current.id == asked) {
            match choice {
                PromptChoice::Proceed => session.menus.save_then_switch(&target),
                PromptChoice::Alternate => session.menus.choose(&target),
                _ => {}
            }
        }
        // The framework reports the check box only with its default button, so a tick is kept with
        // Yes; No and Cancel leave the question asked again next time.
        if skip {
            alerts::remember_skip(app, SWITCH_PREF);
        }
        return true;
    }
    if let Some(SetDelete { name, session: asked }) = answer.take_tag::<SetDelete>() {
        // The box outlives a cancelled dialog, and a reopened one is another session with a fresh
        // draft: the answer only deletes in the session it was asked on.
        if answer.choice == PromptChoice::Proceed
            && let Some(session) = app.prefs_rt.shortcuts.as_mut().filter(|current| current.id == asked)
        {
            session.menus.delete_named(&name);
        }
        return true;
    }
    false
}

/// The Menus tab's Set row: the set dropdown with the built-in set first and "(modified)" on the
/// one in use, and Save, New and Delete as icon buttons with the measured tooltips and enablement
/// (#14450). The framework's own Set row stays on its tab, so this row is PhotoCraft's.
fn set_row(ui: &mut egui::Ui, draft: &mut MenusDraft) {
    let entries = set_entries(draft);
    let mut picked = draft.set.clone();
    ui.horizontal(|ui| {
        ui.label(tl!("Set:"));
        Select::new(tl!("Set").to_string(), Bind::bound(&mut picked), &entries).show(ui);
        let save = IconButton::new(IconId::new("save"))
            .label(tl!("Save all changes to the current set of menus"))
            .tooltip(tl!("Save all changes to the current set of menus"))
            .enabled(draft.can_save())
            .show(ui);
        let new = IconButton::new(IconId::new("plus"))
            .label(tl!("Create a new set based on the current set of menus"))
            .tooltip(tl!("Create a new set based on the current set of menus"))
            .show(ui);
        let delete = IconButton::new(IconId::new("trash"))
            .label(tl!("Delete the current set of menus"))
            .tooltip(tl!("Delete the current set of menus"))
            .enabled(!draft.set.is_empty())
            .show(ui);
        // The pick and the buttons are read after the row was drawn, as the framework's row does.
        if picked != draft.set {
            if draft.modified() {
                // Unsaved edits: the row does not move. The pass asks the switch question, and only
                // its Yes or No loads the picked set (#14450).
                draft.ask_switch = Some(picked);
            } else {
                draft.choose(&picked);
            }
        }
        if save.clicked() {
            if draft.set.is_empty() {
                // The built-in set has no saved copy: the name comes from the Save dialog.
                draft.ask_new_name();
            } else {
                let name = draft.set.clone();
                draft.store(&name);
                // "Save on a modified saved set overwrites its file without a dialog" (#14450): the
                // file is the one that set already has - the one the Save dialog chose for it, or the
                // menu-sets folder's own if it never picked one - and OK is what writes it.
                draft.file_write.entry(name).or_insert(None);
            }
        }
        if new.clicked() {
            draft.ask_new_name();
        }
        if delete.clicked() {
            // Delete is greyed for the built-in set, so there is a saved set to ask about.
            draft.ask_delete = true;
        }
    });
}

/// The dropdown's entries: the built-in set first (its value is "", the engine's name for it), then
/// the saved sets by name. Only the set in use carries "(modified)", as measured (#14450). A
/// hand-edited settings file can hold a set named like the built-in one; it keeps its own row here,
/// and `MenusDraft::can_save` keeps Save off a name the engine would refuse.
fn set_entries(draft: &MenusDraft) -> Vec<Entry<String>> {
    let shown = draft.shown_name();
    let mut entries = vec![Entry::new(String::new(), if draft.set.is_empty() { shown.clone() } else { DEFAULTS_NAME.to_string() })];
    entries.extend(draft.sets.keys().map(|name| Entry::new(name.clone(), if *name == draft.set { shown.clone() } else { name.clone() })));
    entries
}

/// The Menus tab: a search row, then the menus as a tree (#14338) with a Visibility button and a colour on each item
/// and submenu row.
fn menus_tab<'a>(
    lists: MenusLists<'a>,
    draft: &'a mut MenusDraft,
    search: &'a mut MenusSearch,
    tree: &'a mut MenusTree,
    menus_for: &'a mut MenusFor,
) -> DialogTab<'a> {
    DialogTab::new("menus", tl!("Menus").to_string(), move |ui| menus_body(ui, lists, &mut *draft, &mut *search, &mut *tree, &mut *menus_for))
}

/// What the Menus tab lists, picked with its Menu For dropdown (#14447).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MenusFor {
    /// The application's menu bar.
    #[default]
    Application,
    /// The panels' flyout menus.
    Panels,
}

/// The rows of both lists of the Menus tab.
#[derive(Clone, Copy)]
pub(crate) struct MenusLists<'r> {
    /// The menu bar's items before the customization.
    pub(crate) application: &'r [Row],
    /// The panels' own flyout items ([`panel_menu_rows`]).
    pub(crate) panels: &'r [Row],
}

/// The items of every panel flyout as the Menus tab lists them under Panel Menus (#14447): one top-level menu per panel
/// with its own rows (not the dock's Float, Close and Move Panel To), the panel's name as its title, each item's id
/// `panel:<panel>/<command>` ([`MenuCustomization::panel_item_id`]). A row of a flyout submenu is listed under the
/// panel as "Submenu › Item": the ids of submenus are the application menus'.
pub(crate) fn panel_menu_rows(app: &PhotocraftApp, ctx: &egui::Context) -> Vec<Row> {
    use craft::ui::menu::PanelRow;
    fn walk(rows: &[PanelRow], english: bool, panel: &str, title: &str, prefix: &str, ctx: &egui::Context, out: &mut Vec<Row>) {
        for row in rows {
            match row {
                PanelRow::Submenu(label, rows) => {
                    let name = format!("{prefix}{} › ", label.as_str());
                    walk(rows, english, panel, title, &name, ctx, out);
                }
                // A submenu row with no command is named by its key (the Character panel's greyed submenus).
                PanelRow::Keyed(part, inner) if matches!(**inner, PanelRow::SubmenuEnabled(..)) => {
                    let PanelRow::SubmenuEnabled(label, ..) = &**inner else { continue };
                    let id = MenuCustomization::panel_item_id(panel, part);
                    if out.iter().all(|listed| listed.command.id != id) {
                        out.push(Row::new(&[title], CommandRef::new(id), format!("{prefix}{}", label.as_str())));
                    }
                }
                PanelRow::Keyed(_, inner) | PanelRow::Tinted(_, inner) | PanelRow::Hidden(inner) => {
                    walk(std::slice::from_ref(&**inner), english, panel, title, prefix, ctx, out);
                }
                row => {
                    let Some(command) = crate::panels::panel_docking::panel_row_command(row) else { continue };
                    let label = match row {
                        PanelRow::Labelled(label, _) => label.as_str().to_string(),
                        _ => {
                            let resolved = craft::ui::runtime::commands::resolve(ctx, command.clone());
                            let label = if english { resolved.catalog_label.as_ref() } else { None };
                            label.unwrap_or(&resolved.label).to_string()
                        }
                    };
                    let id = MenuCustomization::panel_item_id(panel, &command.key());
                    if out.iter().all(|listed| listed.command.id != id) {
                        out.push(Row::new(&[title], CommandRef::new(id), format!("{prefix}{label}")));
                    }
                }
            }
        }
    }
    let list = |english: bool| {
        let mut out = Vec::new();
        for entry in crate::panels::registry::PANELS {
            walk(&(entry.rows)(app), english, entry.id, &(entry.label)(), "", ctx, &mut out);
        }
        out
    };
    // The path is in English, as the menu bar's is, and the item carries its English name beside the label its flyout
    // shows: the Menus tab searches both.
    let mut english: BTreeMap<String, Row> =
        crate::i18n::with_language(crate::i18n::Lang::EN, || list(true)).into_iter().map(|row| (row.command.id.clone(), row)).collect();
    let mut rows = list(false);
    for row in &mut rows {
        if let Some(english) = english.remove(row.command.id.as_str()) {
            row.path = english.path;
            row.english = Some(english.label);
        }
    }
    rows
}

/// The Menus tab's tree state beside the draft (#14338): which top-level menus and submenus are open and which row is
/// selected. OK keeps it for the next opening of the dialog, Cancel starts that opening collapsed again, as measured.
/// Neither is a change to the menus.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MenusTree {
    /// The open nodes: a top-level menu by its title ("Edit"), a submenu by its id ("Edit > Paste Special").
    pub(crate) expanded: BTreeSet<String>,
    /// The selected row: a node's key as in `expanded`, or an item's command id.
    pub(crate) selected: Option<String>,
}

/// A node of the Menus tab's tree: an item, or a top-level menu or submenu with the nodes under it, in menu order.
pub(crate) enum MenusNode<'r> {
    Item(&'r Row),
    Menu { path: Vec<String>, children: Vec<MenusNode<'r>> },
}

impl MenusNode<'_> {
    /// Whether `search` lists the node: an item it finds, a menu with such an item under it.
    fn found(&self, search: &MenusSearch) -> bool {
        match self {
            MenusNode::Item(row) => search.finds(row),
            MenusNode::Menu { children, .. } => children.iter().any(|child| child.found(search)),
        }
    }
}

/// The menus `rows` make, top-level menus in the menu bar's order, each level in the order its first row comes, as the
/// menu bar builds them (`from_items`). Separators are no rows here, and a submenu with no item goes.
pub(crate) fn menus_tree(rows: &[Row]) -> Vec<MenusNode<'_>> {
    menus_tree_in(rows, &crate::menus::TOP_MENUS)
}

/// The panel flyouts as [`menus_tree`] gives the menus: a top-level menu per panel that has items, alphabetical by its
/// shown name, as measured (#14447).
pub(crate) fn panel_menus_tree(rows: &[Row]) -> Vec<MenusNode<'_>> {
    let mut titles: Vec<&str> = Vec::new();
    for row in rows {
        if let Some(title) = row.path.first().filter(|title| !titles.contains(&title.as_str())) {
            titles.push(title);
        }
    }
    let lang = crate::i18n::current();
    titles.sort_by_key(|title| crate::i18n::tr(lang, title).to_lowercase());
    menus_tree_in(rows, &titles)
}

/// The tree of `rows` under the top-level menus `tops`, in that order.
fn menus_tree_in<'r>(rows: &'r [Row], tops: &[&str]) -> Vec<MenusNode<'r>> {
    fn level<'r>(rows: &[&'r Row], path: &[String]) -> Vec<MenusNode<'r>> {
        let depth = path.len();
        let mut groups: Vec<(String, Vec<&'r Row>)> = Vec::new();
        // Each slot is an item of this level or the index of a submenu's group, in the order they first come.
        let mut order: Vec<Result<&'r Row, usize>> = Vec::new();
        for row in rows {
            if row.path.len() == depth {
                if row.label != "---" {
                    order.push(Ok(row));
                }
            } else if let Some(name) = row.path.get(depth) {
                match groups.iter().position(|(n, _)| n == name) {
                    Some(at) => groups[at].1.push(row),
                    None => {
                        order.push(Err(groups.len()));
                        groups.push((name.clone(), vec![row]));
                    }
                }
            }
        }
        let mut out = Vec::with_capacity(order.len());
        for slot in order {
            match slot {
                Ok(row) => out.push(MenusNode::Item(row)),
                Err(at) => {
                    let (name, members) = &groups[at];
                    let mut sub = path.to_vec();
                    sub.push(name.clone());
                    let children = level(members, &sub);
                    if !children.is_empty() {
                        out.push(MenusNode::Menu { path: sub, children });
                    }
                }
            }
        }
        out
    }
    tops.iter()
        .map(|top| {
            let path = vec![(*top).to_owned()];
            let members: Vec<&Row> = rows.iter().filter(|row| row.path.first().is_some_and(|t| t == top)).collect();
            let children = level(&members, &path);
            MenusNode::Menu { path, children }
        })
        .collect()
}

/// One listed row of the tree.
pub(crate) struct MenusLine<'r> {
    /// The node's key ([`MenusTree`]): a menu's title or submenu id, or an item's command id.
    pub(crate) key: String,
    /// 0 for a top-level menu.
    pub(crate) depth: usize,
    /// The item's row; `None` for a menu or submenu.
    pub(crate) row: Option<&'r Row>,
    /// The English title of a menu or submenu.
    pub(crate) title: Option<String>,
    /// Shown open: expanded, or holding a search hit.
    pub(crate) open: bool,
    /// Inside a hidden submenu: the row's Visibility and Color controls are greyed and do nothing (#14338).
    pub(crate) in_hidden: bool,
}

/// The rows the tree lists: every top-level menu, and under an open one its items and submenus. While the search has
/// words, only the hits and the menus above them, all open, as measured.
pub(crate) fn menus_lines<'r>(nodes: &[MenusNode<'r>], hidden: &BTreeSet<String>, tree: &MenusTree, search: &MenusSearch) -> Vec<MenusLine<'r>> {
    struct Walk<'a> {
        hidden: &'a BTreeSet<String>,
        tree: &'a MenusTree,
        search: &'a MenusSearch,
        searching: bool,
    }
    fn walk<'r>(nodes: &[MenusNode<'r>], depth: usize, in_hidden: bool, cx: &Walk<'_>, out: &mut Vec<MenusLine<'r>>) {
        for node in nodes {
            if cx.searching && !node.found(cx.search) {
                continue;
            }
            match node {
                MenusNode::Item(row) => out.push(MenusLine { key: row.command.id.clone(), depth, row: Some(row), title: None, open: false, in_hidden }),
                MenusNode::Menu { path, children } => {
                    let key = MenuCustomization::submenu_id(path);
                    let open = cx.searching || cx.tree.expanded.contains(&key);
                    let hides = depth > 0 && MenuCustomization::hideable(&key) && cx.hidden.contains(&key);
                    out.push(MenusLine { key, depth, row: None, title: path.last().cloned(), open, in_hidden });
                    if open {
                        walk(children, depth + 1, in_hidden || hides, cx, out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    let cx = Walk { hidden, tree, search, searching: search.text.split_whitespace().next().is_some() };
    walk(nodes, 0, false, &cx, &mut out);
    out
}

/// The tooltip of the colour control of a row inside a hidden submenu, as measured (#14338).
pub(crate) const COLOR_BLOCKED: &str = "Submenu items are hidden so a color cannot be assigned";

/// The Menus tab's body; true when the draft changed. `rows` are the menu items before the
/// customization, so a hidden item is listed here to be shown again.
fn menus_body(
    ui: &mut egui::Ui,
    lists: MenusLists<'_>,
    draft: &mut MenusDraft,
    search: &mut MenusSearch,
    tree: &mut MenusTree,
    menus_for: &mut MenusFor,
) -> bool {
    let before = draft.clone();
    // Menu For comes first, above the Set row, as measured (#14447).
    let entries = [Entry::new(MenusFor::Application, tl!("Application Menus").to_string()), Entry::new(MenusFor::Panels, tl!("Panel Menus").to_string())];
    Select::new(tl!("Menu For").to_string(), Bind::bound(menus_for), &entries).show(ui);
    set_row(ui, draft);
    let placeholder = match menus_for {
        MenusFor::Application => tl!("Search in Application Menus"),
        MenusFor::Panels => tl!("Search in Panel Menus"),
    };
    LayoutRow::new().show(ui, |ui, _| {
        TextField::search(tl!("Search").to_string(), Bind::bound(&mut search.text)).placeholder(placeholder.to_string()).show(ui);
        let ticked = Checkbox::new(Bind::given(search.match_case)).label(tl!("Match Case").to_string()).show(ui);
        if let Some(&on) = ticked.events.value() {
            search.match_case = on;
        }
    });
    if ui.button(tl!("Show All Menu Items")).clicked() {
        draft.hidden.clear();
    }
    // Where the colours are switched off (#25065): the tab keeps showing and setting them either way.
    Text::new(tl!("To turn off menu colors, go to the Interface Preference panel and uncheck Show Menu Colors.")).show(ui);
    let nodes = match menus_for {
        MenusFor::Application => menus_tree(lists.application),
        MenusFor::Panels => panel_menus_tree(lists.panels),
    };
    let lines = menus_lines(&nodes, &draft.hidden, tree, search);
    let colors = menu_color_entries();
    let height = ui.spacing().interact_size.y;
    let lang = crate::i18n::current();
    // PLAN: the framework `Table` draws a value in each cell and cannot hold a Checkbox or a Select, so the rows are laid out by hand.
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, height, lines.len(), |ui, range| {
        for line in &lines[range] {
            let id = line.key.as_str();
            let name = match (line.row, line.title.as_deref()) {
                (Some(row), _) => shown_label(lang, row),
                (None, Some(title)) if line.depth > 0 => format!("{}>", crate::i18n::tr(lang, title)),
                (None, title) => crate::i18n::tr(lang, title.unwrap_or_default()).to_string(),
            };
            with_env(
                ui,
                |set| set.id_salt = Some(egui::Id::unique(id)),
                |ui| {
                    // A row of a tree drawn as plain rows: one indent step per depth.
                    let depth = u8::try_from(line.depth).unwrap_or(u8::MAX);
                    LayoutRow::new().indent(depth).show(ui, |ui, _| menus_line(ui, line, &name, draft, tree, &colors));
                },
            );
        }
    });
    *draft != before
}

/// One row of the tree: the indent, the disclosure of a menu, the name, then (below the top level) the Visibility
/// button and the Color list.
fn menus_line(ui: &mut egui::Ui, line: &MenusLine<'_>, name: &str, draft: &mut MenusDraft, tree: &mut MenusTree, colors: &[Entry<&'static str>]) {
    let id = line.key.as_str();
    // An empty cell where a row has no disclosure or no Visibility button: the glyph's side and the row's gap after it,
    // so the names of a level line up.
    let icon = {
        let env = Env::of(ui);
        let tokens = env.tokens.tokens();
        tokens.size.icon.md + tokens.space.gap.row
    };
    if line.row.is_none() {
        // The open state is the tree's, not the draft's: a search shows its menus open without opening them for later.
        let shown = Disclosure::new(Bind::given(line.open)).label(name.to_owned()).id_salt("open").show(ui);
        if let Some(&open) = shown.events.value() {
            if open {
                tree.expanded.insert(line.key.clone());
            } else {
                tree.expanded.remove(&line.key);
            }
        }
    } else {
        ui.add_space(icon);
    }
    let selected = tree.selected.as_deref() == Some(id);
    // The name is the row's selection: a press selects it (again), and it shows pressed while selected.
    let picked = ToggleButton::new(name.to_owned(), Bind::given(selected)).variant(Variant::GHOST).id_salt("name").show(ui);
    if picked.events.value().is_some() {
        tree.selected = Some(line.key.clone());
    }
    // Top-level menus have no Visibility or Color cell.
    if line.depth == 0 {
        return;
    }
    let hidden = draft.hidden.contains(id);
    // Items that can't be hidden (File › Close, Save…, Edit › Menus…) have no visibility control at all, as in the
    // reference application (#5096, #14335).
    if MenuCustomization::hideable(id) {
        // Inside a hidden submenu the button is greyed and does nothing; the row's own state stays.
        let shown = ToggleButton::new(tl!("Visibility").to_string(), Bind::given(!hidden))
            .on_icon(IconSpec::svg(IconId::new("eye")))
            .icon_only()
            .enabled(!line.in_hidden)
            .id_salt("visibility")
            .show(ui);
        match shown.events.value() {
            Some(&true) => {
                draft.hidden.remove(id);
            }
            Some(&false) => {
                draft.hidden.insert(id.to_owned());
            }
            None => {}
        }
    } else {
        ui.add_space(icon);
    }
    let current = draft.colors.get(id).map_or("none", String::as_str).to_owned();
    let current = MENU_COLORS.iter().copied().find(|c| *c == current).unwrap_or("none");
    ui.scope(|ui| {
        // A hidden row keeps its colour, shown greyed.
        if hidden {
            ui.multiply_opacity(0.5);
        }
        let mut select = Select::new(tl!("Color").to_string(), Bind::given(current), colors).enabled(!line.in_hidden);
        if line.in_hidden {
            select = select.tooltip(tl!(COLOR_BLOCKED).to_string()).description(tl!(COLOR_BLOCKED).to_string());
        }
        let picked = select.show(ui);
        if let Some(&color) = picked.events.value() {
            if color == "none" {
                draft.colors.remove(id);
            } else {
                draft.colors.insert(id.to_owned(), color.to_owned());
            }
        }
    });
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
    let options = options(app.prefs_rt.apply_to_all_commands, &session.keymap);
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

#[cfg(test)]
#[path = "../../shortcuts_color_commands_category_tests.rs"]
mod shortcuts_color_commands_category_tests;
