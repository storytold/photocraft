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
fn an_eyedropper_drag_outside_the_view_keeps_the_last_coordinates_until_its_release() {
    let mut h = new_app(1, Tool::Eyedropper);
    let outside = above(&h);
    drag_out(&mut h, outside);
    assert_eq!(pointer(&h), Some([230, 180]));
    move_to(&mut h, outside + vec2(30.0, 0.0));
    assert_eq!(pointer(&h), Some([230, 180]), "a move outside changes nothing");
    let back = screen(&h, [60.0, 90.0]);
    move_to(&mut h, back);
    assert_eq!(pointer(&h), Some([60, 90]), "back inside they follow the drag again");
    move_to(&mut h, outside);
    assert_eq!(pointer(&h), Some([60, 90]));

    h.event(Event::PointerButton { pos: outside, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.step();
    assert_eq!(pointer(&h), None, "the pass of the release already clears them");
}

#[test]
fn without_an_eyedropper_drag_leaving_the_view_clears_the_coordinates() {
    let mut h = new_app(1, Tool::Eyedropper);
    let (inside, outside) = (screen(&h, [230.0, 180.0]), above(&h));
    move_to(&mut h, inside);
    assert_eq!(pointer(&h), Some([230, 180]));
    move_to(&mut h, outside);
    assert_eq!(pointer(&h), None, "no button held");

    h.state_mut().ui.tool = Tool::RectMarquee;
    h.run_steps(2);
    drag_out(&mut h, outside);
    assert_eq!(pointer(&h), None, "a drag of another tool");
    button(&mut h, outside, false);
    h.state_mut().ui.tool = Tool::Eyedropper;
    h.run_steps(2);

    // The first press ends while the Hand is selected, so the Eyedropper doesn't see its release, and the drag that
    // leaves the view is a pan with Space.
    move_to(&mut h, inside);
    button(&mut h, inside, true);
    h.state_mut().ui.tool = Tool::Hand;
    h.run_steps(2);
    button(&mut h, inside, false);
    h.state_mut().ui.tool = Tool::Eyedropper;
    h.run_steps(2);
    let space = Event::Key { key: egui::Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    h.event(space);
    h.run_steps(2);
    button(&mut h, inside, true);
    assert_eq!(pointer(&h), Some([230, 180]));
    move_to(&mut h, outside);
    assert_eq!(pointer(&h), None, "a pan with Space");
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
