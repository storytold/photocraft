//! Edit › Keyboard Shortcuts and Menus, Menus tab: Search matches its space-separated words in any
//! order over each item's full menu path, and Match Case asks for the exact case.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::super::shortcut_capture_tests::harness;
use crate::PhotocraftApp;

const PLACEHOLDER: &str = "Search in Application Menus";

fn menus_dialog() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness();
    crate::prefs_ui::open_shortcuts(h.state_mut(), 1);
    h.run_steps(4);
    h
}

fn search_field<'h>(h: &'h Harness<'_, Box<PhotocraftApp>>) -> egui_kittest::Node<'h> {
    h.query_all_by_label("Search").find(|n| matches!(n.accesskit_node().role(), Role::TextInput | Role::SearchInput)).expect("the Menus Search field")
}

fn search(h: &mut Harness<'_, Box<PhotocraftApp>>, text: &str) {
    search_field(h).click();
    h.run_steps(1);
    search_field(h).type_text(text);
    h.run_steps(3);
}

fn has_item(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

#[test]
fn menus_search_matches_words_in_any_order_over_full_path() {
    let mut h = menus_dialog();
    search(&mut h, "layer via");
    assert!(has_item(&h, "Layer › New › Layer Via Copy"));
    assert!(has_item(&h, "Layer › New › Layer Via Cut"));
    assert!(has_item(&h, "Layer › Smart Objects › New Smart Object via Copy"));

    let mut h = menus_dialog();
    assert!(h.query_all_by_role(Role::TextInput).chain(h.query_all_by_role(Role::SearchInput)).any(|n| n.accesskit_node().placeholder() == Some(PLACEHOLDER)));
    search(&mut h, "via layer");
    assert!(has_item(&h, "Layer › New › Layer Via Copy"));
    assert!(has_item(&h, "Layer › New › Layer Via Cut"));
    assert!(has_item(&h, "Layer › Smart Objects › New Smart Object via Copy"));
    assert!(!has_item(&h, "Edit › Fade…"));
}

#[test]
fn menus_search_match_case_filters_exact_case_only() {
    let mut h = menus_dialog();
    search(&mut h, "layer via");
    assert!(has_item(&h, "Layer › New › Layer Via Copy"));
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Match Case").accesskit_node().toggled(), Some(Toggled::False));

    h.get_by_role_and_label(Role::CheckBox, "Match Case").click();
    h.run_steps(3);
    assert!(!has_item(&h, "Layer › New › Layer Via Copy"), "ticked, lower-case \"layer\" no longer finds Layer Via Copy");
}

/// The Keyboard Shortcuts tab keeps its own Search placeholder: the Menus tab's one and its Match Case box don't
/// show there, so the dialog has one Match Case box (the framework's, #14317).
#[test]
fn keyboard_shortcuts_tab_keeps_original_placeholder_and_has_no_match_case() {
    let mut h = harness();
    crate::prefs_ui::open_shortcuts(h.state_mut(), 0);
    h.run_steps(4);

    let inputs = || h.query_all_by_role(Role::TextInput).chain(h.query_all_by_role(Role::SearchInput));
    assert!(!inputs().any(|n| n.accesskit_node().placeholder() == Some(PLACEHOLDER)));
    assert_eq!(h.query_all_by_role_and_label(Role::CheckBox, "Match Case").count(), 1, "only the framework's box");
}
