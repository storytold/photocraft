//! #17388: Edit › Preferences ▸ Notifications… is the page between Workspace and Tools, and it holds
//! the one Tooltips switch. The two older "Show tooltips" rows leave Interface and Tools; a settings
//! file that has either one off still loads with Tooltips off.

use std::sync::Arc;
use std::time::Duration;

use craft::i18n::{Folder, matcher::Matcher};
use craft::settings::testing::MemoryFiles;
use craft::settings::{Location, OpenOptions, Settings, SettingsFiles, SettingsStore};
use craft::ui::patterns::preferences::{PreferencesModel, list_pages, row_matches, shown_position};
use egui::accesskit::Role;
use egui::{Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::{self, SavedPrefsExt};
use serde_json::{Value, json};

use super::*;
use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;

// --- helpers (the idiom of `prefs_ui::tests`) ----------------------------------------------------

pub(super) const DIR: &str = "/memory/photocraft-notifications";

pub(super) fn services_on(files: &Arc<MemoryFiles>) -> crate::Services {
    let options = OpenOptions::new(Location::Dir(DIR.into())).debounce(Duration::ZERO).files(files.clone());
    crate::Services { settings: Some(SettingsStore::<prefs::SavedPrefs>::open_with(options)), ..Default::default() }
}

pub(super) fn config_path() -> std::path::PathBuf {
    std::path::Path::new(DIR).join("config.toml")
}

/// An app whose preferences live in `files`.
pub(super) fn app_on(files: &Arc<MemoryFiles>) -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), services_on(files))
}

/// An app that starts on a settings file holding `saved`, at the current schema version.
pub(super) fn app_with_json(saved: &Value) -> (Box<PhotocraftApp>, Arc<MemoryFiles>) {
    let files = Arc::new(MemoryFiles::new());
    let mut seeded = saved.clone();
    if let Some(map) = seeded.as_object_mut() {
        map.insert("schema_version".into(), json!(<prefs::SavedPrefs as Settings>::SCHEMA_VERSION));
    }
    files.write(&config_path(), &toml::to_string(&seeded).unwrap()).unwrap();
    (app_on(&files), files)
}

/// Opens Preferences on `section` and runs the app in a kittest harness.
pub(super) fn prefs_harness(files: &Arc<MemoryFiles>, section: &'static str) -> Harness<'static, Box<PhotocraftApp>> {
    let files = files.clone();
    let mut h = Harness::builder().with_size(vec2(1280.0, 800.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services_on(&files));
        open_preferences(&mut app, section);
        app
    });
    h.run_steps(4);
    h
}

/// The page the open window shows, as `ui.inspect` reads it.
pub(super) fn shown_page(app: &PhotocraftApp) -> String {
    use craft::ui::dialog::StackDialog as _;
    let dialog = app.framework.dialogs.get::<PrefsDialog>().expect("Preferences is open");
    dialog.json_fields().and_then(|fields| fields["page"].as_str().map(str::to_string)).unwrap_or_default()
}

/// A value of the open window's draft, as its rows read it.
pub(super) fn draft(app: &PhotocraftApp, key: &str) -> Option<Value> {
    let dialog = app.framework.dialogs.get::<PrefsDialog>().expect("Preferences is open");
    dialog.doc.as_ref().expect("the window's document").draft().get::<Value>(key)
}

