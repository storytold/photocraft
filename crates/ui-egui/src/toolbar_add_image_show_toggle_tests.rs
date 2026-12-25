//! #25470: the Customize Toolbar dialog's Show row gets a fifth toggle, "Add or generate images", for the footer
//! button #16880 added. On by default and after Restore Defaults; off, the footer draws no such button in one or two
//! columns; stored with the other Show flags through `edit.toolbar` and in toolbar preset files; no history state.

use craft::ui::dialog::{DialogId, StackDialog as _};
use egui::Rect;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::footer_now;
use crate::PhotocraftApp;
use crate::prefs_ui::CustomizeToolbarDialog;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The toggle's tooltip and accessible name, which is also the footer button's.
const LABEL: &str = "Add or generate images";
/// The toggle's `edit.toolbar` flag.
const FLAG: &str = "showAddImages";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app
}

fn stored(app: &PhotocraftApp) -> bool {
    app.session.prefs().toolbar.show_add_images
}

fn store(app: &mut PhotocraftApp, on: bool) {
    app.run("edit.toolbar", json!({ FLAG: on })).unwrap();
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, "edit.toolbar", json!({})).expect("Edit › Toolbar… opens a dialog");
    let want = reply["dialog"].as_str().expect("a dialog id").to_owned();
    app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).expect("the dialog is open")
}

fn is_open(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<CustomizeToolbarDialog>(id).is_some()
}

/// The dialog's field `key`, as the control channel reads it.
fn field(app: &PhotocraftApp, id: DialogId, key: &str) -> Value {
    app.framework.dialogs.get_by_id::<CustomizeToolbarDialog>(id).expect("the dialog is open").json_fields().expect("fields")[key].clone()
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
}

