//! #13323: a right-click on the canvas with the Polygon tool opens the shape and path menu, as
//! measured in the reference application: in Shape mode over a pixel layer and over a polygon
//! shape layer (the same menu on empty canvas and inside the polygon), and in Path mode over a
//! pixel layer with a Work Path of two polygons, where the fill and stroke rows read Fill Subpath…
//! and Stroke Subpath…. Pixels mode and the unmeasured cases open nothing, as before.

use craft::draw::geometry::ShapeGeometry;
use craft::draw::ui::VectorMode;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::line_menu_tests::{greyed, menu, shown};
use super::rectangle_menu_tests::{EMPTY, INSIDE, check_pixel_layer_menu, entries_at, opens_nothing, pixel_layer, with_tool};
use super::tests::{any_dialog, app, harness, open_here, pick};
use super::{available, entry_enabled};
use crate::PhotocraftApp;
use crate::state::Tool;

const POLYGON: Tool = Tool::Polygon;

/// The measured menu over a polygon shape layer, in the issue's notation.
const SHAPE_LAYER_MENU: &str = "Define Custom Shape… ― Blending Options… ― Make Selection… · New Guides From Shape · Fill Path… · Stroke Path… ― \
    Rasterize Layer · Rasterize Layer Style · Rasterize Vector Mask ― Free Transform Path ― Unite Shapes · Subtract Front Shape · \
    Unite Shapes at Overlap · Subtract Shapes at Overlap ― Copy Fill · Copy Complete Stroke ― Paste Fill · Paste Complete Stroke ― \
    Isolate Layers";

/// The measured menu in Path mode over a Work Path of two polygons, the pixel layer active.
const WORK_PATH_MENU: &str = "Define Custom Shape… ― Blending Options… ― Make Selection… · New Guides From Shape · Fill Subpath… · Stroke Subpath… ― \
    Rasterize Layer · Rasterize Layer Style · Rasterize Vector Mask ― Free Transform Path ― Unite Shapes · Subtract Front Shape · \
    Unite Shapes at Overlap · Subtract Shapes at Overlap ― Copy Fill · Copy Complete Stroke ― Paste Fill · Paste Complete Stroke ― \
    Isolate Layers";

const UNITE: [&str; 4] = ["Unite Shapes", "Subtract Front Shape", "Unite Shapes at Overlap", "Subtract Shapes at Overlap"];

/// A five-sided polygon in `[x, y, width, height]`, as `shape.create` takes it.
fn polygon(rect: [f64; 4]) -> serde_json::Value {
    json!({"kind": "polygon", "rect": rect, "sides": 5})
}

/// A 200 × 200 document with a filled five-sided polygon from (40, 40) to (120, 120) and a 2 px
/// stroke, drawn in Shape mode: its shape layer is active.
fn shape_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let mut app = with_tool(app, POLYGON, VectorMode::Shape);
    app.ui.tool_options.shape_fill = true;
    app.ui.tool_options.stroke_width = 2.0;
    let rect = craft::behavior::kurbo::Rect::new(40.0, 40.0, 120.0, 120.0);
    let shape = ShapeGeometry::Polygon { rect, sides: 5, star_ratio: 1.0 };
    crate::vector_ui::create_geometry(&mut app, &shape, crate::vector_ui::kind_of(POLYGON), None).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().content.kind_name(), "Shape");
    app
}

/// A pixel layer active and, in Path mode, a Work Path holding two polygon components: the one of
/// [`shape_layer`] and a second at (130, 130)–(190, 190).
fn work_path() -> Box<PhotocraftApp> {
    let mut app = with_tool(pixel_layer(POLYGON), POLYGON, VectorMode::Path);
    let mut outline = photocraft_engine::vector_cmds::shape_path(&polygon([40.0, 40.0, 80.0, 80.0])).unwrap();
    let second = photocraft_engine::vector_cmds::shape_path(&polygon([130.0, 130.0, 60.0, 60.0])).unwrap();
    outline.subpaths.extend(second.subpaths);
    assert_eq!(outline.subpaths.len(), 2);
    app.run("path.set", json!({"name": "work", "path": photocraft_engine::vector_cmds::path_json(&outline)})).unwrap();
    app.ui.selected_path = Some("work".into());
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().content.kind_name(), "Pixel", "the pixel layer stays active");
    assert_eq!(crate::vector_ui::active_path_name(&app).as_deref(), Some("work"));
    app
}

