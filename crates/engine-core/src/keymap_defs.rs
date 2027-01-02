//! The commands PhotoCraft binds keys to, as craft-keymap's catalog, and the conversion between a
//! keymap's overrides and the preferences' `shortcuts` / `alternateShortcuts` maps.
//!
//! It lives in the engine because the engine's headless `edit.keyboardShortcuts {"importKys": …}`
//! plans a `.kys` import over the same catalog the Keyboard Shortcuts dialog and the runtime use,
//! and the engine cannot depend on the UI. The UI adds the menu paths and the live tool list on
//! top of [`command_defs`] (`shortcut_dispatch::command_rows`).
//!
//! The preferences keep a command's main key in `shortcuts` (`""` for none) and its further keys
//! in `alternateShortcuts`; a keymap's [`Overrides`] keep the whole list of keys per command. An
//! entry equal to the command's defaults is not an override on either side.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use craft::keymap::{Binding, CommandDef, CommandKind, CommandRef, Keymap, Overrides, Platform, Scope, Scopes, reserved};

use crate::prefs::taskspaces::{TASKSPACE_KEYS, TASKSPACES, TaskspaceKind};
use crate::prefs::{BindKind, Interface, Preferences, bindable_items, default_alternates, normalize_shortcut};
use crate::shortcut_sets::ShortcutSet;

/// A command's default keys in our notation: the main key, then the further keys (the main key is
/// never repeated among them).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Defaults {
    main: Option<String>,
    alternates: Vec<String>,
}

impl Defaults {
    /// The keys in the order an override list holds them.
    fn keys(&self) -> Vec<String> {
        self.main.iter().chain(&self.alternates).cloned().collect()
    }
}

/// The Layers panel menu's Lock Layers…, which opens the dialog, and its default key (#28590). The app builds the
/// command, so it has no row in [`command_defs`]; its default is known here so that a removed key is saved.
pub const LOCK_LAYERS_DIALOG: (&str, &str) = ("layers.lock_layers_dialog", "Cmd+Shift+/");

/// Keyboard Shortcuts › Tools › Toggle Preview Mode and its default key (#18431). Another command of the app without a row
/// in [`command_defs`], known here so that a removed key is saved (#27199).
pub const PREVIEW_MODE: (&str, &str) = ("tools.togglePreviewMode", "N");

/// The app's own commands with a default key.
const APP_COMMANDS: [(&str, &str); 2] = [LOCK_LAYERS_DIALOG, PREVIEW_MODE];

/// Commands that are gone. Keys saved for them stay in the settings and hold no chord (#32326).
pub const REMOVED_COMMANDS: &[&str] = &["type.languageOptions.middleEasternAndSouthAsianComposer"];

/// The default keys of every bindable id, and of the app's own [`APP_COMMANDS`].
fn defaults() -> HashMap<&'static str, Defaults> {
    let workspaces = TASKSPACE_KEYS.iter().map(|k| (k.id, k.defaults.first().copied()));
    bindable_items()
        .map(|(id, _, _, default, _)| (id, default))
        .chain(workspaces)
        .chain(APP_COMMANDS.map(|(id, default)| (id, Some(default))))
        .map(|(id, default)| {
            let main = default.and_then(normalize_shortcut);
            let alternates = alternates_without(&main, default_alternates(id).filter_map(normalize_shortcut));
            (id, Defaults { main, alternates })
        })
        .collect()
}

