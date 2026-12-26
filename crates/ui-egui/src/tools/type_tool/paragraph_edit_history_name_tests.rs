//! #31465: a Paragraph panel change made in a text edit is part of its one "Edit Type Layer" state, also when it opens
//! that state. With the layer selected and no edit open it is "Set Paragraph Style".

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::app::framework::BuildApp;
use crate::state::Tool;
use crate::type_tool::vertical_align_buttons_tests::new_app;

/// The history states a click on the panel's `button` adds: in an edit with the caret and anchor `edit`, committed after
/// the click, or on the selected layer.
fn states_added(button: &str, edit: Option<(usize, usize)>) -> Vec<String> {
    let mut app = new_app(if edit.is_some() { Tool::Type } else { Tool::Move });
    app.run("type.create", json!({"text": "One\nTwo\nThree", "x": 300, "y": 80})).unwrap();
    let before = app.session.active().unwrap().history.entries().len();
    if let Some((caret, anchor)) = edit {
        let ctx = crate::canvas::testing::ctx(&mut app);
        crate::type_tool::edit_active(&mut app, &ctx).unwrap();
        let ed = app.ui.text_edit.as_mut().unwrap();
        (ed.caret, ed.anchor) = (caret, anchor);
    }
    let mut h = Harness::builder().with_size(egui::vec2(440.0, 600.0)).build_app(|ui, app| crate::type_tool::character_panel(app, ui, true), app);
    h.run_steps(4);
    h.get_by_label(button).click();
    h.run_steps(3);
    crate::type_tool::commit(h.state_mut());
    h.state().session.active().unwrap().history.entries().split_off(before)
}

#[test]
fn a_paragraph_change_in_an_edit_is_edit_type_layer() {
    assert_eq!(states_added("Right align text", Some((5, 5))), ["Edit Type Layer"]);
    // The list buttons send a bare caret and a selection on two ways.
    assert_eq!(states_added("Bulleted list", Some((5, 5))), ["Edit Type Layer"]);
    assert_eq!(states_added("Bulleted list", Some((5, 1))), ["Edit Type Layer"]);
    assert_eq!(states_added("Right align text", None), ["Set Paragraph Style"], "no edit open");
}
