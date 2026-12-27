//! Edit › Search (⌘F): the framework's `CommandPalette` over every menu command and tool, docked in a side panel at the
//! window's end edge (#26535).

use craft::behavior::IconId;
use craft::behavior::overlay::Side;
use craft::theme::Variant;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::choice::Switch;
use craft::ui::contract::{Bind, MemoProps, MemoView, Pad, PaneEdge, Props as _, RowAlign, ShellPane, Show as _, ShowContainer as _};
use craft::ui::display::{Shade, TargetNote, Text};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::menu::{HelpEntry, SearchIndex, SearchWords, Synonyms};
use craft::ui::patterns::panels::{CommandPalette, PaletteFace, PaletteState as SearchState, PaletteView, SeeAll};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::commands::{self, CommandRef};
use craft::ui::runtime::env::Env;
use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::shell::ShellRegion;
use craft::ui::style::TypeRole;
use egui::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// The panel's width in points, as the reference application's; a window too narrow for it gives it half its room.
const WIDTH: f32 = 312.0;

/// The panel starts closed each session, without a query or recent commands.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PaletteState {
    /// The panel is open. Home covers it.
    #[serde(skip)]
    pub open: bool,
    /// The key focus is in the panel, which keeps Escape from the canvas.
    #[serde(skip)]
    pub(crate) focused: bool,
    /// The commands last run, newest first (per session).
    #[serde(skip)]
    pub recents: Vec<CommandRef>,
    /// Reopening Search keeps the query, unless the active document changed while it was closed (#26538).
    #[serde(skip)]
    search: SearchState,
    #[serde(skip)]
    active_generation: u64,
    /// The panel was open in the last frame.
    #[serde(skip)]
    was_open: bool,
    /// The panel shows its Preferences page (#26540).
    #[serde(skip)]
    preferences: bool,
    /// The result the pointer was last held over, whose place in the window a callout shows (#26896).
    #[serde(skip)]
    pointed: Option<Pointed>,
    /// Where the pointer rested at the last click or key. Rows that come and go under it there point at nothing.
    #[serde(skip)]
    rested: Option<egui::Pos2>,
}

/// A result of the search and what its callout says.
#[derive(Clone, Debug, PartialEq)]
struct Pointed {
    command: CommandRef,
    /// The command as its menu has it, where the search lists another in its place (`shell_command`).
    row: Option<String>,
    /// The tool's name, or the command's whole menu path.
    text: String,
    /// The callout showed and was read out.
    announced: bool,
}

impl Pointed {
    fn of(entry: &HelpEntry) -> Pointed {
        let id = &entry.command().id;
        let names = entry.path().iter().chain([entry.label()]).map(|name| name.as_str());
        let text = match crate::tool_shortcuts::tool(id) {
            Some(tool) => tl!(tool.label()).to_owned(),
            None => names.collect::<Vec<_>>().join(" > "),
        };
        Pointed { command: entry.command().clone(), row: entry.ids().first().cloned(), text, announced: false }
    }
}

/// The most commands and tools a query lists (#26536).
const SUGGESTIONS: usize = 4;

