//! The Rectangular and Elliptical Marquees' W and H beside the pointer are in the ruler unit (Preferences > Units & Rulers).

use serde_json::json;

use crate::canvas::{ToolEvent, tool_event, tool_event_response};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};
use photocraft_engine::prefs::Unit;

/// The W and H shown while `tool` drags out 300 x 150 px on a 600 x 600 px canvas at 300 ppi, and the size selected by
/// the release. The marquee covers the pixels under both ends of the drag.
fn drag(tool: Tool, unit: Unit) -> ([String; 2], [i32; 2]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 600, "height": 600, "resolution": 300})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.resolution_dpi, 300.0);
    app.session.edit_prefs(|p| p.units_and_rulers.rulers = unit);
    app.sync_views();
    app.ui.tool = tool;
    let none = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 100.5, y: 100.5, pressure: 1.0 }, none);
    let rows = tool_event_response(&mut app, ToolEvent::Move { x: 399.5, y: 249.5, pressure: 1.0 }, none).readout.expect("a readout").rows;
    let [w, h] = rows.as_slice() else { panic!("two rows, W and H: {rows:?}") };
    let shown = [w.1.clone(), h.1.clone()];
    tool_event(&mut app, ToolEvent::Up { x: 399.5, y: 249.5 }, none);
    let b = app.session.active().unwrap().doc.selection.as_ref().expect("a selection").content_bounds();
    (shown, [b.width() as i32, b.height() as i32])
}

#[test]
fn the_marquee_readout_follows_the_ruler_unit() {
    for tool in [Tool::RectMarquee, Tool::EllipseMarquee] {
        for (unit, want) in [
            (Unit::Pixels, ["300 px", "150 px"]),
            (Unit::Inches, ["1 in", "0.5 in"]),
            (Unit::Centimeters, ["2.54 cm", "1.27 cm"]),
            (Unit::Millimeters, ["25.4 mm", "12.7 mm"]),
            (Unit::Points, ["72 pt", "36 pt"]),
            (Unit::Picas, ["6 pica", "3 pica"]),
            (Unit::Percent, ["50%", "25%"]),
        ] {
            let (shown, selected) = drag(tool, unit);
            assert_eq!(shown, want, "{tool:?} in {unit:?}");
            assert_eq!(selected, [300, 150], "the selection stays in whole pixels: {tool:?} in {unit:?}");
        }
    }
}

/// The W and H shown while a 600 x 300 px marquee is dragged out in `app`.
fn drag_600_by_300(app: &mut PhotocraftApp) -> [String; 2] {
    let none = egui::Modifiers::NONE;
    app.sync_views();
    app.ui.tool = Tool::RectMarquee;
    tool_event(app, ToolEvent::Down { x: 100.5, y: 100.5, pressure: 1.0 }, none);
    let rows = tool_event_response(app, ToolEvent::Move { x: 699.5, y: 399.5, pressure: 1.0 }, none).readout.expect("a readout").rows;
    tool_event(app, ToolEvent::Up { x: 699.5, y: 399.5 }, none);
    let [w, h] = rows.as_slice() else { panic!("two rows, W and H: {rows:?}") };
    [w.1.clone(), h.1.clone()]
}

#[test]
fn the_marquee_readout_follows_the_document_resolution() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.session.edit_prefs(|p| p.units_and_rulers.rulers = Unit::Inches);
    for (resolution, want) in
        [(72, ["8.333 in", "4.167 in"]), (150, ["4 in", "2 in"]), (300, ["2 in", "1 in"]), (600, ["1 in", "0.5 in"]), (1200, ["0.5 in", "0.25 in"])]
    {
        app.run("file.new", json!({"width": 1000, "height": 1000, "resolution": resolution})).unwrap();
        assert_eq!(drag_600_by_300(&mut app), want, "a new document at {resolution} ppi");
    }
    // The open document's resolution changes, its pixels do not (Image Size without Resample).
    app.run("file.new", json!({"width": 1000, "height": 1000, "resolution": 300})).unwrap();
    assert_eq!(drag_600_by_300(&mut app), ["2 in", "1 in"]);
    app.run("image.imageSize", json!({"resolution": 600, "resample": false})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.resolution_dpi, 600.0);
    assert_eq!(app.session.active().unwrap().doc.size.width, 1000);
    // The selection stays, and a press inside it would move it.
    app.run("select.deselect", json!({})).unwrap();
    assert_eq!(drag_600_by_300(&mut app), ["1 in", "0.5 in"], "after Image Size");
}

#[test]
fn an_exact_half_rounds_away_from_zero() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 2000, "height": 2000})).unwrap();
    app.session.edit_prefs(|p| p.units_and_rulers.rulers = Unit::Percent);
    app.sync_views();
    app.ui.tool = Tool::RectMarquee;
    let none = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 100.5, y: 100.5, pressure: 1.0 }, none);
    let rows = tool_event_response(&mut app, ToolEvent::Move { x: 104.5, y: 144.5, pressure: 1.0 }, none).readout.expect("a readout").rows;
    // 5 px and 45 px of 2000 px: 0.25% and 2.25%.
    assert_eq!(rows.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), ["0.3%", "2.3%"]);
}