/// Runs `read` on the pages the open window lists, in its order.
pub(super) fn read_pages<T>(app: &PhotocraftApp, read: impl FnOnce(&[craft::ui::patterns::preferences::PageSpec<'_>]) -> Vec<T>) -> Vec<T> {
    let dialog = app.framework.dialogs.get::<PrefsDialog>().expect("Preferences is open");
    let doc = dialog.doc.as_ref().expect("the window's document");
    read(&doc.pages())
}

/// The pages the window lists, in its order.
fn page_ids(app: &PhotocraftApp) -> Vec<String> {
    read_pages(app, |pages| pages.iter().map(|page| page.id.to_string()).collect())
}

/// The visible rows of one page: label, and its help line when it has one.
pub(super) fn visible_rows(app: &PhotocraftApp, page: &str) -> Vec<(String, Option<String>)> {
    read_pages(app, |pages| {
        pages
            .iter()
            .filter(|spec| spec.id == page)
            .flat_map(|spec| spec.groups.iter())
            .flat_map(|group| group.rows.iter())
            .filter(|row| row.visible)
            .map(|row| (row.label.to_string(), row.help.map(str::to_string)))
            .collect()
    })
}

/// The texts a viewer actually SEES in the last frame: painted with a non-empty galley and lying
/// fully inside their clip rect. A shape that is painted but clipped away is not on screen.
pub(super) fn visible_texts(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<(String, egui::Rect)> {
    fn collect(clip: egui::Rect, shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                let label = text.galley.text().trim_end_matches(':').trim().to_owned();
                if !label.is_empty() && clip.contains_rect(rect) {
                    out.push((label, rect));
                }
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(clip, shape, out)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| collect(clip.intersect(clipped.clip_rect), &clipped.shape, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| collect(clipped.clip_rect, &clipped.shape, &mut out));
    out
}

/// The settings file's `notifications.showTooltips`, `None` while nothing was written.
fn stored_tooltips(files: &MemoryFiles) -> Option<Value> {
    files.text(&config_path()).map(|text| toml::from_str::<Value>(&text).unwrap()["notifications"]["showTooltips"].clone())
}

/// The Edit › Preferences rows, top to bottom: (label, shortcut, id).
fn preferences_rows() -> Vec<(&'static str, Option<&'static str>, &'static str)> {
    crate::menu_catalog::CATALOG.iter().filter(|row| row.0 == ["Edit", "Preferences"]).map(|row| (row.1, row.2, row.3)).collect()
}

// --- the menu entry and the page order ----------------------------------------------------------

/// The submenu gains "Notifications…" between Workspace… and Tools…, with no shortcut of its own,
/// and no other row moves.
#[test]
fn notifications_menu_row_follows_workspace_without_a_shortcut() {
    let rows = preferences_rows();
    let labels: Vec<&str> = rows.iter().map(|row| row.0).collect();
    let at = labels.iter().position(|label| *label == "Notifications…").expect("the submenu lists Notifications…");
    assert_eq!(labels[at - 1], "Workspace…", "Notifications… follows Workspace…");
    assert_eq!(labels[at + 1], "Tools…", "Notifications… comes before Tools…");
    assert_eq!(rows[at].1, None, "the entry has no shortcut of its own");
    assert_eq!(rows[at].2, "edit.preferences.notifications");
    assert_eq!(photocraft_engine::commands::find("edit.preferences.notifications").map(|spec| spec.label), Some("Notifications…"));
    // No other Edit › Preferences row changed its label or its shortcut.
    let others: Vec<(&str, Option<&str>)> = rows.iter().filter(|(_, _, id)| *id != "edit.preferences.notifications").map(|row| (row.0, row.1)).collect();
    assert_eq!(
        others,
        [
            ("General…", Some("Cmd+K")),
            ("---", None),
            ("AI Integrations…", None),
            ("Interface…", None),
            ("Workspace…", None),
            ("Tools…", None),
            ("History & Content Credentials…", None),
            ("File Handling…", None),
            ("Export…", None),
            ("Performance…", None),
            ("Scratch Disks…", None),
            ("Cursors…", None),
            ("Transparency & Gamut…", None),
            ("Units & Rulers…", None),
            ("Guides, Grid & Slices…", None),
            ("Plugins…", None),
            ("Type…", None),
            ("Enhanced Controls…", None),
            ("---", None),
            ("RAW Defaults…", None),
        ],
        "{others:?}"
    );
}

/// The menu entry opens the window on the Notifications page; the General entry still opens General.
#[test]
fn the_notifications_command_opens_the_page() {
    let (mut app, _) = app_with_json(&json!({}));
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(&mut app, &ctx, "edit.preferences.notifications", json!({})).expect("the command opens the window here");
    assert!(reply.get("dialog").is_some(), "{reply}");
    assert!(window_open(&app), "the window is open");
    assert_eq!(shown_page(&app), "notifications");
    open_preferences(&mut app, "general");
    assert_eq!(shown_page(&app), "general");
}

/// The page sits between Workspace and Tools in the page list; its neighbours keep their places.
#[test]
fn the_page_list_puts_notifications_between_workspace_and_tools() {
    let (mut app, _) = app_with_json(&json!({}));
    open_preferences(&mut app, "notifications");
    assert_eq!(shown_page(&app), "notifications", "an unknown page would fall back to General");
    let ids = page_ids(&app);
    let at = ids.iter().position(|id| id == "notifications").expect("the window lists the Notifications page");
    assert_eq!(ids[at - 1], "workspace");
    assert_eq!(ids[at + 1], "tools");
    assert_eq!(ids.iter().filter(|id| *id == "notifications").count(), 1, "{ids:?}");
    assert_eq!(&ids[..at], ["general", "integrations", "interface", "workspace"], "{ids:?}");
    assert_eq!(&ids[at + 2..at + 5], ["historyLog", "fileHandling", "export"], "{ids:?}");
}

/// Prev and Next step over the new page both ways.
#[test]
fn prev_and_next_step_over_the_notifications_page() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let mut h = prefs_harness(&files, "workspace");
    let page = |h: &Harness<'static, Box<PhotocraftApp>>| shown_page(h.state());
    let step = |h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str| {
        h.get_by_label(label).click();
        h.run_steps(4);
        page(h)
    };
    assert_eq!(page(&h), "workspace");
    assert_eq!(step(&mut h, "Next"), "notifications", "Next from Workspace");
    assert_eq!(step(&mut h, "Next"), "tools", "Next from Notifications");
    assert_eq!(step(&mut h, "Prev"), "notifications", "Prev from Tools");
    assert_eq!(step(&mut h, "Prev"), "workspace", "Prev from Notifications");
    assert_eq!(step(&mut h, "Prev"), "interface", "Prev from Workspace still goes to Interface");
}

// --- the page's rows ----------------------------------------------------------------------------

/// The page shows top to bottom: the intro line, the System alerts info row and its description, and
/// the Tooltips check box and its description; every line is painted once. The intro must be text a
/// viewer SEES (inside its clip rect), not merely a shape in the frame (#17388).
#[test]
fn the_page_shows_its_three_rows_in_order() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let h = prefs_harness(&files, "notifications");
    let texts = visible_texts(&h);
    let top = |wanted: &str| texts.iter().find(|(text, _)| text == wanted).map(|(_, rect)| rect.top()).unwrap_or_else(|| panic!("{wanted:?} is painted"));
    let order = [
        "Set your notification preferences.",
        "System alerts (always active)",
        "Error messages, legal consent requests and other messages the app needs.",
        "Tooltips",
    ];
    let tops: Vec<f32> = order.iter().map(|line| top(line)).collect();
    // A setting's help is its control's hover tooltip and accessible description, not a painted line, since the
    // craft-libs Preferences window #19008 (later) builds on.
    assert!(!texts.iter().any(|(text, _)| text == "Text-only tool labels on hover."), "the Tooltips help is no painted line");
    let tooltips = h.get_by_role_and_label(Role::CheckBox, "Tooltips");
    assert_eq!(tooltips.accesskit_node().description().as_deref(), Some("Text-only tool labels on hover."), "the Tooltips help describes its switch");
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "top to bottom {order:?}: {tops:?}");
    assert_eq!(texts.iter().filter(|(text, _)| text == "Tooltips").count(), 1, "Tooltips is labelled once");
    assert_eq!(texts.iter().filter(|(text, _)| text == "Set your notification preferences.").count(), 1, "the intro line is painted once, not label plus help");
}

/// The intro line follows the interface language like every other word on the page: under a
/// non-English language it paints that language's words, not the English literal. The page's own row
/// draws it, in a pass that sets the language the way the app's frame does each frame.
#[test]
fn the_intro_line_follows_the_interface_language() {
    const ENGLISH: &str = "Set your notification preferences.";
    const OTHER: &str = "Configurez vos preferences de notification";
    const CATALOG: &str = "\tSet your notification preferences.\tConfigurez vos preferences de notification\n";
    let (app, _) = app_with_json(&json!({}));
    let french = crate::i18n::fixture_lang("fr", CATALOG);
    let mut h = Harness::builder().with_size(vec2(600.0, 120.0)).build_app(
        move |ui, app: &mut PhotocraftApp| {
            let previous = crate::i18n::current();
            crate::i18n::set_current(french);
            let mut custom = super::super::custom_rows::PrefsCustom::new(app, false);
            let mut draft = SettingsDraft::default();
            craft::ui::patterns::preferences::CustomSettings::<PrefPages>::row(&mut custom, ui, super::super::fields::NOTIFICATIONS_INTRO, &mut draft);
            crate::i18n::set_current(previous);
        },
        app,
    );
    h.run_steps(4);
    let painted: Vec<String> = visible_texts(&h).into_iter().map(|(text, _)| text).collect();
    assert!(!painted.iter().any(|text| text.as_str() == ENGLISH), "the English literal is not what the row paints: {painted:?}");
    assert_eq!(painted.iter().filter(|text| text.as_str() == OTHER).count(), 1, "the intro line paints once in the page's language: {painted:?}");
}

/// The System alerts row carries no control: the page's check boxes are Tooltips, Enable quiet mode and
/// Rich Tooltips (#17389, #17390), and neither info line renders as an entry box (the window's own
/// search field aside).
#[test]
fn the_system_alerts_row_has_no_control() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let mut h = prefs_harness(&files, "notifications");
    h.run_steps(1);
    let boxes: Vec<String> = h.query_all_by_role(Role::CheckBox).map(|node| node.accesskit_node().label().unwrap_or_default().to_string()).collect();
    assert_eq!(boxes, ["Tooltips", "Enable quiet mode", "Rich Tooltips"], "the info lines carry no check box");
    let fields: Vec<String> = h
        .query_all_by_role(Role::TextInput)
        .filter(|n| !n.accesskit_node().is_hidden())
        .map(|node| node.accesskit_node().label().unwrap_or_default().to_string())
        .collect();
    assert_eq!(fields, ["Search settings"], "the only visible text input is the window's search field");
}

