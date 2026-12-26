//! #31185: Escape in Edit › Puppet Warp cancels the session wherever the keyboard is, and leaves the document's
//! selection, pixels and history alone. An open pin menu, a running drag and a text field keep their own Escape.

use craft::ui::runtime::overlay;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;
use crate::canvas::testing::to_screen;
use crate::canvas_tool_menu::tests::right_click;
use crate::shortcut_dispatch::tests::tap;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app with an opaque block on the layer "Paint" and a selection inside it, Puppet Warp started from the
/// menu bar with a tool whose idle Escape deselects. With `from_layers` the layer's row was clicked first, so it has the
/// keyboard.
fn session(from_layers: bool) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.run("type.create", json!({"text": "cat", "x": 10, "y": 280})).unwrap();
        app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
        app.run("select.rect", json!({"x": 50, "y": 50, "width": 300, "height": 200})).unwrap();
        app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
        app.run("select.rect", json!({"x": 60, "y": 60, "width": 80, "height": 40})).unwrap();
        app.ui.tool = crate::state::Tool::RectMarquee;
        app
    });
    h.run_steps(6);
    if from_layers {
        let row = crate::layers_panel_nodes::row(&h, "Paint").center();
        crate::layers_panel_nodes::click(&mut h, row, Modifiers::NONE);
    }
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.puppetWarp", json!({})).unwrap();
    h.run_steps(6);
    assert!(h.state().distort.puppet.is_some());
    h
}

fn button(h: &mut H, at: [f64; 2], pressed: bool) {
    let pos = to_screen(h.state(), at);
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

/// Presses at `from` and moves to `to` with the button still down.
fn drag(h: &mut H, from: [f64; 2], to: [f64; 2]) {
    button(h, from, true);
    for t in [0.5, 1.0] {
        let at = [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t];
        let pos = to_screen(h.state(), at);
        h.event(Event::PointerMoved(pos));
        h.run_steps(2);
    }
}

/// Places a pin with a click.
fn place(h: &mut H, at: [f64; 2]) {
    button(h, at, true);
    button(h, at, false);
}

fn pins(h: &H) -> Vec<Pin> {
    h.state().distort.puppet.as_ref().expect("Puppet Warp is open").warp.pins().to_vec()
}

/// The document as Escape must leave it: the selection, the layers and the undo steps.
fn document(h: &H) -> (Arc<Document>, usize) {
    let st = h.state().session.active().unwrap();
    (st.doc.clone(), st.history.past_len())
}

/// One Escape ends the session and changes nothing in the document.
fn escape_cancels(h: &mut H, case: &str) {
    let (doc, past) = document(h);
    assert!(doc.selection.is_some());
    tap(h, Key::Escape, Modifiers::NONE);
    assert!(h.state().distort.puppet.is_none(), "{case}: Escape ends Puppet Warp");
    let (after, steps) = document(h);
    assert!(Arc::ptr_eq(&doc, &after), "{case}: the document, its selection included, is as it was");
    assert_eq!(steps, past, "{case}: no undo step");
}

#[test]
fn escape_cancels_with_no_pin() {
    for from_layers in [false, true] {
        escape_cancels(&mut session(from_layers), &format!("from the Layers panel: {from_layers}"));
    }
}

#[test]
fn escape_cancels_with_a_pin_placed() {
    let mut h = session(true);
    place(&mut h, [150.0, 150.0]);
    assert_eq!(pins(&h).len(), 1);
    escape_cancels(&mut h, "a pin placed");
}

#[test]
fn escape_cancels_with_a_pin_moved() {
    let mut h = session(false);
    place(&mut h, [150.0, 150.0]);
    place(&mut h, [250.0, 150.0]);
    let before = pins(&h);
    drag(&mut h, [250.0, 150.0], [280.0, 190.0]);
    button(&mut h, [280.0, 190.0], false);
    assert_ne!(pins(&h), before, "the pin moved");
    escape_cancels(&mut h, "a pin moved");
}

/// The keyboard went to a panel in the middle of the session.
#[test]
fn escape_cancels_after_a_click_in_a_panel() {
    let mut h = session(false);
    place(&mut h, [150.0, 150.0]);
    let row = crate::layers_panel_nodes::row(&h, "Paint").center();
    crate::layers_panel_nodes::click(&mut h, row, Modifiers::NONE);
    escape_cancels(&mut h, "the Layers row has the keyboard");
}

#[test]
fn a_second_escape_deselects_as_before() {
    let mut h = session(false);
    escape_cancels(&mut h, "the first");
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert!(document(&h).0.selection.is_none());
}

#[test]
fn escape_closes_an_open_pin_menu_first() {
    let mut h = session(true);
    place(&mut h, [150.0, 150.0]);
    let before = pins(&h);
    for at in [[150.0, 150.0], [250.0, 150.0]] {
        let pos = to_screen(h.state(), at);
        right_click(&mut h, pos, Modifiers::NONE);
        h.run_steps(4);
        assert!(menu_open(h.state()));
        tap(&mut h, Key::Escape, Modifiers::NONE);
        assert!(!menu_open(h.state()), "Escape closes the menu");
        assert_eq!(pins(&h), before, "and keeps the session and its pins");
        assert!(document(&h).0.selection.is_some(), "and the selection");
    }
    escape_cancels(&mut h, "the menu closed");
}

/// Escape in a running drag takes the drag back and keeps the session, for a placed pin and for a new one.
#[test]
fn escape_in_a_drag_ends_only_the_drag() {
    let mut h = session(false);
    place(&mut h, [150.0, 150.0]);
    let before = pins(&h);
    for from in [[150.0, 150.0], [250.0, 150.0]] {
        drag(&mut h, from, [from[0] + 20.0, 180.0]);
        assert_ne!(pins(&h), before, "the drag from {from:?} is running");
        tap(&mut h, Key::Escape, Modifiers::NONE);
        assert_eq!(pins(&h), before, "Escape takes the drag from {from:?} back");
        button(&mut h, [from[0] + 20.0, 180.0], false);
        assert_eq!(pins(&h), before, "and its release changes nothing");
        assert!(document(&h).0.selection.is_some());
    }
    escape_cancels(&mut h, "the drag over");
}

fn bar_control(h: &H, role: Role, label: &str) -> egui::Rect {
    let node = h.query_all_by_role(role).find(|n| n.accesskit_node().label().as_deref() == Some(label)).expect(label);
    node.focus();
    node.rect()
}

/// The first Escape leaves the Expansion field, as before; the next one ends the session, not the selection.
#[test]
fn a_text_field_of_the_options_bar_has_the_first_escape() {
    let mut h = session(false);
    bar_control(&h, Role::SpinButton, "Expansion");
    h.run_steps(4);
    assert!(h.ctx.text_edit_focused());
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().distort.puppet.is_some() && document(&h).0.selection.is_some(), "Escape only leaves the field");
    escape_cancels(&mut h, "the field left");
}