/// `keys` without repeats and without `main`, which the command already answers.
fn alternates_without(main: &Option<String>, keys: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in keys {
        if main.as_ref() != Some(&key) && !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

fn parse_binding(text: &str) -> Option<Binding> {
    Binding::parse(&normalize_shortcut(text)?).ok()
}

/// Every bindable engine and shell command, tool and held temporary tool, with its label, menu
/// path and default keys. All are in the app scope: the engine builds no panel scopes. A tool's
/// group is its default key, so the tools that share a letter cycle on it as Photoshop's tool
/// groups do.
pub fn command_defs() -> Vec<CommandDef> {
    let defaults = defaults();
    let mut seen = HashSet::new();
    bindable_items()
        .filter(|item| seen.insert(item.0))
        .map(|(id, label, menu, default, kind)| {
            let mut def = CommandDef::new(CommandRef::new(id), label, Scope::app());
            let path = || menu.iter().map(|s| (*s).to_owned()).chain(std::iter::once(label.to_owned())).collect::<Vec<_>>();
            match kind {
                BindKind::Command if !menu.is_empty() => def = def.with_path(path()),
                BindKind::Command => {}
                // Foreign sets file a tool under "Tools" although PhotoCraft's menus do not list it.
                BindKind::Tool => {
                    def = def.with_kind(CommandKind::Tool { group: default.map(str::to_owned) }).with_import_path(path());
                }
                BindKind::Hold => def = def.with_kind(CommandKind::Momentary).with_import_path(path()),
            }
            if let Some(keys) = defaults.get(id) {
                for key in keys.keys().iter().filter_map(|k| parse_binding(k)) {
                    def = def.with_default(key);
                }
            }
            def
        })
        .collect()
}

/// The keys used inside the workspaces ([`TASKSPACE_KEYS`], #25170), each in its workspace's scope and filed under
/// the workspace's name and its group (Tools, Properties and Tool Options). They are not in [`command_defs`]: the
/// runtime holds them as the workspaces' own command sets, and the Keyboard Shortcuts dialog adds these rows to list
/// and edit them. Its keymap needs [`taskspace_scopes`] to know the scopes.
pub fn taskspace_defs() -> Vec<CommandDef> {
    let defaults = defaults();
    TASKSPACE_KEYS
        .iter()
        .filter_map(|k| {
            let name = crate::prefs::taskspaces::taskspace_name(k.scope)?;
            let mut def = CommandDef::new(CommandRef::new(k.id), k.label, Scope::new(k.scope)?).with_path(vec![name.into(), k.section.into(), k.label.into()]);
            def = match k.kind {
                TaskspaceKind::Tool(group) => def.with_kind(CommandKind::Tool { group: group.map(str::to_owned) }),
                TaskspaceKind::Hold => def.with_kind(CommandKind::Momentary),
                TaskspaceKind::Command => def,
            };
            for key in defaults.get(k.id).map(Defaults::keys).unwrap_or_default().iter().filter_map(|key| parse_binding(key)) {
                def = def.with_default(key);
            }
            Some(def)
        })
        .collect()
}

/// `scopes` with each workspace's scope, named after the workspace.
pub fn taskspace_scopes(scopes: Scopes) -> Scopes {
    TASKSPACES.iter().fold(scopes, |scopes, (scope, name)| scopes.with_labelled_panel(scope, name))
}

/// The keymap of `prefs` on `platform`: [`command_defs`] with the system's reserved chords and the
/// preferences' bindings as overrides. The headless import passes `Platform::current()`; the UI
/// passes the platform of its runtime.
pub fn keymap(prefs: &Preferences, platform: Platform) -> Keymap {
    Keymap::new(command_defs(), Scopes::new(), platform)
        .with_shared_tool_keys(true)
        .with_reserved(reserved::system(platform))
        .with_overrides(prefs_overrides(prefs))
}

/// The preferences' bindings as keymap overrides: per command the main key and the further keys in
/// effect. Entries for ids outside the catalog (an action's function key) are kept as they are.
pub fn prefs_overrides(prefs: &Preferences) -> Overrides {
    let mut out = overrides_of(&prefs.shortcuts, &prefs.alternate_shortcuts);
    // A default the preferences move (⌘H Hides PhotoCraft puts View › Extras on ⌃⌘H, see
    // `Interface::default_shortcut`) is an override of the catalog's default.
    const EXTRAS: &str = "view.extras";
    if !prefs.shortcuts.contains_key(EXTRAS) {
        let default = defaults().get(EXTRAS).and_then(|d| d.main.clone());
        let main = prefs.shortcut(EXTRAS, default.as_deref()).and_then(normalize_shortcut);
        if main != default {
            let further = prefs.alternates(EXTRAS, main.as_deref());
            out.insert(EXTRAS.to_string(), main.into_iter().chain(further).collect());
        }
    }
    out
}

/// A saved shortcut set as keymap overrides, as [`prefs_overrides`] reads the preferences.
pub fn set_overrides(set: &ShortcutSet) -> Overrides {
    overrides_of(&set.shortcuts, &set.alternate_shortcuts)
}

fn overrides_of(shortcuts: &BTreeMap<String, String>, alternates: &BTreeMap<String, Vec<String>>) -> Overrides {
    let defaults = defaults();
    let mut out = Overrides::new();
    // Older settings can have given Toggle Preview Mode's key to another command without an entry for the command itself.
    let preview = PREVIEW_MODE.0.to_owned();
    let ids: BTreeSet<&String> = shortcuts.keys().chain(alternates.keys()).chain([&preview]).collect();
    for id in ids {
        let mut default = defaults.get(id.as_str()).cloned().unwrap_or_default();
        let catalog = default.keys();
        // The app gives the Lock Layers dialog its key only while no other command has it, and older settings can lack the
        // removal of Toggle Preview Mode's (#27199). A saved main key, or its removal, stands either way.
        if APP_COMMANDS.iter().any(|(app, _)| id == app) && !shortcuts.contains_key(id) {
            // A key used inside a workspace has that workspace's scope, so Toggle Preview Mode can have the same one. The app
            // gives the Lock Layers dialog no key that any other command has.
            let apart = |other: &str| *id == preview && crate::prefs::taskspaces::taskspace_key(other).is_some();
            let other = |other: &str| other != id && !REMOVED_COMMANDS.contains(&other) && !apart(other);
            let others = shortcuts.iter().filter(|(id, _)| other(id)).map(|(_, key)| key);
            let further = alternates.iter().filter(|(id, _)| other(id)).flat_map(|(_, keys)| keys);
            if others.chain(further).any(|key| normalize_shortcut(key) == default.main) {
                default.main = None;
            }
        }
        let main = match shortcuts.get(id) {
            Some(key) => normalize_shortcut(key),
            None => default.main.clone(),
        };
        let further = match alternates.get(id) {
            Some(list) => alternates_without(&main, list.iter().filter_map(|k| normalize_shortcut(k))),
            None => alternates_without(&main, default.alternates.iter().cloned()),
        };
        let keys: Vec<String> = main.into_iter().chain(further).collect();
        if keys != catalog {
            out.insert(id.clone(), keys);
        }
    }
    out
}

/// Keymap overrides as the preferences keep them: (`shortcuts`, `alternateShortcuts`). A command
/// whose main key is its default has no `shortcuts` entry, and one whose further keys are the
/// defaults has no `alternateShortcuts` entry. A key text the preferences cannot spell (a double
/// press, a scoped binding) is left out.
pub fn overrides_to_prefs(overrides: &Overrides) -> (BTreeMap<String, String>, BTreeMap<String, Vec<String>>) {
    let defaults = defaults();
    let (mut set, mut alternates) = (BTreeMap::new(), BTreeMap::new());
    for (id, texts) in overrides.iter() {
        let default = defaults.get(id).cloned().unwrap_or_default();
        let keys: Vec<String> = texts.iter().filter_map(|t| normalize_shortcut(t)).collect();
        let main = keys.first().cloned();
        if main != default.main {
            set.insert(id.to_owned(), main.clone().unwrap_or_default());
        }
        let further = alternates_without(&main, keys.iter().skip(1).cloned());
        if further != alternates_without(&main, default.alternates.iter().cloned()) {
            alternates.insert(id.to_owned(), further);
        }
    }
    (set, alternates)
}

/// [`overrides_to_prefs`] under `interface`, which can move a command's default
/// ([`Interface::default_shortcut`]: ⌘H Hides PhotoCraft puts View › Extras on ⌃⌘H). The moved
/// default is no override, and a main key that is the catalog's default but not the moved one is.
pub fn overrides_to_prefs_under(interface: &Interface, overrides: &Overrides) -> (BTreeMap<String, String>, BTreeMap<String, Vec<String>>) {
    let (mut set, alternates) = overrides_to_prefs(overrides);
    const EXTRAS: &str = "view.extras";
    let default = defaults().get(EXTRAS).and_then(|d| d.main.clone());
    let moved = interface.default_shortcut(EXTRAS, default.as_deref()).and_then(normalize_shortcut);
    if moved != default {
        let main = match overrides.get(EXTRAS) {
            Some(keys) => keys.first().and_then(|k| normalize_shortcut(k)),
            None => default,
        };
        if main == moved {
            set.remove(EXTRAS);
        } else {
            set.insert(EXTRAS.to_string(), main.unwrap_or_default());
        }
    }
    (set, alternates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_and_overrides_convert_both_ways() {
        crate::install().unwrap();
        let mut prefs = Preferences::default();
        prefs.shortcuts.insert("edit.copy".into(), "F9".into());
        prefs.shortcuts.insert("edit.cut".into(), String::new());
        prefs.alternate_shortcuts.insert("edit.paste".into(), vec!["Cmd+Shift+F4".into()]);
        prefs.shortcuts.insert("actions.play:Sepia".into(), "F5".into());
        let overrides = prefs_overrides(&prefs);
        // Copy keeps its default alternate F3 beside the new main key; Cut has none; Paste keeps
        // its main key and replaces its alternates.
        assert_eq!(overrides.get("edit.copy"), Some(&["F9".to_owned(), "F3".to_owned()][..]));
        assert_eq!(overrides.get("edit.cut"), Some(&["F2".to_owned()][..]));
        assert_eq!(overrides.get("actions.play:Sepia"), Some(&["F5".to_owned()][..]));
        let (set, alternates) = overrides_to_prefs(&overrides);
        assert_eq!(set.get("edit.copy").map(String::as_str), Some("F9"));
        assert_eq!(set.get("edit.cut").map(String::as_str), Some("F2"));
        assert!(!alternates.contains_key("edit.copy"), "F3 is Copy's default alternate");
        assert_eq!(alternates.get("edit.paste"), Some(&vec!["Cmd+Shift+F4".to_owned()]));
        assert!(!set.contains_key("edit.paste"), "Paste keeps its default main key");
    }

    #[test]
    fn a_key_removed_from_the_lock_layers_dialog_is_kept() {
        crate::install().unwrap();
        let mut prefs = Preferences::default();
        let id = LOCK_LAYERS_DIALOG.0;
        prefs.shortcuts.insert(id.into(), String::new());
        let overrides = prefs_overrides(&prefs);
        assert_eq!(overrides.get(id), Some(&[][..]));
        let (set, alternates) = overrides_to_prefs(&overrides);
        assert_eq!(set.get(id).map(String::as_str), Some(""));
        assert!(alternates.is_empty());

        // Only the further keys are cleared: the main key stays.
        prefs.shortcuts.clear();
        prefs.alternate_shortcuts.insert(id.into(), Vec::new());
        assert_eq!(prefs_overrides(&prefs).get(id), None);

        // A further key does not bring back a main key that another command has.
        prefs.alternate_shortcuts.insert(id.into(), vec!["F9".into()]);
        let keys = |prefs: &Preferences| prefs_overrides(prefs).get(id).map(<[String]>::to_vec);
        assert_eq!(keys(&prefs), Some(vec![LOCK_LAYERS_DIALOG.1.to_owned(), "F9".to_owned()]));
        prefs.shortcuts.insert("image.duplicate".into(), LOCK_LAYERS_DIALOG.1.into());
        assert_eq!(keys(&prefs), Some(vec!["F9".to_owned()]));

        // A removal is kept while another command has the key.
        prefs.alternate_shortcuts.clear();
        prefs.shortcuts.insert(id.into(), String::new());
        assert_eq!(keys(&prefs), Some(Vec::new()));
    }

    #[test]
    fn a_key_removed_from_toggle_preview_mode_is_kept() {
        crate::install().unwrap();
        let mut overrides = Overrides::new();
        overrides.insert(PREVIEW_MODE.0.to_owned(), Vec::new());
        let (set, alternates) = overrides_to_prefs(&overrides);
        assert_eq!(set.get(PREVIEW_MODE.0).map(String::as_str), Some(""));
        let prefs = Preferences { shortcuts: set, alternate_shortcuts: alternates, ..Default::default() };
        assert_eq!(prefs_overrides(&prefs).get(PREVIEW_MODE.0), Some(&[][..]));

        // A further key brings the default back, also while a tool inside a workspace has the same key.
        let mut prefs = Preferences::default();
        prefs.alternate_shortcuts.insert(PREVIEW_MODE.0.into(), vec!["F7".into()]);
        prefs.shortcuts.insert("selectMask.hand".into(), PREVIEW_MODE.1.into());
        assert_eq!(prefs_overrides(&prefs).get(PREVIEW_MODE.0), Some(&[PREVIEW_MODE.1.to_owned(), "F7".to_owned()][..]));

        // Settings from before the removal was saved name only the command that took the key.
        let mut prefs = Preferences::default();
        prefs.shortcuts.insert("tools.select.blur".into(), PREVIEW_MODE.1.into());
        assert_eq!(prefs_overrides(&prefs).get(PREVIEW_MODE.0), Some(&[][..]));

        // Its default key is no change.
        overrides.insert(PREVIEW_MODE.0.to_owned(), vec![PREVIEW_MODE.1.to_owned()]);
        assert_eq!(overrides_to_prefs(&overrides), Default::default());
    }

    #[test]
    fn a_binding_equal_to_the_defaults_is_no_override() {
        crate::install().unwrap();
        let mut prefs = Preferences::default();
        prefs.shortcuts.insert("edit.copy".into(), "Cmd+C".into());
        assert!(prefs_overrides(&prefs).is_empty());
    }

    #[test]
    fn the_catalog_holds_commands_tools_and_held_keys_once() {
        crate::install().unwrap();
        let defs = command_defs();
        let mut ids: Vec<String> = defs.iter().map(|d| d.command.key()).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n, "an id twice");
        let tool = defs.iter().find(|d| d.command.id == "tools.select.move").expect("the Move tool");
        assert!(matches!(tool.kind, CommandKind::Tool { .. }));
        assert!(defs.iter().find(|d| d.command.id == "tools.temporary.hand").is_some_and(|d| d.kind == CommandKind::Momentary));
    }

    #[test]
    fn tools_from_different_groups_share_a_key_without_conflict() {
        use craft::keymap::{Binding, CommandRef, Policy};

        crate::install().unwrap();
        let mut km = keymap(&Preferences::default(), Platform::Linux);
        assert!(km.shares_tool_keys(), "PhotoCraft lets tools across groups share a key");
        let assigned = km.set_bindings(&CommandRef::new("tools.select.blur"), vec![Binding::parse("B").unwrap()], Policy::Steal).unwrap();
        assert!(assigned.taken_from.is_empty(), "assigning B to Blur must keep B on the brush tools: {:?}", assigned.taken_from);
        assert!(km.conflicts().is_empty(), "shared tool keys are not conflicts: {:?}", km.conflicts());
        for id in ["tools.select.brush", "tools.select.pencil", "tools.select.colorReplacement", "tools.select.mixerBrush", "tools.select.blur"] {
            assert_eq!(km.bindings(&CommandRef::new(id)), vec![Binding::parse("B").unwrap()], "{id} keeps B");
        }
        // Non-tool commands still conflict with tools and steal the shared key.
        let stolen = km.set_bindings(&CommandRef::new("edit.search"), vec![Binding::parse("B").unwrap()], Policy::Steal).unwrap();
        assert_eq!(stolen.taken_from.len(), 5, "a non-tool command still takes B from all five tools: {:?}", stolen.taken_from);
    }
}
