//! #27776: a right click on the empty part of the main window's document tab bar opens a menu for the bar: gather, close
//! and close the others of the active document, start or open one (real app).

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

const ROWS: [&str; 7] = ["Consolidate All to Here", "Close", "Close All", "Close Others", "New Document…", "Open Document…", "Enable Content Credentials"];

/// The app with documents A, B and C, and B, not the first tab, active.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for name in ["docA", "docB", "docC"] {
            app.run("file.new", json!({"width": 400, "height": 300, "name": name})).unwrap();
        }
        app.session.set_active(1);
        app
    });
    h.run_steps(4);
    h
}

fn names(h: &H) -> Vec<String> {
    h.state().session.documents().iter().map(|st| st.doc.name.clone()).collect()
}

fn tab(h: &H, name: &str) -> Rect {
    h.query_all_by_role(Role::Tab).find(|n| n.accesskit_node().label().is_some_and(|label| label.contains(name))).expect("the document's tab").rect()
}

/// A point on the bar well after its last tab.
fn empty_bar(h: &H) -> Pos2 {
    tab(h, "docC").right_center() + vec2(150.0, 0.0)
}

fn secondary(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerMoved(pos));
    h.event(Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

fn right_click(h: &mut H, at: Pos2) {
    secondary(h, at, true);
    secondary(h, at, false);
    h.run_steps(2);
}

/// The open menu's entries from top to bottom: label, whether it is enabled, and where it is.
fn rows(h: &H) -> Vec<(String, bool, Rect)> {
    let mut rows: Vec<_> = h
        .query_all_by_role(Role::MenuItem)
        .filter(|n| std::iter::successors(n.accesskit_node().parent(), |p| p.parent()).any(|p| p.role() == Role::Menu))
        .map(|n| (n.accesskit_node().label().unwrap_or_default(), !n.accesskit_node().is_disabled(), n.rect()))
        .collect();
    rows.sort_by(|a, b| a.2.top().total_cmp(&b.2.top()));
    rows
}

fn labels(h: &H) -> Vec<String> {
    rows(h).into_iter().map(|(label, ..)| label).collect()
}

fn enabled(h: &H, label: &str) -> bool {
    rows(h).into_iter().find(|(l, ..)| l == label).expect("the menu's row").1
}

fn pick(h: &mut H, label: &str) {
    let at = rows(h).into_iter().find(|(l, ..)| l == label).expect("the menu's row").2.center();
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.run_steps(2);
}

#[test]
fn a_right_click_on_the_empty_bar_opens_its_menu_at_the_pointer() {
    let mut h = harness();
    let at = empty_bar(&h);
    right_click(&mut h, at);
    assert_eq!(labels(&h), ROWS);
    let rows = rows(&h);
    let first = rows[0].2;
    assert!((first.left() - at.x).abs() < 40.0 && (first.top() - at.y).abs() < 40.0, "the menu {first:?} opens at {at:?}");
    // Only the gap a separator takes is wider than the others: before New Document… and before the credentials entry.
    let gaps: Vec<bool> = rows.windows(2).map(|pair| pair[1].2.top() - pair[0].2.bottom() > 2.0).collect();
    assert_eq!(gaps, [false, false, false, true, false, true]);
}

#[test]
fn close_closes_the_active_document_after_its_save_prompt() {
    let mut h = harness();
    let at = empty_bar(&h);
    right_click(&mut h, at);
    pick(&mut h, "Close");
    assert_eq!(names(&h), ["docA", "docC"]);

    let active = h.state().session.active_index();
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(2);
    right_click(&mut h, at);
    pick(&mut h, "Close");
    assert!(h.state().discard.is_some(), "an edited document asks first");
    assert_eq!(names(&h).len(), 2);
    assert_eq!(h.state().session.active_index(), active);
}

/// #27779: the credentials entry switches the active document, as Close closes it.
#[test]
fn the_credentials_entry_switches_the_active_document() {
    let mut h = harness();
    let at = empty_bar(&h);
    right_click(&mut h, at);
    pick(&mut h, "Enable Content Credentials");
    let on: Vec<bool> = h.state().session.documents().iter().map(|st| st.doc.content_credentials).collect();
    assert_eq!(on, [false, true, false]);
}

#[test]
fn close_others_keeps_the_active_document() {
    let mut h = harness();
    let at = empty_bar(&h);
    right_click(&mut h, at);
    pick(&mut h, "Close Others");
    assert_eq!(names(&h), ["docB"]);

    right_click(&mut h, at);
    assert!(!enabled(&h, "Close Others"), "one document has no others");
    assert!(!enabled(&h, "Consolidate All to Here"), "one tab has nothing to gather");
    assert!(enabled(&h, "Close"));
}

/// With a second view of the active document, Close closes the active view alone, as on its tab.
#[test]
fn close_of_a_document_with_two_views_closes_the_active_view() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    h.run_steps(4);
    let doc = h.state().session.active().unwrap().doc.id;
    let active = super::document_windows::active_key(h.state()).unwrap();
    let before = super::document_windows::views_of(h.state(), doc);
    assert_eq!(before.len(), 2);
    let at = empty_bar(&h);
    right_click(&mut h, at);
    pick(&mut h, "Close");
    let kept: Vec<_> = before.into_iter().filter(|&key| key != active).collect();
    assert_eq!(super::document_windows::views_of(h.state(), doc), kept);
    assert_eq!(names(&h).len(), 3);
}

