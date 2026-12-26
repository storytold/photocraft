//! #27162: with the Gradient tool, a second Enter closes the preset picker the first one opened. It does not reach the
//! picker's options button, which gets the focus as the picker opens, so no menu opens and no preset is added. The keys
//! go through the whole app, with the picker drawn between two presses.

use craft::behavior::kurbo::Point;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const NONE: Modifiers = Modifiers::NONE;
const GEAR: &str = "Gradient Options";
const NEW: &str = "New Gradient Preset…";

/// The whole app over a new document with the Gradient tool, the pointer on the canvas; returns where it is.
fn window(classic: bool) -> (H, Pos2) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = classic;
    let mut h = app_harness(app);
    let at = crate::canvas::testing::view(h.state()).expect("the canvas shows the document").to_screen(Point::new(120.0, 90.0));
    h.event(Event::PointerMoved(at));
    h.run_steps(3);
    (h, at)
}

fn picker(h: &H) -> Option<Pos2> {
    crate::gradient_ui::enter_picker::opened_at(h.state())
}

fn enter(h: &mut H) {
    tap(h, Key::Enter, NONE);
    h.run_steps(3);
}

fn presets(h: &mut H) -> Value {
    h.state_mut().run("gradient.presets.list", json!({})).unwrap()
}

fn history(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// Whether the picker's options menu is open.
fn menu_open(h: &H) -> bool {
    h.query_all_by_label(NEW).any(|node| node.accesskit_node().role() == Role::MenuItem)
}

#[test]
fn a_second_enter_closes_the_drawn_picker() {
    for classic in [false, true] {
        let (mut h, at) = window(classic);
        let (list, steps) = (presets(&mut h), history(&h));
        enter(&mut h);
        assert_eq!(picker(&h), Some(at), "classic {classic}: the first Enter opens it at the pointer");
        assert_eq!(h.query_all_by_label(GEAR).count(), 1, "classic {classic}: the picker is drawn");
        enter(&mut h);
        assert_eq!(picker(&h), None, "classic {classic}: the second Enter closes it");
        assert!(!menu_open(&h) && h.query_by_label(GEAR).is_none(), "classic {classic}: nothing of it stays open");
        assert_eq!((presets(&mut h), history(&h)), (list, steps), "classic {classic}: no preset, no History state");
    }
}

#[test]
fn repeated_enters_only_open_and_close_the_picker() {
    let (mut h, at) = window(false);
    let list = presets(&mut h);
    for press in 1..=7 {
        enter(&mut h);
        assert_eq!(picker(&h), (press % 2 == 1).then_some(at), "Enter {press}");
        assert!(!menu_open(&h), "Enter {press}: no menu");
    }
    assert_eq!(presets(&mut h), list, "no preset was added");
}

#[test]
fn an_enter_held_after_closing_the_picker_does_not_reopen_it() {
    let (mut h, _) = window(false);
    enter(&mut h);
    let key = |pressed, repeat| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat, modifiers: NONE };
    h.event(key(true, false));
    h.run_steps(2);
    for _ in 0..4 {
        h.event(key(true, true));
        h.run_steps(2);
    }
    assert_eq!(picker(&h), None, "still closed while the key is held");
    h.event(key(false, false));
    h.run_steps(3);
    assert_eq!(picker(&h), None, "and after its release");
    enter(&mut h);
    assert!(picker(&h).is_some(), "a new press opens it");
}

#[test]
fn enter_after_opening_the_options_menu_by_hand_still_runs_the_menu() {
    let (mut h, _) = window(false);
    enter(&mut h);
    h.get_by_label(GEAR).click();
    h.run_steps(4);
    assert!(menu_open(&h) && picker(&h).is_some(), "a click on the button opens its menu over the picker");
    tap(&mut h, Key::ArrowDown, NONE);
    enter(&mut h);
    assert!(!menu_open(&h), "Enter runs the menu's row");
    assert!(picker(&h).is_some(), "the picker behind it does not take the key");
}

#[test]
fn enter_in_the_pickers_name_field_commits_the_name() {
    let (mut h, _) = window(false);
    enter(&mut h);
    // A new preset is the selected one, which Rename opens a field for.
    for row in [NEW, "Rename Gradient…"] {
        h.get_by_label(GEAR).click();
        h.run_steps(4);
        h.query_all_by_label(row).find(|node| node.accesskit_node().role() == Role::MenuItem).expect("the menu's row").click();
        h.run_steps(5);
    }
    assert!(craft::ui::runtime::focus::focused_rec(&h.ctx).is_some_and(|rec| rec.stop.text), "Rename opens a field");
    h.event(Event::Text("Dawn over water".into()));
    h.run_steps(2);
    enter(&mut h);
    assert!(presets(&mut h).to_string().contains("Dawn over water"), "the typed name is the preset's");
}

#[test]
fn enter_in_an_options_bar_field_commits_the_field_and_opens_nothing() {
    let (mut h, _) = window(true);
    // The options bar's field, above the Layers panel's.
    let field = h.query_all_by_role_and_label(Role::SpinButton, "Opacity").min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    field.expect("the Opacity field").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("50".into()));
    h.run_steps(1);
    enter(&mut h);
    assert_eq!(h.state().ui.tool_options.fill_opacity, 50.0);
    assert_eq!(picker(&h), None);
}

#[test]
fn enter_after_tab_moved_the_focus_is_left_to_the_focused_control() {
    let (mut h, _) = window(false);
    enter(&mut h);
    let before = craft::ui::runtime::focus::focused_rec(&h.ctx).map(|rec| rec.stop.id);
    tap(&mut h, Key::Tab, NONE);
    let after = craft::ui::runtime::focus::focused_rec(&h.ctx).map(|rec| rec.stop.id);
    assert_ne!(after, before, "Tab moved the focus inside the picker");
    enter(&mut h);
    assert!(picker(&h).is_some(), "Enter belongs to the control the user moved to");
}

/// An Enter key event as the desktop delivers it: an auto-repeat is not marked as one.
fn raw_enter(pressed: bool) -> Event {
    Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: NONE }
}

#[test]
fn an_enter_held_after_opening_the_picker_leaves_it_open() {
    for classic in [false, true] {
        let (mut h, at) = window(classic);
        let list = presets(&mut h);
        for _ in 0..5 {
            h.event(raw_enter(true));
            h.run_steps(2);
            assert_eq!(picker(&h), Some(at), "classic {classic}: still open while the key is held");
            assert!(!menu_open(&h), "classic {classic}: no menu");
        }
        h.event(raw_enter(false));
        h.run_steps(3);
        assert_eq!((picker(&h), presets(&mut h)), (Some(at), list), "classic {classic}: and after its release");
        enter(&mut h);
        assert_eq!(picker(&h), None, "classic {classic}: a new press closes it");
    }
}

#[test]
fn a_press_that_arrives_with_the_closing_press_release_opens_the_picker() {
    let (mut h, at) = window(false);
    enter(&mut h);
    h.event(raw_enter(true));
    h.run_steps(3);
    assert_eq!(picker(&h), None, "closed, with the key still held");
    h.input_mut().events.extend([raw_enter(false), raw_enter(true)]);
    h.run_steps(3);
    assert_eq!(picker(&h), Some(at), "the new press opens it");
}
