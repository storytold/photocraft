//! #28257: while Customize Toolbar is open, the toolbar follows its "Show:" row. A toggle shows or hides its button at
//! once and Restore Defaults shows them all; leaving without Done gives back the stored toolbar, and
//! nothing is stored before Done. A loaded preset's flags wait for Done.

use std::cell::RefCell;
use std::rc::Rc;

use egui::Rect;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_engine::paint::tile::b64_decode;
use serde_json::{Value, json};

use super::{SHOW, dialog_key, load_preset, open};
use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::panels::toolbar::{cells, measure};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The accessible names of what the toggles decide in the toolbar, in the row's order.
const ITEMS: [&str; 5] = ["Edit Toolbar", "Switch Foreground and Background Colors", "Edit in Quick Mask Mode", "Screen Mode", "Add or generate images"];

const QUICK_MASK: usize = 2;
const SCREEN_MODE: usize = 3;

/// The app with a document and `flags` stored, before the dialog opens.
fn app(flags: [bool; 5]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 20, "height": 10})).unwrap();
    let params: serde_json::Map<String, Value> = SHOW.iter().zip(flags).map(|((flag, ..), on)| ((*flag).to_string(), json!(on))).collect();
    app.run("edit.toolbar", Value::Object(params)).unwrap();
    app
}

/// The toolbar at the left and the open dialog, without the rest of the window. Tall enough for one tool column with
/// everything shown, where each footer button has a row of its own.
fn harness(flags: [bool; 5]) -> H {
    let mut app = app(flags);
    open(&mut app);
    let body = |ui: &mut egui::Ui, app: &mut PhotocraftApp| {
        let rail = Rect::from_min_size(ui.max_rect().min, egui::vec2(48.0, ui.max_rect().height()));
        crate::panels::toolbar(app, &mut ui.new_child(egui::UiBuilder::new().max_rect(rail)));
        crate::dialogs::run(app, ui);
    };
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 1600.0)).with_max_steps(8).build_app(body, app);
    h.run_steps(4);
    h
}

/// Where the toolbar, at the window's left edge, draws the item at `at`. The dialog, centred in the window, has
/// toggles with similar names.
fn item(h: &H, at: usize) -> Option<Rect> {
    let edge = h.ctx.content_rect().width() * 0.1;
    h.query_all_by_label_contains(ITEMS[at]).map(|node| node.rect()).find(|rect| rect.center().x < edge)
}

fn drawn(h: &H) -> [bool; 5] {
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
fn the_toolbar_follows_the_row_at_once_and_cancel_gives_back_the_stored_one() {
    let stored = [true, false, true, false, true];
    let mut h = harness(stored);
    let before = kept(&h);
    let mut shown = stored;
    assert_eq!(drawn(&h), shown, "the dialog opens on the stored toolbar");
    for (at, (flag, _, tip)) in SHOW.into_iter().enumerate() {
        click(&mut h, tip);
        shown[at] = !shown[at];
        assert_eq!(drawn(&h), shown, "{flag}: its own item alone changed");
    }
    click(&mut h, "Restore Defaults");
    assert_eq!(drawn(&h), [true; 5], "Restore Defaults shows them all");
    click(&mut h, SHOW[QUICK_MASK].2);
    assert_eq!(drawn(&h), [true, true, false, true, true], "a toggle after it hides its item alone");
    assert_eq!(kept(&h), before, "nothing is stored and no history state is added before Done");
    click(&mut h, "Cancel");
    assert!(super::live_show(h.state()).is_none(), "Cancel closed the dialog");
    assert_eq!(drawn(&h), stored, "and gave back the stored toolbar");
    assert_eq!(kept(&h), before);
}

#[test]
fn a_loaded_presets_flags_wait_for_done_and_a_toggle_after_it_still_shows() {
    let mut other = photocraft_engine::Session::new();
    let reply = other.execute("edit.toolbar", json!({"showColors": false, "savePreset": true})).unwrap();
    let preset = b64_decode(reply["preset"].as_str().unwrap()).unwrap();
    let mut h = harness([true; 5]);
    load_preset(h.state_mut(), &preset).unwrap();
    h.run_steps(3);
    assert_eq!(drawn(&h), [true; 5], "the preset only fills the dialog");
    let before = item(&h, SCREEN_MODE).unwrap();
    click(&mut h, SHOW[QUICK_MASK].2);
    assert_eq!(drawn(&h), [true, true, false, true, true], "the toggle shows, the preset still waits");
    let after = item(&h, SCREEN_MODE).unwrap();
    assert!(after.top() < before.top(), "Screen Mode moved up into the free place: {before:?} to {after:?}");
    click(&mut h, "Done");
    assert!(super::live_show(h.state()).is_none(), "Done closed the dialog");
    assert!(!h.state().session.prefs().toolbar.show_quick_mask, "and stored the flag");
    assert_eq!(drawn(&h), [true, false, false, true, true], "Done keeps the row");
}

/// The dock lays the toolbar out by its kept height and its grid's cells, which must follow the dialog too.
#[test]
fn the_toolbars_measured_height_and_cells_follow_the_dialog() {
    let mut app = app([true; 5]);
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
