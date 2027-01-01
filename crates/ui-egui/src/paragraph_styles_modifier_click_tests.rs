//! #31493: with a type layer active, Shift+click and Alt+click on a row of the Paragraph Styles panel apply the style as a
//! click does and keep the local attributes.

use egui::Modifiers;

use crate::character_styles_modifier_click_tests::{click_row, harness, history, text};

#[test]
fn shift_click_and_alt_click_apply_the_style_as_a_click_does() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let after = |mods| {
        let (mut h, layer) = harness("paragraphStyles");
        let (before, states) = (text(&h, layer), history(&h));
        click_row(&mut h, "Quiet", mods);
        let now = text(&h, layer);
        assert_ne!(now.paragraph_runs()[0].style.style_sheet, before.paragraph_runs()[0].style.style_sheet, "the style is applied: {mods:?}");
        assert_eq!(now.char_runs()[0].style.size_pt, before.char_runs()[0].style.size_pt, "the local size stays: {mods:?}");
        assert_eq!(history(&h), states + 1, "one state: {mods:?}");
        now
    };
    let click = after(Modifiers::NONE);
    for mods in [Modifiers::SHIFT, Modifiers::ALT] {
        assert!(after(mods) == click, "as a click: {mods:?}");
    }
}

#[test]
fn alt_click_in_a_text_edit_still_clears_the_overrides() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let (mut h, layer) = harness("paragraphStyles");
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.text_edit.is_some(), "a text edit runs");
    let before = text(&h, layer);
    click_row(&mut h, "Quiet", Modifiers::ALT);
    let after = text(&h, layer);
    assert_ne!(after.paragraph_runs()[0].style.style_sheet, before.paragraph_runs()[0].style.style_sheet, "the style is applied");
    assert_eq!(after.char_runs()[0].style.size_pt, 8.0, "the size of the style Quiet counts");
}
