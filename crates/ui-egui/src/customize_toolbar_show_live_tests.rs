//! #28257: while Customize Toolbar is open, the toolbar follows its "Show:" row. A toggle shows or hides its button at
//! once and Restore Defaults shows them all; Cancel, Escape and the title bar's × give back the stored toolbar, and
//! nothing is stored before Done. A loaded preset's flags wait for Done.

use std::cell::RefCell;
use std::rc::Rc;

use egui::accesskit::Role;
use egui::{Key, Modifiers, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::paint::tile::b64_decode;
use serde_json::{Value, json};

use super::{SHOW, dialog_key, load_preset, open};
use crate::PhotocraftApp;
use crate::panels::toolbar::{cells, measure};
use crate::shortcut_dispatch::tests::{app_harness, tap};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The accessible names of what the toggles decide in the toolbar, in the row's order.
const ITEMS: [&str; 6] =
    ["Edit Toolbar", "Switch Foreground and Background Colors", "Edit in Quick Mask Mode", "Compare with Original", "Screen Mode", "Add or generate images"];

const QUICK_MASK: usize = 2;
const SCREEN_MODE: usize = 4;

/// The app with a document and `flags` stored, before the dialog opens.
fn app(flags: [bool; 6]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 10})).unwrap();
    let params: serde_json::Map<String, Value> = SHOW.iter().zip(flags).map(|((flag, ..), on)| ((*flag).to_string(), json!(on))).collect();
    app.run("edit.toolbar", Value::Object(params)).unwrap();
    app
}

/// The whole app over [`app`], with the dialog open.
fn harness(flags: [bool; 6]) -> H {
    let mut app = app(flags);
    open(&mut app);
    app_harness(app)
}

/// Where the toolbar, at the window's left edge, draws the item at `at`. The dialog, centred in the window, has
/// toggles with similar names.
fn item(h: &H, at: usize) -> Option<Rect> {
    let edge = h.ctx.content_rect().width() * 0.1;
    h.query_all_by_label_contains(ITEMS[at]).map(|node| node.rect()).find(|rect| rect.center().x < edge)
}

fn drawn(h: &H) -> [bool; 6] {
    std::array::from_fn(|at| item(h, at).is_some())
}

/// Clicks the dialog's button named `name`.
fn click(h: &mut H, name: &str) {
    let edge = h.ctx.content_rect().width() * 0.1;
    h.query_all_by_role_and_label(Role::Button, name).find(|node| node.rect().center().x > edge).expect("the dialog's button").click();
    h.run_steps(3);
}

fn set(app: &mut PhotocraftApp, field: &str, on: bool) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, dialog_key(), field, json!(on)).unwrap();
}

/// The stored toolbar and the document's history, which nothing but Done may change.
fn kept(h: &H) -> (String, usize) {
    let app = h.state();
    (serde_json::to_string(&app.session.prefs().toolbar).unwrap(), app.session.active().unwrap().history.past_len())
}

#[test]
fn each_toggle_hides_and_shows_its_own_button_while_the_dialog_is_open() {
    let mut h = harness([true; 6]);
    let before = kept(&h);
    assert_eq!(drawn(&h), [true; 6], "every item is drawn first");
    for (at, (flag, _, tip)) in SHOW.into_iter().enumerate() {
        click(&mut h, tip);
        assert_eq!(drawn(&h), std::array::from_fn(|other| other != at), "{flag} off: its item alone is gone");
        click(&mut h, tip);
        assert_eq!(drawn(&h), [true; 6], "{flag} on: its item is back");
    }
    assert_eq!(kept(&h), before, "nothing is stored and no history state is added before Done");
}

