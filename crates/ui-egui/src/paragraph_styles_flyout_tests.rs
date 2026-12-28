//! #31500: the Paragraph Styles panel menu has the reference application's entries in its order, and none that does
//! nothing.

use craft::behavior::Selection;
use craft::ui::menu::PanelRow;
use serde_json::json;

use crate::character_styles_flyout_tests::{LOAD, SAVE, entries, harness, open_menu, pick, styles};

const PANEL: &str = "paragraphStyles";
/// The panel's own entries, in order.
const ENTRIES: [&str; 9] =
    ["New Paragraph Style", "Style Options…", "Duplicate Style", "Delete Style", "Redefine Style", "Load Paragraph Styles…", "Clear Override", LOAD, SAVE];

#[test]
fn the_entries_come_in_order_and_are_greyed_without_a_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(PANEL, false);
    let rows = crate::panels::panel_docking::customized_rows(h.state(), PANEL);
    let groups: Vec<usize> = rows.split(|row| matches!(row, PanelRow::Separator)).map(<[_]>::len).collect();
    assert_eq!(groups, [2, 4, 1, 2], "a separator between the groups");
    open_menu(&mut h);
    let shown = entries(&h, ENTRIES[0]);
    let (own, docks) = shown.split_at(ENTRIES.len());
    assert_eq!(own, ENTRIES.map(|label| (label.to_owned(), false)));
    assert!(docks.contains(&("Close".to_owned(), true)), "{docks:?}");
    assert!(!docks.iter().any(|(label, _)| label == "Select All Unused"));
}

/// The Character Styles menu greys the same two commands while several of its styles are selected.
#[test]
fn with_a_document_the_entries_work_whatever_is_selected_in_the_character_styles_panel() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(PANEL, true);
    let style = h.state_mut().run("type.paragraphStyle.new", json!({"name": "Body", "fromSelection": false})).unwrap();
    h.state_mut().run("type.paragraphStyle.apply", json!({"id": style["id"]})).unwrap();
    h.state_mut().ui.type_panels.style_selection[0] = Selection::new(vec![0, 1], Some(0), Some(0));
    h.run_steps(4);
    open_menu(&mut h);
    let own = entries(&h, ENTRIES[0])[..ENTRIES.len()].to_vec();
    // Clear Override needs an override.
    assert!(own.iter().all(|(label, enabled)| *enabled || label == "Clear Override"), "a named style is in use: {own:?}");
    h.key_press(egui::Key::Escape);
    h.run_steps(6);
    pick(&mut h, SAVE);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    // Load adds the saved styles to a document that has type.
    h.state_mut().run("file.new", json!({"width": 64, "height": 64})).unwrap();
    h.state_mut().run("type.create", json!({"text": "Abc", "x": 4, "y": 32, "size": 12})).unwrap();
    h.run_steps(6);
    assert!(styles(&h).is_empty());
    pick(&mut h, LOAD);
    assert_eq!(styles(&h), ["Loud"]);
}
