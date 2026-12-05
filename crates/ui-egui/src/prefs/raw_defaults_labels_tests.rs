//! Preferences > RAW Defaults shows proper names instead of words spelled out from the stored ids (#17770).

use craft::i18n::Folder;
use craft::i18n::matcher::Matcher;
use craft::ui::patterns::preferences::{PreferencesModel, RowKind, SettingsDocument, row_matches};
use photocraft_engine::prefs;

use super::{PrefPages, choice_label, rules, rules_for, spelled};

/// The labels hang on stored ids written as text, so a renamed id would silently fall back to `spelled`.
#[test]
fn raw_choices_have_names_of_their_own() {
    for (path, ids) in [("rawDefaults.colorSpace", &["adobeRgb", "displayP3", "proPhoto", "srgb"][..]), ("rawDefaults.sharpenFor", &["glossy", "matte"][..])] {
        let offered = prefs::choices(path).expect("a choice setting");
        for id in ids {
            assert!(offered.contains(id), "{path} no longer offers {id}");
            assert_ne!(choice_label(id), spelled(id), "{path}: {id}");
        }
    }
}

#[test]
fn preferences_search_finds_the_raw_develop_switch() {
    let doc = SettingsDocument::new(PrefPages::default()).expect("the default preferences").rules(rules(&egui::Context::default()));
    let matcher = Matcher::new(&Folder::new("en"), "RAW Develop");
    let pages = PreferencesModel::pages(&doc);
    let found: Vec<&str> = pages.iter().flat_map(|p| &p.groups).flat_map(|g| &g.rows).filter(|r| row_matches(&matcher, r)).map(|r| r.key).collect();
    assert!(found.contains(&"rawDefaults.openInCameraRaw"), "{found:?}");
}

/// The list is reordered for display only: every stored color space is still offered, each under its own id.
#[test]
fn raw_color_spaces_are_reordered_without_losing_one() {
    let doc = SettingsDocument::new(PrefPages::default()).expect("the default preferences").rules(rules(&egui::Context::default()));
    let pages = PreferencesModel::pages(&doc);
    let row = pages.iter().flat_map(|p| &p.groups).flat_map(|g| &g.rows).find(|r| r.key == "rawDefaults.colorSpace").expect("the row");
    let RowKind::Choice { options, .. } = &row.kind else { panic!("not a choice row") };
    let shown: Vec<String> = options.iter().filter_map(|o| o.value().map(|v| v.to_string())).collect();
    let stored: Vec<String> = prefs::choices("rawDefaults.colorSpace").expect("a choice setting").iter().map(|id| id.to_string()).collect();
    assert_ne!(shown, stored, "the stored order is shown");
    let sorted = |mut ids: Vec<String>| {
        ids.sort();
        ids
    };
    assert_eq!(sorted(shown), sorted(stored));
}

/// The dialog shows what the build can do: the settings that do nothing in a browser (the update check, the plug-in folder) are visible rows on the desktop and not on the web
/// (a hidden setting keeps its row in the model with `visible` false).
#[test]
fn the_web_dialog_has_no_rows_for_the_settings_that_do_nothing_there() {
    let rows = |web| {
        let doc = SettingsDocument::new(PrefPages::default()).expect("the default preferences").rules(rules_for(&egui::Context::default(), web));
        PreferencesModel::pages(&doc).iter().flat_map(|p| &p.groups).flat_map(|g| &g.rows).filter(|r| r.visible).map(|r| r.key.to_string()).collect::<Vec<_>>()
    };
    let (web, desktop) = (rows(true), rows(false));
    for path in prefs::NOT_ON_THE_WEB {
        assert!(desktop.iter().any(|k| k == path), "{path} is a row on the desktop");
        assert!(!web.iter().any(|k| k == path), "{path} is not a row on the web");
    }
    assert_eq!(web.len() + prefs::NOT_ON_THE_WEB.len(), desktop.len(), "only those rows differ");
}