#[test]
fn the_buttons_below_a_hidden_one_move_up_and_done_keeps_it_hidden() {
    let mut h = harness([true; 6]);
    // Tall enough for one tool column with everything shown, where each button has a row of its own.
    h.set_size(egui::vec2(1440.0, 1600.0));
    h.run_steps(4);
    let before = item(&h, SCREEN_MODE).unwrap();
    click(&mut h, SHOW[QUICK_MASK].2);
    let after = item(&h, SCREEN_MODE).unwrap();
    assert!(after.top() < before.top(), "Screen Mode moved up: {before:?} to {after:?}");
    click(&mut h, "Done");
    assert!(super::live_show(h.state()).is_none(), "Done closed the dialog");
    assert!(!h.state().session.prefs().toolbar.show_quick_mask, "and stored the flag");
    assert_eq!(drawn(&h), [true, true, false, true, true, true]);
}

#[test]
fn restore_defaults_shows_every_button_at_once() {
    let mut h = harness([false; 6]);
    let before = kept(&h);
    assert_eq!(drawn(&h), [false; 6], "every item is hidden first");
    click(&mut h, "Restore Defaults");
    assert_eq!(drawn(&h), [true; 6]);
    click(&mut h, SHOW[QUICK_MASK].2);
    assert_eq!(drawn(&h), [true, true, false, true, true, true], "a toggle after it hides its item alone");
    assert_eq!(kept(&h), before, "nothing is stored before Done");
}

#[test]
fn leaving_without_done_gives_back_the_stored_toolbar() {
    let stored = [true, false, true, false, true, false];
    for leave in ["Cancel", "Close", "Escape"] {
        let mut h = harness(stored);
        let before = kept(&h);
        for (_, _, tip) in SHOW {
            click(&mut h, tip);
        }
        assert_eq!(drawn(&h), stored.map(|on| !on), "the toolbar follows the row");
        if leave == "Escape" {
            tap(&mut h, Key::Escape, Modifiers::NONE);
        } else {
            click(&mut h, leave);
        }
        assert!(super::live_show(h.state()).is_none(), "{leave} closed the dialog");
        assert_eq!(drawn(&h), stored, "{leave} gave back the stored toolbar");
        assert_eq!(kept(&h), before, "{leave} stored nothing");
    }
}

#[test]
fn a_loaded_presets_flags_wait_for_done_and_a_toggle_after_it_still_shows() {
    let mut other = photocraft_engine::Session::new();
    let reply = other.execute("edit.toolbar", json!({"showColors": false, "savePreset": true})).unwrap();
    let preset = b64_decode(reply["preset"].as_str().unwrap()).unwrap();
    let mut h = harness([true; 6]);
    load_preset(h.state_mut(), &preset).unwrap();
    h.run_steps(3);
    assert_eq!(drawn(&h), [true; 6], "the preset only fills the dialog");
    click(&mut h, SHOW[QUICK_MASK].2);
    assert_eq!(drawn(&h), [true, true, false, true, true, true], "the toggle shows, the preset still waits");
    click(&mut h, "Done");
    assert_eq!(drawn(&h), [true, false, false, true, true, true], "Done keeps the row");
}

/// The dock lays the toolbar out by its kept height and its grid's cells, which must follow the dialog too.
#[test]
fn the_toolbars_measured_height_and_cells_follow_the_dialog() {
    let mut app = app([true; 6]);
    open(&mut app);
    let all = cells(&app);
    let seen: Rc<RefCell<f32>> = Rc::default();
    let last = Rc::clone(&seen);
    let mut ready = false;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(400.0, 900.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            if ready {
                *last.borrow_mut() = measure(app, ui, 200.0);
            }
            ready = true;
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    let shown = *seen.borrow();
    for (flag, ..) in &SHOW[1..] {
        set(h.state_mut(), flag, false);
    }
    h.run_steps(2);
    let hidden = *seen.borrow();
    assert!(hidden < shown, "the footer's items gone, the rail is shorter: {hidden} against {shown}");
    set(h.state_mut(), "showMore", false);
    assert_eq!(cells(h.state()), all - 1, "the \"…\" slot gives up its cell");
    set(h.state_mut(), "restored", true);
    h.run_steps(2);
    assert_eq!((*seen.borrow(), cells(h.state())), (shown, all), "Restore Defaults brings both back");
}
