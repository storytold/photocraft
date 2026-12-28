//! #13289, measured on the reference: Path Selection's canvas menu lists New Guides From Shape and Clipping Path…
//! enabled with or without a targeted path; its transform row reads Free Transform (greyed) with no path targeted and
//! Free Transform Path with one; with components selected its Fill and Stroke rows read Fill Subpath… / Stroke
//! Subpath… and act on those components only. `ui.inspect` lists the rows as the menu shows them. The Pen's menu shares the
//! rows (#27723).

use egui::Modifiers;
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;
use serde_json::{Value, json};

use super::tests::{confirm_hosted, harness, menu_row, right_click, screen_of};
use crate::PhotocraftApp;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The measured document, scaled down: 200 × 150, white Background, a shape layer Rectangle 1, a pixel layer Red
/// (active), and a saved path "Path 1" of two closed subpaths, square A at (20, 20)–(60, 60) and square B at
/// (100, 20)–(140, 60). Nothing is targeted.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [30, 90, 40, 30], "fill": "#2050c0"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    let square = |x: f64| json!({"closed": true, "knots": [[x, 20.0], [x + 40.0, 20.0], [x + 40.0, 60.0], [x, 60.0]]});
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [square(20.0), square(100.0)]}})).unwrap();
    app.ui.selected_path = None;
    app.ui.tool = Tool::PathSelection;
    app
}

/// Right-clicks document point `at` with the app's tool and returns the harness with the menu open.
fn menu_at(app: Box<PhotocraftApp>, at: [f32; 2]) -> H {
    let tool = app.ui.tool;
    let mut h = harness(app);
    let p = screen_of(h.state(), at);
    right_click(&mut h, p, Modifiers::NONE);
    assert!(h.state().ui.canvas_tool_menu.as_ref().is_some_and(|m| m.tool == tool), "{tool:?}: the canvas menu is open");
    h
}

/// The row `label` of the open menu: whether it is enabled. Panics when the menu has no such row.
fn enabled(h: &H, label: &str) -> bool {
    !menu_row(h, label).unwrap_or_else(|| panic!("no row {label}")).accesskit_node().is_disabled()
}

/// `ui.inspect`'s entry for `command`: its label and enabled state.
fn inspected(h: &H, command: &str) -> (String, bool) {
    let inspected = crate::control::inspect(h.state(), &h.ctx);
    let entries = inspected["canvasToolMenu"]["entries"].as_array().cloned().unwrap_or_default();
    let entry = entries.into_iter().find(|e| e["id"] == command).unwrap_or_else(|| panic!("no entry {command}"));
    (entry["label"].as_str().unwrap_or_default().to_owned(), entry["enabled"].as_bool().unwrap_or_default())
}

/// Each of `rows` (label, command, enabled) is in the menu with that state, and `ui.inspect` lists it the same.
fn assert_rows(h: &H, case: &str, rows: &[(&str, &str, bool)]) {
    for &(label, command, want) in rows {
        assert_eq!(enabled(h, label), want, "{case}: {label} enabled");
        assert_eq!(inspected(h, command), (label.to_owned(), want), "{case}: ui.inspect lists {label}");
    }
}

/// The alpha of layer `name` at (x, y).
fn alpha(app: &PhotocraftApp, name: &str, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    let (_, _, layer) = st.doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap();
    layer.surface().unwrap().rgba(x, y)[3]
}

#[test]
fn with_no_path_targeted_guides_and_clipping_path_are_enabled_and_the_transform_row_reads_free_transform() {
    let h = menu_at(app(), [180.0, 130.0]);
    assert_rows(
        &h,
        "no path targeted",
        &[
            ("New Guides From Shape", "view.newGuidesFromShape", true),
            ("Clipping Path…", "path.clippingPath.set", true),
            ("Free Transform", "path.transform", false),
            ("Fill Path…", "path.fill", false),
            ("Stroke Path…", "path.stroke", false),
        ],
    );
    assert!(menu_row(&h, "Free Transform Path").is_none(), "the document's saved path and shape layer are not targeted");
}

#[test]
fn with_a_path_targeted_guides_are_enabled_and_the_transform_row_reads_free_transform_path() {
    let mut app = app();
    app.ui.selected_path = Some("Path 1".into());
    let h = menu_at(app, [180.0, 130.0]);
    assert_rows(
        &h,
        "Path 1 targeted",
        &[
            ("New Guides From Shape", "view.newGuidesFromShape", true),
            ("Clipping Path…", "path.clippingPath.set", true),
            ("Free Transform Path", "path.transform", true),
            ("Fill Path…", "path.fill", true),
            ("Stroke Path…", "path.stroke", true),
        ],
    );
}

#[test]
fn with_a_component_selected_fill_and_stroke_read_subpath_and_fill_only_it() {
    let mut app = app();
    app.ui.selected_path = Some("Path 1".into());
    crate::path_components::press(&mut app, [40.0, 40.0], false);
    let mut h = menu_at(app, [40.0, 40.0]);
    assert_rows(&h, "square A selected", &[("Fill Subpath…", "path.fill", true), ("Stroke Subpath…", "path.stroke", true)]);
    assert!(menu_row(&h, "Fill Path…").is_none() && menu_row(&h, "Stroke Path…").is_none());

    let ctx = h.ctx.clone();
    super::choose(h.state_mut(), &ctx, "path.fill");
    confirm_hosted(h.state_mut(), &ctx);
    let app = h.state();
    assert!(alpha(app, "Red", 40, 40) > 0.99, "square A is filled");
    assert_eq!(alpha(app, "Red", 120, 40), 0.0, "square B is not");
    let filled = app.session.journal.iter().rev().find(|(id, _)| id == "path.fill").map(|(_, p)| p.clone()).unwrap_or(Value::Null);
    assert_eq!(filled["subpaths"], json!([0]), "{filled}");
}

