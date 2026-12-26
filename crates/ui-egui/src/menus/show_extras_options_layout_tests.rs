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
    for text in ["the checked items", "Unchecked items"] {
        let rect = h.get_by_label_contains(text).rect();
        assert!(rect.bottom() <= first[0].top(), "`{text}` is above the boxes: {rect:?}");
    }
    let buttons = ["OK", "Cancel"];
    for button in buttons {
        let rect = h.get_by_role_and_label(Role::Button, button).rect();
        assert!(rects.iter().all(|check| check.bottom() <= rect.top()), "{button} is below the boxes: {rect:?}");
    }

    h.get_by_role_and_label(Role::CheckBox, labels[0]).focus();
    h.run_steps(2);
    for label in labels {
        assert!(h.get_by_role_and_label(Role::CheckBox, label).is_focused(), "Tab reaches {label} in its turn");
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
    }
    assert!(buttons.iter().any(|button| h.get_by_role_and_label(Role::Button, button).is_focused()), "Tab goes on to the buttons");

    // A box of each column changes its own item in the choice OK applies, and no other.
    let mut expected = serde_json::to_value(h.state().ui.view.in_extras).unwrap();
    for (key, label) in [extras_options()[1], extras_options()[labels.len() - 1]] {
        expected[key] = json!(!expected[key].as_bool().unwrap());
        h.get_by_role_and_label(Role::CheckBox, label).click();
        h.run_steps(3);
    }
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
    h.run_steps(3);
    assert_eq!(serde_json::to_value(h.state().ui.view.in_extras).unwrap(), expected);
}
