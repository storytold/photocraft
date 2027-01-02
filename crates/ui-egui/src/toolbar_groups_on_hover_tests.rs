//! #28430: Preferences › Tools › "Show Tool Groups on Hover in the Toolbar", on by default, opens a toolbar button's
//! flyout as soon as the pointer is over it. The flyout follows the pointer from slot to slot and closes once the
//! pointer has left both; off, the toolbar opens its flyouts on a hold, a right click or a double-click alone.

use super::*;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

type H = Harness<'static, Box<PhotocraftApp>>;

const PREF: &str = "tools.showToolGroupsOnHoverInToolbar";
const LABEL: &str = "Show Tool Groups on Hover in the Toolbar";
const GRADIENTS: [&str; 3] = ["Gradient Tool", "Paint Bucket Tool", "Outline Fill Tool"];
const ADD_IMAGES: &str = "Add or generate images";
/// Frames (60 a second) after which a flyout the pointer has left is gone: 0.2 s.
const LEFT: usize = 12;
/// Frames a tool card needs to show (1.2 s, #28434), with room to spare.
const RESTED: usize = 100;
/// Frames a plain tooltip needs to show.
const TOOLTIP: usize = 60;

/// The whole app with a white document, the Brush current, and the preference `on`; `None` leaves it at its default.
fn harness(on: Option<bool>) -> H {
    let mut h = Harness::builder().with_step_dt(1.0 / 60.0).with_size(egui::vec2(1200.0, 1100.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 400, "height": 400, "background": "white"})).unwrap();
        if let Some(on) = on {
            app.run("prefs.set", json!({"path": PREF, "value": on})).unwrap();
        }
        app.ui.remember_group_tool(Tool::Gradient);
        app.ui.tool = Tool::Brush;
        app
    });
    h.run_steps(4);
    h
}

/// The toolbar button named `label`; Screen Mode's name in the whole app is its command's.
fn slot(h: &H, label: &str) -> Rect {
    let buttons = h.query_all_by_role(Role::Button).chain(h.query_all_by_role(Role::RadioButton)).chain(h.query_all_by_label(label));
    let named = buttons.filter(|node| node.accesskit_node().label().is_some_and(|name| name.ends_with(label)));
    named.map(|node| node.rect()).rfind(|rect| rect.width() >= 16.0 && rect.left() < 100.0).unwrap_or_else(|| panic!("the toolbar shows {label}"))
}

/// Moves the pointer and shows the two frames a flyout may take.
fn to(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(3);
}

fn press(h: &mut H, at: Pos2, button: PointerButton, pressed: bool) {
    h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

fn click(h: &mut H, at: Pos2, button: PointerButton) {
    press(h, at, button, true);
    press(h, at, button, false);
    h.run_steps(3);
}

/// The names of the open flyout's rows.
fn rows(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::MenuItemCheckBox).map(|row| row.accesskit_node().label().unwrap_or_default()).collect()
}

fn canvas(h: &H) -> Pos2 {
    h.state().last_canvas_rect.center()
}

fn past(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn leaf_texts(shape: &egui::Shape, out: &mut Vec<String>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| leaf_texts(shape, out)),
        egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| leaf_texts(&clipped.shape, out)),
        egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
        _ => {}
    }
}

/// Every text on screen.
fn texts(h: &H) -> Vec<String> {
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| leaf_texts(&clipped.shape, &mut out));
    out
}

#[test]
fn the_preference_is_on_by_default_and_for_an_older_file_and_prefs_set_changes_it() {
    let mut session = photocraft_engine::Session::new();
    assert_eq!(session.execute("prefs.get", json!({"path": PREF})).unwrap(), json!(true));
    session.execute("prefs.set", json!({"path": PREF, "value": false})).unwrap();
    assert_eq!(session.execute("prefs.get", json!({"path": PREF})).unwrap(), json!(false));

    let mut older = session.prefs().to_json();
    older["tools"].as_object_mut().unwrap().remove("showToolGroupsOnHoverInToolbar").expect("the preference is stored under Tools");
    let older: photocraft_engine::prefs::Preferences = serde_json::from_value(older).unwrap();
    assert!(older.tools.show_tool_groups_on_hover_in_toolbar, "a file without it loads with the default");
}

#[test]
fn the_check_box_is_found_by_hover_and_applies_on_ok() {
    let mut h = harness(None);
    crate::prefs_ui::open_preferences(h.state_mut(), "general");
    h.run_steps(5);
    h.get_by_label("Search settings").click();
    h.run_steps(2);
    h.get_by_label("Search settings").type_text("hover");
    h.run_steps(5);
    // The page list stands left of the page, and right of the docked toolbar, which has the same name.
    let pages = h.query_all_by_label("Tools").filter(|node| node.rect().left() > 100.0);
    pages.min_by(|a, b| a.rect().left().total_cmp(&b.rect().left())).expect("searching lists Tools").click();
    h.run_steps(4);
    h.get_by_role_and_label(Role::CheckBox, LABEL).click();
    h.run_steps(2);
    assert!(h.state().session.prefs().tools.show_tool_groups_on_hover_in_toolbar, "the open window changes nothing");
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert!(!h.state().session.prefs().tools.show_tool_groups_on_hover_in_toolbar);
}

