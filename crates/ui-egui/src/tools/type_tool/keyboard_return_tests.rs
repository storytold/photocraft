//! #33033: after a control is clicked during a text edit, the keys go on reaching the text. The whole window, with
//! pointer and key events.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::state::Tool;

pub(super) type H = Harness<'static, Box<PhotocraftApp>>;

pub(super) fn click_at(h: &mut H, pos: Pos2) {
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
}

/// The options bar's control of that name: the topmost one.
fn control(h: &H, role: Role, name: &str) -> Pos2 {
    h.query_all_by_role(role)
        .filter(|node| node.accesskit_node().label().as_deref() == Some(name))
        .map(|node| node.rect())
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .unwrap_or_else(|| panic!("no {name}"))
        .center()
}

fn editing() -> H {
    editing_with(Tool::Type)
}

/// [`editing`] with either kind of type session.
fn editing_with(tool: Tool) -> H {
    editing_in_with(PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default()), tool)
}

/// An edit of `ab` with all of it selected, in a new document of `app`.
pub(super) fn editing_in(app: Box<PhotocraftApp>) -> H {
    editing_in_with(app, Tool::Type)
}

fn editing_in_with(mut app: Box<PhotocraftApp>, tool: Tool) -> H {
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    let mut h = app_harness(app);
    let canvas = h.state().last_canvas_rect.center();
    click_at(&mut h, canvas);
    h.run_steps(2);
    h.event(Event::Text("ab".into()));
    h.run_steps(2);
    tap(&mut h, Key::A, Modifiers::COMMAND);
    h
}

/// Clicks into the bar's size field, which keeps the keys while it is typed in.
fn click_size_field(h: &mut H) {
    let size = control(h, Role::SpinButton, "Set font size");
    click_at(h, size);
    h.run_steps(4);
    let focused = h.query_all_by_role(Role::SpinButton).any(|node| node.is_focused());
    assert!(focused, "the size field has the keys");
}

/// Types the letter `m` as the platform sends it, key and text, in the very next frame.
fn type_m(h: &mut H) {
    for pressed in [true, false] {
        h.event(Event::Key { key: Key::M, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        if pressed {
            h.event(Event::Text("m".into()));
        }
    }
    h.run_steps(3);
}

#[track_caller]
pub(super) fn assert_m_replaced_the_selection(h: &mut H, what: &str) {
    type_m(h);
    assert!(h.state().ui.text_edit.is_some(), "{what}: the edit stays open");
    assert_eq!(h.state().ui.tool, Tool::Type, "{what}: the letter picks no tool");
    assert_eq!(h.state_mut().run("type.info", json!({})).unwrap()["text"], "m", "{what}");
}

/// The next round: a fresh edit text, all of it selected.
fn select_ab_again(h: &mut H) {
    tap(h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("ab".into()));
    h.run_steps(2);
    tap(h, Key::A, Modifiers::COMMAND);
    assert_eq!(h.state_mut().run("type.info", json!({})).unwrap()["text"], "ab");
}

#[test]
fn letters_after_a_control_is_done_go_into_the_text() {
    let mut h = editing();
    let center = control(&h, Role::Button, "Center text");
    click_at(&mut h, center);
    assert_m_replaced_the_selection(&mut h, "Center");

    select_ab_again(&mut h);
    click_size_field(&mut h);
    tap(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("80".into()));
    h.run_steps(2);
    assert_eq!(h.state_mut().run("type.info", json!({})).unwrap()["text"], "ab", "the digits are the field's");
    tap(&mut h, Key::Enter, Modifiers::NONE);
    assert_m_replaced_the_selection(&mut h, "size");

    select_ab_again(&mut h);
    let well = control(&h, Role::ColorWell, "Text color");
    click_at(&mut h, well);
    h.run_steps(3);
    assert!(h.state().dialog_open(), "the well opens the Color Picker");
    // Keys inside the dialog do not change where the focus goes after it.
    tap(&mut h, Key::Tab, Modifiers::NONE);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    assert!(!h.state().dialog_open(), "Enter is its OK");
    assert_m_replaced_the_selection(&mut h, "colour");

    // A list the click opened keeps the keys while it is open, and gives them to the text when it closes.
    select_ab_again(&mut h);
    let style = h.get_by_label("Set font style").rect().center();
    click_at(&mut h, style);
    h.run_steps(4);
    let open = |h: &H| !craft::ui::runtime::overlay::open_popups(&h.ctx).is_empty();
    assert!(open(&h), "the click opens the list and it stays open");
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert!(!open(&h), "Escape closes it");
    assert_m_replaced_the_selection(&mut h, "font style list");

    tap(&mut h, Key::Enter, Modifiers::COMMAND);
    assert!(h.state().ui.text_edit.is_none(), "Ctrl+Enter commits");
}

/// The bar stays usable by keyboard: a control reached with Tab keeps the focus.
#[test]
fn a_control_reached_with_tab_keeps_the_keyboard() {
    let mut h = editing();
    click_size_field(&mut h);
    tap(&mut h, Key::Tab, Modifiers::NONE);
    h.run_steps(4);
    assert!(!h.query_all_by_role(Role::MultilineTextInput).any(|node| node.is_focused()), "the text does not take the keys back");
    assert!(craft::ui::runtime::focus::has_any(&h.ctx), "the next control has them");
}

/// #34075: with only a caret in the text, a size entered in the bar is for the letters typed next.
#[test]
fn a_size_entered_at_a_caret_styles_only_the_letters_typed_next() {
    let runs = |h: &H| {
        let app = h.state();
        let layer = app.ui.text_edit.as_ref().expect("the edit stays open").layer;
        let doc = &app.session.active().expect("a document").doc;
        let text = super::text_layer(doc, photocraft_doc::LayerId(layer)).expect("a text layer");
        text.char_runs().iter().map(|run| (run.len, run.style.size_pt)).collect::<Vec<_>>()
    };
    for tool in [Tool::Type, Tool::HorizontalTypeMask] {
        let mut h = editing_with(tool);
        tap(&mut h, Key::ArrowRight, Modifiers::NONE);
        let before = runs(&h);
        assert!(before.iter().all(|run| run.1 != 30.0), "{tool:?}: the text starts in another size");
        click_size_field(&mut h);
        tap(&mut h, Key::A, Modifiers::COMMAND);
        h.event(Event::Text("30".into()));
        h.run_steps(2);
        tap(&mut h, Key::Enter, Modifiers::NONE);
        assert_eq!(runs(&h), before, "{tool:?}: the letters already typed keep their size");
        assert_eq!(super::values::character_values(h.state()).size, Some(30.0), "{tool:?}: the field shows the entered size");
        type_m(&mut h);
        assert_eq!(runs(&h), [before[0], (1, 30.0)], "{tool:?}: only the next letter takes it");
    }
}
