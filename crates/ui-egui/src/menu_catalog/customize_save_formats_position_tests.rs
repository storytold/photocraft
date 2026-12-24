use super::CATALOG;

#[test]
fn save_format_customization_follows_the_edit_customization_group() {
    let customize = CATALOG.iter().position(|row| row.3 == photocraft_engine::prefs::save_formats::COMMAND).unwrap();
    let toolbar = CATALOG.iter().position(|row| row.3 == "edit.toolbar").unwrap();
    let preferences = CATALOG.iter().position(|row| row.3 == "edit.preferences.general").unwrap();

    assert!(toolbar < customize, "save format customization should follow Toolbar");
    assert!(customize < preferences, "save format customization should precede Preferences");
}