/// Copy Fill and Paste Fill over a pixel layer follow the rule every shape tool's menu shares
/// (`rectangle_menu_tests::pixel_fill_rows_greyed`): read from the Line tool's menu.
fn pixel_fill_rows_greyed() -> bool {
    let mut app = pixel_layer(Tool::Line);
    assert!(open_here(&mut app, Tool::Line, [10.0, 10.0]));
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    !available(&app, &menu, "path.style.copyFill")
}

/// The labels of `spec` in `greyed`, in menu order, plus Copy Fill and Paste Fill when `pixel` and
/// [`pixel_fill_rows_greyed`].
fn greyed_rows(spec: &str, greyed: &[&str], pixel: bool) -> Vec<String> {
    let fill = pixel && pixel_fill_rows_greyed();
    menu(spec)
        .into_iter()
        .flatten()
        .filter(|label| greyed.contains(&label.as_str()) || (fill && matches!(label.as_str(), "Copy Fill" | "Paste Fill")))
        .collect()
}

fn pick_row(h: &mut Harness<'static, Box<PhotocraftApp>>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(2);
    assert!(h.state().ui.canvas_tool_menu.is_none(), "{label} closes the menu");
}

#[test]
fn on_a_pixel_layer_the_menu_lists_the_reference_rows() {
    check_pixel_layer_menu(POLYGON);
}

#[test]
fn over_a_polygon_layer_the_menu_is_the_same_off_and_inside_the_polygon() {
    let app = shape_layer();
    let st = app.session.active().unwrap();
    let tol = crate::path_components::press_tolerance(&app);
    let inside = [f64::from(INSIDE[0]), f64::from(INSIDE[1])];
    assert_eq!(crate::vector_ui::pick_shape_at(&st.doc, inside, tol), st.active_layer, "{INSIDE:?} is on the polygon");
    for at in [EMPTY, INSIDE] {
        let mut h = harness(shape_layer());
        let entries = entries_at(&mut h, POLYGON, at);
        assert_eq!(shown(&entries), menu(SHAPE_LAYER_MENU), "{at:?}");
        // Paste Fill is live once a fill is copied, as in the measured session.
        pick_row(&mut h, "Copy Fill");
        assert!(h.state().session.path_fill_clipboard.is_some(), "the layer's fill is copied");
        let entries = entries_at(&mut h, POLYGON, at);
        let measured = [&["Fill Path…", "Stroke Path…", "Rasterize Layer Style", "Rasterize Vector Mask"][..], &UNITE, &["Paste Complete Stroke"]].concat();
        assert_eq!(greyed(&entries), greyed_rows(SHAPE_LAYER_MENU, &measured, false), "{at:?}");
    }
}

#[test]
fn in_path_mode_over_two_polygons_the_menu_reads_subpath_and_greys_as_measured() {
    for at in [EMPTY, INSIDE] {
        let mut h = harness(work_path());
        let entries = entries_at(&mut h, POLYGON, at);
        assert_eq!(shown(&entries), menu(WORK_PATH_MENU), "{at:?}");
        let measured = [
            &["Define Custom Shape…", "Fill Subpath…", "Stroke Subpath…"][..],
            &["Rasterize Layer", "Rasterize Layer Style", "Rasterize Vector Mask"],
            &UNITE,
            &["Copy Complete Stroke", "Paste Complete Stroke"],
        ]
        .concat();
        assert_eq!(greyed(&entries), greyed_rows(WORK_PATH_MENU, &measured, true), "{at:?}");
    }
}

