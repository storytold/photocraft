//! #25464: Ctrl, alone or with Alt, makes a shape tool's press the Path Selection tool's.

use craft::behavior::{Cursor, PaintedCursor};
use craft::draw::ui::VectorMode;
use egui::Modifiers;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_ALT: Modifiers = Modifiers { alt: true, ..Modifiers::COMMAND };
const SHAPE_TOOLS: [Tool; 7] = [Tool::Rectangle, Tool::EllipseShape, Tool::Triangle, Tool::Polygon, Tool::Star, Tool::Line, Tool::CustomShape];

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = tool;
    app.ui.tool_options.shape_mode = VectorMode::Shape;
    app.sync_views();
    app
}

/// A shape layer of two squares, the active layer.
fn two_squares(app: &mut PhotocraftApp) -> u64 {
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 100, 100], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [400, 100, 100, 100], "addTo": id, "op": "combine"})).unwrap();
    app.sync_views();
    id
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], press: Modifiers, rest: Modifiers) {
    testing::press(app, from, press);
    testing::move_to(app, to, rest);
    testing::release(app, to, rest);
}

/// The layer and History step counts.
fn counts(app: &PhotocraftApp) -> (usize, usize) {
    let st = app.session.active().unwrap();
    (st.doc.layers.len(), st.history.past_len())
}

/// The left and top edge of each subpath of the shape layer `id`.
fn corners(app: &PhotocraftApp, id: u64) -> Vec<[f64; 2]> {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(LayerId(id)).unwrap().content else { panic!("a shape layer") };
    let edge = |s: &photocraft_doc::vector::Subpath, of: fn(&photocraft_geom::Point) -> f64| s.knots.iter().map(|k| of(&k.anchor)).fold(f64::MAX, f64::min);
    shape.path.subpaths.iter().map(|s| [edge(s, |p| p.x), edge(s, |p| p.y)]).collect()
}

#[test]
fn a_ctrl_drag_moves_the_component_under_the_press_and_draws_no_shape() {
    for tool in SHAPE_TOOLS {
        for mods in [CTRL, CTRL_ALT] {
            let mut app = app(tool);
            let id = two_squares(&mut app);
            let (layers, steps) = counts(&app);
            drag(&mut app, [450.0, 150.0], [480.0, 190.0], mods, mods);
            assert_eq!(corners(&app, id), [[100.0, 100.0], [430.0, 140.0]], "{tool:?} {mods:?}");
            assert_eq!(counts(&app), (layers, steps + 1), "{tool:?} {mods:?}: one step, no new layer");
            assert_eq!(app.ui.tool, tool);
        }
    }
}

/// The pressed component moves and previews alone whichever layer was active: a pixel layer or another shape.
#[test]
fn a_ctrl_drag_moves_the_component_of_an_inactive_shape() {
    for other_shape in [false, true] {
        let mut app = app(Tool::Rectangle);
        let id = two_squares(&mut app);
        let other = if other_shape {
            app.run("shape.create", json!({"kind": "rect", "rect": [100, 400, 100, 100], "fill": "#0000ff"})).unwrap()["layer"].as_u64()
        } else {
            app.run("layer.new.layer", json!({})).unwrap();
            None
        };
        app.sync_views();
        let layers = counts(&app).0;
        testing::press(&mut app, [450.0, 150.0], CTRL);
        testing::move_to(&mut app, [480.0, 190.0], CTRL);
        let st = app.session.active().unwrap();
        let (_, preview) = super::super::path_ops::path_selection_preview(&app, &st.doc).expect("the drag has a preview");
        let xs: Vec<f64> = preview.subpaths.iter().map(|s| s.knots.iter().map(|k| k.anchor.x).fold(f64::MAX, f64::min)).collect();
        assert_eq!(xs, [100.0, 430.0], "other shape active: {other_shape}");
        testing::release(&mut app, [480.0, 190.0], CTRL);
        assert_eq!(corners(&app, id), [[100.0, 100.0], [430.0, 140.0]], "other shape active: {other_shape}");
        assert_eq!(counts(&app).0, layers);
        if let Some(other) = other {
            assert_eq!(corners(&app, other), [[100.0, 400.0]], "the shape that was active stays");
        }
    }
}

#[test]
fn a_ctrl_drag_off_every_component_moves_nothing() {
    let mut app = app(Tool::Rectangle);
    let id = two_squares(&mut app);
    let before = (corners(&app, id), counts(&app), app.session.active().unwrap().active_layer);
    drag(&mut app, [600.0, 450.0], [650.0, 480.0], CTRL, CTRL);
    assert_eq!((corners(&app, id), counts(&app), app.session.active().unwrap().active_layer), before);
}

