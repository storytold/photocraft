//! Toolbar tools in Edit › Keyboard Shortcuts (#4086). Explicit assignments select an
//! individual tool; unchanged tools keep Photoshop's shared keys and Shift cycling.

use craft::keymap::{Binding, CommandDef, CommandKind, Scope};
use craft::ui::runtime::commands::{CommandRef, FirePhase};

use crate::{PhotocraftApp, state::Tool};

/// The id of the command that selects `tool`.
pub(crate) fn id(tool: Tool) -> String {
    format!("tools.select.{}", tool.id())
}

pub(crate) fn tool(id: &str) -> Option<Tool> {
    let name = id.strip_prefix("tools.select.")?;
    Tool::from_id(name)
}

pub(crate) fn default(tool: Tool) -> Option<String> {
    (tool.key() != '\0').then(|| tool.key().to_string())
}

/// The key that selects `tool` now: the user's own, else its letter.
pub(crate) fn shortcut(app: &PhotocraftApp, tool: Tool) -> Option<String> {
    crate::shortcuts::effective_shortcut(app, &id(tool), default(tool).as_deref())
}

/// Whether the user left `tool`'s key alone: a tool the user gave its own key leaves its letter's group.
pub(crate) fn uses_default(app: &PhotocraftApp, tool: Tool) -> bool {
    !app.session.prefs().shortcuts.contains_key(&id(tool))
}

/// The letters `tool` has now, its main key first: its own or its default, then the single letters among its
/// further keys.
fn held_letters(app: &PhotocraftApp, tool: Tool) -> Vec<char> {
    let main = shortcut(app, tool);
    let further = app.session.prefs().alternates(&id(tool), main.as_deref());
    main.iter().chain(&further).filter_map(|key| single_letter(key)).collect()
}

/// `key` as a tool letter, upper case: a single letter with no modifier.
fn single_letter(key: &str) -> Option<char> {
    let mut chars = key.chars();
    let c = chars.next().filter(char::is_ascii_alphabetic)?;
    chars.next().is_none().then(|| c.to_ascii_uppercase())
}

/// Whether `letter` picks `tool` through the tool keys (group memory, Shift cycling, spring-loading): its default
/// while unchanged, or a letter the user gave it, as its main or a further key, that another tool has as well,
/// whichever toolbar group that one is in (#14208, #21295). A key only `tool` has stays an ordinary shortcut that
/// selects just that tool (#4086).
pub(crate) fn picks(app: &PhotocraftApp, tool: Tool, letter: char) -> bool {
    let holds = |t: Tool| held_letters(app, t).contains(&letter);
    (uses_default(app, tool) && tool.key() == letter) || (holds(tool) && Tool::ALL.into_iter().any(|t| t != tool && holds(t)))
}

/// The tools `letter` picks ([`picks`]), in the toolbar layout's order across slots (Edit › Toolbar).
pub(crate) fn tools_for_letter(app: &PhotocraftApp, letter: char) -> Vec<Tool> {
    let mut group: Vec<Tool> = Tool::ALL.into_iter().filter(|t| picks(app, *t, letter)).collect();
    let order = crate::panels::toolbar::layout_order(&app.session.prefs().toolbar);
    group.sort_by_key(|t| order.iter().position(|x| x == t).unwrap_or(usize::MAX));
    group
}

/// Whether `key`, a further key of `tool`, is another tool's main letter. That tool's command takes the press then, so
/// the fired command tells which letter it was; `tool` is still in the letter's group ([`picks`]).
pub(crate) fn yields_key(app: &PhotocraftApp, tool: Tool, key: &str) -> bool {
    let main_letter = |t: Tool| shortcut(app, t).as_deref().and_then(single_letter);
    single_letter(key).is_some_and(|letter| main_letter(tool) != Some(letter) && Tool::ALL.into_iter().any(|t| t != tool && main_letter(t) == Some(letter)))
}

