//! #31970: Show Extras Options says what its boxes do and shows them in two columns, the first one filled first.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::{EXTRAS_OPTIONS, extras_options};
use crate::PhotocraftApp;
use crate::warp_text_dialog_tests::harness;

#[test]
fn the_boxes_stand_in_two_columns_under_the_text_and_tab_goes_down_each() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, EXTRAS_OPTIONS, json!({})).unwrap();
    let id = app.framework.dialogs.open_dialogs().last().expect("the dialog is open").id;
    let mut h = harness(app);

    let labels = extras_options().map(|(_, label)| label);
    let rects = labels.map(|label| h.get_by_role_and_label(Role::CheckBox, label).rect());
    let (first, second) = rects.split_at(7);
    for column in [first, second] {
        assert!(column.windows(2).all(|pair| pair[0].bottom() <= pair[1].top() && (pair[0].left() - pair[1].left()).abs() < 1.0), "{column:?}");
    }
    assert!(first.iter().all(|left| left.right() < second[0].left()), "the columns stand side by side: {rects:?}");
    assert!((first[0].top() - second[0].top()).abs() < 1.0, "the shorter column starts at the top: {rects:?}");
    let text = h.get_by_label_contains("the checked items").rect();
    assert!(text.bottom() <= first[0].top(), "the text is above the boxes: {text:?}");

    h.get_by_role_and_label(Role::CheckBox, labels[0]).focus();
    h.run_steps(2);
    for label in labels {
        assert!(h.get_by_role_and_label(Role::CheckBox, label).is_focused(), "Tab reaches {label} in its turn");
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
    }

    // A box changes the choice OK applies.
    let before = h.state().ui.view.in_extras;
    h.get_by_role_and_label(Role::CheckBox, "Notes").click();
    h.run_steps(3);
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
    h.run_steps(3);
    let after = h.state().ui.view.in_extras;
    assert_eq!((after.notes, after.count), (!before.notes, before.count));
}