#[test]
fn a_ctrl_drag_over_a_pixel_layer_changes_nothing() {
    for tool in SHAPE_TOOLS {
        for mods in [CTRL, CTRL_ALT] {
            let mut app = app(tool);
            app.run("tools.setColors", json!({"foreground": "#123456"})).unwrap();
            let (before, foreground) = (counts(&app), app.session.tools.foreground);
            drag(&mut app, [200.0, 200.0], [300.0, 260.0], mods, mods);
            assert_eq!(counts(&app), before, "{tool:?} {mods:?}");
            assert_eq!(app.session.tools.foreground, foreground, "{tool:?} {mods:?}: Alt samples no colour with Ctrl");
        }
    }
}

#[test]
fn the_press_decides_for_the_whole_drag_and_the_next_one_draws() {
    let mut app = app(Tool::Rectangle);
    let id = two_squares(&mut app);
    let (layers, steps) = counts(&app);
    // Ctrl let go during the drag: still the move, of the one component.
    drag(&mut app, [450.0, 150.0], [480.0, 190.0], CTRL, Modifiers::NONE);
    assert_eq!(corners(&app, id), [[100.0, 100.0], [430.0, 140.0]]);
    assert_eq!(counts(&app), (layers, steps + 1));
    assert!(crate::path_components::selected(&app).is_none(), "the shape tool keeps no component selection");
    // Ctrl pressed only after the press: still the shape tool's drag.
    drag(&mut app, [200.0, 400.0], [300.0, 500.0], Modifiers::NONE, CTRL);
    assert_eq!(counts(&app), (layers + 1, steps + 2));
}

#[test]
fn a_cancelled_ctrl_drag_moves_nothing_and_keeps_no_selection() {
    let mut app = app(Tool::Rectangle);
    let id = two_squares(&mut app);
    let before = (corners(&app, id), counts(&app));
    testing::press(&mut app, [450.0, 150.0], CTRL);
    testing::move_to(&mut app, [480.0, 190.0], CTRL);
    testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);
    testing::release(&mut app, [480.0, 190.0], Modifiers::NONE);
    assert_eq!((corners(&app, id), counts(&app)), before);
    assert!(app.ui.direct_selection.anchors.is_empty());
}

#[test]
fn ctrl_with_shift_stays_the_shape_tools_press() {
    let mut app = app(Tool::Rectangle);
    let (layers, steps) = counts(&app);
    let mods = CTRL | Modifiers::SHIFT;
    drag(&mut app, [200.0, 200.0], [300.0, 300.0], mods, mods);
    assert_eq!(counts(&app), (layers + 1, steps + 1));
}

#[test]
fn ctrl_shows_the_solid_arrow_on_hover_and_during_the_drag() {
    let cursor = |app: &PhotocraftApp| app.canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone());
    let arrow = Some(Cursor::Painted(PaintedCursor::arrow(false)));
    for tool in SHAPE_TOOLS {
        for mods in [CTRL, CTRL_ALT] {
            let mut app = app(tool);
            testing::move_to(&mut app, [300.0, 300.0], Modifiers::NONE);
            let own = cursor(&app);
            assert_ne!(own, arrow, "{tool:?}");
            testing::modifiers(&mut app, mods);
            testing::move_to(&mut app, [310.0, 300.0], mods);
            assert_eq!(cursor(&app), arrow, "{tool:?} {mods:?}: hover");
            testing::press(&mut app, [310.0, 300.0], mods);
            testing::move_to(&mut app, [340.0, 320.0], mods);
            assert_eq!(cursor(&app), arrow, "{tool:?} {mods:?}: drag");
            testing::release(&mut app, [340.0, 320.0], mods);
            testing::modifiers(&mut app, Modifiers::NONE);
            testing::move_to(&mut app, [300.0, 300.0], Modifiers::NONE);
            assert_eq!(cursor(&app), own, "{tool:?}: Ctrl let go");
        }
    }
}

