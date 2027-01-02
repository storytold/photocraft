//! #30309: Flame's dialog has the preview beside the fields, the fields on a Basic and an Advanced tab in the
//! reference application's order, and a visible Reset button. The cases are shared with the other filter that has
//! the layout (`filter_dialog::render_layout::testing`).

#![cfg(not(target_arch = "wasm32"))]

use serde_json::json;

use super::testing::{self, Case};

fn case() -> Case {
    Case {
        command: "filter.render.flame",
        basic: &["flameType", "length", "randomizeLength", "width", "angle", "interval", "adjustIntervalForLoops", "useCustomColor", "color", "quality"],
        // Arrangement (#30279) will stand before Seed; Seed, Path and New Layer are our own and come last.
        advanced: &[
            "turbulent",
            "jag",
            "opacity",
            "flameLines",
            "flameBottomAlignment",
            "flameStyle",
            "flameShape",
            "randomizeShapes",
            "seed",
            "path",
            "newLayer",
        ],
        own: &["path", "newLayer"],
        edits: [("length", json!(300)), ("turbulent", json!(60))],
    }
}

#[test]
fn the_fields_stand_on_basic_and_advanced_tabs_in_the_reference_order() {
    testing::the_fields_stand_on_basic_and_advanced_tabs_in_the_reference_order(&case());
}

#[test]
fn the_preview_stands_beside_the_fields_and_nothing_scrolls() {
    testing::the_preview_stands_beside_the_fields_and_nothing_scrolls(&case());
}

#[test]
fn the_reset_button_restores_both_tabs_and_keeps_the_dialog_open() {
    testing::the_reset_button_restores_both_tabs_and_keeps_the_dialog_open(&case());
}

#[test]
fn alt_cancel_resets_both_tabs_and_shows_basic() {
    testing::alt_cancel_resets_both_tabs_and_shows_basic(&case());
}

#[test]
fn the_dialog_reopens_on_basic() {
    testing::the_dialog_reopens_on_basic(&case());
}

#[test]
fn our_own_rows_stay_reachable() {
    testing::our_own_rows_stay_reachable(&case());
}

#[test]
fn values_survive_switching_tabs_and_ok_sends_both() {
    testing::values_survive_switching_tabs_and_ok_sends_both(&case());
}

#[test]
fn the_tabs_and_reset_work_by_keyboard_and_have_names() {
    testing::the_tabs_and_reset_work_by_keyboard_and_have_names(&case());
}

#[test]
fn a_missing_or_unknown_row_does_not_panic() {
    testing::a_missing_or_unknown_row_does_not_panic(&case());
}

#[test]
fn other_filter_dialogs_keep_their_layout() {
    testing::other_filter_dialogs_keep_their_layout();
}
