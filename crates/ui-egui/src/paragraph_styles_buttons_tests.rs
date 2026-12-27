//! #31556: the Paragraph Styles panel has four bottom buttons, all greyed without a document.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::text_styles::ParagraphStyleDef;
use serde_json::{Value, json};

use crate::character_styles_buttons_tests::{AppHarness, bottom_buttons, click, harness, panel, pick};

const BUTTONS: [&str; 4] = ["Clear Override", "Update the paragraph style with the text's overrides", "Create a paragraph style", "Delete the paragraph style"];

/// The panel over text in the style "Loud" that is centred, which the style is not.
fn centred() -> AppHarness {
    let mut h = harness("paragraphStyles");
    h.state_mut().run("type.setStyle", json!({"align": "center"})).unwrap();
    h.run_steps(8);
    h
}

fn styles(h: &AppHarness) -> &[ParagraphStyleDef] {
    &h.state().session.active().unwrap().doc.text_styles.paragraph
}

/// The text's paragraph style, and whether the text overrides it.
fn current(h: &mut AppHarness) -> (Option<u64>, Option<bool>) {
    let list = h.state_mut().run("type.paragraphStyle.list", json!({})).unwrap();
    (list["current"]["paragraph"].as_u64(), list["current"]["paragraphOverride"].as_bool())
}

#[test]
fn the_paragraph_styles_panel_has_four_bottom_buttons_greyed_without_a_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = centred();
    assert_eq!(bottom_buttons(&h), BUTTONS);
    panel(&h).query_all_by_role(Role::ListItem).last().expect("the style Loud").click();
    h.run_steps(8);
    let greyed = |h: &_| BUTTONS.map(|name| panel(h).get_by_role_and_label(Role::Button, name).accesskit_node().is_disabled());
    assert_eq!(greyed(&h), [false; 4], "with a document and a style selected");

    // Without a document the Home screen would hide the panel.
    h.state_mut().session.prefs.edit(|prefs| prefs.general.auto_show_home_screen = false);
    h.state_mut().run("file.close", json!({"save": false})).unwrap();
    h.run_steps(8);
    assert!(h.state().session.active().is_none());
    assert!(h.state().ui.type_panels.style_selection[1].lead.is_some(), "the panel still holds the closed document's selection");
    assert_eq!(greyed(&h), [true; 4]);
}

#[test]
fn clear_override_and_redefine_run_the_paragraph_commands() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = centred();
    let loud = Some(u64::from(styles(&h)[0].id));
    assert_eq!(current(&mut h), (loud, Some(true)));
    click(&mut h, BUTTONS[0]);
    assert_eq!(current(&mut h), (loud, Some(false)), "Clear Override");
    assert_eq!(styles(&h)[0].para_attrs.get("align"), None, "the style keeps its alignment");

    let mut h = centred();
    click(&mut h, BUTTONS[1]);
    assert_eq!(current(&mut h), (loud, Some(false)), "Redefine");
    assert_eq!(styles(&h)[0].para_attrs.get("align").and_then(Value::as_str), Some("Center"), "the style takes the text's alignment");
}

#[test]
fn both_menus_still_open_style_options_and_duplicate_a_paragraph_style() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for row in [false, true] {
        let mut h = centred();
        pick(&mut h, row, "Style Options…");
        assert_eq!(h.state().ui.type_panels.options, Some((true, styles(&h)[0].id)), "row menu: {row}");
        let mut h = centred();
        pick(&mut h, row, "Duplicate Style");
        let [loud, copy] = styles(&h) else { panic!("one more style, row menu: {row}") };
        assert_eq!((&copy.char_attrs, &copy.para_attrs), (&loud.char_attrs, &loud.para_attrs), "row menu: {row}");
    }
}
