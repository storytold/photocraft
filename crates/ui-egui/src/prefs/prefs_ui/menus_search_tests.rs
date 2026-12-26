//! #14339: Edit › Menus… has a Search field on the Menus tab: each space-separated word must occur in the item's full
//! path (menu, submenus, item), in any order; case is ignored unless Match Case, off when the tab opens, is ticked.

use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};

use super::shortcut_capture_tests::harness;
use super::shortcuts::MenusSearch;
use crate::PhotocraftApp;

/// The full paths of the menu items the Menus tab lists for `text`.
fn found(app: &PhotocraftApp, text: &str, match_case: bool) -> Vec<String> {
    let search = MenusSearch { text: text.into(), match_case };
    crate::menus::base_rows(app)
        .iter()
        .filter(|row| row.label != "---" && search.finds(row))
        .map(|row| format!("{} › {}", row.path.join(" › "), row.label))
        .collect()
}

fn has(found: &[String], item: &str) -> bool {
    found.iter().any(|path| path == item)
}

#[test]
fn words_match_in_any_order_over_the_full_path() {
    let h = harness();
    for text in ["layer via", "via layer"] {
        let hits = found(h.state(), text, false);
        for item in ["Layer › New › Layer Via Copy", "Layer › New › Layer Via Cut", "Layer › Smart Objects › New Smart Object via Copy"] {
            assert!(has(&hits, item), "{text:?} finds {item}: {hits:?}");
        }
        assert!(!has(&hits, "Edit › Fade…"), "{text:?}");
    }
    assert!(has(&found(h.state(), "edit fade", false), "Edit › Fade…"), "a word of the menu and one of the item");
    // A command id is not searched: "smartObjects" is only in the ids.
    assert!(found(h.state(), "smartObjects", true).is_empty());
}

#[test]
fn match_case_needs_the_exact_case() {
    let h = harness();
    let lower = found(h.state(), "layer via", true);
    assert!(!has(&lower, "Layer › New › Layer Via Copy"), "\"layer\" is written \"Layer\" there: {lower:?}");
    let exact = found(h.state(), "Layer Via", true);
    assert!(has(&exact, "Layer › New › Layer Via Copy") && has(&exact, "Layer › New › Layer Via Cut"), "{exact:?}");
    assert!(!has(&exact, "Layer › Smart Objects › New Smart Object via Copy"), "its \"via\" is lower case");
}

#[test]
fn localized_words_follow_the_search_language_without_changing_english_fallback() {
    const CATALOG: &str = "\tLayer\tIŞIK\n\tLayer Via Copy\tİŞLEM\n\tImage\tGÖRÜNTÜ\n\tLoad Multiple DICOM Files…\tÇoklu DICOM Yükle…\n";
    let h = harness();
    let item = "Layer › New › Layer Via Copy";
    for code in ["tr", "az"] {
        let lang = crate::i18n::fixture_lang(code, CATALOG);
        let _language = crate::i18n::language_scope(lang);
        assert!(has(&found(h.state(), "ışık işlem", false), item), "{code}: local case folding");
        assert!(has(&found(h.state(), "LAYER VIA COPY", false), item), "{code}: English case folding");
        assert!(!has(&found(h.state(), "işik işlem", false), item), "{code}: dotted and dotless I stay distinct");
        assert!(!has(&found(h.state(), "ışık işlem", true), item), "{code}: Match Case still applies");
        assert!(has(&found(h.state(), "IŞIK İŞLEM", true), item), "{code}: Match Case finds the exact letters");
        // "Image Size…" has no translation here, so its row shows "GÖRÜNTÜ › Image Size…".
        assert!(has(&found(h.state(), "görüntü image", false), "Image › Image Size…"), "{code}: an English part keeps the English I");
        assert!(!has(&found(h.state(), "ımage", false), "Image › Image Size…"), "{code}: an English part has no dotless I");
        for text in ["çoklu dicom", "ÇOKLU DİCOM"] {
            let dicom = "File › Scripts › Load Multiple DICOM Files…";
            assert!(has(&found(h.state(), text, false), dicom), "{code}: {text:?} finds the English name kept in a translation");
        }
    }
}

#[test]
fn a_stem_finds_a_word_that_goes_on_with_a_combining_mark() {
    let h = harness();
    // A Hindi vowel sign and the Thai mark that silences a letter are combining characters.
    for (code, catalog, stem) in [("hi", "\tLayer\tपरतें\n", "परत"), ("th", "\tLayer\tเลเยอร์\n", "เลเยอร")] {
        let _language = crate::i18n::language_scope(crate::i18n::fixture_lang(code, catalog));
        assert!(has(&found(h.state(), stem, false), "Layer › New › Layer Via Copy"), "{code}");
    }
}

/// The Menus tab's Search field.
///
/// The framework names the field twice (its own node and the editor's, which carries the placeholder): the one with the
/// placeholder is the field.
fn search_field<'h>(h: &'h Harness<'_, Box<PhotocraftApp>>) -> Node<'h> {
    let inputs = move || h.query_all_by_label("Search").filter(|n| matches!(n.accesskit_node().role(), Role::TextInput | Role::SearchInput));
    inputs().find(|n| n.accesskit_node().placeholder().is_some()).or_else(|| inputs().next()).expect("the Search field")
}

#[test]
fn the_menus_tab_searches_as_you_type_with_match_case_off() {
    let mut h = harness();
    crate::prefs_ui::open_shortcuts(h.state_mut(), 1);
    h.run_steps(2);
    let placeholder = |node: &Node<'_>| node.accesskit_node().placeholder().map(str::to_owned);
    let fields = || h.query_all_by_role(Role::TextInput).chain(h.query_all_by_role(Role::SearchInput));
    assert!(fields().any(|node| placeholder(&node).as_deref() == Some("Search in Application Menus")), "the field carries the placeholder");
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Match Case").accesskit_node().toggled(), Some(Toggled::False));
    search_field(&h).click();
    h.run_steps(1);
    search_field(&h).type_text("via layer");
    h.run_steps(3);
    assert!(h.query_all_by_label_contains("Layer Via Copy").next().is_some());
    assert!(h.query_all_by_label_contains("Fade").next().is_none(), "the list is filtered");
}
