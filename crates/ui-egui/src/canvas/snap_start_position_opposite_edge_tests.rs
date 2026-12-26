//! #25408: a layer dragged with the Move tool lines up with where it started, but its bottom does not
//! snap to the start position's top, so it stays where it is dropped there and the equal-gap pull beside it wins.

use craft::behavior::Axis;
use craft::behavior::geometry::SnapLine;
use craft::ui::canvas_controls::Measure;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;

/// Where B starts: its top left corner.
const START: [f64; 2] = [600.0, 500.0];

/// The issue's 1000 x 800 document at 100 %: A 100,50 to 300,150 and C 120,250 to 220,310 in a column, B (150 x 80) at
/// [`START`] on top and active; the Move tool without Auto-Select, Snap and Smart Guides on.
fn column() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    // The document centred in the frames' window: every point these tests use lands on the canvas.
    app.ui.views[0].center = [500.0, 400.0];
    app.ui.views[0].clear_pending();
    for (name, [x, y, width, height]) in [("A", [100, 50, 200, 100]), ("C", [120, 250, 100, 60]), ("B", [600, 500, 150, 80])] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
        app.run("edit.fill", json!({"color": "#3366ff"})).unwrap();
    }
    app.run("select.deselect", json!({})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = false;
    app.ui.extras.snap = true;
    app.ui.view.show.smart_guides = true;
    app
}

/// B dragged under C and released with its left edge at 145 and its top at `top`: where its top ends, with the last
/// move's snap lines and measures. The drag is taken back.
fn release_at(app: &mut PhotocraftApp, top: f64) -> (f64, Vec<SnapLine>, Vec<Measure>) {
    let none = egui::Modifiers::NONE;
    let [x, y] = START.map(|v| v + 10.0);
    let by = [145.0 - START[0], top - START[1]];
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Move { x: x + by[0] / 2.0, y: y + by[1] / 2.0, pressure: 1.0 }, none);
    let last = tool_event_response(app, ToolEvent::Move { x: x + by[0], y: y + by[1], pressure: 1.0 }, none);
    tool_event(app, ToolEvent::Up { x: x + by[0], y: y + by[1] }, none);
    let st = app.session.active().unwrap();
    let b = st.doc.walk().into_iter().find(|(_, _, l)| l.name == "B").unwrap().2.surface().unwrap().content_bounds();
    app.run("edit.undo", json!({})).unwrap();
    (f64::from(b.y0), last.snapped, last.measures)
}

/// Whether a horizontal line at `y` is among `lines`.
fn line_at(lines: &[SnapLine], y: f64) -> bool {
    lines.iter().any(|l| l.along == Axis::X && (l.position - y).abs() < 1e-6)
}

#[test]
fn the_bottom_edge_passes_the_start_positions_top_and_leaves_the_pull_to_equal_gaps() {
    let mut app = column();
    assert!(line_at(&release_at(&mut app, START[1]).1, START[1]), "top on the start's top draws its line");
    // 420 puts the bottom exactly on the start's top.
    for top in [420.0, 421.0] {
        let (ends, lines, _) = release_at(&mut app, top);
        assert_eq!(ends, top, "released with its top at {top}");
        assert!(!line_at(&lines, START[1]), "released with its top at {top}: {lines:?}");
    }
    // 418 is nearer to the start's top than to the equal gaps at 410.
    let (ends, lines, measures) = release_at(&mut app, 418.0);
    assert_eq!(ends, 410.0);
    assert_eq!(measures.iter().filter(|m| m.gap).count(), 2, "both gaps are marked: {measures:?}");
    assert!(!line_at(&lines, START[1]), "{lines:?}");
}
