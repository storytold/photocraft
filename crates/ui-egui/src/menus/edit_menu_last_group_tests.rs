use super::CATALOG;

#[test]
fn preferences_and_save_formats_follow_toolbar_without_a_separator() {
    let toolbar = CATALOG.iter().position(|row| row.3 == "edit.toolbar").unwrap();
    let preferences = CATALOG.iter().position(|row| row.3 == "edit.preferences.general").unwrap();
    let last_preference = CATALOG.iter().rposition(|row| row.0 == ["Edit", "Preferences"]).unwrap();
    let customize = CATALOG.iter().position(|row| row.3 == photocraft_engine::prefs::save_formats::COMMAND).unwrap();

    assert_eq!(preferences, toolbar + 1);
    assert_eq!(customize, last_preference + 1);
}
