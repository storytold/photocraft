//! #26602: a slice drawn with the Slice tool snaps its edges to guides, layer edges and the other slices, as measured
//! in the reference application, under View › Snap and the matching View › Snap To entry, at the distance the
//! Rectangular Marquee snaps at.

use super::*;
use crate::canvas::{ToolEvent, tool_event};
use crate::menus::view_cmds::SnapTo;

/// The guide; the measured drag ends 2 px past it.
const GUIDE: f64 = 200.0;
/// The Blue layer's right edge; the measured drag ends 2 px past it.
const LAYER_EDGE: f64 = 420.0;
/// The right edge of the slice that is there; the measured drag starts 6 px past it.
const SLICE_EDGE: f64 = 276.0;

/// The measured drags, as [left, top, right, bottom] of the box the pointer spans.
const BY_GUIDE: [f64; 4] = [100.0, 100.0, 202.0, 180.0];
const BY_LAYER: [f64; 4] = [350.0, 100.0, 422.0, 180.0];
const BY_SLICE: [f64; 4] = [282.0, 300.0, 340.0, 340.0];

/// The measured document at 100 %: 600 x 400, white Background, Red (100 x 80 at 50,50) and Blue (120 x 60 at
/// 300,200, active), a guide at x 200, the Slice tool, and View › Snap with every Snap To entry but Grid, as by default.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [300.0, 200.0];
    app.ui.views[0].clear_pending();
    for (name, rect, color) in [("Red", [50, 50, 100, 80], "#ff0000"), ("Blue", [300, 200, 120, 60], "#0000ff")] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
        app.run("edit.fill", json!({"color": color})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": GUIDE})).unwrap();
    app.ui.panels.context_task_bar = false;
    app.ui.tool = Tool::Slice;
    app.ui.extras.snap = true;
    app.ui.view.snap_to = SnapTo { guides: true, grid: false, layers: true, slices: true, document_bounds: true };
    app.ui.view.extras = true;
    app.ui.view.show.slices = true;
    app
}

/// The measured document with a slice whose right edge is `SLICE_EDGE`, clear of both layers and the guide.
fn app_with_slice() -> Box<PhotocraftApp> {
    let mut app = app();
    app.run("slice.new", json!({"rect": [176, 280, 100, 80]})).unwrap();
    app
}

/// Drags the active tool from the top-left to the bottom-right corner of `drag`.
fn drag(app: &mut PhotocraftApp, [x0, y0, x1, y1]: [f64; 4]) {
    let m = egui::Modifiers::NONE;
    tool_event(app, ToolEvent::Down { x: x0, y: y0, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: x0.midpoint(x1), y: y0.midpoint(y1), pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: x1, y: y1, pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: x1, y: y1 }, m);
}

/// Draws a slice over `over` and gives its [left, right].
fn drawn(app: &mut PhotocraftApp, over: [f64; 4]) -> [f64; 2] {
    let before = app.session.active().unwrap().doc.slices.list.len();
    drag(app, over);
    let list = &app.session.active().unwrap().doc.slices.list;
    assert_eq!(list.len(), before + 1, "the drag draws one slice: {}", app.ui.status);
    let rect = list.last().unwrap().rect;
    [f64::from(rect.x0), f64::from(rect.x1)]
}

/// One measured case.
struct Case {
    what: &'static str,
    /// The document it is drawn on.
    app: fn() -> Box<PhotocraftApp>,
    /// The drag.
    over: [f64; 4],
    /// Which side of the drawn slice snaps: 0 left, 1 right.
    side: usize,
    /// Where that side snaps to.
    target: f64,
    /// Turns the case's Snap To entry off.
    entry_off: fn(&mut PhotocraftApp),
}

fn cases() -> [Case; 3] {
    [
        Case { what: "guide", app, over: BY_GUIDE, side: 1, target: GUIDE, entry_off: |app| app.ui.view.snap_to.guides = false },
        Case { what: "layer edge", app, over: BY_LAYER, side: 1, target: LAYER_EDGE, entry_off: |app| app.ui.view.snap_to.layers = false },
        Case { what: "slice edge", app: app_with_slice, over: BY_SLICE, side: 0, target: SLICE_EDGE, entry_off: |app| app.ui.view.snap_to.slices = false },
    ]
}

/// The pointer's own place on `side` of `over`.
fn raw(over: [f64; 4], side: usize) -> f64 {
    over[side * 2]
}

#[test]
fn a_drawn_slice_snaps_to_a_guide_a_layer_edge_and_a_slice_edge() {
    for Case { what, app, over, side, target, .. } in cases() {
        let edges = drawn(&mut app(), over);
        assert_eq!(edges[side], target, "{what}: drawn over {over:?} as {edges:?}");
        assert_eq!(edges[1 - side], raw(over, 1 - side), "{what}: the other edge stays where the pointer was");
    }
}