fn confirm(app: &mut PhotocraftApp, id: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// The open dialog drawn in a harness.
fn dialog_harness(mut app: Box<PhotocraftApp>) -> (H, DialogId) {
    let id = open(&mut app);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1100.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    (h, id)
}

/// The toggle named `name` in the drawn dialog: its state and where it is.
fn toggle(h: &H, name: &str) -> (Option<Toggled>, Rect) {
    let node = h.get_by_role_and_label(Role::Button, name);
    (node.accesskit_node().toggled(), node.rect())
}

/// The toolbar's footer alone, laid out in `columns` rail columns.
fn footer_harness(app: Box<PhotocraftApp>, columns: usize) -> H {
    use crate::app::framework::BuildApp;
    let mut h = Harness::builder().with_size(egui::vec2(260.0, 220.0)).with_max_steps(32).build_app(
        move |ui: &mut egui::Ui, app: &mut PhotocraftApp| {
            footer_now(app, ui, columns, false);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The footer's "Add or generate images" button, if it is drawn.
fn add_button(h: &H) -> Option<Rect> {
    h.query_all_by_role(Role::Button).find(|node| node.accesskit_node().label().as_deref() == Some(LABEL)).map(|node| node.rect())
}

/// The footer's Screen Mode button.
fn screen_mode(h: &H) -> Rect {
    h.query_all_by_role(Role::Button)
        .find(|node| node.accesskit_node().label().is_some_and(|name| name.ends_with("Screen Mode")))
        .expect("the footer's Screen Mode button")
        .rect()
}

/// The flyout's "Add from device" row, if it is open.
fn flyout_entry(h: &H) -> Option<Rect> {
    h.query_all_by_role(Role::MenuItemCheckBox)
        .chain(h.query_all_by_role(Role::MenuItem))
        .find(|row| row.accesskit_node().label().as_deref() == Some("Add from device"))
        .map(|row| row.rect())
}

/// Turning the toggle off while the flyout is open must not leave the flyout open for the next time the button is
/// shown: its open flag is dropped with the button, as a closed flyout's is (autocraft-bot review of #26260).
#[test]
fn a_flyout_open_when_the_button_is_hidden_is_closed_when_it_comes_back() {
    for columns in [1, 2] {
        let mut app = app();
        // The click opens the flyout, not the pointer over the button (#28430).
        app.run("prefs.set", json!({"path": "tools.showToolGroupsOnHoverInToolbar", "value": false})).unwrap();
        let mut h = footer_harness(app, columns);
        let at = add_button(&h).expect("the button is drawn").center();
        h.event(egui::Event::PointerMoved(at));
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(1);
        }
        h.run_steps(4);
        assert!(flyout_entry(&h).is_some(), "{columns} columns: the click opened the flyout");

        store(h.state_mut(), false);
        h.run_steps(4);
        assert!(add_button(&h).is_none(), "{columns} columns: the button is hidden");
        store(h.state_mut(), true);
        h.run_steps(4);
        assert!(add_button(&h).is_some(), "{columns} columns: the button is back");
        assert!(flyout_entry(&h).is_none(), "{columns} columns: the flyout is closed, not open by itself");
    }
}

#[test]
fn the_show_row_has_a_fifth_toggle_after_screen_mode_on_by_default() {
    let (h, id) = dialog_harness(app());
    let (state, rect) = toggle(&h, LABEL);
    assert_eq!(state, Some(Toggled::True), "the toggle reads on by default");
    let (_, screen) = toggle(&h, "Show Screen Mode");
    assert!(rect.center().x > screen.center().x, "it sits after Show Screen Mode: {rect:?} against {screen:?}");
    assert_eq!(field(h.state(), id, FLAG), true, "the control channel reads it on");
}

#[test]
fn done_with_the_toggle_off_hides_the_button_in_both_layouts_and_on_brings_it_back_after_screen_mode() {
    for columns in [1, 2] {
        let mut app = app();
        let id = open(&mut app);
        set(&mut app, id, FLAG, json!(false));
        confirm(&mut app, id);
        assert!(!stored(&app), "Done stored it off");
        let mut h = footer_harness(app, columns);
        assert!(add_button(&h).is_none(), "{columns} columns: the button is gone");
        let _ = screen_mode(&h);

        let id = open(h.state_mut());
        set(h.state_mut(), id, FLAG, json!(true));
        confirm(h.state_mut(), id);
        h.run_steps(4);
        let add = add_button(&h).unwrap_or_else(|| panic!("{columns} columns: the button is back"));
        let screen = screen_mode(&h);
        // Below it in one column, beside it in two (#32153).
        let after = if columns == 1 { add.min.y >= screen.max.y } else { add.min.x >= screen.max.x };
        assert!(after, "{columns} columns: after Screen Mode: {add:?} against {screen:?}");
    }
}

#[test]
fn restore_defaults_turns_it_on() {
    let mut app = app();
    store(&mut app, false);
    let (mut h, id) = dialog_harness(app);
    assert_eq!(toggle(&h, LABEL).0, Some(Toggled::False), "the toggle opens on the stored value");
    h.get_by_role_and_label(Role::Button, "Restore Defaults").click();
    h.run_steps(4);
    assert_eq!(toggle(&h, LABEL).0, Some(Toggled::True), "Restore Defaults turned it on");
    h.get_by_role_and_label(Role::Button, "Done").click();
    h.run_steps(4);
    assert!(!is_open(h.state(), id), "Done closed the dialog");
    assert!(stored(h.state()), "and stored it on");
}

#[test]
fn cancel_escape_and_the_close_button_keep_the_stored_value() {
    for stored_on in [true, false] {
        for close in ["Cancel", "Escape", "Close"] {
            let mut app = app();
            store(&mut app, stored_on);
            let (mut h, id) = dialog_harness(app);
            h.get_by_role_and_label(Role::Button, LABEL).click();
            h.run_steps(2);
            assert_eq!(field(h.state(), id, FLAG), !stored_on, "the click flipped the toggle");
            if close == "Escape" {
                h.key_press(egui::Key::Escape);
            } else {
                h.get_by_role_and_label(Role::Button, close).click();
            }
            h.run_steps(4);
            assert!(!is_open(h.state(), id), "{close} closed the dialog");
            assert_eq!(stored(h.state()), stored_on, "{close} kept the stored value");
        }
    }
}

#[test]
fn edit_toolbar_reads_and_writes_the_flag_and_reset_and_older_settings_turn_it_on() {
    let mut app = app();
    let out = app.run("edit.toolbar", json!({ FLAG: false })).unwrap();
    assert_eq!(out[FLAG], false, "the reply reads it");
    assert!(!stored(&app), "and it is stored");
    let out = app.run("edit.toolbar", json!({"toolbar": [["Move"], ["Zoom"]]})).unwrap();
    assert_eq!(out[FLAG], false, "a layout write keeps it");
    let out = app.run("edit.toolbar", json!({"reset": true})).unwrap();
    assert_eq!(out[FLAG], true, "reset turns it back on");
    let prefs: photocraft_engine::prefs::Preferences = serde_json::from_value(json!({"toolbar": {"showColors": false}})).unwrap();
    assert!(prefs.toolbar.show_add_images, "settings written before the flag existed load it on");
}

#[test]
fn a_toolbar_preset_saves_and_loads_the_flag() {
    for saved in [false, true] {
        let mut from = app();
        store(&mut from, saved);
        let preset = from.run("edit.toolbar", json!({"savePreset": true})).unwrap()["preset"].clone();
        assert!(preset.is_string(), "the preset comes back as data");
        let mut to = app();
        store(&mut to, !saved);
        let out = to.run("edit.toolbar", json!({"loadPreset": {"data": preset}})).unwrap();
        assert_eq!(stored(&to), saved, "the preset's flag was loaded");
        assert_eq!(out[FLAG], saved);
    }
}

#[test]
fn hiding_the_button_adds_no_history_state() {
    let mut app = app();
    let steps = app.session.active().unwrap().history.past_len();
    let id = open(&mut app);
    set(&mut app, id, FLAG, json!(false));
    confirm(&mut app, id);
    assert!(!stored(&app));
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "no history state");
}