/// The ticket draws the shared info glyph beside the static System alerts label. It is decoration: it
/// never joins the tab order.
#[test]
fn the_system_alerts_row_shows_the_info_glyph() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let mut h = prefs_harness(&files, "notifications");
    h.run_steps(1);
    let glyphs: Vec<String> = h.query_all_by_role(Role::Image).map(|node| node.accesskit_node().label().unwrap_or_default().to_string()).collect();
    assert_eq!(glyphs, ["System alerts (always active)"], "the row shows the info glyph once");
    h.get_by_label("Search settings").click();
    h.run_steps(2);
    let mut focused: Vec<String> = Vec::new();
    for _ in 0..4 {
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
        for role in [Role::CheckBox, Role::Image, Role::TextInput] {
            focused.extend(
                h.query_all_by_role(role)
                    .filter(|node| node.is_focused())
                    .map(|node| format!("{role:?}:{}", node.accesskit_node().label().unwrap_or_default())),
            );
        }
    }
    assert!(focused.iter().any(|label| label == "CheckBox:Tooltips"), "Tab walks to the page's control: {focused:?}");
    assert!(!focused.iter().any(|label| label.starts_with("Image:")), "the glyph is never a tab stop: {focused:?}");
}

/// Enable quiet mode and Rich Tooltips follow Tooltips (#17389, #17390). What's new and Feature
/// Onboarding switch nothing the app shows yet, so the page has no row for them.
#[test]
fn the_page_lists_quiet_mode_and_rich_tooltips_after_tooltips() {
    let (mut app, _) = app_with_json(&json!({}));
    open_preferences(&mut app, "notifications");
    let rows = visible_rows(&app, "notifications");
    let labels: Vec<&str> = rows.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(labels, ["Set your notification preferences.", "System alerts (always active)", "Tooltips", "Enable quiet mode", "Rich Tooltips"], "{labels:?}");
    for (label, help) in &rows {
        for word in ["what", "onboarding"] {
            assert!(
                !label.to_lowercase().contains(word) && !help.as_deref().is_some_and(|text| text.to_lowercase().contains(word)),
                "{label} names a setting nothing reads"
            );
        }
    }
}

