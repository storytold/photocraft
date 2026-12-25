//! #27174: an Eyedropper drag that leaves its document's view keeps the Info panel's X and Y at the last point inside
//! the view, also over another document's tile. Inside the view, and once the button is up, they follow the pointer.
//! Real pointer input through the whole app.

use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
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

/// Two views of one document side by side, as with a floating window in the web app: the drag is the first one's.
/// Whichever view paints first, the last coordinates stay during the drag and the release drops them.
#[test]
fn an_eyedropper_drag_over_another_view_of_the_document_keeps_the_last_coordinates() {
    for source_paints_first in [true, false] {
        two_views_drag(source_paints_first);
    }
}

fn two_views_drag(source_paints_first: bool) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "window.arrange.newWindowForDocument", json!({})).unwrap();
    app.ui.tool = Tool::Eyedropper;
    // The new view is in front, the first one behind it.
    let behind = crate::state::ViewKey::first(app.session.documents()[0].doc.id);
    let hosts = [CanvasHost::primary(&app, 0), CanvasHost { view: behind.view, ..CanvasHost::main(0) }];
    let own = Rect::from_min_size(pos2(20.0, 20.0), vec2(440.0, 340.0));
    let other = own.translate(vec2(480.0, 0.0));
    let mut h: H = Harness::builder().with_size(vec2(960.0, 400.0)).with_context(ctx).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                let views = (app.ui.views[0].clone(), app.ui.extra_views.get(behind).cloned().expect("the first view"));
                let mut paints = [(hosts[0], own, views.0, true), (hosts[1], other, views.1, false)];
                if !source_paints_first {
                    paints.reverse();
                }
                for (host, rect, view, active) in paints {
                    crate::canvas::canvas_view(app, ui, host, rect, view, active);
                }
            });
        },
        app,
    );
    h.run_steps(4);
    assert!(own.contains_rect(canvas(&h)), "the new view is the active document's canvas");
    drag_out(&mut h, other.center());
    assert_eq!(pointer(&h), Some([230, 180]), "source view first: {source_paints_first}");
    let over = other.center();
    button(&mut h, over, false);
    let released = pointer(&h);
    // Where the pointer then shows depends on which view paints last (the active one reads only its own view, as
    // before), so only the kept point has to be gone.
    assert_ne!(released, Some([230, 180]), "after the release the kept point is gone (source view first: {source_paints_first})");
    if source_paints_first {
        assert!(released.is_some(), "after the release they follow the pointer again: {released:?}");
    }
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
fn a_release_and_a_new_press_outside_the_view_in_one_pass_clear_the_coordinates() {
    let mut h = new_app(1, Tool::Eyedropper);
    let outside = above(&h);
    drag_out(&mut h, outside);
    for pressed in [false, true] {
        h.event(Event::PointerButton { pos: outside, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.step();
    assert_eq!(pointer(&h), None);
}

/// The first press ends while the Hand is selected, so the Eyedropper doesn't see its release.
#[test]
fn a_pan_with_space_that_leaves_the_view_clears_the_coordinates() {
    let mut h = new_app(1, Tool::Eyedropper);
    let inside = screen(&h, [230.0, 180.0]);
    move_to(&mut h, inside);
    button(&mut h, inside, true);
    h.state_mut().ui.tool = Tool::Hand;
    h.run_steps(2);
    button(&mut h, inside, false);
    h.state_mut().ui.tool = Tool::Eyedropper;
    h.run_steps(2);
    h.event(Event::Key { key: egui::Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    button(&mut h, inside, true);
    let outside = above(&h);
    move_to(&mut h, outside);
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
