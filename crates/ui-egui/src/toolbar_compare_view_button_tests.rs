//! #28256: the toolbar's Compare with Original button, between Quick Mask and Screen Mode, and the Show toggle of the
//! Customize Toolbar dialog that hides it. The button runs the View menu's command, shows whether the comparison is on
//! and is greyed exactly while the command is.

use craft::ui::dialog::DialogId;
use egui::Rect;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::{Preferences, SavedPrefsExt};
use serde_json::{Value, json};

use super::footer_now;
use crate::PhotocraftApp;
use crate::canvas::compare_split::{COMMAND, on};
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::prefs_ui::CustomizeToolbarDialog;

type H = Harness<'static, Box<PhotocraftApp>>;

const BUTTON: &str = "Compare with Original";
const TOGGLE: &str = "Show Compare with Original";
const QUICK_MASK: &str = "Edit in Quick Mask Mode";
const FLAG: &str = "showCompare";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app
}

fn stored(app: &PhotocraftApp) -> bool {
    app.session.prefs().toolbar.show_compare
}

fn store(app: &mut PhotocraftApp, on: bool) {
    app.run("edit.toolbar", json!({ FLAG: on })).unwrap();
}

/// The toolbar's footer alone, laid out in `columns` rail columns.
fn footer(app: Box<PhotocraftApp>, columns: usize) -> H {
    use crate::app::framework::BuildApp;
    let mut h = Harness::builder().with_size(egui::vec2(260.0, 300.0)).with_max_steps(32).build_app(
        move |ui: &mut egui::Ui, app: &mut PhotocraftApp| {
            footer_now(app, ui, columns, false);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The drawn button whose name ends with `name`: where it is, whether it is on and whether it is greyed.
fn button(h: &H, name: &str) -> Option<(Rect, Option<Toggled>, bool)> {
    h.query_all_by_role(Role::Button)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.ends_with(name)))
        .map(|node| (node.rect(), node.accesskit_node().toggled(), node.accesskit_node().is_disabled()))
}

fn rect(h: &H, name: &str) -> Rect {
    button(h, name).unwrap_or_else(|| panic!("{name} is drawn")).0
}

fn state(h: &H) -> (Option<Toggled>, bool) {
    let (_, toggled, greyed) = button(h, BUTTON).expect("the button is drawn");
    (toggled, greyed)
}

fn click(h: &mut H) {
    h.get_by_role_and_label(Role::Button, BUTTON).click();
    h.run_steps(4);
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, "edit.toolbar", json!({})).expect("Edit › Toolbar… opens a dialog");
    let want = reply["dialog"].as_str().expect("a dialog id").to_owned();
    app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).expect("the dialog is open")
}

fn field(app: &PhotocraftApp, id: DialogId) -> Value {
    use craft::ui::dialog::StackDialog as _;
    app.framework.dialogs.get_by_id::<CustomizeToolbarDialog>(id).expect("the dialog is open").json_fields().expect("fields")[FLAG].clone()
}

fn set(app: &mut PhotocraftApp, id: DialogId, value: bool) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, FLAG, json!(value)).unwrap();
}

/// Closes the dialog with Done (`keep`) or Cancel.
fn close(app: &mut PhotocraftApp, id: DialogId, keep: bool) {
    let ctx = app.ctx().clone();
    if keep { crate::dialogs::confirm(app, &ctx, id) } else { crate::dialogs::cancel(app, &ctx, id) }.unwrap();
}

#[test]
fn a_click_turns_the_comparison_on_and_the_next_one_off() {
    let mut h = app_harness(app());
    assert_eq!(state(&h), (Some(Toggled::False), false));
    click(&mut h);
    assert!(on(h.state()), "the click started the comparison");
    assert_eq!(state(&h), (Some(Toggled::True), false), "the button shows it is on and stays live");
    click(&mut h);
    assert!(!on(h.state()), "the second click ended it");
    assert_eq!(state(&h), (Some(Toggled::False), false));

    // Switched somewhere else, the button follows.
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({"on": true})).unwrap();
    h.run_steps(4);
    assert_eq!(state(&h).0, Some(Toggled::True));
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(state(&h).0, Some(Toggled::False));
}