// --- Tooltips is one setting --------------------------------------------------------------------

/// An empty settings file loads the one Tooltips row on.
#[test]
fn tooltips_defaults_to_on() {
    let (mut app, _) = app_with_json(&json!({}));
    open_preferences(&mut app, "notifications");
    assert_eq!(draft(&app, "notifications.showTooltips"), Some(json!(true)), "default on");
    assert!(app.session.prefs().interface.show_tooltips && app.session.prefs().tools.show_tooltips, "the older keys default on too");
}

/// A file that has the old `interface.showTooltips` off loads with Tooltips off, in the window and
/// through `prefs.get`.
#[test]
fn an_interface_file_with_tooltips_off_loads_off() {
    let (mut app, _) = app_with_json(&json!({"interface": {"showTooltips": false}}));
    assert!(!app.session.prefs().interface.show_tooltips, "the old key still loads");
    open_preferences(&mut app, "notifications");
    assert_eq!(draft(&app, "notifications.showTooltips"), Some(json!(false)), "the one row shows the user's off");
    assert_eq!(app.run("prefs.get", json!({"path": "notifications.showTooltips"})).unwrap(), json!(false), "agents read the same value");
}

/// The same for the old `tools.showTooltips`.
#[test]
fn a_tools_file_with_tooltips_off_loads_off() {
    let (mut app, _) = app_with_json(&json!({"tools": {"showTooltips": false}}));
    assert!(!app.session.prefs().tools.show_tooltips, "the old key still loads");
    open_preferences(&mut app, "notifications");
    assert_eq!(draft(&app, "notifications.showTooltips"), Some(json!(false)), "the one row shows the user's off");
    assert_eq!(app.run("prefs.get", json!({"path": "notifications.showTooltips"})).unwrap(), json!(false), "agents read the same value");
}

