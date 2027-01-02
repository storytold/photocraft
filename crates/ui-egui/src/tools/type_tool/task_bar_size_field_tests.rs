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

fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

fn hold_size_drag(h: &mut Harness<'_, Box<PhotocraftApp>>) -> egui::Pos2 {
    let start = h.get_by_role_and_label(Role::SpinButton, "Size").rect().center();
    h.hover_at(start);
    h.run_steps(1);
    h.event(pointer(start, true));
    h.run_steps(1);
    // Cross the drag threshold, then move with the button still held.
    h.hover_at(start + egui::vec2(8.0, 0.0));
    h.run_steps(1);
    let held = start + egui::vec2(24.0, 0.0);
    h.hover_at(held);
    h.run_steps(2);
    held
}

fn drag_size(h: &mut Harness<'static, Box<PhotocraftApp>>, read_size: impl Fn(&Harness<'static, Box<PhotocraftApp>>) -> f32) {
    let before = read_size(h);
    let held = hold_size_drag(h);
    let larger = read_size(h);
    assert!(larger > before, "the selected text grows while dragging right");

    let end = held - egui::vec2(12.0, 0.0);
    h.hover_at(end);
    h.run_steps(2);
    let smaller = read_size(h);
    assert!(smaller < larger, "the selected text shrinks while dragging back");
    h.event(pointer(end, false));
    h.run_steps(2);
    assert_eq!(read_size(h), smaller, "release keeps the last preview");
}

/// The edited text, all selected, with its last three characters at half the size of the first two.
fn editing_mixed_sizes() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = editing();
    let ed = h.state().ui.text_edit.as_ref().unwrap();
    let params = json!({"layer": ed.layer, "range": [2, 5], "size": size(&h) / 2.0, "coalesce": ed.session});
    h.state_mut().run("type.setStyle", params).unwrap();
    h.run_steps(2);
    let runs = sizes(&h);
    assert_ne!(runs[0].1, runs[1].1);
    h
}

/// The length and point size of each run of the edited layer.
fn sizes(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<(usize, f32)> {
    let app = h.state();
    let layer = app.ui.text_edit.as_ref().expect("a text edit is live").layer;
    let doc = &app.session.active().expect("a document").doc;
    let text = super::super::text_layer(doc, super::super::LayerId(layer)).expect("a text layer");
    text.char_runs().into_iter().map(|r| (r.len, r.style.size_pt)).collect()
}

#[test]
fn escape_preserves_mixed_sizes_while_typing_and_dragging() {
    for drag in [false, true] {
        let mut h = editing_mixed_sizes();
        let before = sizes(&h);
        let held = if drag {
            let pos = hold_size_drag(&mut h);
            assert_ne!(sizes(&h), before, "drag previews a new size");
            Some(pos)
        } else {
            type_size(&mut h, before[0].1 * 2.0);
            None
        };
        tap(&mut h, Key::Escape, Modifiers::NONE);
        if let Some(pos) = held {
            h.event(pointer(pos, false));
        }
        h.run_steps(2);
        assert!(h.state().ui.text_edit.is_some(), "Escape leaves the text edit open");
        assert_eq!(sizes(&h), before, "each run keeps its size (drag = {drag})");
    }
}

#[test]
fn typing_the_shown_size_gives_it_to_every_run_of_mixed_sizes() {
    for leave in [Key::Enter, Key::Tab] {
        let mut h = editing_mixed_sizes();
        let shown = sizes(&h)[0].1;
        type_size(&mut h, shown);
        tap(&mut h, leave, Modifiers::NONE);
        h.run_steps(2);
        let runs = sizes(&h);
        assert!(runs.iter().all(|(_, size)| (size - shown).abs() < 0.5), "{leave:?}: every run takes {shown}: {runs:?}");
    }
}

#[test]
fn an_untouched_size_field_leaves_mixed_sizes_alone() {
    for leave in [Key::Enter, Key::Tab, Key::Escape] {
        let mut h = editing_mixed_sizes();
        let before = sizes(&h);
        h.get_by_role_and_label(Role::SpinButton, "Size").click();
        h.run_steps(2);
        tap(&mut h, leave, Modifiers::NONE);
        h.run_steps(2);
        assert_eq!(sizes(&h), before, "{leave:?} with nothing typed changes nothing");
    }
}

/// #34075: at a bare caret the size waits for the letters typed next, so Escape has no run to restore, only the wait
/// to end. The size typed again is still the choice for new type.
#[test]
fn a_size_at_a_caret_in_mixed_sizes_leaves_every_run_alone() {
    let mut h = editing_mixed_sizes();
    tap(&mut h, Key::ArrowRight, Modifiers::NONE);
    let before = sizes(&h);
    let shown = before[1].1;

    let held = hold_size_drag(&mut h);
    assert_eq!(sizes(&h), before, "the drag changes no run");
    assert!(h.state().ui.type_insertion_style.as_ref().is_some_and(|next| next.style.size_pt > shown), "the dragged size waits at the caret");
    tap(&mut h, Key::Escape, Modifiers::NONE);
    h.event(pointer(held, false));
    h.run_steps(2);
    assert_eq!(sizes(&h), before, "Escape changes no run");
    assert!(h.state().ui.type_insertion_style.is_none(), "Escape leaves no size waiting");

    h.state_mut().ui.type_size_default_choice = None;
    type_size(&mut h, shown);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(sizes(&h), before, "the shown size entered again changes no run");
    assert_eq!(h.state().ui.type_size_default_choice.map(|(_, size)| size), Some(shown), "it is the size of new type");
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