#[test]
fn stroke_subpath_strokes_only_the_selected_component() {
    let mut app = app();
    app.ui.selected_path = Some("Path 1".into());
    crate::path_components::press(&mut app, [120.0, 40.0], false);
    let mut h = menu_at(app, [120.0, 40.0]);
    let ctx = h.ctx.clone();
    super::choose(h.state_mut(), &ctx, "path.stroke");
    confirm_hosted(h.state_mut(), &ctx);
    let app = h.state();
    assert!(alpha(app, "Red", 100, 40) > 0.5, "square B's left edge is stroked");
    assert_eq!(alpha(app, "Red", 20, 40), 0.0, "square A's left edge is not");
}

#[test]
fn with_no_component_selected_fill_and_stroke_act_on_the_whole_path() {
    let mut app = app();
    app.ui.selected_path = Some("Path 1".into());
    let mut h = menu_at(app, [180.0, 130.0]);
    let ctx = h.ctx.clone();
    super::choose(h.state_mut(), &ctx, "path.fill");
    confirm_hosted(h.state_mut(), &ctx);
    let app = h.state();
    assert!(alpha(app, "Red", 40, 40) > 0.99 && alpha(app, "Red", 120, 40) > 0.99, "both squares are filled");
}

#[test]
fn the_pens_menu_enables_guides_and_clipping_path() {
    let mut app = app();
    app.ui.tool = Tool::Pen;
    let h = menu_at(app, [180.0, 130.0]);
    // Red is a pixel layer and the saved path isn't targeted: the Pen enables both (#27723) and names no path to transform.
    assert_rows(
        &h,
        "Pen",
        &[
            ("New Guides From Shape", "view.newGuidesFromShape", true),
            ("Clipping Path…", "path.clippingPath.set", true),
            ("Free Transform", "path.transform", false),
        ],
    );
}

/// #29267: Make Selection… keeps its label with a component selected, selects that one only and leaves the path
/// targeted. With none selected it selects the whole path and untargets it.
#[test]
fn make_selection_uses_the_selected_component_and_keeps_the_path_targeted() {
    for (at, want, targeted) in [([120.0, 40.0], [false, true], Some("Path 1")), ([180.0, 130.0], [true, true], None)] {
        let mut app = app();
        app.ui.selected_path = Some("Path 1".into());
        crate::path_components::press(&mut app, [f64::from(at[0]), f64::from(at[1])], false);
        let mut h = menu_at(app, at);
        assert_rows(&h, "Path Selection", &[("Make Selection…", "path.toSelection", true)]);
        let ctx = h.ctx.clone();
        super::choose(h.state_mut(), &ctx, "path.toSelection");
        h.run_steps(2);
        confirm_hosted(h.state_mut(), &ctx);
        let app = h.state();
        let selection = app.session.active().unwrap().doc.selection.clone().expect("a selection");
        let selected = [40, 120].map(|x| selection.read_region(photocraft_geom::Rect::from_xywh(x, 40, 1, 1))[0] > 0.99);
        assert_eq!((selected, app.ui.selected_path.as_deref()), (want, targeted), "opened at {at:?}");
    }
}

/// `path.toSelection` without a path name runs on the targeted path: it stays targeted only when parts of it were used.
#[test]
fn a_command_without_a_name_keeps_a_partly_used_path_targeted() {
    for (params, targeted) in [(json!({"subpaths": [1]}), Some("Path 1")), (json!({"subpaths": null}), None), (json!({}), None)] {
        let mut app = app();
        app.ui.selected_path = Some("Path 1".into());
        crate::vector_ui::path_to_selection(&mut app, params.clone()).unwrap();
        assert!(app.session.active().unwrap().doc.selection.is_some(), "{params}");
        assert_eq!(app.ui.selected_path.as_deref(), targeted, "{params}");
    }
}

/// With every component selected Make Selection… uses the path itself: an inverted one still selects around its shapes.
#[test]
fn make_selection_with_every_component_selected_uses_the_whole_path() {
    let mut app = app();
    let square = json!({"closed": true, "knots": [[100, 20], [140, 20], [140, 60], [100, 60]]});
    app.run("path.set", json!({"name": "Path 1", "path": {"inverted": true, "subpaths": [square]}})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    crate::path_components::press(&mut app, [120.0, 40.0], false);
    let mut h = menu_at(app, [120.0, 40.0]);
    let ctx = h.ctx.clone();
    super::choose(h.state_mut(), &ctx, "path.toSelection");
    h.run_steps(2);
    confirm_hosted(h.state_mut(), &ctx);
    let app = h.state();
    let selection = app.session.active().unwrap().doc.selection.clone().expect("a selection");
    let selected = [40, 120].map(|x| selection.read_region(photocraft_geom::Rect::from_xywh(x, 40, 1, 1))[0] > 0.99);
    assert_eq!((selected, app.ui.selected_path.as_deref()), ([true, false], None));
}

/// The tools past the Eraser run their own `paint.*` command along the path, which must not receive `subpaths` (its
/// params are closed). Engine-core's test session has no paint commands, so this runs here.
#[test]
fn stroke_subpath_with_a_paint_tool_runs() {
    let mut app = app();
    app.run("path.stroke", json!({"name": "Path 1", "subpaths": [1], "tool": "smudge"})).unwrap();
    app.run("path.stroke", json!({"name": "Path 1", "subpaths": [0], "tool": "blur"})).unwrap();
}