/// Neighbour case: a file holding neither key gets Tooltips on, and every key round-trips.
#[test]
fn a_file_with_neither_key_loads_tooltips_on_and_the_keys_round_trip() {
    let (mut app, files) = app_with_json(&json!({"interface": {"showTooltips": true}, "tools": {"showTooltips": true}}));
    open_preferences(&mut app, "notifications");
    assert_eq!(draft(&app, "notifications.showTooltips"), Some(json!(true)));
    let saved = app.session.prefs_to_json();
    let mut again = app_on(&files);
    again.session.load_prefs_json(&saved).expect("the written file loads back");
    assert_eq!(again.session.prefs().get("notifications.showTooltips"), Some(json!(true)), "the new key round-trips");
    assert!(again.session.prefs().interface.show_tooltips && again.session.prefs().tools.show_tooltips, "the old keys round-trip");
}

/// Neighbour case: writing one old key off still takes tooltips off everywhere, so the shell's two
/// readers and the new row agree.
#[test]
fn an_old_key_written_off_takes_the_one_switch_off() {
    let (mut app, _) = app_with_json(&json!({}));
    app.run("prefs.set", json!({"values": {"interface.showTooltips": false}})).unwrap();
    assert_eq!(app.run("prefs.get", json!({"path": "notifications.showTooltips"})).unwrap(), json!(false), "the row follows");
    open_preferences(&mut app, "notifications");
    assert_eq!(draft(&app, "notifications.showTooltips"), Some(json!(false)));
}

