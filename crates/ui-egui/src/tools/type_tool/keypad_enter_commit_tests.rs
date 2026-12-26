//! #15084: while editing type, the numeric keypad's Enter commits the edit, as Ctrl+Enter does, and the main Enter
//! key types a line break. egui reports both as `Key::Enter`; only the physical key tells them apart. Keys go through
//! full app frames (`raw_input_hook` included), as on the canvas.

use egui::accesskit::Role;
use egui::{Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::state::Tool;

fn harness(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    crate::canvas::testing::not_a_mac(app.ctx());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    app.ui.panels.context_task_bar = true;
    app_harness(app)
}

/// Clicks the canvas with the harness's tool and types `ab`: a new text session with the editor focused.
fn start_typing(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    let pos = h.state().last_canvas_rect.center();
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.event(egui::Event::Text("ab".into()));
    h.run_steps(2);
    assert!(h.query_all_by_role(Role::MultilineTextInput).any(|node| node.is_focused()), "the Type editor takes keyboard focus");
}

/// A press and release of Enter at the physical key `physical` (`Key::Enter` for the main key, `Key::NumpadEnter` for
/// the keypad's), without modifiers, as egui-winit and the web runner report them.
fn enter(h: &mut Harness<'_, Box<PhotocraftApp>>, physical: Key) {
    enter_with(h, physical, Modifiers::NONE);
}

fn enter_with(h: &mut Harness<'_, Box<PhotocraftApp>>, physical: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        h.event(egui::Event::Key { key: Key::Enter, physical_key: Some(physical), pressed, repeat: false, modifiers });
    }
    h.run_steps(3);
}

fn edited_text(h: &mut Harness<'_, Box<PhotocraftApp>>) -> String {
    h.state_mut().run("type.info", json!({})).unwrap()["text"].as_str().unwrap_or_default().to_owned()
}

fn layer_text(app: &PhotocraftApp, id: LayerId) -> String {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        other => panic!("{}", other.kind_name()),
    }
}

#[test]
fn keypad_enter_commits_where_the_main_enter_breaks_the_line() {
    for tool in [Tool::Type, Tool::VerticalType, Tool::HorizontalTypeMask, Tool::VerticalTypeMask] {
        let mut h = harness(tool);
        start_typing(&mut h);
        let layer = LayerId(h.state().ui.text_edit.as_ref().expect("a text edit is live").layer);

        enter(&mut h, Key::Enter);
        assert!(h.state().ui.text_edit.is_some(), "{tool:?}: the main Enter leaves the edit open");
        h.event(egui::Event::Text("cd".into()));
        h.run_steps(2);
        let typed = edited_text(&mut h);
        assert_eq!(typed.lines().collect::<Vec<_>>(), ["ab", "cd"], "{tool:?}: the main Enter types one line break: {typed:?}");

        enter(&mut h, Key::NumpadEnter);
        assert!(h.state().ui.text_edit.is_none(), "{tool:?}: the keypad Enter ends the edit");
        if matches!(tool, Tool::Type | Tool::VerticalType) {
            assert_eq!(layer_text(h.state(), layer), typed, "{tool:?}: the keypad Enter keeps the text and adds no line break");
        }
    }
}

/// Shift or Alt held with the keypad Enter does not turn it into another chord (the path shortcuts): it still commits.
#[test]
fn keypad_enter_with_shift_or_alt_still_commits_the_edit() {
    for modifiers in [Modifiers::SHIFT, Modifiers::ALT, Modifiers::SHIFT | Modifiers::ALT] {
        let mut h = harness(Tool::Type);
        start_typing(&mut h);
        let layer = LayerId(h.state().ui.text_edit.as_ref().expect("a text edit is live").layer);
        let typed = edited_text(&mut h);

        enter_with(&mut h, Key::NumpadEnter, modifiers);
        assert!(h.state().ui.text_edit.is_none(), "{modifiers:?}: the keypad Enter ends the edit");
        assert_eq!(layer_text(h.state(), layer), typed, "{modifiers:?}: the text is kept with no line break");
    }
}

/// The keypad Enter commits only the canvas editor's session: in a field that has the keyboard it is that field's
/// Enter, as the main Enter is.
#[test]
fn keypad_enter_in_the_task_bar_size_field_applies_the_size_and_keeps_the_edit() {
    let mut h = harness(Tool::Type);
    start_typing(&mut h);
    tap(&mut h, Key::A, Modifiers::COMMAND);
    let size = |h: &Harness<'_, Box<PhotocraftApp>>| {
        let app = h.state();
        let layer = app.ui.text_edit.as_ref().expect("a text edit is live").layer;
        let doc = &app.session.active().expect("a document").doc;
        super::text_layer(doc, LayerId(layer)).expect("a text layer").char_runs()[0].style.size_pt
    };
    let before = size(&h);
    let wanted = before * 2.0;

    h.get_by_role_and_label(Role::SpinButton, "Size").click();
    h.run_steps(2);
    tap(&mut h, Key::A, Modifiers::COMMAND);
    h.event(egui::Event::Text(format!("{wanted}")));
    h.run_steps(3);
    enter(&mut h, Key::NumpadEnter);

    assert!(h.state().ui.text_edit.is_some(), "the text edit stays open");
    let after = size(&h);
    assert!((after - wanted).abs() < 0.5, "the text takes the typed size: {before} -> {after}, wanted {wanted}");
}