/// The letter whose group a key press that fired `tool`'s command picks from; `None` when the key is `tool`'s alone.
/// A shared letter fires the first tool it is bound to ([`yields_key`]), and the fired command does not say which key it
/// was: a tool with several letters was fired by one it is the first to have, its main key before the further ones.
pub(crate) fn fired_letter(app: &PhotocraftApp, tool: Tool) -> Option<char> {
    let held = held_letters(app, tool);
    let bound = |t: Tool, letter: char| held_letters(app, t).contains(&letter) && !yields_key(app, t, letter.encode_utf8(&mut [0; 4]));
    let fires = |letter: char| Tool::ALL.into_iter().find(|t| bound(*t, letter)) == Some(tool);
    let letter = held.iter().copied().find(|l| fires(*l)).or_else(|| held.first().copied())?;
    picks(app, tool, letter).then_some(letter)
}

/// The first tool, in toolbar order, that `letter` picks ([`picks`]): the one its Shift+letter row names.
pub(crate) fn first_with_letter(app: &PhotocraftApp, letter: char) -> Option<Tool> {
    Tool::ALL.into_iter().filter(|t| picks(app, *t, letter)).min_by_key(|t| crate::panels::toolbar::toolbar_position(*t))
}

/// The letters users gave to several tools that are no tool's default, each with its first tool in toolbar
/// order: each needs its own Shift+letter cycle row (#14208).
pub(crate) fn shared_letters(app: &PhotocraftApp) -> Vec<(char, Tool)> {
    let defaults = group_letters();
    let mut letters: Vec<char> = Vec::new();
    for letter in Tool::ALL.into_iter().flat_map(|t| held_letters(app, t)) {
        if !letters.contains(&letter) && !defaults.iter().any(|(d, _)| *d == letter) {
            letters.push(letter);
        }
    }
    letters.into_iter().filter_map(|letter| Some((letter, first_with_letter(app, letter)?))).collect()
}

/// One catalog row per tool: kind `Tool` in the group of its letter, so the tools that share a letter cycle, with the
/// letter as the default key.
// The runtime's own definition of each tool (`panels::tool_commands::ToolCommand`) carries the same letter and group, which is what binds the key
// and shows in tooltips; these rows keep the Keyboard Shortcuts dialog's tool pages.
pub(crate) fn defs(_app: &PhotocraftApp) -> Vec<CommandDef> {
    Tool::ALL
        .into_iter()
        .map(|t| {
            let letter = default(t);
            let mut def = CommandDef::new(CommandRef::new(id(t)), t.label(), Scope::app())
                .with_kind(CommandKind::Tool { group: letter.clone() })
                .with_path(vec!["Tools".into(), t.label().into()])
                .with_icon(crate::icons::tool_icon(t).name().to_owned());
            def.defaults.extend(letter.and_then(|l| Binding::parse(&l).ok()));
            def
        })
        .collect()
}

/// The id of Keyboard Shortcuts › Tools › Toggle Preview Mode (#18431).
pub(crate) const PREVIEW_MODE: &str = "tools.togglePreviewMode";

/// The Toggle Preview Mode row: a held key (N by default) in the Tools set, in no menu, as in the reference
/// application. It shows the Object Selection tool's all-objects preview while it is down ([`preview_mode_key`]).
pub(crate) fn preview_mode_def() -> CommandDef {
    let label = "Toggle Preview Mode";
    let mut def =
        CommandDef::new(CommandRef::new(PREVIEW_MODE), label, Scope::app()).with_kind(CommandKind::Momentary).with_path(vec!["Tools".into(), label.into()]);
    def.defaults.extend(Binding::parse("N").ok());
    def
}

/// The Toggle Preview Mode key going down or up (#18431). With the Object Selection tool active and a document open,
/// key down turns Show all objects on and key up turns it off, whatever it was before, as the reference application
/// does; a repeat of the held key changes nothing. With another tool or no document the key does nothing. A tool
/// held over Object Selection for the moment (a held tool letter, e.g. H) still lets the key up turn it off, so the
/// overlay does not stay on once that tool springs back. The drain calls it for every fired command, so the runtime's
/// typing rule already kept text fields out.
pub(crate) fn preview_mode_key(app: &mut PhotocraftApp, phase: FirePhase) {
    let held_over = app.ui.spring.as_ref().is_some_and(|s| s.tool == app.ui.tool && s.previous == Tool::ObjectSelection);
    let object_selection = app.ui.tool == Tool::ObjectSelection || (phase == FirePhase::Release && held_over);
    if !object_selection || app.session.active().is_none() {
        return;
    }
    match phase {
        FirePhase::Press => app.ui.tool_options.object_show_all_objects = true,
        FirePhase::Release => app.ui.tool_options.object_show_all_objects = false,
        FirePhase::Repeat => {}
    }
}

