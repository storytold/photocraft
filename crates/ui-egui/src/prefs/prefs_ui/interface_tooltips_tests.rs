//! #25954: every row the window draws on Preferences › Interface has a one-line hover tip in PhotoCraft's own words,
//! from the same rule help as the Tools page.

use craft::ui::patterns::preferences::{PreferencesModel, RowKind, SettingsDocument};
use photocraft_engine::prefs;

use super::{PrefPages, rules};

/// The keys and tips of the Interface rows the window draws (not the app's own rows, which put their tips on their
/// own controls).
fn interface_rows() -> Vec<(String, Option<String>)> {
    let ctx = egui::Context::default();
    let doc = SettingsDocument::new(PrefPages::of(&prefs::Preferences::default())).expect("the pages serialize").rules(rules(&ctx));
    let pages = PreferencesModel::pages(&doc);
    let page = pages.iter().find(|page| page.id == "interface").expect("the Interface page");
    page.groups
        .iter()
        .flat_map(|group| group.rows.iter())
        .filter(|row| row.visible && !matches!(row.kind, RowKind::Custom | RowKind::CustomRows))
        .map(|row| (row.key.to_string(), row.tooltip.map(str::to_string)))
        .collect()
}

#[test]
fn every_interface_row_the_window_draws_has_a_tip() {
    let rows = interface_rows();
    assert!(rows.len() > 5, "the page lists its rows: {rows:?}");
    let missing: Vec<&str> = rows.iter().filter(|(_, tip)| tip.as_deref().is_none_or(|tip| tip.trim().is_empty())).map(|(key, _)| key.as_str()).collect();
    assert!(missing.is_empty(), "Interface rows without a tip: {missing:?}");
}