/// The two old "Show tooltips" rows leave the Interface and Tools pages.
#[test]
fn the_two_old_rows_leave_the_interface_and_tools_pages() {
    let (mut app, _) = app_with_json(&json!({}));
    open_preferences(&mut app, "interface");
    for page in ["interface", "tools"] {
        let labels: Vec<String> = visible_rows(&app, page).into_iter().map(|(label, _)| label).collect();
        assert!(!labels.iter().any(|label| label.to_lowercase().contains("tooltip")), "{page} still lists {labels:?}");
    }
}

/// OK writes the one setting through the engine without a restart: the two keys the shell reads move
/// with it, and the settings file holds the new value.
#[test]
fn ok_writes_the_one_setting_and_the_readers_follow() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let mut h = prefs_harness(&files, "notifications");
    h.get_by_role_and_label(Role::CheckBox, "Tooltips").click();
    h.run_steps(2);
    assert_eq!(draft(h.state(), "notifications.showTooltips"), Some(json!(false)), "the row changed in the draft");
    h.get_by_label("OK").click();
    h.run_steps(4);
    let prefs = h.state().session.prefs();
    assert_eq!(prefs.get("notifications.showTooltips"), Some(json!(false)), "the new key saved");
    assert!(!prefs.interface.show_tooltips && !prefs.tools.show_tooltips, "the shell's readers see the same switch");
    assert_eq!(stored_tooltips(&files), Some(json!(false)), "the settings file holds it");
}

/// Cancel drops the draft: nothing is written.
#[test]
fn cancel_discards_the_tooltips_change() {
    let (app, files) = app_with_json(&json!({}));
    drop(app);
    let mut h = prefs_harness(&files, "notifications");
    h.get_by_role_and_label(Role::CheckBox, "Tooltips").click();
    h.run_steps(2);
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    assert!(!window_open(h.state()), "the window closed");
    let prefs = h.state().session.prefs();
    assert_eq!(prefs.get("notifications.showTooltips"), Some(json!(true)), "Cancel wrote nothing");
    assert!(prefs.interface.show_tooltips && prefs.tools.show_tooltips, "Cancel wrote nothing");
}

/// A file written before the page that has BOTH older keys off loads with Tooltips off too.
#[test]
fn a_file_with_both_old_keys_off_loads_off() {
    let (mut app, _) = app_with_json(&json!({"interface": {"showTooltips": false}, "tools": {"showTooltips": false}}));
    assert!(!app.session.prefs().interface.show_tooltips && !app.session.prefs().tools.show_tooltips, "both old keys still load");
    open_preferences(&mut app, "notifications");
    assert_eq!(draft(&app, "notifications.showTooltips"), Some(json!(false)), "the one row shows the user's off");
    assert_eq!(app.run("prefs.get", json!({"path": "notifications.showTooltips"})).unwrap(), json!(false), "agents read the same value");
}

/// A reset of the older sections (which carries their keys back to on) leaves the merged value, and
/// every reader, consistent with the page: the Notifications page's own key stays off.
#[test]
fn a_reset_of_the_old_sections_leaves_the_merged_value_consistent_with_the_page() {
    let (mut app, _) = app_with_json(&json!({
        "notifications": {"showTooltips": false},
        "interface": {"showTooltips": false},
        "tools": {"showTooltips": false},
    }));
    app.run("prefs.reset", json!({"path": "interface"})).expect("reset Interface");
    app.run("prefs.reset", json!({"path": "tools"})).expect("reset Tools");
    let prefs = app.session.prefs();
    assert!(prefs.interface.show_tooltips && prefs.tools.show_tooltips, "the reset carried the two older keys back to on");
    assert!(!prefs.tooltips_on(), "the page's key stays off, so the merged value is off");
    open_preferences(&mut app, "notifications");
    assert_eq!(draft(&app, "notifications.showTooltips"), Some(json!(false)), "the page paints off");
    assert_eq!(app.run("prefs.get", json!({"path": "notifications.showTooltips"})).unwrap(), json!(false), "agents read off");
    let ctx = app.ctx().clone();
    super::super::appearance::sync_tooltips(&app, &ctx);
    assert_eq!(ctx.global_style().interaction.tooltip_delay, f32::INFINITY, "the legacy-control reader answers off, as the page does");
}

