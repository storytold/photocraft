//! #13871: with View › Snap on, an empty frame being moved snaps its edges onto other layers'
//! edges, never back onto its own starting edges; with Snap off it goes where the pointer does.
use super::*;
use crate::canvas::{ToolEvent, tool_event};

/// A 600 × 400 document with a layer whose pixels span x 53..136 and y 40..89 (edges at 53, 137,
/// 40 and 90), viewed at 100 %, the document bounds not a snap target.
fn app(snap: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":600,"height":400,"background":"white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x":53,"y":40,"width":84,"height":50})).unwrap();
    app.run("edit.fill", json!({"color":"#2266aa"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    let v = &mut app.ui.views[0];
    v.zoom = 1.0;
    v.center = [300.0, 200.0];
    v.clear_pending();
    app.ui.view.snap_to.document_bounds = false;
    app.ui.extras.snap = snap;
    app.ui.tool = Tool::Frame;
    app
}

fn frames(app: &PhotocraftApp) -> Vec<[i32; 4]> {
    let st = app.session.active().unwrap();
    st.doc.walk().into_iter().filter_map(|(_, _, l)| l.frame.as_ref().map(|f| f.bounds())).map(|b| [b.x0, b.y0, b.x1, b.y1]).collect()
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    let m = egui::Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    tool_event(app, ToolEvent::Move { x: mid[0], y: mid[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
}

/// A move from `from` that goes out 40 px first, past any click distance, and ends at `to`.
fn move_frame(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    let m = egui::Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: from[0] + 40.0, y: from[1] + 40.0, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
}

/// An empty 40 × 30 frame at 140..180 × 93..123, clear of the layer (a frame drawn over the active
/// layer's pixels would take them in), drawn with Snap off.
fn with_frame(snap: bool) -> Box<PhotocraftApp> {
    let mut app = app(false);
    drag(&mut app, [140.0, 93.0], [180.0, 123.0]);
    assert_eq!(frames(&app), vec![[140, 93, 180, 123]]);
    app.ui.extras.snap = snap;
    app
}

#[test]
fn an_empty_frame_moved_snaps_its_edges() {
    let mut app = with_frame(true);
    // -2,-2 by the pointer: the left edge (138) lands on the layer's right edge (137) and the top
    // (91) on its bottom edge (90).
    move_frame(&mut app, [160.0, 108.0], [158.0, 106.0]);
    assert_eq!(frames(&app), vec![[137, 90, 177, 120]], "moved -3,-3");
    let entries = app.session.active().unwrap().history.entries();
    assert_eq!(entries.last().map(String::as_str), Some("Move"), "one Move step");
    assert_eq!(app.ui.frame_tool.moving, None, "the move ended");
}

#[test]
fn a_moved_frame_does_not_snap_back_to_where_it_started() {
    let mut app = with_frame(true);
    // Away from the layer: +3,+2 moves by the pointer, not back onto its own starting edges.
    move_frame(&mut app, [160.0, 108.0], [163.0, 110.0]);
    assert_eq!(frames(&app), vec![[143, 95, 183, 125]]);
}

#[test]
fn with_snap_off_a_moved_frame_goes_where_the_pointer_does() {
    let mut app = with_frame(false);
    move_frame(&mut app, [160.0, 108.0], [158.0, 106.0]);
    assert_eq!(frames(&app), vec![[138, 91, 178, 121]], "moved by the pointer, -2,-2");
}