#[test]
fn the_subpath_rows_are_greyed_for_the_control_channel_too() {
    let mut app = work_path();
    assert!(open_here(&mut app, POLYGON, [10.0, 10.0]));
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    for command in ["edit.defineCustomShape", "path.fill", "path.stroke"] {
        assert!(!entry_enabled(&app, &menu, command), "{command}");
        assert!(!available(&app, &menu, command), "{command}");
    }
    let before = app.session.journal.len();
    pick(&mut app, "path.fill");
    assert_eq!(app.session.journal.len(), before, "a greyed row runs nothing");
    assert!(!any_dialog(&app));
}

/// What choosing a row did: the dialog it opened, the commands it recorded, whether a fill was
/// copied, and how many layers are isolated.
type Outcome = (bool, Vec<String>, bool, usize);

/// A document builder.
type Make = fn() -> Box<PhotocraftApp>;

/// Choose `command` from `menu_tool`'s menu on the document `make` builds.
fn outcome(make: Make, menu_tool: Tool, command: &str) -> Outcome {
    let mut app = make();
    app.ui.tool = menu_tool;
    assert!(open_here(&mut app, menu_tool, [2.0, 2.0]), "{menu_tool:?}");
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    assert!(available(&app, &menu, command), "{menu_tool:?}: {command} is enabled");
    let before = app.session.journal.len();
    pick(&mut app, command);
    assert!(!app.ui.status_error, "{menu_tool:?}: {command}: {}", app.ui.status);
    let ran = app.session.journal[before..].iter().map(|(id, _)| id.clone()).collect();
    let isolated = app.session.active().map_or(0, |st| st.isolated_layers.len());
    (any_dialog(&app), ran, app.session.path_fill_clipboard.is_some(), isolated)
}

#[test]
fn the_rows_run_the_pen_menu_and_menu_bar_commands() {
    let cases: [(Make, &[&str]); 2] = [
        (shape_layer, &["edit.defineCustomShape", "path.toSelection", "path.transform", "path.style.copyFill", "select.isolateLayers"]),
        (work_path, &["path.toSelection", "path.transform", "select.isolateLayers"]),
    ];
    for (make, commands) in cases {
        for command in commands {
            let pen = outcome(make, Tool::Pen, command);
            assert!(pen.0 || !pen.1.is_empty() || pen.2 || pen.3 > 0, "{command} does something from the Pen's menu");
            assert_eq!(outcome(make, POLYGON, command), pen, "{command}");
        }
    }
    let mut app = shape_layer();
    assert!(open_here(&mut app, POLYGON, [2.0, 2.0]));
    pick(&mut app, "layer.rasterize.layer");
    assert_eq!(app.session.journal.last().map(|(id, _)| id.as_str()), Some("layer.rasterize.layer"));
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer(st.active_layer.unwrap()).unwrap().content.kind_name(), "Pixel", "rasterized");
}

#[test]
fn pixels_mode_and_unmeasured_cases_open_nothing() {
    for make in [|| pixel_layer(POLYGON), shape_layer, work_path] {
        let mut h = harness(with_tool(make(), POLYGON, VectorMode::Pixels));
        opens_nothing(&mut h, EMPTY, "Pixels mode");
    }
    let mut h = harness(with_tool(pixel_layer(POLYGON), POLYGON, VectorMode::Path));
    opens_nothing(&mut h, EMPTY, "Path mode, no path");
    let mut h = harness(with_tool(shape_layer(), POLYGON, VectorMode::Path));
    opens_nothing(&mut h, EMPTY, "Path mode, a shape layer active");
    let mut app = app();
    app.run("type.create", json!({"x": 4, "y": 20, "text": "A", "size": 12})).unwrap();
    let mut app = with_tool(app, POLYGON, VectorMode::Shape);
    assert!(!open_here(&mut app, POLYGON, [2.0, 2.0]), "a type layer");
    assert!(app.ui.canvas_tool_menu.is_none());
}