#[test]
fn snap_off_or_the_snap_to_entry_off_leaves_the_edge_at_the_pointer() {
    for Case { what, app, over, side, entry_off, .. } in cases() {
        let mut snap_off = app();
        snap_off.ui.extras.snap = false;
        let edges = drawn(&mut snap_off, over);
        assert_eq!(edges[side], raw(over, side), "{what} with View > Snap off: {edges:?}");
        let mut no_entry = app();
        entry_off(&mut no_entry);
        let edges = drawn(&mut no_entry, over);
        assert_eq!(edges[side], raw(over, side), "{what} with its Snap To entry off: {edges:?}");
    }
}

/// A right edge dragged to each distance past the guide and the slice edge ends where the Rectangular Marquee's does:
/// on the target within the marquee's snap distance, at the pointer beyond it.
#[test]
fn the_snap_distance_is_the_rectangular_marquees() {
    for (what, target) in [("guide", GUIDE), ("slice edge", SLICE_EDGE)] {
        let (mut pulled, mut free) = (0, 0);
        for past in 1..=12 {
            let over = [target - 60.0, 300.0, target + f64::from(past), 340.0];
            let mut marquee = app_with_slice();
            marquee.ui.tool = Tool::RectMarquee;
            drag(&mut marquee, over);
            let selected = marquee.session.active().unwrap().doc.selection.as_ref().expect("the drag selects").content_bounds();
            let slice = drawn(&mut app_with_slice(), over);
            assert_eq!(slice[1], f64::from(selected.x1), "{what}: {past} px past it");
            if slice[1] == target {
                pulled += 1;
            } else {
                free += 1;
            }
        }
        assert!(pulled > 0 && free > 0, "{what}: the distances reach across the snap distance ({pulled} pulled, {free} free)");
    }
}

/// Hidden slices are not targets, as for every other tool: with View › Show › Slices or View › Extras off, the
/// measured slice-edge drag starts where the pointer was.
#[test]
fn hidden_slices_do_not_pull_the_drawn_slice() {
    for (what, show_slices, extras) in [("View > Show > Slices off", false, true), ("View > Extras off", true, false)] {
        // After the slice is made: making one shows the slices again.
        let mut app = app_with_slice();
        app.ui.view.show.slices = show_slices;
        app.ui.view.extras = extras;
        let edges = drawn(&mut app, BY_SLICE);
        assert_eq!(edges[0], raw(BY_SLICE, 0), "{what}: {edges:?}");
    }
}

/// The display number of the slice `app_with_slice` made.
fn user_slice(app: &PhotocraftApp) -> Option<usize> {
    let id = app.session.active().unwrap().doc.slices.list.iter().find(|s| s.origin == SliceOrigin::User).expect("a user slice").id;
    number_of(app, id)
}

/// A click picks the slice under the pointer, not the one its snapped point lies on: a few pixels inside the right or
/// the bottom edge (which the slice leaves out) it is the slice itself, and a few pixels outside the left or the top
/// edge it is the neighbour. No click draws a slice.
#[test]
fn a_click_beside_a_slice_edge_selects_the_slice_under_the_pointer() {
    for (what, at, inside) in [
        ("inside the right edge", [272.0, 320.0], true),
        ("inside the bottom edge", [220.0, 356.0], true),
        ("outside the left edge", [172.0, 320.0], false),
        ("outside the top edge", [220.0, 276.0], false),
    ] {
        let mut app = app_with_slice();
        let before = app.session.active().unwrap().doc.slices.list.len();
        crate::canvas::testing::click(&mut app, at, egui::Modifiers::NONE);
        assert_eq!(app.session.active().unwrap().doc.slices.list.len(), before, "{what}: a click draws no slice");
        let selected = app.ui.slices.selected;
        assert!(selected.is_some(), "{what}: the click selects a slice");
        assert_eq!(selected == user_slice(&app), inside, "{what}: selected {selected:?}");
    }
}

/// A press that drifts within the click slop is a click wherever its points snap to: here the press snaps onto the
/// slice's right edge and the release, a pixel further away, does not.
#[test]
fn a_press_that_drifts_across_the_snap_distance_is_still_a_click() {
    let mut app = app_with_slice();
    let before = app.session.active().unwrap().doc.slices.list.len();
    let m = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 270.0, y: 320.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Move { x: 268.0, y: 321.0, pressure: 1.0 }, m);
    tool_event(&mut app, ToolEvent::Up { x: 268.0, y: 321.0 }, m);
    assert_eq!(app.session.active().unwrap().doc.slices.list.len(), before, "the drift draws no slice");
    assert_eq!(app.ui.slices.selected, user_slice(&app));
}

/// A double click inside the right edge opens Slice Options for that slice, not for the auto slice beside it.
#[test]
fn a_double_click_beside_a_slice_edge_opens_that_slices_options() {
    let mut app = app_with_slice();
    let id = app.session.active().unwrap().doc.slices.list.iter().find(|s| s.origin == SliceOrigin::User).unwrap().id;
    crate::canvas::testing::double_click(&mut app, [272.0, 320.0], egui::Modifiers::NONE);
    let target = app.ui.slices.options.as_ref().map(|(_, target, _)| *target);
    assert_eq!(target, Some(SliceTarget::Stored(id)));
}