/// Each tool letter with the first tool of its group in toolbar order, in the order the letters first appear.
pub(crate) fn group_letters() -> Vec<(char, Tool)> {
    let mut groups: Vec<(char, Tool)> = Vec::new();
    for t in Tool::ALL {
        let letter = t.key();
        if letter == '\0' {
            continue;
        }
        match groups.iter_mut().find(|(l, _)| *l == letter) {
            Some(group) if crate::panels::toolbar::toolbar_position(t) < crate::panels::toolbar::toolbar_position(group.1) => group.1 = t,
            Some(_) => {}
            None => groups.push((letter, t)),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_toolbar_tool_has_a_unique_live_shortcut_row() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let ctx = app.ctx().clone();
        let rows = crate::shortcut_dispatch::command_rows(&app);
        let mut ids = std::collections::HashSet::new();
        for t in Tool::ALL {
            let id = id(t);
            assert!(ids.insert(id.clone()));
            assert_eq!(tool(&id), Some(t));
            assert!(crate::menus::is_live(&id));
            assert!(crate::menus::is_enabled(&app, &id));
            let matching: Vec<_> = rows.iter().filter(|r| r.command.id == id).collect();
            assert_eq!(matching.len(), 1);
            assert_eq!(matching[0].label, t.label());
            assert_eq!(matching[0].paths, [vec!["Tools".to_string(), t.label().to_string()]]);
            assert_eq!(matching[0].kind, CommandKind::Tool { group: default(t) });
            let bound: Vec<Binding> = default(t).and_then(|l| Binding::parse(&l).ok()).into_iter().collect();
            assert_eq!(matching[0].defaults, bound);
            assert_eq!(crate::shortcuts::default_shortcut(&id), default(t));
            crate::menus::invoke(&mut app, &ctx, &id, json!({})).unwrap();
            assert_eq!(app.ui.tool, t);
        }
        for id in ["tools.select.", "tools.select.missing", "tools.select.Brush"] {
            assert!(!crate::menus::is_live(id));
            assert!(crate::menus::invoke(&mut app, &ctx, id, json!({})).is_err());
        }
    }
}

#[cfg(test)]
mod engine_table_tests {
    use super::*;

    /// The engine knows the tools as data (headless shortcut sets); it must match the toolbar.
    #[test]
    fn the_engines_tool_table_matches_the_tools() {
        let ours: Vec<(String, &str, Option<String>)> = Tool::ALL.into_iter().map(|t| (id(t), t.label(), default(t))).collect();
        let engine: Vec<(String, &str, Option<String>)> =
            photocraft_engine::shell_commands::TOOLS.iter().map(|(i, n, k)| (i.to_string(), *n, k.map(str::to_string))).collect();
        assert_eq!(ours, engine, "update photocraft_engine::shell_commands::TOOLS");
    }
}

#[cfg(test)]
mod id_tests {
    use super::*;

    #[test]
    fn selection_ids_preserve_debug_names_and_resolve_exactly() {
        for tool_value in Tool::ALL {
            let mut old_name = format!("{tool_value:?}");
            old_name.get_mut(..1).unwrap().make_ascii_lowercase();
            let old_id = format!("tools.select.{old_name}");
            assert_eq!(id(tool_value), old_id);
            assert_eq!(tool(&old_id), Tool::from_name(&old_name).filter(|found| *found == tool_value));
        }
        assert_eq!(tool("tools.select.Brush"), None);
        assert_eq!(tool("tools.select.notATool"), None);
    }
}