#[test]
fn every_kind_of_toolbar_button_opens_its_flyout_under_the_pointer() {
    let mut h = harness(None);
    let history = past(&h);
    let modes = 3;
    // A tool slot, and the two footer buttons with a hover rule of their own.
    for (label, first, count) in [
        ("Gradient Tool", "Gradient Tool", GRADIENTS.len()),
        ("Screen Mode", "Standard Screen Mode", modes),
        (ADD_IMAGES, "Add from device", 1),
        ("Gradient Tool", "Gradient Tool", GRADIENTS.len()),
    ] {
        let at = slot(&h, label).center();
        to(&mut h, at);
        let rows = rows(&h);
        assert_eq!((rows.first().map(String::as_str), rows.len()), (Some(first), count), "{label}: its flyout replaces the last: {rows:?}");
        h.run_steps(LEFT);
        assert_eq!(self::rows(&h), rows, "{label}: it stays while the pointer rests");
    }
    assert_eq!(h.state().ui.tool, Tool::Brush, "hovering picks no tool");
    assert_eq!(past(&h), history, "and leaves the history alone");
}

#[test]
fn the_flyout_keeps_itself_open_and_closes_once_the_pointer_has_left() {
    let mut h = harness(None);
    let at = slot(&h, ADD_IMAGES).center();
    to(&mut h, at);
    let row = h.query_all_by_role(Role::MenuItemCheckBox).last().expect("the flyout is open").rect().center();
    to(&mut h, row);
    h.run_steps(LEFT);
    assert!(!rows(&h).is_empty(), "the pointer on the flyout keeps it");
    let aside = canvas(&h);
    h.event(Event::PointerMoved(aside));
    h.run_steps(2);
    to(&mut h, row);
    h.run_steps(LEFT);
    assert!(!rows(&h).is_empty(), "a short slip off it keeps it");
    to(&mut h, aside);
    h.run_steps(LEFT);
    assert!(rows(&h).is_empty(), "leaving both closes it");
}

#[test]
fn an_open_flyout_takes_the_slots_tooltip_and_keeps_its_rows_cards() {
    let about = "Paints strokes in the foreground color with the current brush.";
    let mut h = harness(None);
    let brush = slot(&h, "Brush Tool").center();
    to(&mut h, brush);
    h.run_steps(RESTED);
    assert!(!texts(&h).iter().any(|text| text == about), "the slot shows no card");
    let row = h.query_all_by_role(Role::MenuItemCheckBox).next().expect("the flyout is open").rect().center();
    to(&mut h, row);
    h.run_steps(RESTED);
    assert!(texts(&h).iter().any(|text| text == about), "the flyout's row shows it");
}

/// The button shows no tool: its tooltip would lie over the flyout.
#[test]
fn an_open_flyout_takes_the_tooltip_of_the_add_images_button() {
    let mut h = harness(None);
    let (at, aside) = (slot(&h, ADD_IMAGES).center(), canvas(&h));
    for on in [true, false] {
        h.state_mut().run("prefs.set", json!({"path": PREF, "value": on})).unwrap();
        to(&mut h, aside);
        h.run_steps(LEFT);
        to(&mut h, at);
        h.run_steps(TOOLTIP);
        assert_eq!(h.query_all_by_role(Role::Tooltip).count() == 0, on, "on={on}");
    }
}

#[test]
fn escape_or_a_click_closes_it_until_the_pointer_has_left_the_slot() {
    let mut h = harness(None);
    let (at, aside) = (slot(&h, ADD_IMAGES).center(), canvas(&h));
    for escape in [true, false] {
        to(&mut h, at);
        assert!(!rows(&h).is_empty());
        if escape {
            h.key_press(Key::Escape);
            h.run_steps(3);
        } else {
            click(&mut h, at, PointerButton::Primary);
        }
        assert!(rows(&h).is_empty(), "escape={escape}: it closes");
        to(&mut h, at + egui::vec2(2.0, 1.0));
        h.run_steps(LEFT);
        assert!(rows(&h).is_empty(), "escape={escape}: it stays closed over the slot");
        to(&mut h, aside);
        to(&mut h, at);
        assert!(!rows(&h).is_empty(), "escape={escape}: coming back opens it");
    }
}

