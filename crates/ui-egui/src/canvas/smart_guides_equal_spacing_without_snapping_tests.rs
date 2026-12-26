//! #28342: with Smart Guides on, gaps equal to the pixel are marked also where nothing pulls: View > Snap off, Snap To >
//! Layers off, or the suspend key pressed during the drag. One pixel off marks nothing and the layer stays where it is
//! dropped. Measured with a single layer; a dragged group keeps marking its gaps only while it snaps.

use craft::behavior::kurbo::Point;
use craft::ui::canvas_controls::Measure;
use egui::Modifiers;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

const A: [i32; 4] = [100, 100, 200, 160];
const C: [i32; 4] = [400, 100, 100, 100];

fn suspend_key() -> Modifiers {
    if cfg!(target_os = "macos") { Modifiers::CTRL } else { Modifiers::COMMAND }
}

/// Where nothing pulls the dragged layer to its neighbours.
#[derive(Clone, Copy, Debug)]
enum Unsnapped {
    SnapOff,
    LayersOff,
    Suspended,
}

const UNSNAPPED: [Unsnapped; 3] = [Unsnapped::SnapOff, Unsnapped::LayersOff, Unsnapped::Suspended];

/// A 1000 x 800 document at 100 % with white Background and the pixel layers `layers` (x, y, width, height), the last
/// (B) on top and active; the Move tool without Auto-Select, Smart Guides on.
fn document(layers: &[[i32; 4]], state: Unsnapped) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    // Room around the document at 100 %: a drag near the canvas's edge would scroll the view.
    crate::canvas::testing::window(&mut app, egui::vec2(1600.0, 1200.0));
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].center = [500.0, 400.0];
    app.ui.views[0].clear_pending();
    for [x, y, width, height] in layers {
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
        app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = !matches!(state, Unsnapped::SnapOff);
    app.ui.view.snap_to.layers = !matches!(state, Unsnapped::LayersOff);
    app.ui.view.show.smart_guides = true;
    app
}

/// Drags B's top left corner to `to`, with the suspend key pressed after the first move for [`Unsnapped::Suspended`]. The
/// measures of the last move and where B's corner is after the release.
fn drag_b(app: &mut PhotocraftApp, state: Unsnapped, to: [i32; 2]) -> (Vec<Measure>, [i32; 2]) {
    let corner = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let b = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds();
        [b.x0, b.y0]
    };
    let mods = if matches!(state, Unsnapped::Suspended) { suspend_key() } else { Modifiers::NONE };
    let from = corner(app).map(|v| f64::from(v) + 10.0);
    let [x, y] = to.map(|v| f64::from(v) + 10.0);
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: from[0].midpoint(x), y: from[1].midpoint(y), pressure: 1.0 }, Modifiers::NONE);
    let measures = tool_event_response(app, ToolEvent::Move { x, y, pressure: 1.0 }, mods).measures;
    tool_event(app, ToolEvent::Up { x, y }, mods);
    (measures, corner(app))
}

/// Drops B of a fresh `layers` document at `to` in `state`, checks that it stays there, and returns the gaps marked.
fn gaps(layers: &[[i32; 4]], state: Unsnapped, to: [i32; 2]) -> Vec<(Point, Point)> {
    let mut app = document(layers, state);
    let (measures, dropped) = drag_b(&mut app, state, to);
    assert_eq!(dropped, to, "{state:?}: nothing pulls B");
    assert!(measures.iter().all(|m| m.gap && m.label.is_some()), "{measures:?}");
    measures.iter().map(|m| (m.a, m.b)).collect()
}

#[test]
fn a_row_marks_exactly_equal_gaps_and_pulls_nothing() {
    let row = [A, C, [600, 400, 150, 120]];
    for state in UNSNAPPED {
        for (y, line) in [(100, 155.0), (107, 158.5)] {
            let marked = gaps(&row, state, [600, y]);
            assert_eq!(marked.len(), 2, "{state:?}, y {y}: {marked:?}");
            assert!(marked.contains(&(Point::new(300.0, 165.0), Point::new(400.0, 165.0))), "{state:?}: {marked:?}");
            assert!(marked.contains(&(Point::new(500.0, line), Point::new(600.0, line))), "{state:?}: {marked:?}");
        }
        for x in [599, 601, 603] {
            let marked = gaps(&row, state, [x, 107]);
            assert!(marked.is_empty(), "{state:?}, x {x}: {marked:?}");
        }
    }
}

