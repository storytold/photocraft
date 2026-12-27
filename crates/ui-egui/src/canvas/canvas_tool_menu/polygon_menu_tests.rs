//! #13323: in Path mode over a pixel layer with a Work Path of two polygons, the Polygon tool's canvas
//! menu reads Fill Subpath… and Stroke Subpath…, as measured in the reference application. The rest of
//! the menu is the shape tools' own (`rectangle_menu_tests`).

use craft::draw::ui::VectorMode;
use serde_json::json;

use super::line_menu_tests::{greyed, menu, shown};
use super::rectangle_menu_tests::{EMPTY, entries_at, pixel_layer, with_tool};
use super::tests::harness;
use crate::PhotocraftApp;
use crate::state::Tool;

const POLYGON: Tool = Tool::Polygon;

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

/// A pixel layer active and, in Path mode, a Work Path holding two polygon components, at (40, 40)–(120, 120)
/// and (130, 130)–(190, 190).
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

/// The labels of `spec` in `greyed`, in menu order.
fn greyed_rows(spec: &str, greyed: &[&str]) -> Vec<String> {
    menu(spec).into_iter().flatten().filter(|label| greyed.contains(&label.as_str())).collect()
}

#[test]
fn in_path_mode_over_two_polygons_the_menu_reads_subpath_and_greys_as_measured() {
    let mut h = harness(work_path());
    let entries = entries_at(&mut h, POLYGON, EMPTY);
    assert_eq!(shown(&entries), menu(WORK_PATH_MENU));
    let measured = [
        &["Define Custom Shape…", "Fill Subpath…", "Stroke Subpath…"][..],
        &["Rasterize Layer", "Rasterize Layer Style", "Rasterize Vector Mask"],
        &UNITE,
        &["Copy Complete Stroke", "Paste Complete Stroke"],
    ]
    .concat();
    assert_eq!(greyed(&entries), greyed_rows(WORK_PATH_MENU, &measured));
}
