//! #32284: Tree's Preset menu, the render filters' menu of Flame and Picture Frame. Default restores every field, a
//! saved preset is listed and gives back its values when picked or loaded, Delete Preset… is greyed for Custom and
//! Default, a taken name is asked about, a damaged or foreign file changes nothing and says why, and the menu works by
//! keyboard. The cases are shared (`filter_dialog::filter_presets::testing`).

#![cfg(not(target_arch = "wasm32"))]

use serde_json::json;

use super::testing::{self, Case};
use super::{CUSTOM, DEFAULT, KEY, USER, saved};

fn case() -> Case {
    Case {
        command: "filter.render.tree",
        other: "filter.render.flame",
        edits: [("leavesAmount", json!(80)), ("branchesHeight", json!(200)), ("leavesSize", json!(150))],
        again: json!(20),
        too_large: ("leavesSize", json!(500)),
    }
}

#[test]
fn the_preset_menu_is_the_first_row_with_the_measured_entries() {
    testing::the_preset_menu_is_the_first_row_with_the_measured_entries(&case());
}

#[test]
fn default_restores_every_field_and_an_edit_shows_custom() {
    testing::default_restores_every_field_and_an_edit_shows_custom(&case());
}

#[test]
fn a_saved_preset_is_listed_and_gives_back_its_values() {
    testing::a_saved_preset_is_listed_and_gives_back_its_values(&case());
}

#[test]
fn delete_is_greyed_for_custom_and_default() {
    testing::delete_is_greyed_for_custom_and_default(&case());
}

#[test]
fn saving_under_a_taken_name_asks_before_replacing() {
    testing::saving_under_a_taken_name_asks_before_replacing(&case());
}

#[test]
fn a_damaged_or_foreign_file_says_why_and_changes_nothing() {
    testing::a_damaged_or_foreign_file_says_why_and_changes_nothing(&case());
}

#[test]
fn the_menu_and_its_entries_work_by_keyboard() {
    testing::the_menu_and_its_entries_work_by_keyboard(&case());
}

#[test]
fn a_preset_with_unknown_or_missing_keys_does_not_panic() {
    testing::a_preset_with_unknown_or_missing_keys_does_not_panic(&case());
}

#[test]
fn an_answer_for_a_closed_dialog_changes_nothing() {
    testing::an_answer_for_a_closed_dialog_changes_nothing(&case());
}

#[test]
fn a_file_naming_some_rows_is_listed_whole() {
    testing::a_file_naming_some_rows_is_listed_whole(&case());
}

/// Tree's two colours have no default, so Default leaves them without a value. A row without a value is part of what a
/// preset holds: giving it one is an edit, a saved preset without it clears it, and loading its own file again stores
/// nothing new in it.
#[test]
fn a_colour_without_a_value_is_part_of_the_entry() {
    let case = case();
    let mut o = testing::open(&case);
    let has = |o: &testing::Open, key: &str| testing::settings(&o.h, o.id).contains_key(key);
    let red = json!([1.0, 0.0, 0.0]);

    testing::set(&mut o.h, o.id, KEY, json!(DEFAULT));
    assert!(!has(&o, "leavesColor") && !has(&o, "branchesColor"), "Default leaves the colours without a value");
    assert_eq!(testing::menu(&o.h, o.id), DEFAULT);
    testing::set(&mut o.h, o.id, "leavesColor", red.clone());
    assert_eq!(testing::menu(&o.h, o.id), CUSTOM, "a colour given to an unset row is an edit");
    testing::set(&mut o.h, o.id, KEY, json!(DEFAULT));
    assert!(!has(&o, "leavesColor"), "Default takes the colour away again");

    // Preset A holds no colour; preset B has red branches. Picking A clears the colour B set.
    testing::set(&mut o.h, o.id, "customBranchColor", json!(true));
    let file_a = testing::save_as(&mut o, "A");
    let held = |o: &testing::Open, name: &str| saved(&o.h.ctx, case.command).into_iter().find(|preset| preset.name == name).expect("listed");
    assert!(!held(&o, "A").values.contains_key("branchesColor"));
    testing::set(&mut o.h, o.id, "branchesColor", red.clone());
    testing::save_as(&mut o, "B");
    assert!(held(&o, "B").values.contains_key("branchesColor"));
    testing::set(&mut o.h, o.id, KEY, json!(format!("{USER}A")));
    assert_eq!(testing::menu(&o.h, o.id), format!("{USER}A"));
    assert!(!has(&o, "branchesColor"), "a preset without the colour clears it: {:?}", testing::settings(&o.h, o.id));

    // A's own file, loaded while every row is what A holds, leaves A in the menu.
    testing::load(&mut o, &file_a);
    assert!(testing::question(&o.h).is_none() && testing::take_alert(&mut o.h).is_none(), "the file matches its own listing");
    assert_eq!(testing::menu(&o.h, o.id), format!("{USER}A"));

    // A colour picked after A was chosen does not enter A when its own file is loaded, and the menu shows Custom: the
    // dialog holds a colour A does not.
    testing::set(&mut o.h, o.id, "leavesColor", red.clone());
    testing::load(&mut o, &file_a);
    assert!(testing::question(&o.h).is_none() && testing::take_alert(&mut o.h).is_none(), "the file matches its own listing");
    assert!(!held(&o, "A").values.contains_key("leavesColor"), "{:?}", held(&o, "A").values);
    assert!(has(&o, "leavesColor"), "the file leaves the colour it does not name");
    assert_eq!(testing::menu(&o.h, o.id), CUSTOM);

    // A file that names some rows leaves the others, a colour included, as they are.
    let file = json!({"photocraft": "filterPreset", "version": 1, "command": case.command, "name": "Part", "values": {"leavesAmount": 80}});
    let path = o.dir.path().join("Part.json");
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    testing::load(&mut o, &path);
    assert!(has(&o, "leavesColor"), "the colour the file does not name stays");
}

#[test]
fn a_delete_frees_a_place_in_a_full_list() {
    testing::a_delete_frees_a_place_in_a_full_list(&case());
}