/// A tab, also after the bar's own menu was open, still gives the tab menu for that tab; its close button and a drag
/// that only ends on the bar give no menu for the bar.
#[test]
fn a_right_click_elsewhere_does_not_open_the_bars_menu() {
    let mut h = harness();
    let at = empty_bar(&h);
    right_click(&mut h, at);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(labels(&h).is_empty());

    let on_tab = tab(&h, "docA").center();
    right_click(&mut h, on_tab);
    assert!(labels(&h).iter().any(|label| label == "Move to New Window"), "{:?}", labels(&h));
    pick(&mut h, "Close");
    assert_eq!(names(&h), ["docB", "docC"], "the clicked tab's document closes, not the active one");

    let close = h
        .query_all_by_role(Role::Button)
        .find(|n| n.accesskit_node().label().is_some_and(|label| label.starts_with("Close docB")))
        .expect("the tab's close button")
        .rect()
        .center();
    right_click(&mut h, close);
    assert_ne!(labels(&h), ROWS);
    h.key_press(Key::Escape);
    h.run_steps(4);

    let canvas = h.state().last_canvas_rect.center();
    let at = empty_bar(&h);
    secondary(&mut h, canvas, true);
    secondary(&mut h, at, false);
    assert!(!labels(&h).iter().any(|label| label == "Close Others"), "a drag from the canvas released on the bar: {:?}", labels(&h));
}

/// A pass can hold a release and the next press: the press that began the click decides, not the later one.
#[test]
fn a_press_after_the_release_in_the_same_pass_does_not_decide() {
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    let mut h = harness();
    let canvas = h.state().last_canvas_rect.center();
    let at = empty_bar(&h);
    secondary(&mut h, canvas, true);
    h.input_mut().events.extend([Event::PointerMoved(at), button(at, false), button(at, true)]);
    h.run_steps(3);
    assert!(!labels(&h).iter().any(|label| label == "Close Others"), "the drag began on the canvas: {:?}", labels(&h));

    let mut h = harness();
    secondary(&mut h, at, true);
    h.input_mut().events.extend([button(at, false), Event::PointerMoved(canvas), button(canvas, true)]);
    h.run_steps(3);
    assert_eq!(labels(&h), ROWS, "the click began and ended on the bar");
}

/// A pen's barrel press reaches the strip only as the runtime's mapped secondary button (egui holds a primary contact).
/// A pass holding the release of a drag that began on the canvas and then a press on the bar is no click on the bar;
/// a click that begins and ends on the bar in one pass still is one.
#[test]
fn a_barrel_release_and_press_on_the_bar_in_one_pass_open_no_menu_for_a_canvas_drag() {
    let touch = |phase, pos| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(9), phase, pos, force: None };
    let primary = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let barrel = |h: &mut H| {
        let held = std::rc::Rc::new(std::cell::Cell::new(true));
        let mut was_held = false;
        h.state_mut().services.pen_barrel = Some(Box::new(move || {
            let now = held.get();
            let pressed = now && !was_held;
            was_held = now;
            crate::pen_barrel::BarrelInput { held: now, pressed, clicked: false, tipless: false }
        }));
    };
    let step = |h: &mut H, events: Vec<Event>| {
        h.input_mut().events.extend(events);
        h.step();
    };

    let mut h = harness();
    barrel(&mut h);
    let canvas = h.state().last_canvas_rect.center();
    let at = empty_bar(&h);
    step(&mut h, vec![Event::PointerMoved(canvas)]);
    step(&mut h, vec![touch(egui::TouchPhase::Start, canvas), primary(canvas, true)]);
    step(&mut h, vec![]);
    step(&mut h, vec![Event::PointerMoved(at), touch(egui::TouchPhase::End, at), primary(at, false), touch(egui::TouchPhase::Start, at), primary(at, true)]);
    h.run_steps(3);
    assert!(!labels(&h).iter().any(|label| label == "Close Others"), "the drag began on the canvas: {:?}", labels(&h));

    let mut h = harness();
    barrel(&mut h);
    let at = empty_bar(&h);
    step(&mut h, vec![Event::PointerMoved(at)]);
    step(&mut h, vec![touch(egui::TouchPhase::Start, at), primary(at, true), touch(egui::TouchPhase::End, at), primary(at, false)]);
    h.run_steps(3);
    assert_eq!(labels(&h), ROWS, "the click began and ended on the bar");
}

