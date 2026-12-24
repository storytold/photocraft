//! Keys after a click in the Properties panel's Transform fields while a transform box is open (#25387).
//!
//! The click puts no caret in the field, so Ctrl/Cmd+A selected all behind the box, the digits set the layer's opacity
//! and Tab hid the panels. They stay in the panel now, as Enter does (#18645), and do nothing there.
//!
//! Each test drives the whole window with key and pointer events and reads back the document, the box and the chrome.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// A 800 × 600 document under the Move tool with two pixel layers, the upper one a 200 × 150 fill at (100, 100), or
/// with a live rectangle on top when `shape`.
fn harness(shape: bool) -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        for name in ["A", "B"] {
            app.run("layer.new.layer", json!({"name": name})).unwrap();
            app.run("select.rect", json!({"x": 100, "y": 100, "width": 200, "height": 150})).unwrap();
            app.run("edit.fill", json!({"color": "#cc6644"})).unwrap();
            app.run("select.deselect", json!({})).unwrap();
        }
        if shape {
            app.run("shape.create", json!({"kind": "rect", "rect": [300, 350, 200, 150], "fill": "#cc6644"})).unwrap();
        }
        app.ui.tool = Tool::Move;
        app.ui.extras.snap = false;
        app
    });
    h.run_steps(5);
    h
}

fn is_open(h: &H) -> bool {
    h.state().ui.transform.is_some()
}

/// Opens the box of `command` and changes it: W 125 % in the options bar.
fn open_changed(h: &mut H, command: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(4);
    assert!(is_open(h), "{command} opens the box");
    let before = quad(h);
    type_in_bar(h, "125");
    assert_ne!(quad(h), before, "{command}: the bar's W changes the box");
}

/// Selects all in the options bar's W, types `percent` and ends with Tab.
fn type_in_bar(h: &mut H, percent: &str) {
    let at = h.query_all_by_role_and_label(Role::SpinButton, "Width").next().expect("the bar's W").rect().center();
    click(h, at);
    press(h, Key::A, Modifiers::COMMAND);
    type_digits(h, percent);
    press(h, Key::Tab, Modifiers::NONE);
}

fn click(h: &mut H, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
}

fn click_in_panel(h: &mut H, label: &str) {
    let at = h.query_all_by_role_and_label(Role::SpinButton, label).find(|node| node.rect().min.y > 100.0).expect("the panel's field").rect().center();
    click(h, at);
}

fn key_event(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers }
}

fn press(h: &mut H, key: Key, modifiers: Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(3);
}

/// Types `digits` as the platform sends them: each key with the text it types.
fn type_digits(h: &mut H, digits: &str) {
    for digit in digits.chars() {
        let key = Key::from_name(&digit.to_string()).expect("a digit key");
        h.event(key_event(key, true, Modifiers::NONE));
        h.event(Event::Text(digit.to_string()));
        h.event(key_event(key, false, Modifiers::NONE));
        h.run_steps(3);
    }
}

fn quad(h: &H) -> [[f64; 2]; 4] {
    h.state().ui.transform.as_ref().expect("the box is open").session.quad().map(|p| [p.x, p.y])
}

fn steps(h: &H) -> Vec<String> {
    h.state().session.active().unwrap().history.entries()
}

fn selected(h: &H) -> bool {
    h.state().session.active().unwrap().doc.selection.is_some()
}

fn layer(h: &H) -> photocraft_doc::Layer {
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().clone()
}

/// Each of the keys alone, after a click in each field: no step, no selection, no change to the layer, the panels or the
/// box; then Enter leaves the box open and Escape cancels it.
#[test]
fn select_all_digits_and_tab_after_a_click_in_the_fields_do_nothing_under_the_box() {
    type Keys = fn(&mut H);
    let keys: [(&str, Keys); 4] = [
        ("Ctrl+A", |h| press(h, Key::A, Modifiers::COMMAND)),
        ("500", |h| type_digits(h, "500")),
        ("Tab", |h| press(h, Key::Tab, Modifiers::NONE)),
        ("Ctrl+A, 500, Tab", |h| {
            press(h, Key::A, Modifiers::COMMAND);
            type_digits(h, "500");
            press(h, Key::Tab, Modifiers::NONE);
        }),
    ];
    for (shape, command, field) in [
        (false, "edit.transform.skew", "Width"),
        (false, "edit.freeTransform", "X position"),
        (true, "edit.freeTransform", "Height"),
        (true, "edit.transform.skew", "Y position"),
    ] {
        for (name, send) in keys {
            let mut h = harness(shape);
            let (layer_before, steps_before) = (layer(&h), steps(&h));
            open_changed(&mut h, command);
            let boxed = quad(&h);
            click_in_panel(&mut h, field);
            send(&mut h);
            let case = format!("{command}, {field}, {name}");
            assert_eq!(steps(&h), steps_before, "{case}: no history step");
            assert!(!selected(&h), "{case}: nothing selected");
            assert!(layer(&h) == layer_before, "{case}: the layer as it was");
            assert!(!crate::view_cmds::chrome_hiding(h.state()), "{case}: the panels stay");
            assert!(is_open(&h), "{case}: the box stays open");
            assert_eq!(quad(&h), boxed, "{case}: the box keeps its values");
            press(&mut h, Key::Enter, Modifiers::NONE);
            assert!(is_open(&h), "{case}: Enter does not commit the box");
            press(&mut h, Key::Escape, Modifiers::NONE);
            assert!(!is_open(&h), "{case}: Escape cancels the box");
            assert_eq!(steps(&h), steps_before, "{case}: no step after Escape");
        }
    }
}

/// Tab and Enter in one batch of events, as a slow frame gets them: the Tab stays in the panel, so the Enter does too.
#[test]
fn a_tab_and_an_enter_in_one_batch_both_stay_in_the_panel() {
    let mut h = harness(false);
    open_changed(&mut h, "edit.freeTransform");
    click_in_panel(&mut h, "Width");
    for key in [Key::Tab, Key::Enter] {
        for pressed in [true, false] {
            h.event(key_event(key, pressed, Modifiers::NONE));
        }
    }
    h.run_steps(6);
    assert!(is_open(&h), "the box stays open");
    assert!(!crate::view_cmds::chrome_hiding(h.state()), "the panels stay");
}

/// The keys go back to where they belong: to the options bar's field after a click in it, and to the document once the
/// box is gone.
#[test]
fn the_keys_work_again_after_a_click_in_the_bar_and_after_the_box() {
    let mut h = harness(false);
    open_changed(&mut h, "edit.freeTransform");
    let boxed = quad(&h);
    click_in_panel(&mut h, "Width");
    type_in_bar(&mut h, "150");
    assert_ne!(quad(&h), boxed, "the bar's W takes the typed value");
    click_in_panel(&mut h, "Width");
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert!(!is_open(&h));
    let opacity = layer(&h).opacity;
    type_digits(&mut h, "5");
    assert_ne!(layer(&h).opacity, opacity, "a digit sets the layer's opacity");
    press(&mut h, Key::A, Modifiers::COMMAND);
    assert!(selected(&h), "Ctrl+A selects all");
    press(&mut h, Key::Tab, Modifiers::NONE);
    assert!(crate::view_cmds::chrome_hiding(h.state()), "Tab hides the panels");
}
