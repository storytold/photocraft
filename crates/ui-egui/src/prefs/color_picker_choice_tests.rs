//! #25920: Preferences › General › Color Picker lists the system's picker first and PhotoCraft's own second, under our
//! names, with the stored ids and the default unchanged.

use craft::ui::patterns::preferences::{PreferencesModel, RowKind, SettingsDocument};
use photocraft_engine::prefs;
use serde_json::json;

use super::{PrefPages, rules};

/// The Color Picker dropdown's `(id, label)` entries and its value, as the window builds them from `prefs`.
fn color_picker(prefs: &prefs::Preferences) -> (String, Vec<(String, String)>) {
    let ctx = egui::Context::default();
    let doc = SettingsDocument::new(PrefPages::of(prefs)).expect("the pages serialize").rules(rules(&ctx));
    let pages = PreferencesModel::pages(&doc);
    let row = pages
        .iter()
        .flat_map(|page| page.groups.iter().flat_map(|group| group.rows.iter()))
        .find(|row| row.key == "general.colorPicker")
        .expect("the Color Picker row");
    let RowKind::Choice { value, options, .. } = &row.kind else { panic!("a dropdown") };
    let entries = options.iter().filter_map(|option| option.value().map(|id| (id.to_string(), option.label().as_str().to_owned()))).collect();
    (value.to_string(), entries)
}

#[test]
fn the_system_picker_comes_first_and_ours_second_under_our_name() {
    let (value, entries) = color_picker(&prefs::Preferences::default());
    let ids: Vec<&str> = entries.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["system", "adobe"], "the system's picker first, our own second; the stored ids stay");
    assert_eq!(value, "adobe", "our own picker is still the default");
    let ours = &entries[1].1;
    assert_eq!(ours, "PhotoCraft", "our own picker is named after the application");
    let system = &entries[0].1;
    if cfg!(target_os = "windows") {
        assert_eq!(system, "Windows");
    }
    assert!(entries.iter().all(|(id, label)| !label.eq_ignore_ascii_case(id) || id == "system"), "no entry shows a stored id: {entries:?}");
}

#[test]
fn the_stored_values_still_round_trip() {
    let mut s = photocraft_engine::Session::new();
    s.execute("prefs.set", json!({"values": {"general.colorPicker": "system"}})).unwrap();
    assert_eq!(s.execute("prefs.get", json!({"path": "general.colorPicker"})).unwrap(), json!("system"));
    let mut p = prefs::Preferences::default();
    p.general.color_picker = prefs::ColorPicker::System;
    assert_eq!(color_picker(&p).0, "system", "a stored system picker shows as the first entry's value");
}