/// The bar's own menu lies over part of the bar: a press on it is not one on the bar. A press beside it is.
#[test]
fn a_press_on_the_open_menu_does_not_count_as_one_on_the_bar() {
    let mut h = harness();
    let at = empty_bar(&h);
    let beside = at - vec2(60.0, 0.0);
    let opened_beside = |h: &H| rows(h).first().is_some_and(|row| (row.2.left() - beside.x).abs() < 40.0);
    right_click(&mut h, at);
    secondary(&mut h, at + vec2(8.0, 4.0), true);
    secondary(&mut h, beside, false);
    assert!(!opened_beside(&h), "{:?}", rows(&h));

    h.key_press(Key::Escape);
    h.run_steps(4);
    right_click(&mut h, at);
    right_click(&mut h, beside);
    assert!(opened_beside(&h), "a click beside the open menu moves it: {:?}", rows(&h));
}

/// A press the strip never saw (it was hidden, or the button went down outside the window) counts for nothing, also
/// after an earlier click on the bar.
#[test]
fn a_release_without_a_press_does_not_reuse_an_earlier_one() {
    let mut h = harness();
    let at = empty_bar(&h);
    right_click(&mut h, at);
    assert_eq!(labels(&h), ROWS);
    h.key_press(Key::Escape);
    h.run_steps(4);
    secondary(&mut h, at, false);
    assert!(labels(&h).is_empty(), "{:?}", labels(&h));
}

/// A right drag that began on a tab or its close button and ends on the empty bar is not a click on the bar.
#[test]
fn a_drag_from_a_tab_released_on_the_empty_bar_opens_no_menu() {
    let mut h = harness();
    let at = empty_bar(&h);
    let on_tab = tab(&h, "docA").center();
    secondary(&mut h, on_tab, true);
    secondary(&mut h, at, false);
    assert!(!labels(&h).iter().any(|label| label == "Close Others"), "{:?}", labels(&h));

    let close = h
        .query_all_by_role(Role::Button)
        .find(|n| n.accesskit_node().label().is_some_and(|label| label.starts_with("Close docA")))
        .expect("the tab's close button")
        .rect()
        .center();
    secondary(&mut h, close, true);
    secondary(&mut h, at, false);
    assert!(!labels(&h).iter().any(|label| label == "Close Others"), "{:?}", labels(&h));

    right_click(&mut h, at);
    assert_eq!(labels(&h), ROWS, "a click on the empty bar still opens it");
}

/// The bar's menu works on the active view: when another becomes active while it is open, it closes.
#[test]
fn the_menu_closes_when_another_document_becomes_active() {
    let mut h = harness();
    let at = empty_bar(&h);
    right_click(&mut h, at);
    assert_eq!(labels(&h), ROWS);
    h.state_mut().session.set_active(0);
    h.run_steps(4);
    assert!(labels(&h).is_empty(), "{:?}", labels(&h));
    assert_eq!(names(&h).len(), 3);
}

/// Not measured in the reference, so unchanged: no menu while the active document is in a floating window.
#[test]
fn no_menu_while_the_active_document_floats() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let id = h.state().session.documents()[0].doc.id.0;
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": id})).unwrap();
    h.run_steps(4);
    h.state_mut().session.set_active(0);
    h.run_steps(2);
    let at = empty_bar(&h);
    right_click(&mut h, at);
    assert!(labels(&h).is_empty(), "{:?}", labels(&h));

    h.state_mut().session.set_active(1);
    h.run_steps(2);
    right_click(&mut h, at);
    assert!(enabled(&h, "Consolidate All to Here"), "a floating window to gather");
}
