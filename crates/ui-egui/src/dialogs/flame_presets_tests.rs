//! #30308: Flame's Preset menu. Default restores the fields, a saved preset is listed and gives back its values
//! when picked or loaded, Delete Preset… is greyed for Custom and Default, a taken name is asked about, a damaged or
//! foreign file changes nothing and says why, and the menu works by keyboard. The cases are shared with the other
//! filter that has the menu (`filter_dialog::filter_presets::testing`).

#![cfg(not(target_arch = "wasm32"))]

use serde_json::json;

use super::testing::{self, Case};

fn case() -> Case {
    Case {
        command: "filter.render.flame",
        other: "filter.render.pictureFrame",
        edits: [("length", json!(300)), ("turbulent", json!(60)), ("flameStyle", json!("violent"))],
        again: json!(500),
        too_large: ("width", json!(5000)),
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
fn a_save_without_a_file_dialog_asks_for_the_name() {
    testing::a_save_without_a_file_dialog_asks_for_the_name(&case());
}

#[test]
fn a_file_naming_some_rows_is_listed_whole() {
    testing::a_file_naming_some_rows_is_listed_whole(&case());
}

#[test]
fn a_delete_frees_a_place_in_a_full_list() {
    testing::a_delete_frees_a_place_in_a_full_list(&case());
}

#[test]
fn other_filter_dialogs_have_no_preset_row() {
    testing::other_filter_dialogs_have_no_preset_row();
}