#[test]
fn a_column_and_a_layer_in_the_middle_follow_the_same_rule() {
    let column = [[100, 50, 200, 100], [120, 250, 100, 60], [600, 500, 150, 80]];
    let middle = [A, [670, 100, 100, 100], [600, 400, 150, 120]];
    for state in UNSNAPPED {
        assert_eq!(gaps(&column, state, [150, 410]).len(), 2, "{state:?}");
        assert!(gaps(&column, state, [150, 411]).is_empty(), "{state:?}");
        assert_eq!(gaps(&middle, state, [410, 107]).len(), 2, "{state:?}");
        assert!(gaps(&middle, state, [411, 107]).is_empty(), "{state:?}");
    }
}

#[test]
fn smart_guides_off_marks_nothing() {
    for state in UNSNAPPED {
        let mut app = document(&[A, C, [600, 400, 150, 120]], state);
        app.ui.view.show.smart_guides = false;
        let (measures, _) = drag_b(&mut app, state, [600, 107]);
        assert!(measures.is_empty(), "{state:?}: {measures:?}");
    }
}

#[test]
fn another_zoom_marks_nothing() {
    // Only 100 % is measured.
    for state in UNSNAPPED {
        let mut app = document(&[A, C, [600, 400, 150, 120]], state);
        app.ui.views[0].zoom = 0.5;
        app.ui.views[0].clear_pending();
        let (measures, dropped) = drag_b(&mut app, state, [600, 107]);
        assert_eq!(dropped, [600, 107], "{state:?}: B is where 100 % marks both gaps");
        assert!(measures.is_empty(), "{state:?}: {measures:?}");
    }
}

#[test]
fn the_background_is_no_neighbour() {
    // Two layers 40 px apart, B dropped left of the canvas 40 px before them: the canvas edge is nearer to B.
    let layers = [[20, 100, 40, 100], [100, 100, 40, 100], [600, 400, 40, 120]];
    for state in UNSNAPPED {
        let marked = gaps(&layers, state, [-60, 107]);
        assert_eq!(marked.len(), 2, "{state:?}: {marked:?}");
    }
}

#[test]
fn a_dragged_group_marks_its_gaps_only_while_it_snaps() {
    for state in UNSNAPPED {
        let mut app = document(&[A, C, [600, 400, 150, 120]], state);
        app.run("layer.groupLayers", json!({})).unwrap();
        let mods = if matches!(state, Unsnapped::Suspended) { suspend_key() } else { Modifiers::NONE };
        tool_event(&mut app, ToolEvent::Down { x: 610.0, y: 410.0, pressure: 1.0 }, Modifiers::NONE);
        tool_event(&mut app, ToolEvent::Move { x: 610.0, y: 300.0, pressure: 1.0 }, Modifiers::NONE);
        let snapped = tool_event_response(&mut app, ToolEvent::Move { x: 610.0, y: 117.0, pressure: 1.0 }, Modifiers::NONE).measures;
        let measures = tool_event_response(&mut app, ToolEvent::Move { x: 610.0, y: 117.0, pressure: 1.0 }, mods).measures;
        tool_event(&mut app, ToolEvent::Up { x: 610.0, y: 117.0 }, mods);
        assert!(measures.is_empty(), "{state:?}: {measures:?}");
        // The suspend case snaps until the key is pressed.
        assert_eq!(!snapped.is_empty(), matches!(state, Unsnapped::Suspended), "{state:?}: {snapped:?}");
    }
}

#[test]
fn a_mask_moved_alone_marks_no_gaps() {
    for (linked, marks) in [(false, 0), (true, 2)] {
        let mut app = document(&[A, C, [600, 400, 150, 120]], Unsnapped::SnapOff);
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.run("layer.layerMask.linked", json!({"linked": linked})).unwrap();
        app.ui.mask_target = true;
        let (measures, _) = drag_b(&mut app, Unsnapped::SnapOff, [600, 107]);
        assert_eq!(measures.len(), marks, "mask linked {linked}: {measures:?}");
    }
}
