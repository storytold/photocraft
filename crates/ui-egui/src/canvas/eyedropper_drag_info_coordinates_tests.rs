//! #27174: an Eyedropper drag that leaves its document's view keeps the Info panel's X and Y at the last point inside
//! the view, also over another document's tile. Inside the view, and once the button is up, they follow the pointer.
//! Real pointer input through the whole app.

use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::CanvasHost;
use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

fn new_app(documents: usize, tool: Tool) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for _ in 0..documents {
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    }
    app.sync_views();
    app.ui.tool = tool;
    app.ui.panels.context_task_bar = false;
    app_harness(app)
}

/// The view of the active document's canvas on screen.
fn canvas(h: &H) -> Rect {
    crate::canvas::testing::view(h.state()).expect("the canvas shows the active document").rect
}

fn screen(h: &H, at: [f64; 2]) -> Pos2 {
    crate::canvas::testing::view(h.state()).unwrap().to_screen(Point::new(at[0], at[1]))
}

fn move_to(h: &mut H, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.run_steps(2);
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

/// Where the Info panel reads the pointer, in whole document pixels.
fn pointer(h: &H) -> Option<[i64; 2]> {
    h.state().hover_doc.map(|at| at.map(|v| v.round() as i64))
}

/// Presses at (100, 120), moves to (230, 180), both in document pixels, and then to `outside` on screen.
fn drag_out(h: &mut H, outside: Pos2) {
    let (from, inside) = (screen(h, [100.0, 120.0]), screen(h, [230.0, 180.0]));
    move_to(h, from);
    button(h, from, true);
    move_to(h, inside);
    assert_eq!(pointer(h), Some([230, 180]), "inside the view X and Y follow the drag");
    move_to(h, outside);
}

/// A point above the canvas, over the bars.
fn above(h: &H) -> Pos2 {
    canvas(h).center_top() - vec2(0.0, 40.0)
}

#[test]
fn an_eyedropper_drag_that_leaves_the_view_keeps_the_last_coordinates() {
    let mut h = new_app(1, Tool::Eyedropper);
    let outside = above(&h);
    drag_out(&mut h, outside);
    assert_eq!(pointer(&h), Some([230, 180]));
    move_to(&mut h, outside + vec2(30.0, 0.0));
    assert_eq!(pointer(&h), Some([230, 180]), "a move outside changes nothing");
}

#[test]
fn an_eyedropper_drag_over_another_documents_tile_keeps_the_first_documents_coordinates() {
    let mut h = new_app(2, Tool::Eyedropper);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.twoUpVertical", json!({})).unwrap();
    h.run_steps(6);
    let active = h.state().session.active_index().unwrap();
    let other = ToolHost::shown_space(&h.ctx, CanvasHost::main(1 - active).canvas_id()).expect("the other tile is shown").view.rect;
    assert!(!canvas(&h).intersects(other.shrink(2.0)), "side by side");
    drag_out(&mut h, other.center());
    assert_eq!(h.state().session.active_index(), Some(active));
    assert_eq!(pointer(&h), Some([230, 180]));
}

#[test]
fn back_inside_the_view_the_coordinates_follow_the_drag_again() {
    let mut h = new_app(1, Tool::Eyedropper);
    let outside = above(&h);
    drag_out(&mut h, outside);
    let back = screen(&h, [60.0, 90.0]);
    move_to(&mut h, back);
    assert_eq!(pointer(&h), Some([60, 90]));
}

#[test]
fn a_release_outside_the_view_clears_the_coordinates() {
    let mut h = new_app(1, Tool::Eyedropper);
    let outside = above(&h);
    drag_out(&mut h, outside);
    button(&mut h, outside, false);
    assert_eq!(pointer(&h), None);
}

#[test]
fn the_pass_of_a_release_outside_the_view_already_clears_the_coordinates() {
    let mut h = new_app(1, Tool::Eyedropper);
    let outside = above(&h);
    drag_out(&mut h, outside);
    h.event(Event::PointerButton { pos: outside, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.step();
    assert_eq!(pointer(&h), None);
}

#[test]
fn leaving_the_view_without_a_button_clears_the_coordinates() {
    let mut h = new_app(1, Tool::Eyedropper);
    let (inside, outside) = (screen(&h, [230.0, 180.0]), above(&h));
    move_to(&mut h, inside);
    assert_eq!(pointer(&h), Some([230, 180]));
    move_to(&mut h, outside);
    assert_eq!(pointer(&h), None);
}

#[test]
fn a_drag_of_another_tool_that_leaves_the_view_clears_the_coordinates() {
    for tool in [Tool::RectMarquee, Tool::Brush] {
        let mut h = new_app(1, tool);
        let outside = above(&h);
        drag_out(&mut h, outside);
        assert_eq!(pointer(&h), None, "{tool:?}");
    }
}
