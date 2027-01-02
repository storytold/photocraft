//! #26586: a temporary Slice drag starts even over a visible automatic slice.

use super::ctrl_select_tests::{canvas, drag};
use super::*;
use crate::canvas::testing;
use craft::behavior::{Cursor, CursorIcon};
use egui::Modifiers;
use photocraft_geom::Rect;

#[test]
fn command_drag_draws_once_over_an_auto_slice_then_slice_select_moves_it() {
    let rects = [[100, 100, 150, 100], [300, 50, 150, 100], [350, 250, 150, 100]];
    let (from, to) = ([522.0, 30.0], [562.0, 80.0]);
    let mut ordinary = canvas(Tool::Slice, &rects);
    testing::on_a_mac(&ordinary);
    testing::clear_of_dialogs(&mut ordinary, from);
    drag(&mut ordinary, from, to, Modifiers::NONE);
    let drawn = ordinary.session.active().unwrap();
    assert_eq!(drawn.doc.slices.list[3].rect, Rect::new(522, 30, 562, 80));
    let label = drawn.history.undo_label().expect("ordinary Slice draw");

    let mut app = canvas(Tool::SliceSelect, &rects);
    testing::on_a_mac(&app);
    testing::clear_of_dialogs(&mut app, from);
    let before = app.session.active().unwrap().history.past_len();
    testing::move_to(&mut app, from, Modifiers::COMMAND);
    testing::press(&mut app, from, Modifiers::COMMAND);
    testing::move_to(&mut app, to, Modifiers::NONE);
    // Read the tool host's cursor during the gesture, when the canvas owns the pointer.
    let cursor = app.canvas_tools.last_response.as_ref().and_then(|response| response.cursor.as_ref());
    assert_eq!(cursor, Some(&Cursor::System(CursorIcon::Crosshair)));
    assert_eq!(app.ui.tool, Tool::SliceSelect);
    testing::release(&mut app, to, Modifiers::NONE);
    assert_eq!(app.ui.tool, Tool::SliceSelect);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.slices.list.len(), 4);
    assert_eq!(st.doc.slices.list[3].rect, Rect::new(522, 30, 562, 80));
    assert_eq!(st.history.past_len(), before + 1);
    assert_eq!(st.history.undo_label(), Some(label));
    drag(&mut app, [542.0, 55.0], [552.0, 65.0], Modifiers::NONE);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.slices.list.len(), 4);
    assert_eq!(st.doc.slices.list[3].rect, Rect::new(532, 40, 572, 90));
}

#[test]
fn command_click_still_selects_when_slice_has_a_saved_fixed_size() {
    let mut app = canvas(Tool::SliceSelect, &[[100, 100, 150, 100]]);
    app.ui.tool_options.slice_style = "fixedSize".into();
    let st = app.session.active().unwrap();
    let id = st.doc.slices.list[0].id;
    let before = st.history.past_len();
    testing::move_to(&mut app, [175.0, 150.0], Modifiers::COMMAND);
    testing::click(&mut app, [175.0, 150.0], Modifiers::COMMAND);
    assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)));
    assert_eq!(app.session.active().unwrap().history.past_len(), before);
}

#[test]
fn pressing_command_during_a_slice_select_drag_does_not_lose_the_move() {
    let mut app = canvas(Tool::SliceSelect, &[[100, 100, 150, 100]]);
    testing::press(&mut app, [175.0, 150.0], Modifiers::NONE);
    testing::move_to(&mut app, [185.0, 160.0], Modifiers::NONE);
    testing::move_to(&mut app, [205.0, 170.0], Modifiers::COMMAND);
    testing::release(&mut app, [205.0, 170.0], Modifiers::COMMAND);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.slices.list.len(), 1);
    assert_eq!(st.doc.slices.list[0].rect, Rect::new(130, 120, 280, 220));
    assert!(app.ui.slices.preview.is_none());
}

#[test]
fn a_locked_press_in_borrowed_slice_reports_refusal_and_clears_the_selection() {
    super::ctrl_select_tests::locked_press(Tool::SliceSelect, false);
}

#[test]
fn a_release_that_reaches_the_tool_a_pass_late_keeps_the_temporary_draw() {
    let mut app = canvas(Tool::SliceSelect, &[]);
    app.ui.tool_options.slice_style = "fixedSize".into();
    app.ui.tool_options.slice_width = 30.0;
    app.ui.tool_options.slice_height = 25.0;
    let (from, to) = ([300.0, 200.0], [340.0, 250.0]);
    testing::move_to(&mut app, from, Modifiers::COMMAND);
    testing::press(&mut app, from, Modifiers::COMMAND);
    testing::modifiers(&mut app, Modifiers::NONE);
    let end = testing::to_screen(&app, to);
    let button = egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    testing::raw_frame(&mut app, vec![egui::Event::PointerMoved(end), button]);
    testing::frame(&mut app);
    testing::frame(&mut app);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.slices.list.len(), 1);
    assert_eq!(st.doc.slices.list[0].rect, Rect::new(300, 200, 340, 250));
    assert_eq!(app.ui.slices.press_command, None);
}

fn late_command_click(end: Option<[f64; 2]>) {
    let mut app = canvas(Tool::SliceSelect, &[[100, 100, 150, 100]]);
    app.ui.tool_options.slice_style = "fixedSize".into();
    app.ui.tool_options.slice_width = 30.0;
    app.ui.tool_options.slice_height = 25.0;
    let st = app.session.active().unwrap();
    let id = st.doc.slices.list[0].id;
    let before = st.history.past_len();
    let at = [175.0, 150.0];
    testing::move_to(&mut app, at, Modifiers::COMMAND);
    testing::press(&mut app, at, Modifiers::COMMAND);
    testing::modifiers(&mut app, Modifiers::NONE);
    let end = testing::to_screen(&app, end.unwrap_or(at));
    let button = egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    testing::raw_frame(&mut app, vec![egui::Event::PointerMoved(end), button]);
    testing::frame(&mut app);
    testing::frame(&mut app);
    assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)));
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.slices.list.len(), 1);
    assert_eq!(st.history.past_len(), before);
    assert_eq!(app.ui.slices.press_command, None);
    assert!(!app.ui.slices.tool_press);
}

#[test]
fn a_late_release_of_a_command_click_selects_even_with_a_saved_fixed_size() {
    late_command_click(None);
}
