//! ⌘F command palette: the framework's `CommandPalette` over every menu command and tool.

use craft::behavior::IconId;
use craft::ui::contract::Bind;
use craft::ui::menu::{HelpEntry, SearchIndex, SearchWords, Synonyms};
use craft::ui::patterns::panels::{CommandPalette, PaletteState as SearchState};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::commands::CommandRef;
use craft::ui::runtime::env::Env;

use crate::PhotocraftApp;
use crate::state::Tool;

/// The palette starts closed each session, without a query or recent commands.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PaletteState {
    /// The palette is open.
    #[serde(skip)]
    pub open: bool,
    /// The commands last run, newest first (per session).
    #[serde(skip)]
    pub recents: Vec<CommandRef>,
    /// Reopening Search keeps the query until the active document changes (#26538).
    #[serde(skip)]
    search: SearchState,
    #[serde(skip)]
    active_generation: u64,
}

/// The most commands and tools a query lists (#26536).
const SUGGESTIONS: usize = 4;

/// Every command the palette lists: the menu commands with a menu icon, their paths and English names, and one entry
/// per tool's select command with the tool's icon and no menu name.
pub(crate) fn entries(app: &mut PhotocraftApp, ctx: &egui::Context) -> Vec<HelpEntry> {
    let mut entries: Vec<HelpEntry> = crate::menus::help_entries(app, ctx)
        .into_iter()
        .map(|entry| shell_command(entry).with_icon(IconSpec::svg(IconId::new("menu"))).with_action(action("Open")))
        .collect();
    entries.extend(Tool::ALL.iter().map(|&tool| {
        HelpEntry::new(CommandRef::new(crate::tool_shortcuts::id(tool)), tl!(tool.label()))
            .with_english(tool.label())
            .with_path([tl!("Tool")])
            .with_home("")
            .with_icon(IconSpec::svg(crate::icons::tool_icon(tool)))
            .with_action(action("Select"))
    }));
    entries
}

/// The word a highlighted row ends in, translated under its own context so that a menu title's
/// translation ("Select" the menu) is not borrowed for the verb.
fn action(word: &str) -> &str {
    crate::i18n::tr_action(crate::i18n::current(), word)
}

/// A View › Screen Mode entry fires the window shell's own command, as the F key does. The palette fires its pick from
/// beneath its modal layer; the PhotoCraft row would fire the shell's command again a pass later, while the runtime
/// still judges it from inside the closed palette and refuses it (#24298). The entry is still found by the row's id.
fn shell_command(entry: HelpEntry) -> HelpEntry {
    let id = entry.command().id.clone();
    if !crate::shortcut_dispatch::is_screen_mode(&id) {
        return entry;
    }
    let mut shell = HelpEntry::new(palette_command(&id), entry.label().clone()).with_path(entry.path().iter().cloned()).with_ids([id]);
    if let Some(english) = entry.english() {
        shell = shell.with_english(english.clone());
    }
    shell
}

/// The command the palette lists for row `id`: the shell's command for a screen-mode row, else the row's own.
fn palette_command(id: &str) -> CommandRef {
    if crate::shortcut_dispatch::is_screen_mode(id) { crate::shortcut_dispatch::keymap_command(id) } else { CommandRef::new(id) }
}

/// Shows the palette while `app.ui.palette.open` is set. A pick fires through the runtime as a palette command and
/// runs where a menu's fired command runs, so nothing is invoked here.
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    if !app.ui.palette.open {
        return;
    }
    let ctx = ui.ctx().clone();
    let listed = entries(app, &ctx);
    let env = Env::of(ui);
    let view = env.view();
    let index = SearchIndex::new(&view, &listed, &Synonyms::of(&view.words::<SearchWords>()));
    let generation = app.session.active_generation();
    let PaletteState { open, recents, search, active_generation } = &mut app.ui.palette;
    if *active_generation != generation {
        *active_generation = generation;
        *search = SearchState::default();
    }
    CommandPalette::new(tl!("Command Palette"), &listed, &index, Bind::bound(open))
        .state(Bind::bound(search))
        .recents(Bind::bound(recents))
        .compact_rows(SUGGESTIONS)
        .show(ui);
}

/// Records `id` as the most recently run command. The palette records its own picks; this covers commands run from
/// a menu or a shortcut.
pub(crate) fn note_recent(app: &mut PhotocraftApp, id: &str) {
    CommandPalette::remember(&mut app.ui.palette.recents, palette_command(id));
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::entries;
    use crate::PhotocraftApp;

    /// Every entry keeps the English name of its command, as its label or beside a translated label, so a query in
    /// English finds every command in any language.
    #[test]
    fn azerbaijani_palette_keeps_english_aliases() {
        if !crate::i18n::needs_catalogs() {
            return;
        }
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        let english = entries(&mut app, &ctx);
        let az = crate::i18n::Lang::from_code("az").unwrap();
        let listed = crate::i18n::with_language(az, || entries(&mut app, &ctx));
        assert!(!listed.is_empty());
        assert_eq!(listed.iter().map(|e| e.command()).collect::<Vec<_>>(), english.iter().map(|e| e.command()).collect::<Vec<_>>());
        for (shown, en) in listed.iter().zip(&english) {
            assert_eq!(
                shown.english().unwrap_or(shown.label()).as_str(),
                en.english().unwrap_or(en.label()).as_str(),
                "{:?} keeps its English name",
                shown.command()
            );
        }
        assert!(listed.iter().any(|e| e.english().is_some_and(|english| english.as_str() != e.label().as_str())), "some label is translated");
    }

    /// A command run from a menu (not only from the palette) is first in the recents once; running it again does
    /// not duplicate it.
    #[test]
    fn a_command_run_from_a_menu_is_remembered_once() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        let new = || json!({"width": 64, "height": 64});
        crate::menus::invoke(&mut app, &ctx, "file.new", new()).unwrap();
        let first = app.ui.palette.recents.first().cloned().expect("file.new was recorded");
        crate::menus::invoke(&mut app, &ctx, "file.new", new()).unwrap();
        assert_eq!(app.ui.palette.recents.first(), Some(&first));
        assert_eq!(app.ui.palette.recents.len(), 1, "no duplicate");
    }
}

#[cfg(test)]
#[path = "palette_screen_mode_tests.rs"]
mod palette_screen_mode_tests;

#[cfg(test)]
#[path = "search_query_kept_tests.rs"]
mod search_query_kept_tests;

#[cfg(test)]
#[path = "search_suggestion_rows_tests.rs"]
mod search_suggestion_rows_tests;