/// Every command the palette lists: the menu commands with a menu icon, their paths and English names, and one entry
/// per tool's select command with the tool's icon and no menu name.
pub(crate) fn entries(app: &mut PhotocraftApp, ctx: &egui::Context) -> Vec<HelpEntry> {
    let mut entries: Vec<HelpEntry> = crate::menus::help_entries(app, ctx)
        .into_iter()
        .map(|entry| shell_command(plain_history(entry)).with_icon(IconSpec::svg(IconId::new("menu"))).with_action(action("Open")))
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

/// Edit › Undo and Redo are listed under their plain names, with their own path and the English name, not the step the
/// menus name (#31826): "Undo Ripple" only starts the query "undo", so Edit › Purge › Undo, whose whole name it is,
/// would rank above it, and Enter on the best match would purge the step the user wanted to take back.
fn plain_history(entry: HelpEntry) -> HelpEntry {
    let id = entry.command().id.clone();
    let verb = match id.as_str() {
        "edit.undo" => "Undo",
        "edit.redo" => "Redo",
        _ => return entry,
    };
    let shown = crate::i18n::tr_id(crate::i18n::current(), &id, verb).to_string();
    let translated = shown != verb;
    let mut plain = HelpEntry::new(entry.command().clone(), shown).with_path(entry.path().iter().cloned());
    if !entry.ids().is_empty() {
        plain = plain.with_ids(entry.ids().iter().cloned());
    }
    if translated {
        plain = plain.with_english(verb);
    }
    plain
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

/// Edit › Search: opens or closes the panel. On Home it leaves Home and shows the panel in the workspace.
pub(crate) fn toggle(app: &mut PhotocraftApp) {
    if app.home_screen_up() {
        app.ui.chrome.dismiss_home(app.session.documents().len());
        app.ui.palette.open = true;
    } else {
        app.ui.palette.open = !app.ui.palette.open;
    }
}

/// What the panel shows of the app besides the document, for its replay (`region_versions::search_panel`).
pub(crate) fn shown(app: &PhotocraftApp) -> impl std::hash::Hash + '_ {
    let state = &app.ui.palette;
    let search = (state.search.query.as_str(), state.search.selected, state.search.results_hidden, state.search.view);
    let settings = &app.session.prefs().search;
    (search, state.preferences, settings.location_coach_marks, settings.quick_select, state.recents.iter().map(|c| c.id.as_str()).collect::<Vec<_>>())
}

/// Shows the panel at the end edge of `ui`'s room, at its full height, while it is open; returns the room it leaves. It
/// is no layer, so the canvas and the panels stay in use beside it.
pub(crate) fn dock(app: &mut PhotocraftApp, ui: &mut egui::Ui) -> Rect {
    let mut room = ui.max_rect();
    let state = &mut app.ui.palette;
    let was_open = std::mem::replace(&mut state.was_open, state.open);
    state.focused = false;
    // The next action takes the callout away, wherever it goes.
    let acted = |input: &egui::InputState| {
        let act = |event: &egui::Event| {
            matches!(event, egui::Event::PointerButton { pressed: true, .. } | egui::Event::Key { pressed: true, .. } | egui::Event::Text(_))
        };
        input.raw.events.iter().any(act).then(|| input.pointer.latest_pos())
    };
    if let Some(at) = ui.input(acted) {
        (state.pointed, state.rested) = (None, at);
    }
    if !state.open {
        state.pointed = None;
        return room;
    }
    let generation = app.session.active_generation();
    if std::mem::replace(&mut state.active_generation, generation) != generation && !was_open {
        state.search = SearchState::default();
    }
    let width = WIDTH.min(room.width() / 2.0);
    let mut at = room;
    if crate::direction::is_rtl() {
        at.max.x = room.min.x + width;
        room.min.x = at.max.x;
    } else {
        at.min.x = room.max.x - width;
        room.max.x = at.min.x;
    }
    let ctx = ui.ctx().clone();
    let ((), focus) = craft::ui::runtime::focus::focus_in_run(&ctx, || {
        ShellRegion::chrome(ShellPane::new("search").edge(PaneEdge::End).at(at)).label(tl!("Search")).show(ui, |ui, _| {
            let version = crate::panels::region_versions::search_panel(app);
            let _ =
                MemoView::new("photocraft.search", Panel { version, app: &mut *app }, |panel: &mut Panel<'_>, ui: &mut egui::Ui| body(panel.app, ui)).show(ui);
        });
    });
    app.ui.palette.focused = focus.is_some();
    if app.session.prefs().search.location_coach_marks {
        show_location(&mut app.ui.palette, ui, at);
    }
    room
}

/// Points at where the pointed result lives: a tool at its toolbar slot, a command at its menu's title. A place the
/// window does not show (a hidden toolbar, a menu bar of the system) has no callout. `panel` is the search panel.
fn show_location(state: &mut PaletteState, ui: &mut egui::Ui, panel: Rect) {
    let Some(pointed) = &mut state.pointed else { return };
    let ctx = ui.ctx().clone();
    let tool = crate::tool_shortcuts::tool(&pointed.command.id);
    // A slot's button runs the toolbar's own command for its tool.
    let command = tool.map_or_else(|| pointed.command.clone(), |tool| crate::panels::tool_commands::command_of(tool).into());
    let tool = tool.is_some();
    let places = |command: &CommandRef| commands::shown_all(&ctx, command);
    let mut shown = places(&command);
    if let Some(row) = &pointed.row {
        shown.extend(places(&CommandRef::new(row.clone())));
    }
    // A panel's button can run a menu command too; its menu's title holds it.
    let Some(place) = shown.into_iter().find(|place| tool || place.holder) else { return };
    let text = if tool && place.holder { crate::i18n::fmt(tl!("{tool} (click and hold to reveal)"), &[("tool", &pointed.text)]) } else { pointed.text.clone() };
    if !std::mem::replace(&mut pointed.announced, true) {
        announce(&ctx, text.clone(), Politeness::Polite);
    }
    let side = if tool { Side::End } else { Side::Below };
    TargetNote::new(text, place.rect).side(side).clear_of(panel).show_note(ui);
}

/// The panel's content: the app it reads, which its version stands for.
#[derive(MemoProps)]
struct Panel<'a> {
    version: u64,
    #[memo_props(covered_by = "version", reason = "the version holds everything the panel shows of the app")]
    app: &'a mut PhotocraftApp,
}

/// The title and the close button, the search field with its results, and the settings button at the bottom. A pick
/// fires through the runtime as a palette command and runs where a menu's fired command runs, so nothing is invoked
/// here for it.
fn body(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let (mut close, mut settings) = (false, false);
    let preferences = app.ui.palette.preferences;
    let title = if preferences { tl!("Preferences") } else { tl!("Search") };
    Stack::new()
        .fill()
        .pad(Pad::Regular)
        .header(|ui, _| {
            Stack::new()
                .fill_width()
                .footer(|ui, _| {
                    let label = tl!("Close Search");
                    close |= IconButton::new(IconId::new("close")).label(label).tooltip(label).show(ui).clicked();
                })
                .footer_beside()
                .show(ui, |ui, _| {
                    Text::new(title).role(TypeRole::Title).show(ui);
                });
        })
        .footer(|ui, _| {
            Row::new().fill_width().align(RowAlign::End).show(ui, |ui, _| {
                let label = tl!("Search settings");
                settings |= IconButton::new(IconId::new("settings")).label(label).tooltip(label).id(settings_id()).show(ui).clicked();
            });
        })
        .footer_rule()
        .show(ui, |ui, _| {
            if preferences {
                preferences_page(app, ui);
                return;
            }
            if app.ui.palette.search.view == PaletteView::Suggestions {
                Text::new(tl!("Find tools, help, and more")).role(TypeRole::BodyStrong).show(ui);
            }
            // The first row is the one Enter takes: the results view, or with Quick select the best match.
            let see_all = if app.session.prefs().search.quick_select { SeeAll::Last } else { SeeAll::First };
            // An empty query lists nothing, so the menus are read only for a search.
            let listed = if app.ui.palette.search.query.trim().is_empty() { Vec::new() } else { entries(app, &ctx) };
            let env = Env::of(ui);
            let view = env.view();
            let index = SearchIndex::new(&view, &listed, &Synonyms::of(&view.words::<SearchWords>()));
            let PaletteState { open, recents, search, pointed, rested, .. } = &mut app.ui.palette;
            let before = search.query.clone();
            let out = CommandPalette::new(tl!("Search"), &listed, &index, Bind::bound(open))
                .face(PaletteFace::Docked)
                .compact_rows(SUGGESTIONS)
                .see_all(see_all)
                .placeholder(tl!("Search PhotoCraft"))
                .state(Bind::bound(search))
                .recents(Bind::bound(recents))
                .show(ui);
            // The callout stays when the pointer leaves the rows.
            if let Some(entry) = out.hovered.and_then(|command| listed.iter().find(|entry| *entry.command() == command))
                && pointed.as_ref().is_none_or(|pointed| pointed.command != *entry.command())
                && ui.input(|i| i.pointer.latest_pos()) != *rested
            {
                *pointed = Some(Pointed::of(entry));
            }
            // The first letters list their matches in the next frame, which reads the menus.
            if before.trim().is_empty() && !search.query.trim().is_empty() {
                ctx.request_repaint();
            }
        });
    if close && let Err(e) = crate::menus::invoke(app, &ctx, crate::shortcuts::SEARCH_COMMAND, json!({})) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
    if settings {
        app.ui.palette.preferences = true;
    }
}

/// The settings button, which gets the keyboard back from the page it opened.
fn settings_id() -> egui::Id {
    egui::Id::unique("photocraft.search.settings")
}

/// The page the settings button opens: the two switches, each with what it does, and Done, which goes back to the view
/// before. A switch is saved with the preferences as it changes.
fn preferences_page(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let saved = app.session.prefs().search.clone();
    let switches = [
        (
            "search.locationCoachMarks",
            saved.location_coach_marks,
            tl!("Location coach marks"),
            tl!("Hold the pointer over a tool or feature to reveal its location in the app."),
        ),
        (
            "search.quickSelect",
            saved.quick_select,
            tl!("Quick select"),
            tl!("Press Enter to select the top tool or feature when typing in the search field. When turned off, pressing Enter shows all results."),
        ),
    ];
    for (path, before, label, help) in switches {
        let mut on = before;
        Switch::new(Bind::bound(&mut on)).label(label).description(help).id_salt(path).show(ui);
        Text::new(help).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        if on != before
            && let Err(e) = app.session.execute("prefs.set", json!({"path": path, "value": on}))
        {
            app.ui.status = e.to_string();
            app.ui.status_error = true;
        }
    }
    Row::new().fill_width().align(RowAlign::End).show(ui, |ui, _| {
        if Button::new(tl!("Done")).variant(Variant::PRIMARY).show(ui).clicked() {
            app.ui.palette.preferences = false;
            // Done goes with the page; the settings button that opened it stays.
            focus::request(ui.ctx(), FocusTarget::Id(settings_id()));
        }
    });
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
#[path = "search_coach_marks_tests.rs"]
mod search_coach_marks_tests;

#[cfg(test)]
#[path = "search_escape_tests.rs"]
mod search_escape_tests;

#[cfg(test)]
#[path = "search_quick_select_tests.rs"]
mod search_quick_select_tests;

#[cfg(test)]
#[path = "search_query_kept_tests.rs"]
mod search_query_kept_tests;

#[cfg(test)]
#[path = "search_panel_dock_tests.rs"]
mod search_panel_dock_tests;

#[cfg(test)]
#[path = "search_suggestion_rows_tests.rs"]
mod search_suggestion_rows_tests;
