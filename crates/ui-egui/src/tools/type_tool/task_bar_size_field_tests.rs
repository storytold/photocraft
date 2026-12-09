//! #22348: the Type task bar's Size field changes the size of the text being edited when the typed size commits.

use egui::accesskit::Role;
use egui::{Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::state::Tool;

/// A new text layer being edited with all its text selected, the task bar under it.
fn editing() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Type;
    app.ui.panels.context_task_bar = true;
    let mut h = app_harness(app);
    let pos = h.state().last_canvas_rect.center();
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
    h.event(egui::Event::Text("Lorem".into()));
    h.run_steps(2);
    tap(&mut h, Key::A, Modifiers::COMMAND);
    h
}

/// The size of the edited layer's first run, in points.
fn size(h: &Harness<'_, Box<PhotocraftApp>>) -> f32 {
    let app = h.state();
    let layer = app.ui.text_edit.as_ref().expect("a text edit is live").layer;
    let doc = &app.session.active().expect("a document").doc;
    super::super::text_layer(doc, super::super::LayerId(layer)).expect("a text layer").char_runs()[0].style.size_pt
}

/// Clicks the task bar's Size field, selects its text and types `typed`.
fn type_size(h: &mut Harness<'_, Box<PhotocraftApp>>, typed: f32) {
    h.get_by_role_and_label(Role::SpinButton, "Size").click();
    h.run_steps(2);
    tap(h, Key::A, Modifiers::COMMAND);
    h.event(egui::Event::Text(format!("{typed}")));
    h.run_steps(3);
}

#[test]
fn typed_size_applies_to_the_selected_text_on_enter() {
    let mut h = editing();
    let before = size(&h);
    let wanted = before * 2.0;

    type_size(&mut h, wanted);
    assert_eq!(size(&h), before, "typing alone leaves the text as it is");
    tap(&mut h, Key::Enter, Modifiers::NONE);

    assert!(h.state().ui.text_edit.is_some(), "the text edit stays open");
    let after = size(&h);
    assert!((after - wanted).abs() < 0.5, "the text takes the typed size: {before} -> {after}, wanted {wanted}");
}

#[test]
fn escape_leaves_the_size_as_it_was() {
    let mut h = editing();
    let before = size(&h);

    type_size(&mut h, before * 2.0);
    tap(&mut h, Key::Escape, Modifiers::NONE);
    h.run_steps(2);

    assert_eq!(size(&h), before, "Escape drops the typed size");
}
