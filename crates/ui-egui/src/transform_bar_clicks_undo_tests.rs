//! #19622: inside an open Free Transform box, Rotate and Flip clicks in a row on the Contextual Task Bar undo as
//! one step, back to the box before the first click, and the box stays open; Redo right after brings the combined
//! box back. A drag or a typed options-bar value between clicks still ends the run: each stays its own step.

use egui::accesskit::Role;
use egui::{Key, Rect, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A 500 x 400 document with a red 300 x 200 block at 100,100 on its own layer, the options bar above the canvas
/// at 100 %, Free Transform open on the block.
fn open_box() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (command, params) in [
        ("file.new", json!({"width": 500, "height": 400, "background": "white"})),
        ("layer.new.layer", json!({})),
        ("select.rect", json!({"x": 100, "y": 100, "width": 300, "height": 200})),
        ("edit.fill", json!({"contents": "color", "color": "#ff0000"})),
        ("select.deselect", json!({})),
    ] {
        app.run(command, params).unwrap();
    }
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.extras.snap = false;
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(2400.0, 900.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| crate::panels::options_bar(app, ui));
                crate::canvas::testing::document_area(app, ui);
            });
        },
        app,
    );
    h.run_steps(4);
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = 1.0;
    view.center = [250.0, 200.0];
    view.clear_pending();
    h.run_steps(2);
    menu(&mut h, "edit.freeTransform");
    h
}

fn menu(h: &mut AppHarness, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
    h.run_steps(6);
}

/// Clicks the task bar's button named `label`.
fn click(h: &mut AppHarness, label: &str) {
    let [x0, y0, x1, y1] = crate::transform_task_bar::shown_rect(h.state(), &h.ctx).expect("the Free Transform bar shows");
    let bar = Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
    h.query_all_by_label(label).find(|node| bar.contains(node.rect().center())).unwrap_or_else(|| panic!("{label} in the task bar")).click();
    h.run_steps(6);
}

/// The open box's corners, rounded to hundredths of a pixel.
fn quad(h: &AppHarness) -> [[i64; 2]; 4] {
    let t = h.state().ui.transform.as_ref().expect("the box stays open");
    t.session.quad().map(|p| [(p.x * 100.0).round() as i64, (p.y * 100.0).round() as i64])
}

/// Drags the box by (40, 30) document pixels from a point inside it.
fn drag_box(h: &mut AppHarness) {
    let from = crate::canvas::testing::to_screen(h.state_mut(), [250.0, 200.0]);
    let to = crate::canvas::testing::to_screen(h.state_mut(), [290.0, 230.0]);
    h.hover_at(from);
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    for i in 1..=4 {
        h.hover_at(from + (to - from) * (i as f32 / 4.0));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(6);
}

/// Types `text` into the options bar's Width field the way a person does: a press and release on the field puts the
/// caret in it, select all, the digits, then Tab (Enter would apply the box).
fn type_width(h: &mut AppHarness, text: &str) {
    let at = h.query_all_by_role_and_label(Role::SpinButton, "Width").next().expect("the options bar's Width field").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(1);
    assert!(h.ctx.text_edit_focused() || h.query_all_by_role(Role::SpinButton).any(|n| n.is_focused()), "the click puts the caret in Width");
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(6);
}

#[test]
fn two_rotate_clicks_undo_as_one_step_and_redo_brings_both_back() {
    let mut h = open_box();
    let start = quad(&h);
    click(&mut h, "Rotate 90° Clockwise");
    let one = quad(&h);
    click(&mut h, "Rotate 90° Clockwise");
    let both = quad(&h);
    assert!(one != start && both != one, "each click turns the box: {start:?} {one:?} {both:?}");
    menu(&mut h, "edit.undo");
    assert_eq!(quad(&h), start, "one Undo goes back to the box before the first click");
    assert!(!crate::menus::is_enabled(h.state(), "edit.undo"), "nothing older than the run is left to undo");
    menu(&mut h, "edit.redo");
    assert_eq!(quad(&h), both, "Redo right after brings back the combined box");
}

#[test]
fn a_flip_then_a_rotate_click_undo_as_one_step() {
    let mut h = open_box();
    let start = quad(&h);
    click(&mut h, "Flip Vertical");
    click(&mut h, "Rotate 90° Clockwise");
    assert_ne!(quad(&h), start);
    menu(&mut h, "edit.undo");
    assert_eq!(quad(&h), start, "one Undo goes back to the box before the flip");
}

#[test]
fn a_drag_between_clicks_ends_the_run() {
    let mut h = open_box();
    click(&mut h, "Rotate 90° Clockwise");
    let first = quad(&h);
    drag_box(&mut h);
    let dragged = quad(&h);
    assert_ne!(dragged, first, "the drag moved the box");
    click(&mut h, "Rotate 90° Clockwise");
    menu(&mut h, "edit.undo");
    assert_eq!(quad(&h), dragged, "Undo takes back only the click after the drag");
    menu(&mut h, "edit.undo");
    assert_eq!(quad(&h), first, "the drag is its own step");
}

#[test]
fn a_typed_value_between_clicks_ends_the_run() {
    let mut h = open_box();
    click(&mut h, "Rotate 90° Clockwise");
    let first = quad(&h);
    type_width(&mut h, "50");
    let typed = quad(&h);
    assert_ne!(typed, first, "the typed width changed the box");
    click(&mut h, "Rotate 90° Clockwise");
    menu(&mut h, "edit.undo");
    assert_eq!(quad(&h), typed, "Undo takes back only the click after the typed value");
    menu(&mut h, "edit.undo");
    assert_eq!(quad(&h), first, "the typed value is its own step");
}
