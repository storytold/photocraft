//! The Type task bar previews size drags and applies typed sizes on commit (#22348).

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

#[test]
fn dragging_size_resizes_the_selection_before_release() {
    drag_size(&mut editing(), size);
}

fn drag_size(h: &mut Harness<'static, Box<PhotocraftApp>>, read_size: impl Fn(&Harness<'static, Box<PhotocraftApp>>) -> f32) {
    let before = read_size(h);
    let start = h.get_by_role_and_label(Role::SpinButton, "Size").rect().center();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.hover_at(start);
    h.run_steps(1);
    h.event(button(start, true));
    h.run_steps(1);
    // Cross the drag threshold, then move in both directions with the same press.
    h.hover_at(start + egui::vec2(8.0, 0.0));
    h.run_steps(1);
    h.hover_at(start + egui::vec2(24.0, 0.0));
    h.run_steps(2);
    let larger = read_size(h);
    assert!(larger > before, "the selected text grows while dragging right");

    let end = start + egui::vec2(12.0, 0.0);
    h.hover_at(end);
    h.run_steps(2);
    let smaller = read_size(h);
    assert!(smaller < larger, "the selected text shrinks while dragging back");
    h.event(button(end, false));
    h.run_steps(2);
    assert_eq!(read_size(h), smaller, "release keeps the last preview");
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

/// A session that ends while a typed size is still pending (another layer selected) leaves no draft for the next
/// edit of the same layer: the field shows the layer's size again.
#[test]
fn a_new_edit_session_shows_the_layer_size_not_an_old_draft() {
    let mut h = editing();
    let before = size(&h);

    let draft = before * 2.0;
    type_size(&mut h, draft);
    h.state_mut().ui.text_edit = None;
    h.run_steps(2);
    let ctx = h.ctx.clone();
    super::super::editing::edit_active(h.state_mut(), &ctx).unwrap();

    for frame in 0..4 {
        h.step();
        let field = h.query_by_role_and_label(Role::SpinButton, "Size").unwrap_or_else(|| panic!("frame {frame}: the task bar's Size field is back"));
        let shown = field.value().unwrap_or_default();
        assert!(shown.starts_with(&format!("{before} ")), "frame {frame}: the field shows {shown}, not the layer's size {before} (old draft {draft})");
    }
    assert_eq!(size(&h), before, "the dropped edit changed nothing");
}

/// The type layer's task bar (selected and edited layer) has its own test file.
#[path = "../../task_bar_type_layer_tests.rs"]
mod task_bar_type_layer_tests;
