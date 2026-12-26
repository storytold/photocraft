//! #25919: the Image Interpolation dropdown shows the reference application's six entries with their hints.

use craft::ui::patterns::preferences::{PreferencesModel, RowKind, SettingsDocument};
use photocraft_engine::prefs;

use super::{PrefPages, rules};

/// The dropdown's labels at `key` and its value, as the window builds them.
fn dropdown(key: &str) -> (String, Vec<String>) {
    let doc = SettingsDocument::new(PrefPages::of(&prefs::Preferences::default())).expect("the pages serialize").rules(rules(&egui::Context::default()));
    let pages = PreferencesModel::pages(&doc);
    let row = pages.iter().flat_map(|page| page.groups.iter().flat_map(|group| group.rows.iter())).find(|row| row.key == key).expect("the row");
    let RowKind::Choice { value, options, .. } = &row.kind else { panic!("a dropdown") };
    (value.to_string(), options.iter().map(|option| option.label().as_str().to_owned()).collect())
}

#[test]
fn the_six_entries_carry_their_hints_and_preserve_details_is_not_offered() {
    let (value, labels) = dropdown("general.imageInterpolation");
    assert_eq!(
        labels,
        [
            "Nearest Neighbor (preserve hard edges)",
            "Bilinear",
            "Bicubic (best for smooth gradients)",
            "Bicubic Smoother (best for enlargement)",
            "Bicubic Sharper (best for reduction)",
            "Bicubic Automatic",
        ]
    );
    assert_eq!(value, "bicubicAutomatic");
}
