//! #31492: Ctrl+click selects several rows of the Paragraph Styles panel, and Delete removes them together. The character
//! styles' tests cover the gestures the two panels share.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use photocraft_doc::text::ParagraphStyle;
use serde_json::json;

use crate::character_styles_multi_select_tests::{AppHarness, PARAGRAPH_TRASH as TRASH, agree, click_row, delete, enabled, harness, panel, picked, text};

fn names(h: &AppHarness) -> Vec<String> {
    h.state().session.active().unwrap().doc.text_styles.paragraph.iter().map(|d| d.name.clone()).collect()
}

#[test]
fn ctrl_click_selects_paragraph_styles_that_only_delete_acts_on() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("paragraphStyles");
    click_row(&mut h, "Loud", Modifiers::NONE);
    h.state_mut().run("type.setStyle", json!({"layer": layer, "align": "center"})).unwrap();
    h.run_steps(6);
    assert!(enabled(&h, Role::Button, "Clear Override"));
    let before = text(&h, layer);
    let loud = before.paragraphs[0].style.style_sheet;
    assert!(loud.is_some(), "a click applies the style");
    let history = h.state().session.active().unwrap().history.entries();
    click_row(&mut h, "Basic Paragraph", Modifiers::COMMAND);
    click_row(&mut h, "Plain", Modifiers::COMMAND);
    assert_eq!(picked(&h), ["Basic Paragraph", "Loud, overridden", "Plain"]);
    assert!(text(&h, layer) == before, "nothing applied");
    assert!(h.state().session.active().unwrap().history.entries() == history, "no history state");

    for name in ["Clear Override", "Create new style (from the selected type)", "Redefine style by current selection", "Duplicate style", "Style Options…"] {
        assert!(!enabled(&h, Role::Button, name), "{name}");
    }
    assert!(enabled(&h, Role::Button, TRASH));
    panel(&h).get_by_role_and_label(Role::Button, "Panel Menu").click();
    h.run_steps(12);
    for name in ["New Paragraph Style", "Redefine Style", "Duplicate Style", "Style Options…", "Clear Override"] {
        assert!(!enabled(&h, Role::MenuItem, name), "menu {name}");
    }
    h.get_by_role_and_label(Role::MenuItem, "Delete Style").click();
    h.run_steps(12);
    agree(&mut h);
    assert_eq!(names(&h), ["Quiet"]);
    assert_eq!(picked(&h), ["Basic Paragraph, overridden"], "the base style stays, the deleted rows no longer count");
    let after = text(&h, layer);
    assert_eq!(after.paragraphs[0].style, ParagraphStyle { style_sheet: None, ..before.paragraphs[0].style.clone() });
    assert_eq!(after.char_runs()[0].style, before.char_runs()[0].style, "the text keeps its look");

    click_row(&mut h, "Quiet", Modifiers::NONE);
    assert_eq!(picked(&h), ["Quiet, overridden"]);
    let quiet = text(&h, layer).paragraphs[0].style.style_sheet;
    assert!(quiet.is_some() && quiet != loud, "a plain click applies as before");
}

#[test]
fn a_paragraph_selection_does_not_carry_over_to_another_document() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("paragraphStyles");
    click_row(&mut h, "Loud", Modifiers::NONE);
    click_row(&mut h, "Plain", Modifiers::COMMAND);
    assert_eq!(picked(&h), ["Loud", "Plain"]);
    let ids = |h: &AppHarness| h.state().session.active().unwrap().doc.text_styles.paragraph.iter().map(|d| d.id).collect::<Vec<_>>();
    let first = ids(&h);
    let app = h.state_mut();
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    for name in ["One", "Two", "Three"] {
        app.run("type.paragraphStyle.new", json!({"name": name, "attrs": {"size": 20}, "fromSelection": false})).unwrap();
    }
    h.run_steps(8);
    assert_eq!(ids(&h), first, "both documents use the same style ids");
    assert!(picked(&h).is_empty(), "{:?}", picked(&h));
    assert!(!enabled(&h, Role::Button, TRASH), "nothing is selected here");
}

#[test]
fn a_second_delete_key_takes_no_style_that_is_not_selected() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for panel_id in ["characterStyles", "paragraphStyles"] {
        let (mut h, _) = harness(panel_id);
        click_row(&mut h, "Loud", Modifiers::NONE);
        delete(&mut h, true);
        assert!(h.ctx.memory(|m| m.focused()).is_some(), "{panel_id}: the list keeps the focus");
        delete(&mut h, true);
        for name in ["Quiet", "Plain"] {
            assert!(panel(&h).query_by_role_and_label(Role::ListItem, name).is_some(), "{panel_id}: {name}");
        }
        assert!(panel(&h).query_by_role_and_label(Role::ListItem, "Loud").is_none(), "{panel_id}");
    }
}

#[test]
fn delete_in_a_row_menu_opened_by_keyboard_takes_a_row_that_is_not_selected() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for panel_id in ["characterStyles", "paragraphStyles"] {
        let (mut h, _) = harness(panel_id);
        let count = |h: &AppHarness| panel(h).get_all_by_role(Role::ListItem).count();
        let rows = count(&h);
        click_row(&mut h, "Loud", Modifiers::NONE);
        delete(&mut h, true);
        h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
        h.run_steps(12);
        h.get_by_role_and_label(Role::MenuItem, "Delete Style").click();
        h.run_steps(12);
        agree(&mut h);
        assert_eq!(count(&h), rows - 2, "{panel_id}: the menu's row goes too");
    }
}

#[test]
fn shift_click_selects_no_range_of_paragraph_styles() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, _) = harness("paragraphStyles");
    click_row(&mut h, "Loud", Modifiers::NONE);
    click_row(&mut h, "Plain", Modifiers::SHIFT);
    assert_eq!(picked(&h), ["Plain"]);
}