#[test]
fn a_check_of_the_options_bar_leaves_escape_to_the_session() {
    let mut h = session(false);
    bar_control(&h, Role::CheckBox, "Show Mesh");
    h.run_steps(4);
    escape_cancels(&mut h, "Show Mesh has the keyboard");
}

#[test]
fn an_open_list_of_the_options_bar_closes_first() {
    let mut h = session(false);
    let at = bar_control(&h, Role::ComboBox, "Mode").center();
    crate::layers_panel_nodes::click(&mut h, at, Modifiers::NONE);
    h.run_steps(4);
    let lists = |h: &H| overlay::open_popups(&h.ctx).len();
    assert_eq!(lists(&h), 1, "the Mode list is open");
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert_eq!(lists(&h), 0, "Escape closes the list");
    assert!(h.state().distort.puppet.is_some() && document(&h).0.selection.is_some(), "and nothing else");
    escape_cancels(&mut h, "the list closed");
}

/// Opens a window over the session with `command`, moves the keyboard with `focus` and presses Escape: the window, for
/// which `is_open` answers, closes and the session and the selection stay. The next Escape ends the session.
fn window_closes_first(command: &str, focus: impl Fn(&mut H), is_open: impl Fn(&PhotocraftApp) -> bool) {
    let mut h = session(false);
    place(&mut h, [150.0, 150.0]);
    let before = pins(&h);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(6);
    assert!(is_open(h.state()), "{command} opened its window");
    focus(&mut h);
    h.run_steps(4);
    assert!(is_open(h.state()) && !h.ctx.text_edit_focused(), "{command}: no text field has the keyboard");
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert!(!is_open(h.state()), "{command}: Escape closes the window");
    assert_eq!(pins(&h), before, "{command}: the session stays");
    assert!(document(&h).0.selection.is_some(), "{command}: so does the selection");
    escape_cancels(&mut h, command);
}

fn focus_control(h: &H, role: Role, label: &str) {
    h.query_all_by_role(role).rfind(|n| n.accesskit_node().label().as_deref() == Some(label)).expect(label).focus();
}

#[test]
fn the_keyboard_shortcuts_window_closes_first() {
    window_closes_first("edit.keyboardShortcuts", |h| focus_control(h, Role::Button, "Cancel"), crate::prefs_ui::shortcuts_open);
}

#[test]
fn find_and_replace_closes_first() {
    let command = crate::dialogs::find_replace_ui::COMMAND;
    window_closes_first(command, |h| focus_control(h, Role::CheckBox, "Forward"), crate::dialogs::find_replace_ui::is_open);
}

#[test]
fn match_font_closes_first() {
    window_closes_first(crate::dialogs::match_font_ui::COMMAND, |_| {}, crate::dialogs::match_font_ui::is_open);
}

/// The palette with the keyboard moved out of its search field by Tab.
#[test]
fn the_command_palette_closes_first() {
    window_closes_first("edit.search", |h| tap(h, Key::Tab, Modifiers::NONE), |app| app.ui.palette.open);
}