#[test]
fn a_right_click_opens_a_flyout_that_ignores_the_pointer_leaving() {
    let mut h = harness(None);
    let at = slot(&h, ADD_IMAGES).center();
    to(&mut h, at);
    click(&mut h, at, PointerButton::Secondary);
    assert!(!rows(&h).is_empty(), "the right click opens it");
    let aside = canvas(&h);
    to(&mut h, aside);
    h.run_steps(LEFT);
    assert!(!rows(&h).is_empty(), "it stays without the pointer");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(rows(&h).is_empty(), "Escape closes it");
}

#[test]
fn a_press_on_the_canvas_closes_it_and_paints() {
    let mut h = harness(None);
    let (at, on) = (slot(&h, "Gradient Tool").center(), canvas(&h));
    let history = past(&h);
    to(&mut h, at);
    assert_eq!(rows(&h), GRADIENTS);
    h.event(Event::PointerMoved(on));
    press(&mut h, on, PointerButton::Primary, true);
    h.event(Event::PointerMoved(on + egui::vec2(20.0, 0.0)));
    h.run_steps(1);
    assert!(rows(&h).is_empty(), "the press closes it at once");
    press(&mut h, on + egui::vec2(20.0, 0.0), PointerButton::Primary, false);
    h.run_steps(3);
    assert_eq!(past(&h), history + 1, "the same press painted a stroke");
}

#[test]
fn arrow_down_enters_the_flyouts_rows() {
    let mut h = harness(None);
    let at = slot(&h, "Gradient Tool").center();
    to(&mut h, at);
    assert!(!h.query_all_by_role(Role::MenuItemCheckBox).any(|row| row.is_focused()), "opening leaves the keyboard alone");
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    assert!(h.query_all_by_role(Role::MenuItemCheckBox).any(|row| row.is_focused()), "Down goes to a row");
}

#[test]
fn a_two_column_toolbar_does_not_cover_the_neighbouring_tool_column_on_hover() {
    let mut h = harness(None);
    h.state_mut().run("window.panel.float", json!({"panel": "toolbar", "column": true, "x": 350.0, "y": 90.0})).unwrap();
    h.run_steps(4);
    h.query_by_label("Show in two columns").expect("the floating toolbar's column button").click();
    h.run_steps(4);
    let at = h.query_all_by_label("Gradient Tool").rfind(|node| node.rect().width() >= 16.0).expect("the floating toolbar shows Gradient Tool").rect().center();
    to(&mut h, at);
    let rail = h.get_by_role_and_label(Role::Toolbar, "Tools").rect();
    let buttons: Vec<Rect> = h
        .query_all_by_role(Role::Button)
        .chain(h.query_all_by_role(Role::RadioButton))
        .map(|node| node.rect())
        .filter(|rect| rail.contains(rect.center()) && rect.width() >= 16.0 && rect.height() >= 16.0)
        .collect();
    let rows = h.query_all_by_role(Role::MenuItemCheckBox).map(|node| node.rect()).collect::<Vec<_>>();
    assert!(
        !rows.iter().any(|row| buttons.iter().any(|button| row.intersects(*button))),
        "the hover flyout must not overlap a neighbouring tool in the two-column toolbar: rows={rows:?}, buttons={buttons:?}"
    );
    for label in ["Screen Mode", ADD_IMAGES] {
        let at = h
            .query_all_by_role(Role::Button)
            .chain(h.query_all_by_role(Role::RadioButton))
            .filter(|node| node.accesskit_node().label().is_some_and(|name| name.ends_with(label)))
            .map(|node| node.rect())
            .find(|rect| rail.contains_rect(*rect))
            .unwrap_or_else(|| panic!("the floating toolbar shows {label}"))
            .center();
        to(&mut h, at);
        assert!(self::rows(&h).is_empty(), "{label} does not open on hover in two columns");
        click(&mut h, at, PointerButton::Secondary);
        assert!(!self::rows(&h).is_empty(), "{label} still opens on right click");
        h.key_press(Key::Escape);
        h.run_steps(3);
    }
}

#[test]
fn nothing_opens_with_the_preference_off_or_under_a_dialog() {
    let mut h = harness(Some(false));
    let every = ["Gradient Tool", "Screen Mode", ADD_IMAGES];
    let slots = every.map(|label| slot(&h, label).center());
    for case in ["off", "dialog"] {
        if case == "dialog" {
            let aside = canvas(&h);
            to(&mut h, aside);
            crate::prefs_ui::open_preferences(h.state_mut(), "general");
            h.run_steps(4);
            h.state_mut().run("prefs.set", json!({"path": PREF, "value": true})).unwrap();
        }
        for (label, at) in every.into_iter().zip(slots) {
            to(&mut h, at);
            assert!(rows(&h).is_empty(), "{case}: {label}");
        }
    }
}
