//! Preferences > RAW Defaults shows proper names instead of words spelled out from the stored ids (#17770).

use craft::i18n::Folder;
use craft::i18n::matcher::Matcher;
use craft::ui::patterns::preferences::{PreferencesModel, SettingsDocument, row_matches};
use photocraft_engine::prefs;

use super::{PrefPages, choice_label, rules, spelled};

/// The labels hang on stored ids written as text, so a renamed id would silently fall back to `spelled`.
#[test]
fn raw_choices_have_names_of_their_own() {
    for (path, ids) in [("rawDefaults.colorSpace", &["srgb", "proPhoto", "displayP3"][..]), ("rawDefaults.sharpenFor", &["glossy", "matte"][..])] {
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
