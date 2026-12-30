//! #28365: with the Quick Mask row active, Delete Channel in the Channels panel menu leaves Quick Mask like the trash
//! button. With an alpha channel active it deletes that channel, and on the composite it stays greyed, as on a colour row
//! in Quick Mask. Out of Quick Mask one colour channel can be deleted (#15675).

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::QUICK_MASK;

type H = Harness<'static, Box<PhotocraftApp>>;

const DELETE: &str = "Delete Channel";

/// The issue's document in the whole app: 200 x 100 px, a Background and "Layer 1" (active), a selection 50,25-150,75,
/// with the Channels panel in front. `steps` run on it first.
fn harness(steps: &[(&str, Value)]) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Layer 1"})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    app.run("window.panel.channels", json!({"show": true})).unwrap();
    for (command, params) in steps {
        app.run(command, params.clone()).unwrap();
    }
    app_harness(app)
}

fn click(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    // The dock's popup shows a few passes after the request.
    h.run_steps(12);
}

/// Opens the Channels panel menu: where its Delete Channel row is and whether it is enabled.
fn open_menu(h: &mut H) -> (Pos2, bool) {
    let button = h.get_by_role_and_label(Role::TabPanel, "Channels").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(h, button);
    let row = h.get_by_role_and_label(Role::MenuItem, DELETE);
    (row.rect().center(), !row.accesskit_node().is_disabled())
}

fn quick_mask_on(h: &H) -> bool {
    h.state().session.active().unwrap().doc.quick_mask.is_some()
}

fn history(h: &H) -> Vec<String> {
    h.state().session.active().unwrap().history.entries().to_vec()
}

fn channels(h: &H) -> usize {
    h.state().session.active().unwrap().doc.channels.len()
}

fn selection_bounds(h: &mut H) -> Value {
    h.state_mut().run("document.inspect", json!({})).unwrap()["selectionBounds"].clone()
}

#[test]
fn delete_channel_on_the_quick_mask_row_leaves_quick_mask() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let bounds = selection_bounds(&mut harness(&[]));
    // The alpha channel is there to stay: Quick Mask is the active row.
    let mut h = harness(&[("channel.new", json!({})), ("channel.target", json!({"channel": "composite"})), (QUICK_MASK, json!({}))]);
    let before = history(&h);
    let (at, enabled) = open_menu(&mut h);
    assert!(enabled, "Delete Channel is enabled on the Quick Mask row");
    click(&mut h, at);
    assert!(!quick_mask_on(&h), "it leaves Quick Mask");
    assert!(crate::dialogs::alerts::alerts(h.state()).is_empty(), "without a question");
    let mut expected = before;
    expected.push("Exit Quick Mask".into());
    assert_eq!(history(&h), expected, "with one history state");
    assert_eq!(selection_bounds(&mut h), bounds, "the mask is the selection again");
    assert_eq!(channels(&h), 1, "the alpha channel stays");
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 2, "the layers stay");
}

#[test]
fn delete_channel_on_an_all_black_mask_warns_that_no_pixels_are_selected() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&[(QUICK_MASK, json!({})), ("edit.fill", json!({"color": "#000000"}))]);
    let (at, _) = open_menu(&mut h);
    click(&mut h, at);
    assert!(!quick_mask_on(&h), "it leaves Quick Mask");
    assert_eq!(crate::dialogs::alerts::alerts(h.state()).len(), 1, "the alert, as with the trash button");
}

#[test]
fn delete_channel_on_an_alpha_channel_in_quick_mask_deletes_that_channel() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = harness(&[("channel.new", json!({})), (QUICK_MASK, json!({})), ("channel.target", json!({"channel": 0}))]);
    assert_eq!(channels(&h), 1);
    let (at, enabled) = open_menu(&mut h);
    assert!(enabled, "Delete Channel is enabled on the alpha row");
    click(&mut h, at);
    assert_eq!(channels(&h), 0, "the alpha channel is gone");
    assert!(quick_mask_on(&h), "the document stays in Quick Mask");
}

#[test]
fn delete_channel_stays_greyed_on_the_composite_and_on_a_colour_row_in_quick_mask() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let red = ("channel.target", json!({"channel": {"color": 0}}));
    for (row, steps) in [("RGB", vec![]), ("Red in Quick Mask", vec![(QUICK_MASK, json!({})), red])] {
        assert!(!open_menu(&mut harness(&steps)).1, "Delete Channel is greyed with {row} active");
    }
}
