//! #31556: the Paragraph Styles panel has four bottom buttons, all greyed without a document.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::character_styles_buttons_tests::{bottom_buttons, harness, panel};

const BUTTONS: [&str; 4] = ["Clear Override", "Update the paragraph style with the text's overrides", "Create a paragraph style", "Delete the paragraph style"];

#[test]
fn the_paragraph_styles_panel_has_four_bottom_buttons_greyed_without_a_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness("paragraphStyles");
    assert_eq!(bottom_buttons(&h), BUTTONS);
    // The panel still holds this selection after the document is closed.
    panel(&h).query_all_by_role(Role::ListItem).last().expect("the style Loud").click();
    h.run_steps(8);
    let greyed = |h: &_| BUTTONS.map(|name| panel(h).get_by_role_and_label(Role::Button, name).accesskit_node().is_disabled());
    assert_eq!(greyed(&h)[2..], [false, false], "New and Delete with a style selected");

    // Without a document the Home screen would hide the panel.
    h.state_mut().session.prefs.edit(|prefs| prefs.general.auto_show_home_screen = false);
    h.state_mut().run("file.close", json!({"save": false})).unwrap();
    h.run_steps(8);
    assert!(h.state().session.active().is_none());
    assert_eq!(greyed(&h), [true; 4]);
}
