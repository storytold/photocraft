//! #19864: a single click into the Brush options bar's Opacity or Flow field puts a caret at the click and selects
//! nothing, so a typed digit is inserted there, as in the reference application. A double-click still selects the
//! whole value, and Tab into a field selects its value. The real window, the real pointer.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The desktop shell on a white document with the Brush picked at 100 % opacity and flow.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.ui.tool = Tool::Brush;
        crate::paint_mouse::sync_tool_brush(&mut app);
        app.run("tools.setBrush", json!({"brush": {"opacity": 1.0, "flow": 1.0}})).unwrap();
        app
    });
    h.run_steps(8);
    h
}

fn field<'a>(h: &'a H, name: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == name))
        .unwrap_or_else(|| panic!("the {name} field"))
}

/// The text the field shows.
fn text(h: &H, name: &str) -> String {
    field(h, name).accesskit_node().value().unwrap_or_default().to_string()
}

/// The text the focused field reports selected: empty for a caret.
fn selected(h: &H, name: &str) -> String {
    let node = field(h, name);
    assert!(node.is_focused(), "{name} has the focus");
    node.accesskit_node().text_selection().map(|range| if range.is_degenerate() { String::new() } else { range.text() }).expect("the field reports its caret")
}

/// A point inside the field's digits: just right of its left edge, past the padding, before the last digit.
fn in_digits(h: &H, name: &str) -> Pos2 {
    let rect = field(h, name).rect();
    egui::pos2(rect.left() + rect.height().min(rect.width() / 3.0), rect.center().y)
}

fn click(h: &mut H, at: Pos2, times: usize) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for _ in 0..times {
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(2);
}

fn digits(text: &str) -> usize {
    text.chars().filter(char::is_ascii_digit).count()
}

#[test]
fn a_single_click_places_a_caret_and_a_digit_is_inserted_there() {
    for name in ["Opacity", "Flow"] {
        let mut h = harness();
        let before = text(&h, name);
        assert_eq!(digits(&before), 3, "{name} opens at 100: {before:?}");
        let at = in_digits(&h, name);
        click(&mut h, at, 1);
        assert_eq!(selected(&h, name), "", "a single click in {name} selects nothing");
        h.event(Event::Text("5".into()));
        h.run_steps(2);
        let after = text(&h, name);
        assert_eq!(digits(&after), 4, "{name}: the 5 is inserted into 100, not over it: {after:?}");
    }
}

#[test]
fn a_double_click_selects_the_whole_value() {
    for name in ["Opacity", "Flow"] {
        let mut h = harness();
        let at = in_digits(&h, name);
        click(&mut h, at, 2);
        assert!(selected(&h, name).starts_with("100"), "a double-click in {name} selects the value: {:?}", selected(&h, name));
    }
}

#[test]
fn tab_into_flow_selects_its_value() {
    let mut h = harness();
    let at = in_digits(&h, "Opacity");
    click(&mut h, at, 1);
    h.key_press(Key::Tab);
    h.run_steps(3);
    assert!(selected(&h, "Flow").starts_with("100"), "Tab into Flow selects its value: {:?}", selected(&h, "Flow"));
}