#[test]
fn it_is_greyed_with_artboards_and_while_the_dialog_is_open() {
    let mut h = app_harness(app());
    let id = open(h.state_mut());
    h.run_steps(4);
    assert!(state(&h).1, "greyed while Customize Toolbar is open");
    close(h.state_mut(), id, false);
    h.run_steps(4);
    assert!(!state(&h).1, "live again after it closed");

    h.state_mut().run("layer.new.artboard", json!({})).unwrap();
    h.run_steps(4);
    assert!(state(&h).1, "greyed with artboards");
    click(&mut h);
    assert!(!on(h.state()), "a click on the greyed button does nothing");
}

#[test]
fn resting_on_it_shows_a_card_with_its_name_and_a_sentence() {
    let mut h = app_harness(app());
    let sentence = "Shows the image as you opened it next to how it looks now.";
    assert!(h.query_all_by_label(sentence).next().is_none());
    h.hover_at(rect(&h, BUTTON).center());
    h.run_steps(60);
    assert!(h.query_all_by_label(sentence).next().is_some(), "the card says what the button does");
    assert!(h.query_all_by_label(BUTTON).count() >= 2, "and names it");

    // It follows Rich Tooltips alone, as the tools' cards do.
    for (plain, rich) in [(false, true), (true, false)] {
        let mut app = app();
        app.run("prefs.set", json!({"values": {"notifications.showTooltips": plain, "notifications.richTooltips": rich}})).unwrap();
        let mut h = app_harness(app);
        h.hover_at(rect(&h, BUTTON).center());
        h.run_steps(60);
        assert_eq!(h.query_all_by_label(sentence).next().is_some(), rich, "Tooltips {plain}, Rich Tooltips {rich}");
    }
}

#[test]
fn it_sits_between_quick_mask_and_screen_mode_inside_the_toolbar() {
    let reading = |rect: Rect| (rect.center().y.round() as i32, rect.center().x.round() as i32);
    for columns in [1, 2] {
        let h = footer(app(), columns);
        let [mask, compare, screen] = [QUICK_MASK, BUTTON, "Screen Mode"].map(|name| reading(rect(&h, name)));
        assert!(mask < compare && compare < screen, "{columns} columns: {mask:?}, {compare:?}, {screen:?}");
    }
    let h = footer(app(), 3);
    let [mask, compare, screen] = [QUICK_MASK, BUTTON, "Screen Mode"].map(|name| rect(&h, name).center().y);
    assert!(mask == compare && compare == screen, "three columns hold the three in one row: {mask}, {compare}, {screen}");
    // In the app, each at its narrowest width, no footer button hangs past the panel's edge onto the next one.
    for columns in [1, 2, 3] {
        let mut h = app_harness(app());
        let ctx = h.ctx.clone();
        let (request, _) = crate::control::ControlRequest::new("ui.set", json!({"toolbarColumns": columns}));
        let _ = crate::control::handle(h.state_mut(), &ctx, &request);
        h.run_steps(6);
        let rects = [QUICK_MASK, BUTTON, "Screen Mode", "Add or generate images"].map(|name| rect(&h, name));
        for (at, a) in rects.iter().enumerate() {
            assert!(rects[at + 1..].iter().all(|b| !a.shrink(1.0).intersects(b.shrink(1.0))), "{columns} columns: {rects:?}");
        }
    }
}

