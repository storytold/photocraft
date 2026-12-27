//! #13233: the Ellipse tool's gear in the options bar sizes the tool's next drag, keeps apart from the
//! Rectangle's and goes back to the defaults with Reset Tool. The box each constraint gives a drag is the
//! framework's, which `rectangle_gear_tests` checks.

use egui::{Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::preset_panels::tool_presets::{new_params, select};
use crate::state::{Tool, ToolOptions};

/// The `[x, y, w, h]` of the live shape a drag from 400,300 to 600,400 draws, with `held` pressed after it starts.
/// Each drag has a document of its own: a press on the handle of a shape drawn before would scale that one.
fn drawn(app: &mut PhotocraftApp, held: Modifiers) -> [f64; 4] {
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    tool_event(app, ToolEvent::Down { x: 400.0, y: 300.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(app, ToolEvent::Move { x: 600.0, y: 400.0, pressure: 1.0 }, held);
    tool_event(app, ToolEvent::Up { x: 600.0, y: 400.0 }, held);
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    let info = app.session.execute("shape.info", json!({"layer": id})).unwrap();
    serde_json::from_value(info["live"]["rect"].clone()).unwrap()
}

#[test]
fn the_gears_circle_and_from_center_size_the_next_drag() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::EllipseShape;
    app.ui.tool_options.path_options.color = Some([200, 0, 0]);
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 600.0)).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h.get_by_label("Set additional shape and path options").click();
    h.run_steps(3);
    let circle = h.get_by_label("Circle (draw diameter or radius)").rect();
    assert!(h.get_by_label("Default").rect().bottom() < circle.top(), "the gear leads with the Path Options");
    h.get_by_label("Default").click();
    h.run_steps(3);
    assert_eq!(h.state().ui.tool_options.path_options.color, None, "the Path Options are the Pen's");
    // Another tool and back: the gear left open is closed.
    for tool in [Tool::Polygon, Tool::EllipseShape] {
        h.state_mut().ui.tool = tool;
        h.run_steps(3);
        assert!(h.query_by_label("Circle (draw diameter or radius)").is_none(), "{tool:?}");
    }
    h.get_by_label("Set additional shape and path options").click();
    h.run_steps(3);
    h.get_by_label("Circle (draw diameter or radius)").click();
    h.run_steps(3);
    h.get_by_label("From Center").click();
    h.run_steps(3);

    let app = h.state_mut();
    // A circle of the drag's shorter side about the press; Shift and Alt turn the two off for one drag.
    assert_eq!(drawn(app, Modifiers::NONE), [300.0, 200.0, 200.0, 200.0]);
    assert_eq!(drawn(app, Modifiers::SHIFT | Modifiers::ALT), [400.0, 300.0, 200.0, 100.0]);
    app.ui.tool = Tool::Rectangle;
    assert_eq!(drawn(app, Modifiers::NONE), [400.0, 300.0, 200.0, 100.0], "the Rectangle's gear is its own");

    crate::tool_reset::reset_options(&mut app.ui.tool_options, Tool::EllipseShape);
    assert_eq!(app.ui.tool_options.ellipse_gear, ToolOptions::default().ellipse_gear);
}

#[test]
fn an_ellipse_preset_leaves_the_pens_rubber_band_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.tool_options.path_options.color = Some([200, 0, 0]);
    app.ui.tool_options.path_options.thickness = Some(3.0);
    let params = new_params(&app, Tool::EllipseShape);
    let saved = app.run("tool.presets.new", params).unwrap()["name"].as_str().unwrap().to_owned();
    app.ui.tool_options.path_options = Default::default();
    app.ui.tool_options.path_options.rubber_band = true;
    assert!(select(&mut app, &saved));
    let now = app.ui.tool_options.path_options;
    assert_eq!((now.color, now.thickness, now.rubber_band), (Some([200, 0, 0]), Some(3.0), true));

    // A preset made through the command may hold more: the Pen's part is still left alone.
    let options = json!({"toolOptions": {"path_options": {"rubberBand": false}}});
    app.run("tool.presets.new", json!({"name": "By hand", "tool": Tool::EllipseShape.id(), "options": options})).unwrap();
    assert!(select(&mut app, "By hand"));
    assert!(app.ui.tool_options.path_options.rubber_band);
}

/// A preset whose options do not decode (hand-edited, or from a newer build) still switches the tool, but the reply and
/// the status line say its options were not applied, and the tool keeps its options.
#[test]
fn an_ellipse_preset_with_an_unreadable_gear_value_reports_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let options = json!({"toolOptions": {"ellipse_gear": "x"}});
    app.run("tool.presets.new", json!({"name": "Damaged", "tool": Tool::EllipseShape.id(), "options": options})).unwrap();
    let before = app.ui.tool_options.ellipse_gear;
    app.ui.status.clear();

    let reply = app.run("tool.presets.select", json!({"preset": "Damaged"})).unwrap();
    assert!(reply["warning"].is_string(), "{reply}");
    assert_eq!(app.ui.status, reply["warning"].as_str().unwrap());
    assert_eq!(app.ui.tool_options.ellipse_gear, before);

    let reply = crate::preset_panels::tool_presets::select_for_action(&mut app, json!({"preset": "Damaged"}), false).unwrap();
    assert!(reply["warning"].is_string(), "desktop Action playback gets the notice too: {reply}");
}

/// `toolOptions` that is not an object cannot be read either; a preset without it has nothing to apply and no notice.
#[test]
fn a_preset_whose_tool_options_are_not_an_object_reports_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("tool.presets.new", json!({"name": "Text", "tool": Tool::EllipseShape.id(), "options": {"toolOptions": "x"}})).unwrap();
    app.run("tool.presets.new", json!({"name": "Bare", "tool": Tool::EllipseShape.id(), "options": {}})).unwrap();
    assert!(app.run("tool.presets.select", json!({"preset": "Text"})).unwrap()["warning"].is_string());
    assert!(app.run("tool.presets.select", json!({"preset": "Bare"})).unwrap()["warning"].is_null());
}

/// A preset whose options do not decode applies nothing of itself, Resize Windows to Fit (a preference) included.
#[test]
fn an_unreadable_zoom_preset_leaves_resize_windows_to_fit_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.prefs.edit(|p| p.general.zoom_resizes_windows = false);
    let options = json!({"toolOptions": {"zoom_in": "x", "zoom_resizes_windows": true}});
    app.run("tool.presets.new", json!({"name": "Damaged zoom", "tool": Tool::Zoom.id(), "options": options})).unwrap();
    let reply = app.run("tool.presets.select", json!({"preset": "Damaged zoom"})).unwrap();
    assert!(reply["warning"].is_string(), "{reply}");
    assert!(!app.session.prefs().general.zoom_resizes_windows);
}
