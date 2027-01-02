//! The mid grey keeps its look where a person already has it: craft-libs#9481 gave its id, `craft.artcraft`, to the
//! ArtCraft Launcher's navy theme, and the grey is `craft.pro-medium-gray` now.

use craft::theme_store::{Op, Scope, SelectionChange};
use photocraft_engine::prefs::theme_ids::{ARTCRAFT, MEDIUM_GRAY};
use serde::{Deserialize, Serialize};

use super::*;

/// PhotoCraft up to version 3 of the settings, as far as the file goes: v0.25.0 is one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct OldBuild {
    interface: serde_json::Map<String, Value>,
}

impl Settings for OldBuild {
    const APP_ID: &'static str = "photocraft";
    const SCHEMA_VERSION: u32 = 3;
}

fn old_build(files: &Arc<MemoryFiles>) -> SettingsStore<OldBuild> {
    SettingsStore::open_with(OpenOptions::new(Location::Dir(DIR.into())).debounce(Duration::ZERO).files(files.clone())).0
}

/// Picks Medium Gray in the old build, by the id it has there, and saves.
fn save_old_grey(store: &mut SettingsStore<OldBuild>) {
    store.update(|old| {
        old.interface.insert("darkTheme".into(), json!(ARTCRAFT));
        old.interface.insert("density".into(), json!("comfortable"));
    });
    assert!(store.flush().is_err(), "the old build must not write a file of the new version");
}

/// Runs the frames a start takes to agree with the suite and show the theme.
fn settle(app: &mut PhotocraftApp) {
    let ctx = egui::Context::default();
    for _ in 0..4 {
        if app.framework.sync_theme(&mut app.session) {
            crate::prefs_ui::show_selected_theme(app, &ctx);
        }
        crate::prefs_ui::sync_appearance(app, &ctx);
    }
    tick(app, &ctx);
}

fn suite_dark(app: &PhotocraftApp) -> Option<String> {
    app.framework.suite().accepted().suite.theme_dark.as_ref().map(ToString::to_string)
}

/// The test that lifts craft-libs' repin hold `artcraft-theme-id` (Cargo.toml, `lifted-holds`).
#[test]
fn a_saved_medium_gray_stays_gray_when_artcraft_turns_navy() {
    let old = json!({"interface": {
        "appearanceMode": "dark", "darkTheme": ARTCRAFT, "lightTheme": ARTCRAFT, "favoriteThemes": ["craft.studio", ARTCRAFT, MEDIUM_GRAY],
    }});
    let alias = json!({"interface": {"appearanceMode": "dark", "darkTheme": "Pro (Medium Gray)", "lightTheme": ARTCRAFT, "favoriteThemes": ["craft.studio", "proMedium"]}});
    for (case, (mut app, files)) in [
        ("version 3", app_with_json_at(&old, Some(3))),
        ("version 2", app_with_json_at(&old, Some(2))),
        ("a name from before theme ids", app_with_json_at(&alias, Some(3))),
        ("preferences.json", app_with_legacy_json(&old, Some(3))),
        ("preferences.json without a version", app_with_legacy_json(&old, None)),
    ] {
        settle(&mut app);
        let interface = &app.session.prefs().interface;
        assert_eq!((interface.dark_theme.as_str(), interface.light_theme.as_str()), (MEDIUM_GRAY, MEDIUM_GRAY), "{case}");
        assert_eq!(interface.favorite_themes, ["craft.studio", MEDIUM_GRAY], "{case}");
        assert_eq!(app.ui.theme, AppTheme::pro_medium(), "{case}: on screen");
        assert_eq!(suite_dark(&app), None, "{case}: the dark slot was no choice, so the suite gets none");

        // Back in the old build, and in the new one after it.
        app.run("prefs.set", json!({"path": "performance.historyStates", "value": 12})).unwrap();
        settle(&mut app);
        let saved = saved_text(&files).unwrap();
        let mut old_app = old_build(&files);
        assert_eq!(old_app.get().interface.get("darkTheme"), None, "{case}: the old build shows its own default, the same grey");
        save_old_grey(&mut old_app);
        assert_eq!(saved_text(&files).unwrap(), saved, "{case}");
        let mut next = app_on(&files);
        settle(&mut next);
        assert_eq!(next.session.prefs().interface, app.session.prefs().interface, "{case}: after a restart");
        assert_eq!(next.ui.theme, AppTheme::pro_medium(), "{case}: after a restart");
    }
}

/// Since version 4 the id is a choice of the navy theme. The old build cannot turn it back to grey, also when it was
/// open all along.
#[test]
fn artcraft_picked_since_the_move_stays_navy() {
    let (mut app, files) = app_with_json_at(&json!({"interface": {"darkTheme": ARTCRAFT}}), Some(3));
    let mut open_all_along = old_build(&files);
    settle(&mut app);
    app.run("prefs.set", json!({"path": "interface.darkTheme", "value": ARTCRAFT})).unwrap();
    settle(&mut app);
    assert_eq!(suite_dark(&app).as_deref(), Some(ARTCRAFT), "a pick goes to the suite, as any other");
    save_old_grey(&mut open_all_along);
    save_old_grey(&mut old_build(&files));
    let mut next = app_on(&files);
    settle(&mut next);
    assert_eq!(next.session.prefs().interface.dark_theme, ARTCRAFT);
    assert_eq!(next.ui.theme.id().as_str(), ARTCRAFT);
    assert_ne!(next.ui.theme.tokens().card, AppTheme::pro_medium().tokens().card, "navy, not the grey the id had");

    // The grey is not in the file, so a pick of it takes the navy id out.
    next.run("prefs.set", json!({"path": "interface.darkTheme", "value": MEDIUM_GRAY})).unwrap();
    settle(&mut next);
    assert_eq!(app_on(&files).session.prefs().interface.dark_theme, MEDIUM_GRAY);
}

/// The suite's selection is every app's, and an old grey choice there looks the same as a new navy one: PhotoCraft
/// follows it and does not move it.
#[test]
fn a_choice_in_the_suite_is_followed_and_not_moved() {
    let (mut app, _) = app_with_json_at(&json!({"interface": {"darkTheme": ARTCRAFT}}), Some(3));
    let base = app.framework.suite().accepted().clone();
    let change = SelectionChange { theme_dark: craft::theme::ThemeId::parse(ARTCRAFT).ok(), ..SelectionChange::default() };
    app.framework.suite().watch().request(Op::Update { base, scope: Scope::Suite, change });
    settle(&mut app);
    assert_eq!(suite_dark(&app).as_deref(), Some(ARTCRAFT));
    assert_eq!(app.session.prefs().interface.dark_theme, ARTCRAFT);
}