#[test]
fn ctrl_shows_the_work_path_it_can_move() {
    let mut app = app(Tool::Rectangle);
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[100, 100], [200, 100], [200, 200], [100, 200]]}]}})).unwrap();
    app.ui.selected_path = None;
    let doc = app.session.active().unwrap().doc.id;
    let shows =
        |app: &PhotocraftApp, mods| super::super::overlay::overlay_paths_with(app, doc, mods).iter().any(|(r, ..)| *r == crate::direct_select::PathRef::Work);
    assert!(!shows(&app, craft::keymap::Mods::NONE));
    assert!(shows(&app, craft::keymap::Mods::CMD));
    drag(&mut app, [150.0, 150.0], [170.0, 160.0], CTRL, CTRL);
    let st = app.session.active().unwrap();
    let first = st.doc.work_path.as_ref().unwrap().subpaths[0].knots[0].anchor;
    assert_eq!([first.x, first.y], [120.0, 110.0]);
}

/// The tool that is picked takes the release, so the lent drag must end there and not take over the next shape drag.
#[test]
fn a_tool_picked_during_a_ctrl_drag_ends_it() {
    let mut app = app(Tool::Rectangle);
    let id = two_squares(&mut app);
    let (before, layers) = (corners(&app, id), counts(&app).0);
    testing::press(&mut app, [450.0, 150.0], CTRL);
    testing::move_to(&mut app, [480.0, 190.0], Modifiers::NONE);
    app.ui.tool = Tool::Brush;
    testing::move_to(&mut app, [490.0, 200.0], Modifiers::NONE);
    testing::release(&mut app, [490.0, 200.0], Modifiers::NONE);
    app.ui.tool = Tool::Rectangle;
    drag(&mut app, [200.0, 400.0], [300.0, 500.0], Modifiers::NONE, Modifiers::NONE);
    assert_eq!(corners(&app, id), before);
    assert_eq!(counts(&app).0, layers + 1, "the plain drag draws");
}

#[test]
fn a_ctrl_drag_on_a_type_path_leaves_the_work_path() {
    let mut app = app(Tool::Rectangle);
    app.run("type.create", json!({"x": 20, "y": 70, "text": "Hello path", "size": 36, "color": "#000000"})).unwrap();
    let line = json!({"name": "work", "path": {"subpaths": [{"closed": false, "knots": [[150, 100], [150, 300]]}]}});
    app.run("path.set", line.clone()).unwrap();
    app.run("type.attachToPath", json!({"start": 4})).unwrap();
    app.run("path.set", line).unwrap();
    app.ui.selected_path = None;
    app.sync_views();
    let work = |app: &PhotocraftApp| app.session.active().unwrap().doc.work_path.clone();
    let before = (work(&app), counts(&app));
    assert!(before.0.is_some());
    drag(&mut app, [150.0, 200.0], [190.0, 230.0], CTRL, CTRL);
    assert_eq!((work(&app), counts(&app)), before);
}

/// The inner of two joined squares is a hole or filled by the path's fill rule; only a filled one takes the press.
#[test]
fn a_ctrl_drag_inside_joined_squares_follows_the_fill_rule() {
    for (rule, filled) in [("evenodd", false), ("nonzero", true)] {
        let mut app = app(Tool::Rectangle);
        let id = two_squares(&mut app);
        let square = |lo: f64, hi: f64, op: &str| json!({"closed": true, "op": op, "knots": [[lo, lo], [hi, lo], [hi, hi], [lo, hi]]});
        let path = json!({"fillRule": rule, "subpaths": [square(100.0, 400.0, "combine"), square(200.0, 300.0, "join")]});
        app.run("shape.edit", json!({"layer": id, "path": path})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.sync_views();
        let state = |app: &PhotocraftApp| (corners(app, id), counts(app), app.session.active().unwrap().active_layer);
        let before = state(&app);
        drag(&mut app, [250.0, 250.0], [260.0, 250.0], CTRL, CTRL);
        if filled {
            assert_eq!(corners(&app, id), [[110.0, 100.0], [210.0, 200.0]], "{rule}");
        } else {
            assert_eq!(state(&app), before, "{rule}");
        }
    }
}

#[test]
fn a_ctrl_drag_inside_an_open_filled_contour_moves_it() {
    let mut app = app(Tool::Rectangle);
    let id = two_squares(&mut app);
    let open = json!({"subpaths": [{"closed": false, "knots": [[100, 100], [300, 100], [300, 300], [100, 300]]}]});
    app.run("shape.edit", json!({"layer": id, "path": open})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.sync_views();
    drag(&mut app, [200.0, 200.0], [230.0, 240.0], CTRL, CTRL);
    assert_eq!(corners(&app, id), [[130.0, 140.0]]);
}
