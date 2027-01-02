//! #31459: after a button of the docked Paragraph panel is clicked during a text edit, the keys go on reaching the text,
//! also while the flyout of a collapsed column stands open beside it.

use egui::accesskit::Toggled;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::keyboard_return_tests::{H, assert_m_replaced_the_selection, click_at, editing_in};
use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::tap;

/// The centre of the Paragraph panel's Bulleted list button and whether it is pressed. The Properties page of the edited
/// layer has the same button (#31511); the panel stands in the column at the window's start.
fn bulleted(h: &H) -> (egui::Pos2, bool) {
    let button = h.query_all_by_label("Bulleted list").min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("the panel's button");
    (button.rect().center(), button.accesskit_node().toggled() == Some(Toggled::True))
}

#[test]
fn keys_after_a_paragraph_panel_click_go_to_the_text_beside_an_open_flyout() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    for (command, params) in [
        ("window.panel.paragraph", json!({"show": true})),
        // In a column of its own, tall enough to show the list buttons at the panel's foot.
        ("window.panel.dock", json!({"panel": "paragraph", "side": "start"})),
        ("window.panel.history", json!({"show": true})),
    ] {
        crate::menus::invoke(&mut app, &ctx, command, params).unwrap();
    }
    let mut h = editing_in(app);
    let flyout = |h: &H| h.state().ui.flyout.as_deref() == Some("history");
    assert!(flyout(&h), "History is open as a flyout");

    let (list, _) = bulleted(&h);
    click_at(&mut h, list);
    h.run_steps(2);
    assert!(bulleted(&h).1, "the click pressed the button");
    assert_m_replaced_the_selection(&mut h, "Bulleted list");
    tap(&mut h, Key::Enter, Modifiers::COMMAND);
    assert!(h.state().ui.text_edit.is_none(), "Ctrl+Enter commits");
    assert!(flyout(&h), "the flyout stays open");
}