/// An unrelated write after that reset leaves the page's off alone: it must not rebuild Tooltips from
/// the two older keys the reset carried back to on.
#[test]
fn an_unrelated_write_after_a_reset_of_the_old_sections_keeps_tooltips_off() {
    let (mut app, _) = app_with_json(&json!({
        "notifications": {"showTooltips": false},
        "interface": {"showTooltips": false},
        "tools": {"showTooltips": false},
    }));
    app.run("prefs.reset", json!({"path": "interface"})).expect("reset Interface");
    app.run("prefs.reset", json!({"path": "tools"})).expect("reset Tools");
    app.run("prefs.set", json!({"values": {"interface.showFileNameInTitle": false}})).expect("an unrelated write");
    let prefs = app.session.prefs();
    assert!(!prefs.notifications.show_tooltips, "the page's key keeps the user's off");
    assert!(!prefs.tooltips_on(), "the merged value stays off");
    assert_eq!(app.run("prefs.get", json!({"path": "notifications.showTooltips"})).unwrap(), json!(false), "agents read off");
    open_preferences(&mut app, "notifications");
    assert_eq!(draft(&app, "notifications.showTooltips"), Some(json!(false)), "the page still paints off");
}

/// Reset Section on Interface or Tools in the window, then OK, leaves Tooltips off: the two older keys
/// are hidden rows of the Notifications switch, not settings of those pages.
#[test]
fn reset_section_on_the_old_pages_keeps_tooltips_off() {
    for section in ["interface", "tools"] {
        let (app, files) = app_with_json(&json!({
            "notifications": {"showTooltips": false},
            "interface": {"showTooltips": false},
            "tools": {"showTooltips": false},
        }));
        drop(app);
        let mut h = prefs_harness(&files, section);
        h.get_by_label("Reset Section").click();
        h.run_steps(2);
        h.get_by_label("OK").click();
        h.run_steps(4);
        let prefs = h.state().session.prefs();
        assert!(!prefs.tooltips_on(), "Reset Section on {section} turned Tooltips back on");
        assert_eq!(prefs.get("notifications.showTooltips"), Some(json!(false)), "{section}: the page's key keeps the user's off");
    }
}

/// The framework's reader (`app/framework.rs`) follows the merged value as well: after the same reset
/// of the two older sections, hovering the toolbar shows no tooltip.
#[test]
fn the_framework_reader_stays_off_after_a_reset_of_the_old_sections() {
    let (mut app, _) = app_with_json(&json!({
        "notifications": {"showTooltips": false},
        "interface": {"showTooltips": false},
        "tools": {"showTooltips": false},
    }));
    app.run("prefs.reset", json!({"path": "interface"})).expect("reset Interface");
    app.run("prefs.reset", json!({"path": "tools"})).expect("reset Tools");
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    let mut h = Harness::builder().with_size(vec2(400.0, 1800.0)).with_step_dt(1.0 / 60.0).build_app(|ui, app| crate::panels::toolbar(app, ui), app);
    h.run_steps(4);
    let brush = h.query_all_by_label_contains("Brush Tool").next().expect("the Brush slot is visible").rect().center();
    h.hover_at(Pos2::new(380.0, 1780.0));
    h.run_steps(45);
    h.hover_at(brush);
    h.run_steps(45);
    let shown = h.query_all_by_role(Role::Tooltip).any(|node| node.accesskit_node().label().is_some_and(|label| label.contains("Brush Tool")));
    assert!(!shown, "the merged value is off, so the framework shows no tooltip");
}