#[test]
fn done_with_the_toggle_off_removes_the_button_and_the_ones_below_move_up() {
    for columns in [1, 2] {
        let mut app = app();
        let mut before = footer(self::app(), columns);
        let add = |h: &H| rect(h, "Add or generate images").center().y;
        let with_button = add(&before);
        let id = open(before.state_mut());
        set(before.state_mut(), id, false);
        close(before.state_mut(), id, false);
        assert!(stored(before.state()), "Cancel keeps the stored value");

        let id = open(&mut app);
        assert_eq!(field(&app, id), true, "on by default");
        set(&mut app, id, false);
        close(&mut app, id, true);
        assert!(!stored(&app), "Done stored it off");
        let mut h = footer(app, columns);
        assert!(button(&h, BUTTON).is_none(), "{columns} columns: the button is gone");
        assert!(add(&h) < with_button, "{columns} columns: the buttons below moved up");

        // The View menu's entry still starts the comparison.
        let ctx = h.ctx.clone();
        assert!(crate::menus::is_enabled(h.state(), COMMAND));
        crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
        assert!(on(h.state()));
    }
}

#[test]
fn restore_defaults_turns_the_toggle_on() {
    let mut app = app();
    store(&mut app, false);
    let id = open(&mut app);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1100.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    let toggled = |h: &H| h.get_by_role_and_label(Role::Button, TOGGLE).accesskit_node().toggled();
    assert_eq!(toggled(&h), Some(Toggled::False), "the toggle opens on the stored value");
    h.get_by_role_and_label(Role::Button, "Restore Defaults").click();
    h.run_steps(4);
    assert_eq!(toggled(&h), Some(Toggled::True));
    close(h.state_mut(), id, true);
    assert!(stored(h.state()));
}

#[test]
fn edit_toolbar_reads_and_writes_the_flag_and_older_settings_read_as_on() {
    let mut app = app();
    assert_eq!(app.run("edit.toolbar", json!({ FLAG: false })).unwrap()[FLAG], false);
    assert_eq!(app.run("edit.toolbar", json!({"toolbar": [["Move"], ["Zoom"]]})).unwrap()[FLAG], false, "a layout write keeps it");
    let saved: Preferences = serde_json::from_str(&app.session.prefs_to_json()).unwrap();
    assert!(!saved.toolbar.show_compare, "the settings carry it");
    assert_eq!(app.run("edit.toolbar", json!({"reset": true})).unwrap()[FLAG], true);
    let older: Preferences = serde_json::from_value(json!({"toolbar": {"showColors": false}})).unwrap();
    assert!(older.toolbar.show_compare);
}

#[test]
fn a_toolbar_preset_leaves_the_flag_as_it_is() {
    let preset = app().run("edit.toolbar", json!({"savePreset": true})).unwrap()["preset"].clone();
    let mut to = app();
    store(&mut to, false);
    let out = to.run("edit.toolbar", json!({"loadPreset": {"data": preset}})).unwrap();
    assert_eq!((stored(&to), &out[FLAG]), (false, &json!(false)));
}

#[test]
fn a_comparison_leaves_the_tool_the_hand_slot_remembers_alone() {
    use crate::Tool;
    let mut h = app_harness(app());
    // Rotate View stands in the Hand's slot; the Brush is in hand.
    crate::tool_memory::select(h.state_mut(), Tool::RotateView);
    h.run_steps(4);
    crate::tool_memory::select(h.state_mut(), Tool::Brush);
    h.run_steps(4);
    assert!(h.state().ui.group_tools.contains(&Tool::RotateView), "the slot remembers Rotate View");
    click(&mut h);
    assert!(on(h.state()) && h.state().ui.tool == Tool::Hand, "the comparison stands on the Hand");
    h.run_steps(4);
    click(&mut h);
    assert!(!on(h.state()) && h.state().ui.tool == Tool::Brush, "the Brush comes back");
    let slot = &h.state().ui.group_tools;
    assert!(slot.contains(&Tool::RotateView) && !slot.contains(&Tool::Hand), "the slot still holds Rotate View: {slot:?}");
}
