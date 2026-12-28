//! #29734: with the work path selected in the Paths panel, Edit > Transform > Rotate and Flip turn the
//! path about its centre and leave the layer.

use craft::draw::ui::paths::PathsEvent;
use photocraft_doc::vector::Path;
use photocraft_geom::Rect;
use serde_json::json;

use crate::direct_select::PathRef;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// A 1000 x 700 document with a pixel layer over 200,150-600,450 and the work path 600,100-900,300
/// (its first corner at the top left), which `selected` says is selected in the Paths panel.
fn app(tool: Tool, selected: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 200, "y": 150, "width": 400, "height": 300})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let rectangle = json!({"subpaths": [{"closed": true, "knots": [[600, 100], [900, 100], [900, 300], [600, 300]]}]});
    app.run("path.set", json!({"name": "work", "path": rectangle})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    crate::vector_ui::apply_paths_event(&mut app, PathsEvent::Select(selected.then_some(PathRef::Work)));
    app
}

fn path(app: &PhotocraftApp) -> Path {
    app.session.active().unwrap().doc.work_path.clone().unwrap()
}

fn corners(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    path(app).subpaths[0].knots.iter().map(|k| [k.anchor.x, k.anchor.y].map(f64::round)).collect()
}

fn layer(app: &PhotocraftApp) -> (photocraft_raster::Surface, Rect) {
    let st = app.session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone();
    let bounds = surface.covered_bounds();
    (surface, bounds)
}

fn preset(app: &mut PhotocraftApp, command: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, &format!("edit.transform.{command}"), json!({})).unwrap_or_else(|e| panic!("{command}: {e}"));
}

fn steps(app: &PhotocraftApp) -> (usize, Option<String>) {
    let history = &app.session.active().unwrap().history;
    (history.past_len(), history.undo_label().map(str::to_owned))
}

#[test]
fn rotate_and_flip_turn_the_selected_work_path_with_any_tool() {
    let turned: [(&str, [[f64; 2]; 4]); 5] = [
        ("rotate90Cw", [[850.0, 50.0], [850.0, 350.0], [650.0, 350.0], [650.0, 50.0]]),
        ("rotate90Ccw", [[650.0, 350.0], [650.0, 50.0], [850.0, 50.0], [850.0, 350.0]]),
        ("rotate180", [[900.0, 300.0], [600.0, 300.0], [600.0, 100.0], [900.0, 100.0]]),
        ("flipHorizontal", [[900.0, 100.0], [600.0, 100.0], [600.0, 300.0], [900.0, 300.0]]),
        ("flipVertical", [[600.0, 300.0], [900.0, 300.0], [900.0, 100.0], [600.0, 100.0]]),
    ];
    for tool in [Tool::Move, Tool::PathSelection, Tool::Pen] {
        for (command, expected) in turned {
            let mut app = app(tool, true);
            let (pixels, (before, _)) = (layer(&app), steps(&app));
            preset(&mut app, command);
            assert_eq!(corners(&app), expected, "{tool:?}, {command}");
            assert!(layer(&app) == pixels, "{tool:?}, {command}: the layer stays");
            let (after, name) = steps(&app);
            assert_eq!(after, before + 1, "{tool:?}, {command}");
            if command.starts_with("rotate") {
                assert_eq!(name.as_deref(), Some("Rotate"), "{command}");
            }
        }
    }
}

#[test]
fn without_a_selected_path_or_with_a_selection_the_layer_turns() {
    for selection in [false, true] {
        let mut app = app(Tool::Move, selection);
        // A blue mark in the layer's top left corner shows which way it turns.
        app.run("select.rect", json!({"x": 200, "y": 150, "width": 20, "height": 20})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        if selection {
            app.run("select.rect", json!({"x": 200, "y": 150, "width": 400, "height": 300})).unwrap();
        }
        let before = path(&app);
        preset(&mut app, "rotate90Cw");
        let (surface, bounds) = layer(&app);
        assert_eq!(bounds, Rect::new(250, 100, 550, 500), "selection: {selection}");
        // Clockwise, the top left corner goes to the top right; counter-clockwise, to the bottom left.
        let (mark, plain) = (surface.pixel(540, 110), surface.pixel(260, 110));
        assert!(mark[2] > 0.5 && mark[0] < 0.5, "selection: {selection}: the mark is at the top right, {mark:?}");
        assert!(plain[0] > 0.5 && plain[2] < 0.5, "selection: {selection}: the top left is plain, {plain:?}");
        assert_eq!(path(&app), before, "the path stays");
    }
}

#[test]
fn a_hidden_layer_still_greys_rotate_and_flip_unless_the_selected_work_path_has_points() {
    let mut app = app(Tool::Move, true);
    app.run("layer.hideLayers", json!({})).unwrap();
    for command in ["rotate90Cw", "flipHorizontal"] {
        assert!(crate::menus::is_enabled(&app, &format!("edit.transform.{command}")), "{command}: a path with points is turned, whatever the layer");
    }
    app.run("path.set", json!({"name": "work", "path": {"subpaths": []}})).unwrap();
    app.sync_views();
    assert!(app.session.active().unwrap().doc.work_path.as_ref().is_some_and(|p| p.control_bounds().is_none()), "the work path is empty");
    for command in ["rotate90Cw", "flipHorizontal"] {
        assert!(!crate::menus::is_enabled(&app, &format!("edit.transform.{command}")), "{command}: an empty path keeps the hidden layer's rule");
    }
}

#[test]
fn a_targeted_vector_mask_keeps_its_own_rotation() {
    let mut app = app(Tool::Move, true);
    let shape = json!({"subpaths": [{"closed": true, "knots": [[300, 200], [500, 200], [500, 300], [300, 300]]}]});
    app.run("layer.vectorMask.add", json!({"path": shape})).unwrap();
    app.ui.vector_mask_target = true;
    let before = path(&app);
    preset(&mut app, "rotate90Cw");
    assert_eq!(path(&app), before);
    let st = app.session.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().vector_mask.as_ref().unwrap();
    assert_eq!(mask.path.control_bounds().map(|(x0, y0, x1, y1)| [x0, y0, x1, y1].map(f64::round)), Some([350.0, 150.0, 450.0, 350.0]));
    // About its centre (400,250), clockwise: a counter-clockwise turn has the same bounds.
    let anchors: Vec<[f64; 2]> = mask.path.subpaths[0].knots.iter().map(|k| [k.anchor.x, k.anchor.y].map(f64::round)).collect();
    assert_eq!(anchors, [[450.0, 150.0], [450.0, 350.0], [350.0, 350.0], [350.0, 150.0]]);
}

#[test]
fn a_targeted_colour_channel_of_a_shape_layer_keeps_the_path_and_the_layer() {
    let mut app = app(Tool::Move, true);
    app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 120, 80], "fill": "#ff0000"})).unwrap();
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    let (before, steps_before) = (path(&app), steps(&app).0);
    let ctx = app.ctx().clone();
    // The engine refuses Rotate on a non-raster layer with a colour channel targeted; the path stays too.
    assert!(crate::menus::invoke(&mut app, &ctx, "edit.transform.rotate90Cw", json!({})).is_err());
    assert_eq!(path(&app), before, "the work path is not turned");
    assert_eq!(steps(&app).0, steps_before);
}
