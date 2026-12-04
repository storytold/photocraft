//! ⌘F command palette: the framework's `CommandPalette` over every menu command and tool.

use craft::ui::contract::Bind;
use craft::ui::menu::{HelpEntry, SearchIndex, SearchWords, Synonyms};
use craft::ui::patterns::panels::CommandPalette;
use craft::ui::runtime::commands::CommandRef;
use craft::ui::runtime::env::Env;

use crate::PhotocraftApp;
use crate::state::Tool;

/// What the app keeps for the palette: whether it is open and the commands last run. Neither is saved: the palette
/// starts closed and the recents last one session.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PaletteState {
    /// The palette is open.
    #[serde(skip)]
    pub open: bool,
    /// The commands last run, newest first (per session).
    #[serde(skip)]
    pub recents: Vec<CommandRef>,
}

/// Every command the palette lists: the menu commands with their paths and English names, and one entry per tool's
/// select command.
pub(crate) fn entries(app: &mut PhotocraftApp, ctx: &egui::Context) -> Vec<HelpEntry> {
    let mut entries = crate::menus::help_entries(app, ctx);
    entries.extend(
        Tool::ALL.iter().map(|&tool| {
            HelpEntry::new(CommandRef::new(crate::tool_shortcuts::id(tool)), tl!(tool.label())).with_english(tool.label()).with_path([tl!("Tool")])
        }),
    );
    entries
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
    let PaletteState { open, recents } = &mut app.ui.palette;
    CommandPalette::new(tl!("Command Palette"), &listed, &index, Bind::bound(open)).recents(Bind::bound(recents)).show(ui);
}

/// Records `id` as the most recently run command. The palette records its own picks; this covers commands run from
/// a menu or a shortcut.
pub(crate) fn note_recent(app: &mut PhotocraftApp, id: &str) {
    CommandPalette::remember(&mut app.ui.palette.recents, CommandRef::new(id));
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{CommandPalette, CommandRef, entries};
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
            assert_eq!(shown.english().unwrap_or(shown.label()).as_str(), en.label().as_str(), "{:?} keeps its English name", shown.command());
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

    #[test]
    fn provider_resource_names_stay_complete_in_palette_search_and_recents() {
        let french = crate::i18n::fixture_lang("fr", "\tFile\tFichier\n");
        let provider = crate::file_providers::Host::default();
        provider.set_session("palette-provider-instance".into()).unwrap();
        let connection = provider.connect("storage".into(), "Example Storage".into(), "account".into()).unwrap();
        let names = [("catalog", "File"), ("ellipsis", "File…"), ("dashes", "---")];
        provider
            .set_resources(
                &connection,
                names.iter().map(|(id, name)| crate::file_providers::Resource { id: (*id).into(), name: (*name).into(), updated_at: String::new() }).collect(),
            )
            .unwrap();
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services { file_provider: Some(provider), ..Default::default() });
        let ctx = app.ctx().clone();
        let listed = crate::i18n::with_language(french, || entries(&mut app, &ctx));
        let mut recents = Vec::new();
        for (id, name) in names {
            let command = CommandRef::new(format!("file.openProviderRecent.{id}"));
            let entry = listed.iter().find(|entry| entry.command() == &command).expect("provider palette entry");
            assert_eq!(entry.path().first().map(|label| label.as_str()), Some("Fichier"));
            assert_eq!(entry.label().as_str(), name);
            assert_eq!(entry.english().map_or(entry.label().as_str(), |label| label.as_str()), name);
            CommandPalette::remember(&mut recents, command);
        }
        assert_eq!(recents.len(), names.len());
        for command in recents {
            let entry = listed.iter().find(|entry| entry.command() == &command).unwrap();
            let resource = names.iter().find(|(id, _)| command.id == format!("file.openProviderRecent.{id}")).unwrap();
            assert_eq!(entry.label().as_str(), resource.1);
        }
    }
}
