//! #27175: while an Eyedropper press is held on the image, the Info panel keeps the labels of its colour cells, shows
//! no values in them and follows the pointer with X and Y. The values come back at the release.
//! Real pointer input through the whole app, the Info panel open beside the canvas.

use craft::behavior::kurbo::Point;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::json;

use super::readings;
use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The document's one colour, and its readout.
const FILL: &str = "#7b2d4e";
const RGB: [u8; 3] = [123, 45, 78];

fn window(tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 240, "height": 160, "background": FILL})).unwrap();
    app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    app.ui.panels.context_task_bar = false;
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    app_harness(app)
}

fn move_to(h: &mut H, at: [f64; 2]) {
    let pos = crate::canvas::testing::view(h.state()).expect("the canvas shows the document").to_screen(Point::new(at[0], at[1]));
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
}

/// The primary button goes down or up at the document point `at`.
fn button(h: &mut H, at: [f64; 2], pressed: bool, modifiers: Modifiers) {
    let pos = crate::canvas::testing::view(h.state()).unwrap().to_screen(Point::new(at[0], at[1]));
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
    h.run_steps(2);
}

fn rgb(h: &mut H) -> Option<[u8; 3]> {
    readings(h.state_mut(), &[]).color.map(|color| color.rgb)
}

fn position(h: &mut H) -> Option<[String; 2]> {
    readings(h.state_mut(), &[]).position.map(|at| at.map(|label| label.as_str().to_owned()))
}

/// The texts the Info panel draws.
fn drawn(h: &H) -> Vec<String> {
    let panel = h.get_by_role_and_label(Role::TabPanel, "Info").rect();
    h.query_all(by().include_labels())
        .filter(|node| node.accesskit_node().role() == Role::Label && panel.contains(node.rect().center()))
        .filter_map(|node| node.accesskit_node().label().or_else(|| node.accesskit_node().value()))
        .collect()
}

/// The texts of `drawn` that are not numbers, percentages or a dash: the names of the cells.
fn names(drawn: &[String]) -> Vec<&String> {
    drawn.iter().filter(|text| text.chars().any(char::is_alphabetic)).collect()
}

fn shows_colour(drawn: &[String]) -> bool {
    RGB.iter().all(|byte| drawn.iter().any(|text| *text == byte.to_string()))
}

#[test]
fn the_colour_cells_are_empty_while_the_eyedropper_is_held_and_filled_after_the_release() {
    let mut h = window(Tool::Eyedropper);
    move_to(&mut h, [30.0, 40.0]);
    assert_eq!(rgb(&mut h), Some(RGB), "hovering");
    button(&mut h, [30.0, 40.0], true, Modifiers::NONE);
    assert_eq!(rgb(&mut h), None, "pressed, before any move");
    move_to(&mut h, [90.0, 100.0]);
    assert_eq!(rgb(&mut h), None, "dragging");
    button(&mut h, [90.0, 100.0], false, Modifiers::NONE);
    assert_eq!(rgb(&mut h), Some(RGB), "released, without another move");
}

#[test]
fn x_and_y_follow_the_pointer_while_the_eyedropper_is_held() {
    let mut h = window(Tool::Eyedropper);
    move_to(&mut h, [30.5, 40.5]);
    button(&mut h, [30.5, 40.5], true, Modifiers::NONE);
    for at in [[90.5, 100.5], [200.5, 20.5]] {
        move_to(&mut h, at);
        let [x, y] = position(&mut h).expect("X and Y");
        assert!(x.starts_with(&at[0].floor().to_string()) && y.starts_with(&at[1].floor().to_string()), "{at:?}: {x}, {y}");
    }
}

#[test]
fn the_open_panel_keeps_its_labels_and_drops_only_the_values_during_the_press() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = window(Tool::Eyedropper);
    move_to(&mut h, [30.0, 40.0]);
    let hover = drawn(&h);
    assert!(shows_colour(&hover), "hovering: {hover:?}");
    button(&mut h, [30.0, 40.0], true, Modifiers::NONE);
    let held = drawn(&h);
    assert!(!RGB.iter().any(|byte| held.contains(&byte.to_string())), "held: {held:?}");
    assert_eq!(names(&held), names(&hover), "the cells keep their names");
    button(&mut h, [30.0, 40.0], false, Modifiers::NONE);
    assert!(shows_colour(&drawn(&h)), "released: {:?}", drawn(&h));
}

#[test]
fn an_indexed_document_drops_its_idx_value_during_the_press_too() {
    let mut h = window(Tool::Eyedropper);
    h.state_mut().run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    h.run_steps(3);
    move_to(&mut h, [30.0, 40.0]);
    assert!(matches!(readings(h.state_mut(), &[]).index, Some(Some(_))), "hovering");
    button(&mut h, [30.0, 40.0], true, Modifiers::NONE);
    assert_eq!(readings(h.state_mut(), &[]).index, Some(None), "the row stays, empty");
}

#[test]
fn other_tools_keep_the_colour_values_while_the_button_is_held() {
    for tool in [Tool::RectMarquee, Tool::ColorSampler, Tool::Hand] {
        let mut h = window(tool);
        move_to(&mut h, [30.0, 40.0]);
        button(&mut h, [30.0, 40.0], true, Modifiers::NONE);
        move_to(&mut h, [60.0, 70.0]);
        assert_eq!(rgb(&mut h), Some(RGB), "{tool:?}");
    }
}

#[test]
fn placing_a_colour_sampler_with_shift_keeps_the_colour_values() {
    let mut h = window(Tool::Eyedropper);
    move_to(&mut h, [30.0, 40.0]);
    button(&mut h, [30.0, 40.0], true, Modifiers::SHIFT);
    assert_eq!(rgb(&mut h), Some(RGB), "this press samples nothing");
}

#[test]
fn a_press_that_ended_while_another_tool_was_selected_leaves_no_empty_cells() {
    let mut h = window(Tool::Eyedropper);
    move_to(&mut h, [30.0, 40.0]);
    button(&mut h, [30.0, 40.0], true, Modifiers::NONE);
    h.state_mut().ui.tool = Tool::Hand;
    h.run_steps(2);
    button(&mut h, [30.0, 40.0], false, Modifiers::NONE);
    h.state_mut().ui.tool = Tool::Eyedropper;
    h.run_steps(2);
    move_to(&mut h, [60.0, 70.0]);
    assert_eq!(rgb(&mut h), Some(RGB), "no button is held");
}

#[test]
fn a_pan_with_space_after_such_a_press_keeps_the_colour_values() {
    let mut h = window(Tool::Eyedropper);
    move_to(&mut h, [30.0, 40.0]);
    button(&mut h, [30.0, 40.0], true, Modifiers::NONE);
    h.state_mut().ui.tool = Tool::Hand;
    h.run_steps(2);
    button(&mut h, [30.0, 40.0], false, Modifiers::NONE);
    h.state_mut().ui.tool = Tool::Eyedropper;
    h.run_steps(2);
    h.event(Event::Key { key: egui::Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    button(&mut h, [30.0, 40.0], true, Modifiers::NONE);
    move_to(&mut h, [60.0, 70.0]);
    assert_eq!(rgb(&mut h), Some(RGB), "the held button pans and samples nothing");
}
