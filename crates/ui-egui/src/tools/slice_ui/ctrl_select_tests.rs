//! #26603: Ctrl (Command on macOS) borrows Slice Select without switching the active tool.

use super::*;
use crate::canvas::testing;
use egui::Modifiers;
use photocraft_geom::Rect;

/// Original synthetic document at 100%, with no snapping to alter the measured drag.
pub(super) fn canvas(tool: Tool, rects: &[[i32; 4]]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 600, "height": 400})).unwrap();
    for rect in rects {
        app.run("slice.new", json!({"rect": rect})).unwrap();
    }
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [300.0, 200.0];
    app.ui.views[0].clear_pending();
    app.ui.extras.snap = false;
    app.ui.tool = tool;
    app
}

pub(super) fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    let tool = app.ui.tool;
    testing::move_to(app, from, mods);
    testing::press(app, from, mods);
    testing::move_to(app, to, mods);
    assert_eq!(app.ui.tool, tool);
    testing::release(app, to, mods);
    assert_eq!(app.ui.tool, tool);
}

#[test]
fn command_click_selects_instead_of_making_a_fixed_size_slice() {
    let mut app = canvas(Tool::Slice, &[[100, 100, 60, 20]]);
    app.ui.tool_options.slice_style = "fixedSize".into();
    app.ui.tool_options.slice_width = 30.0;
    app.ui.tool_options.slice_height = 25.0;
    let st = app.session.active().unwrap();
    let id = st.doc.slices.list[0].id;
    let before = st.history.past_len();
    testing::move_to(&mut app, [130.0, 110.0], Modifiers::COMMAND);
    testing::click(&mut app, [130.0, 110.0], Modifiers::COMMAND);
    assert_eq!(selected_target(&app), Some(SliceTarget::Stored(id)));
    assert_eq!(app.session.active().unwrap().history.past_len(), before);
    assert_eq!(app.ui.tool, Tool::Slice);
    testing::move_to(&mut app, [300.0, 200.0], Modifiers::NONE);
    testing::click(&mut app, [300.0, 200.0], Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().doc.slices.list[1].rect, Rect::new(300, 200, 330, 225));
}

/// A button that comes up in the pass that starts the drag reports its release one pass later: with Command let go
/// by then, the move still lands, and the canvas tool is its own again afterwards.
#[test]
fn a_release_in_the_pass_that_starts_the_drag_still_moves_the_slice() {
    use egui::{Event, PointerButton};
    let mut app = canvas(Tool::Slice, &[[100, 100, 60, 20]]);
    testing::shown(&mut app);
    let (from, to) = (testing::to_screen(&app, [130.0, 110.0]), testing::to_screen(&app, [180.0, 151.0]));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::COMMAND };
    testing::raw_frame(&mut app, vec![Event::ModifiersChanged(Modifiers::COMMAND), Event::PointerMoved(from)]);
    testing::frame(&mut app);
    testing::raw_frame(&mut app, vec![button(from, true)]);
    testing::raw_frame(&mut app, vec![Event::PointerMoved(to), button(to, false), Event::ModifiersChanged(Modifiers::NONE)]);
    assert!(app.ui.slices.preview.is_some(), "the drag started, its release is still to come");
    testing::frame(&mut app);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.slices.list.len(), 1);
    assert_eq!(st.doc.slices.list[0].rect, Rect::new(150, 141, 210, 161));
    assert!(app.ui.slices.preview.is_none());
    testing::frame(&mut app);
    testing::frame(&mut app);
    assert_eq!(app.ui.slices.press_command, None, "the gesture is over");
}

/// Another view of the document in a window of its own has a pointer of its own, which holds no button: it must not
/// end the press of the canvas that takes the gesture.
#[test]
fn a_display_only_view_leaves_the_press_of_a_running_drag_alone() {
    use craft::ui::canvas::{CanvasSpace, with_canvas_space};
    let mut app = canvas(Tool::SliceSelect, &[[100, 100, 60, 20]]);
    testing::press(&mut app, [130.0, 110.0], Modifiers::NONE);
    testing::move_to(&mut app, [150.0, 120.0], Modifiers::NONE);
    let held = app.ui.slices.clone();
    assert_eq!(held.press_command, Some(false));
    let other = egui::Context::default();
    let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 200.0));
    let view = craft::behavior::CanvasView::new(area, craft::behavior::kurbo::Point::new(150.0, 100.0), 1.0);
    let mut output = other.run_ui(egui::RawInput { screen_rect: Some(area), ..Default::default() }, |ui| {
        with_canvas_space(ui, CanvasSpace::new(view, 1.0), |ui| canvas_controls(ui, &mut app, area, 0, false));
    });
    output.textures_delta.clear();
    assert_eq!(app.ui.slices, held);
}

#[test]
fn command_drag_moves_the_user_slice_once_and_a_plain_drag_draws_again() {
    let rects = [[100, 100, 60, 20]];
    let (from, to) = ([130.0, 110.0], [180.0, 151.0]);
    let mut ordinary = canvas(Tool::SliceSelect, &rects);
    drag(&mut ordinary, from, to, Modifiers::NONE);
    let selected = ordinary.session.active().unwrap();
    let moved = selected.doc.slices.list[0].rect;
    let label = selected.history.undo_label().expect("ordinary Slice Select move");
    assert_eq!(moved, Rect::new(150, 141, 210, 161));

    let mut app = canvas(Tool::Slice, &rects);
    let before = app.session.active().unwrap().history.past_len();
    drag(&mut app, from, to, Modifiers::COMMAND);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.slices.list.len(), 1);
    assert_eq!(st.doc.slices.list[0].rect, moved);
    assert_eq!(st.history.past_len(), before + 1);
    assert_eq!(st.history.undo_label(), Some(label));
    drag(&mut app, [300.0, 200.0], [340.0, 250.0], Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().doc.slices.list[1].rect, Rect::new(300, 200, 340, 250));
}