/// Resetting the page's own key restores Tooltips ON everywhere: the two older flags the shell reads
/// follow the reset value, as they follow a write.
#[test]
fn resetting_the_tooltips_key_turns_the_readers_back_on() {
    let (mut app, _) = app_with_json(&json!({
        "notifications": {"showTooltips": false},
        "interface": {"showTooltips": false},
        "tools": {"showTooltips": false},
    }));
    app.run("prefs.reset", json!({"path": "notifications.showTooltips"})).expect("reset the key");
    let prefs = app.session.prefs();
    assert_eq!(prefs.get("notifications.showTooltips"), Some(json!(true)), "the reset key reads its default");
    assert!(prefs.tooltips_on(), "the merged value follows the reset key");
    assert!(prefs.interface.show_tooltips && prefs.tools.show_tooltips, "the shell's two readers follow the reset key");
}

/// The same for a reset of the whole Notifications section: the page paints on and the readers follow.
#[test]
fn resetting_the_notifications_section_turns_the_readers_back_on() {
    let (mut app, _) = app_with_json(&json!({
        "notifications": {"showTooltips": false},
        "interface": {"showTooltips": false},
        "tools": {"showTooltips": false},
    }));
    app.run("prefs.reset", json!({"path": "notifications"})).expect("reset the section");
    let prefs = app.session.prefs();
    assert_eq!(prefs.get("notifications.showTooltips"), Some(json!(true)), "the reset section reads its default");
    assert!(prefs.tooltips_on(), "the merged value follows the reset section");
    assert!(prefs.interface.show_tooltips && prefs.tools.show_tooltips, "the shell's two readers follow the reset section");
    open_preferences(&mut app, "notifications");
    assert_eq!(draft(&app, "notifications.showTooltips"), Some(json!(true)), "the page paints on");
}

// --- the window's search ------------------------------------------------------------------------

/// Searching the preferences for "tooltips" lists the row on the Notifications page, and the window
/// shows that page.
#[test]
fn searching_for_tooltips_lists_the_row_on_the_notifications_page() {
    let (mut app, _) = app_with_json(&json!({}));
    open_preferences(&mut app, "general");
    let matcher = Matcher::new(&Folder::new("en"), "tooltips");
    let found = read_pages(&app, |pages| {
        let listed = list_pages(pages, &matcher);
        let mut out = vec![format!("pages:{}", listed.len())];
        for entry in &listed {
            let page = &pages[entry.index];
            out.push(page.id.to_string());
            for row in page.groups.iter().flat_map(|group| group.rows.iter()).filter(|row| row.visible && row_matches(&matcher, row)) {
                out.push(format!("row:{}", row.label));
            }
            out.push(format!("shown:{}", shown_position(&listed, pages, "general") == Some(listed.iter().position(|l| pages[l.index].id == page.id).unwrap())));
        }
        out
    });
    assert_eq!(found, ["pages:1", "notifications", "row:Tooltips", "row:Rich Tooltips", "shown:true"], "{found:?}");
}

/// Searching for the page's own word lists the page with all its rows, as the fifth page, after Integrations.
#[test]
fn searching_for_notifications_lists_the_page() {
    let (mut app, _) = app_with_json(&json!({}));
    open_preferences(&mut app, "general");
    let matcher = Matcher::new(&Folder::new("en"), "notifications");
    let found = read_pages(&app, |pages| {
        let listed = list_pages(pages, &matcher);
        listed.iter().filter(|entry| pages[entry.index].id == "notifications").map(|entry| format!("{}:all_rows={}", entry.index, entry.all_rows)).collect()
    });
    assert_eq!(found, ["4:all_rows=true"], "{found:?}");
}
