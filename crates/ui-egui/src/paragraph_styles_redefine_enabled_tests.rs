//! #31494: Redefine in the Paragraph Styles panel: the button asks for a named style with overrides, the panel menu for a
//! named style.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::character_styles_redefine_tests::{REDEFINE, edit, harness, offered, panel, run};

#[test]
fn the_redefine_button_needs_a_named_paragraph_style_with_overrides() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("paragraphStyle");
    assert_eq!(offered(&mut h), (false, true), "a type layer without overrides");
    edit(&mut h);
    assert_eq!(offered(&mut h), (false, true), "a text edit without overrides");
    run(&mut h, "type.setStyle", json!({"layer": layer, "size": 30}));
    assert_eq!(offered(&mut h), (true, true), "a text edit with a local size");
    assert!(h.state().ui.text_edit.is_some(), "the panel menu keeps the edit open");
    let text = h.state_mut().ui.text_edit.as_mut().unwrap();
    text.anchor = text.caret;
    h.run_steps(6);
    assert_eq!(offered(&mut h), (true, true), "a bare caret in text with a local size");
    crate::type_tool::commit(h.state_mut());
    h.run_steps(6);
    assert_eq!(offered(&mut h), (true, true), "a type layer with a local size");

    panel(&h).get_by_role_and_label(Role::Button, REDEFINE).click();
    h.run_steps(6);
    assert_eq!(offered(&mut h), (false, true), "Redefine took the size into the style");
    let style = &h.state().session.active().unwrap().doc.text_styles.paragraph[0];
    assert_eq!(style.char_attrs.get("size_pt"), Some(&json!(30.0)));

    run(&mut h, "type.paragraphStyle.apply", json!({"id": 0, "layer": layer, "clearOverrides": true}));
    assert_eq!(offered(&mut h), (false, false), "Basic Paragraph without overrides");
    run(&mut h, "type.setStyle", json!({"layer": layer, "size": 50}));
    assert_eq!(offered(&mut h), (false, false), "Basic Paragraph with overrides");
    for button in ["Style Options…", "Duplicate style"] {
        assert!(!panel(&h).get_by_role_and_label(Role::Button, button).accesskit_node().is_disabled(), "{button} stays for Basic Paragraph");
    }
}
