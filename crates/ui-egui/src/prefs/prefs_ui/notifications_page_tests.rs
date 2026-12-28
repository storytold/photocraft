//! #17388: Edit › Preferences ▸ Notifications… is the page between Workspace and Tools, and it holds
//! the one Tooltips switch. The two older "Show tooltips" rows leave Interface and Tools; a settings
//! file that has either one off still loads with Tooltips off.

use std::sync::Arc;
use std::time::Duration;

use craft::settings::testing::MemoryFiles;
use craft::settings::{Location, OpenOptions, Settings, SettingsFiles, SettingsStore};
use craft::ui::patterns::preferences::PreferencesModel;
use egui::accesskit::Role;
use egui::{Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs;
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

// --- the page order -----------------------------------------------------------------------------

/// The page sits between Workspace and Tools in the page list, and neither Interface nor Tools has a tooltips row of
/// its own any more.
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
    for page in ["interface", "tools"] {
        let labels: Vec<String> = visible_rows(&app, page).into_iter().map(|(label, _)| label).collect();
        assert!(!labels.iter().any(|label| label.to_lowercase().contains("tooltip")), "{page} still lists {labels:?}");
    }
}

// --- the page's rows ----------------------------------------------------------------------------

/// The page shows top to bottom: the intro line, the System alerts info row and its description, and
/// the Tooltips check box, whose help is no painted line; the intro and Tooltips are painted once. The intro must be text a
/// viewer SEES (inside its clip rect), not merely a shape in the frame (#17388). The System alerts row has the info
/// glyph and no control; Enable quiet mode and Rich Tooltips follow Tooltips (#17389, #17390), and settings nothing
/// reads yet have no row.
#[test]
fn the_page_shows_its_rows_in_order() {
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
    let labels = |role: Role| -> Vec<String> {
        let shown = h.query_all_by_role(role).filter(|node| !node.accesskit_node().is_hidden());
        shown.map(|node| node.accesskit_node().label().unwrap_or_default()).collect()
    };
    assert_eq!(labels(Role::CheckBox), ["Tooltips", "Enable quiet mode", "Rich Tooltips"], "the info lines carry no check box");
    assert_eq!(labels(Role::TextInput), ["Search settings"], "the info lines are no entry boxes");
    assert_eq!(labels(Role::Image), ["System alerts (always active)"], "the row shows the info glyph once");
    let rows: Vec<String> = visible_rows(h.state(), "notifications").into_iter().map(|(label, _)| label).collect();
    let listed = ["Set your notification preferences.", "System alerts (always active)", "Tooltips", "Enable quiet mode", "Rich Tooltips"];
    assert_eq!(rows, listed, "the page lists no other row");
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

// --- Tooltips is one setting --------------------------------------------------------------------

/// A file that has only one of the two old keys off, `interface.showTooltips` or `tools.showTooltips`, loads with
/// Tooltips off, in the window and through `prefs.get`.
#[test]
fn a_file_with_either_old_key_off_loads_off() {
    for section in ["interface", "tools"] {
        let (mut app, _) = app_with_json(&json!({section: {"showTooltips": false}}));
        let prefs = app.session.prefs();
        let old_key = if section == "interface" { prefs.interface.show_tooltips } else { prefs.tools.show_tooltips };
        assert!(!old_key, "{section}: the old key still loads");
        open_preferences(&mut app, "notifications");
        assert_eq!(draft(&app, "notifications.showTooltips"), Some(json!(false)), "{section}: the one row shows the user's off");
        assert_eq!(app.run("prefs.get", json!({"path": "notifications.showTooltips"})).unwrap(), json!(false), "{section}: agents read the same value");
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

/// Reset Section on Interface or Tools in the window, then OK, leaves Tooltips off: the two older keys
/// are hidden rows of the Notifications switch, not settings of those pages.
#[test]
fn reset_section_on_the_old_pages_keeps_tooltips_off() {
    let (app, files) = app_with_json(&json!({
        "notifications": {"showTooltips": false},
        "interface": {"showTooltips": false, "showMenuColors": false},
        "tools": {"showTooltips": false, "overscroll": false},
    }));
    drop(app);
    let mut h = prefs_harness(&files, "interface");
    for section in ["interface", "tools"] {
        open_preferences(h.state_mut(), section);
        h.run_steps(2);
        // Under the long pages' last rows: a click on it out of view lands nowhere.
        h.get_by_label("Reset Section").scroll_to_me();
        h.run_steps(4);
        h.get_by_label("Reset Section").click();
        h.run_steps(2);
    }
    h.get_by_label("OK").click();
    h.run_steps(4);
    let prefs = h.state().session.prefs();
    assert!(prefs.interface.show_menu_colors && prefs.tools.overscroll, "both sections were reset");
    assert!(!prefs.interface.show_tooltips, "Reset Section on Interface left the hidden key alone");
    assert!(!prefs.tools.show_tooltips, "Reset Section on Tools left the hidden key alone");
    assert_eq!(prefs.get("notifications.showTooltips"), Some(json!(false)), "the page's key keeps the user's off");
}

/// A reset of the two older sections carries their keys back to on, and an unrelated write follows: the page's own key
/// stays off, and so do the page, `prefs.get`, the legacy controls' reader and the framework's (`app/framework.rs`),
/// where hovering the toolbar shows no tooltip.
#[test]
fn every_reader_stays_off_after_a_reset_of_the_old_sections_and_an_unrelated_write() {
    let (mut app, _) = app_with_json(&json!({
        "notifications": {"showTooltips": false},
        "interface": {"showTooltips": false},
        "tools": {"showTooltips": false},
    }));
    app.run("prefs.reset", json!({"path": "interface"})).expect("reset Interface");
    app.run("prefs.reset", json!({"path": "tools"})).expect("reset Tools");
    app.run("prefs.set", json!({"values": {"interface.showFileNameInTitle": false}})).expect("an unrelated write");
    let prefs = app.session.prefs();
    assert!(prefs.interface.show_tooltips && prefs.tools.show_tooltips, "the reset carried the two older keys back to on");
    assert!(!prefs.notifications.show_tooltips, "the page's key keeps the user's off");
    assert_eq!(app.run("prefs.get", json!({"path": "notifications.showTooltips"})).unwrap(), json!(false), "agents read off");
    let ctx = app.ctx().clone();
    super::super::appearance::sync_tooltips(&app, &ctx);
    assert_eq!(ctx.global_style().interaction.tooltip_delay, f32::INFINITY, "the legacy-control reader answers off, as the page does");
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
    open_preferences(h.state_mut(), "notifications");
    assert_eq!(draft(h.state(), "notifications.showTooltips"), Some(json!(false)), "the page paints off");
}

/// Resetting the page's own key, or its whole section, restores Tooltips ON everywhere: the two older flags the shell
/// reads follow the reset value, as they follow a write.
#[test]
fn resetting_the_tooltips_key_or_its_section_turns_the_readers_back_on() {
    for path in ["notifications.showTooltips", "notifications"] {
        let (mut app, _) = app_with_json(&json!({
            "notifications": {"showTooltips": false},
            "interface": {"showTooltips": false},
            "tools": {"showTooltips": false},
        }));
        app.run("prefs.reset", json!({"path": path})).expect("the reset runs");
        let prefs = app.session.prefs();
        assert_eq!(prefs.get("notifications.showTooltips"), Some(json!(true)), "{path}: the reset key reads its default");
        assert!(prefs.tooltips_on(), "{path}: the merged value follows the reset");
        assert!(prefs.interface.show_tooltips && prefs.tools.show_tooltips, "{path}: the shell's two readers follow the reset");
        open_preferences(&mut app, "notifications");
        assert_eq!(draft(&app, "notifications.showTooltips"), Some(json!(true)), "{path}: the page paints on");
    }
}
