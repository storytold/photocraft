//! #13232, #34022: the Ellipse tool's Shape-mode canvas right-click opens the shape menu, in the reference
//! application's order: with no path on a pixel layer, a group, a smart object or a type layer, and
//! on an ellipse shape layer, inside the ellipse or off it. Its rows run what the menu bar or the
//! Pen's menu runs. Path mode opens it on a pixel layer (#33967); Pixels mode, and other layer
//! kinds, open no menu, as before.

use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::{Value, json};

use super::available;
use super::line_menu_tests::{greyed, menu, shown};
use super::tests::{any_dialog, app, confirm_hosted, harness, open_here, pen_clicks, pick, right_click, screen_of, work_path};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;
use craft::draw::ui::VectorMode;

const PIXEL_MENU: &str = "Define Custom Shape… ― Blending Options… ― Make Selection… · New Guides From Shape · Fill Path… · Stroke Path… ― \
    Rasterize Layer · Rasterize Layer Style · Rasterize Vector Mask ― Free Transform ― Unite Shapes · Subtract Front Shape · \
    Unite Shapes at Overlap · Subtract Shapes at Overlap ― Copy Fill · Copy Complete Stroke ― Paste Fill · Paste Complete Stroke ― \
    Isolate Layers";

const SHAPE_LAYER_MENU: &str = "Define Custom Shape… ― Blending Options… ― Make Selection… · New Guides From Shape · Fill Path… · Stroke Path… ― \
    Rasterize Layer · Rasterize Layer Style · Rasterize Vector Mask ― Free Transform Path ― Unite Shapes · Subtract Front Shape · \
    Unite Shapes at Overlap · Subtract Shapes at Overlap ― Copy Fill · Copy Complete Stroke ― Paste Fill · Paste Complete Stroke ― \
    Isolate Layers";

/// The Ellipse tool picked in `mode`.
fn ellipse_tool(mut app: Box<PhotocraftApp>, mode: VectorMode) -> Box<PhotocraftApp> {
    app.ui.tool = Tool::EllipseShape;
    app.ui.tool_options.shape_mode = mode;
    app
}

/// A pixel layer filled red above the Background, active, and no path.
fn pixel_layer() -> Box<PhotocraftApp> {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    ellipse_tool(app, VectorMode::Shape)
}

/// An ellipse the Ellipse tool drew over the middle of a 200 px document, with a stroke: its shape
/// layer is active. The live shape's handles take a press near them, so the points this file
/// right-clicks, (10, 10) off the ellipse and (100, 100) inside it, keep clear of them.
fn ellipse_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let mut app = ellipse_tool(app, VectorMode::Shape);
    // The measured ellipse had a stroke; without one Copy Complete Stroke greys, as in the Line's menu.
    app.ui.tool_options.stroke_width = 2.0;
    testing::press(&mut app, [40.0, 40.0], Modifiers::NONE);
    testing::move_to(&mut app, [100.0, 100.0], Modifiers::NONE);
    testing::move_to(&mut app, [160.0, 160.0], Modifiers::NONE);
    testing::release(&mut app, [160.0, 160.0], Modifiers::NONE);
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(matches!(layer.content, photocraft_doc::LayerContent::Shape(_)), "the ellipse made a shape layer");
    app
}

/// Right-click document point `doc`: the open menu's entries as `ui.inspect` lists them.
fn entries_at(h: &mut Harness<'static, Box<PhotocraftApp>>, doc: [f32; 2]) -> Vec<Value> {
    let p = screen_of(h.state(), doc);
    right_click(h, p, Modifiers::NONE);
    let inspected = crate::control::inspect(h.state(), &h.ctx);
    assert_eq!(inspected["canvasToolMenu"]["tool"], json!("EllipseShape"));
    inspected["canvasToolMenu"]["entries"].as_array().cloned().unwrap_or_default()
}

/// What a right-click at `doc` opens, as `ui.inspect` lists it: the tool menu and the layer menu.
fn opened_at(h: &mut Harness<'static, Box<PhotocraftApp>>, doc: [f32; 2]) -> (Value, Value) {
    let p = screen_of(h.state(), doc);
    right_click(h, p, Modifiers::NONE);
    let inspected = crate::control::inspect(h.state(), &h.ctx);
    (inspected["canvasToolMenu"].clone(), inspected["layerMenu"].clone())
}

#[test]
fn on_a_pixel_layer_the_menu_lists_the_reference_rows() {
    let mut h = harness(pixel_layer());
    let entries = entries_at(&mut h, [16.0, 16.0]);
    assert_eq!(shown(&entries), menu(PIXEL_MENU));
    // The measured greyed rows: Copy Fill and Paste Fill stay live here (#13706).
    assert_eq!(
        greyed(&entries),
        [
            "Define Custom Shape…",
            "Make Selection…",
            "Fill Path…",
            "Stroke Path…",
            "Rasterize Layer",
            "Rasterize Layer Style",
            "Rasterize Vector Mask",
            "Unite Shapes",
            "Subtract Front Shape",
            "Unite Shapes at Overlap",
            "Subtract Shapes at Overlap",
            "Copy Complete Stroke",
            "Paste Complete Stroke",
        ]
    );
    // With no path, Free Transform is the menu bar's: a box around the layer.
    let app = h.state_mut();
    pick(app, "edit.freeTransform");
    assert!(!app.ui.status_error, "{}", app.ui.status);
    assert!(app.ui.transform.is_some(), "Free Transform opens the box");
}

#[test]
fn on_an_ellipse_layer_the_menu_is_the_same_inside_and_off_the_ellipse() {
    let mut h = harness(ellipse_layer());
    let off = entries_at(&mut h, [10.0, 10.0]);
    assert_eq!(shown(&off), menu(SHAPE_LAYER_MENU));
    let before = h.state().session.journal.len();
    pick(h.state_mut(), "path.style.copyFill");
    assert!(h.state().session.journal[before..].iter().any(|(id, _)| id == "path.style.copyFill"));
    // With a fill copied, as in the measured session, the greyed rows are the reference's.
    let off = entries_at(&mut h, [10.0, 10.0]);
    assert_eq!(
        greyed(&off),
        [
            "Fill Path…",
            "Stroke Path…",
            "Rasterize Layer Style",
            "Rasterize Vector Mask",
            "Unite Shapes",
            "Subtract Front Shape",
            "Unite Shapes at Overlap",
            "Subtract Shapes at Overlap",
            "Paste Complete Stroke",
        ]
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state().ui.canvas_tool_menu.is_none(), "Escape closes the menu");
    assert_eq!(entries_at(&mut h, [100.0, 100.0]), off, "inside the ellipse");
}

/// A row that acts on the path opens the dialog or runs the command the Pen's menu does for the
/// same layer.
#[test]
fn path_rows_run_as_from_the_pen() {
    for command in ["path.transform", "path.style.copyFill", "path.style.copyStroke", "select.isolateLayers"] {
        let mut by_tool = Vec::new();
        for tool in [Tool::Pen, Tool::EllipseShape] {
            let mut app = ellipse_layer();
            app.ui.tool = tool;
            assert!(open_here(&mut app, tool, [10.0, 10.0]), "{tool:?}");
            let menu = app.ui.canvas_tool_menu.clone().unwrap();
            assert!(available(&app, &menu, command), "{tool:?}: {command} is enabled");
            let before = app.session.journal.len();
            pick(&mut app, command);
            assert!(!app.ui.status_error, "{tool:?}: {command}: {}", app.ui.status);
            let ran: Vec<_> = app.session.journal[before..].iter().map(|(id, _)| id.clone()).collect();
            by_tool.push((any_dialog(&app), ran, app.session.path_fill_clipboard.is_some()));
        }
        assert_eq!(by_tool[0], by_tool[1], "{command}");
    }
}

/// The layer rows run the menu bar's command.
#[test]
fn layer_rows_run_the_menu_bar_command() {
    let mut app = ellipse_layer();
    assert!(open_here(&mut app, Tool::EllipseShape, [10.0, 10.0]));
    pick(&mut app, "layer.layerStyle.blendingOptions");
    assert!(any_dialog(&app), "the menu bar's Layer Style dialog");

    for command in ["view.newGuidesFromShape", "layer.rasterize.layer"] {
        let mut app = ellipse_layer();
        assert!(open_here(&mut app, Tool::EllipseShape, [10.0, 10.0]));
        let before = app.session.journal.len();
        pick(&mut app, command);
        assert!(app.session.journal[before..].iter().any(|(id, _)| id == command), "{command} runs");
    }
    let mut app = ellipse_layer();
    assert!(open_here(&mut app, Tool::EllipseShape, [10.0, 10.0]));
    pick(&mut app, "layer.rasterize.layer");
    let st = app.session.active().unwrap();
    assert!(matches!(st.doc.layer(st.active_layer.unwrap()).unwrap().content, photocraft_doc::LayerContent::Raster(_)), "the ellipse is rasterized");
}

#[test]
fn pixels_mode_and_path_mode_on_a_shape_layer_open_no_menu() {
    // One app at a time: an array of built apps keeps them all on the test thread's stack.
    type Make = fn() -> Box<PhotocraftApp>;
    let cases: [(VectorMode, Make); 3] = [(VectorMode::Pixels, pixel_layer), (VectorMode::Pixels, ellipse_layer), (VectorMode::Path, ellipse_layer)];
    for (mode, make) in cases {
        let mut h = harness(ellipse_tool(make(), mode));
        assert_eq!(opened_at(&mut h, [16.0, 16.0]), (Value::Null, Value::Null), "{mode:?} mode");
    }
}

/// A shape dragged from `from` to `to` with the picked tool.
fn draw(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    app.ui.canvas_tool_menu = None;
    testing::press(app, from, Modifiers::NONE);
    testing::move_to(app, [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0], Modifiers::NONE);
    testing::move_to(app, to, Modifiers::NONE);
    testing::release(app, to, Modifiers::NONE);
}

/// The labels of the entries that can be chosen.
fn live(entries: &[Value]) -> Vec<String> {
    entries.iter().filter(|e| e["enabled"] == json!(true)).filter_map(|e| e["label"].as_str().map(String::from)).collect()
}

/// A 200 px document with an empty pixel layer active and `tool` in Path mode.
fn path_mode(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = tool;
    app.ui.tool_options.shape_mode = VectorMode::Path;
    harness(app)
}

/// Right-click off the shapes the tests draw, with `tool`: the open menu's entries.
fn path_entries(h: &mut Harness<'static, Box<PhotocraftApp>>, tool: Tool) -> Vec<Value> {
    let (menu, _) = opened_at(h, [10.0, 190.0]);
    assert_eq!(menu["tool"], json!(format!("{tool:?}")));
    menu["entries"].as_array().cloned().unwrap_or_default()
}

/// #33967: Path mode over an empty pixel layer, with both tools. The menu follows the Work Path: none,
/// one shape, and a second one, which the Subpath rows then act on alone, while
/// the path is the one that shape left.
#[test]
fn path_mode_opens_the_menu_and_acts_on_the_shape_drawn_last() {
    for tool in [Tool::EllipseShape, Tool::Line] {
        let mut h = path_mode(tool);
        let with_path = |fill: &str, stroke: &str| {
            ["Define Custom Shape…", "Blending Options…", "Make Selection…", "New Guides From Shape", fill, stroke, "Free Transform Path", "Isolate Layers"]
                .map(String::from)
        };

        let entries = path_entries(&mut h, tool);
        assert_eq!(shown(&entries), menu(PIXEL_MENU), "{tool:?}");
        assert_eq!(live(&entries), ["Blending Options…", "New Guides From Shape", "Free Transform", "Isolate Layers"], "{tool:?}");

        draw(h.state_mut(), [20.0, 20.0], [80.0, 80.0]);
        let entries = path_entries(&mut h, tool);
        assert_eq!(shown(&entries), menu(SHAPE_LAYER_MENU), "{tool:?}");
        assert_eq!(live(&entries), with_path("Fill Path…", "Stroke Path…"), "{tool:?}");

        draw(h.state_mut(), [110.0, 20.0], [170.0, 80.0]);
        assert_eq!(live(&path_entries(&mut h, tool)), with_path("Fill Subpath…", "Stroke Subpath…"), "{tool:?}");
        let ctx = h.ctx.clone();
        for (command, subpaths) in [("path.fill", json!([1])), ("path.stroke", json!([1])), ("path.toSelection", Value::Null)] {
            path_entries(&mut h, tool);
            super::choose(h.state_mut(), &ctx, command);
            confirm_hosted(h.state_mut(), &ctx);
            let app = h.state();
            let params = app.session.journal.iter().rev().find(|(id, _)| id == command).map(|(_, p)| p.clone()).expect("the row ran");
            assert_eq!(params["subpaths"], subpaths, "{tool:?} {command}");
            if command == "path.fill" {
                let st = app.session.active().unwrap();
                let alpha = |x, y| st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)[3];
                assert!(alpha(140, 50) > 0.0, "{tool:?}: the second shape is filled");
                assert_eq!(alpha(50, 50), 0.0, "{tool:?}: the first shape is not");
            }
        }

        // An edit that moves no anchor makes it another path as well, until it is undone. The selection just
        // made is not part of the check.
        h.state_mut().run("select.deselect", json!({})).unwrap();
        h.state_mut().run("path.setOperation", json!({"subpaths": [1], "op": "subtract"})).unwrap();
        assert_eq!(live(&path_entries(&mut h, tool)), with_path("Fill Path…", "Stroke Path…"), "{tool:?}");
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(live(&path_entries(&mut h, tool)), with_path("Fill Subpath…", "Stroke Subpath…"), "{tool:?}");
    }
}

/// Whether the menu has a row called `label`.
fn has(entries: &[Value], label: &str) -> bool {
    entries.iter().any(|e| e["label"] == json!(label))
}

/// #33967: a preset the Custom Shape tool can't join into one component counts as one shape: alone it is
/// the whole path, after another it is taken as a whole.
#[test]
fn a_drawn_shape_of_several_components_stays_one_shape() {
    let mut h = path_mode(Tool::EllipseShape);
    // A square with a corner cut out that reaches past it: joined into one component it would cover another
    // area, so the shape stays two components (the built-in presets all join since #33431).
    let preset = json!({"name": "Cut Square", "path": "M 0 0 L 60 0 L 60 60 L 0 60 Z ! M 40 40 L 100 40 L 100 100 L 40 100 Z"});
    h.state_mut().run("shape.presets.new", preset).unwrap();
    let crescent = |h: &mut Harness<'static, Box<PhotocraftApp>>| {
        let app = h.state_mut();
        app.ui.presets_ui.custom_shape = "Cut Square".into();
        app.ui.tool = Tool::CustomShape;
        draw(app, [110.0, 20.0], [170.0, 80.0]);
        app.ui.tool = Tool::EllipseShape;
        app.session.active().unwrap().doc.work_path.clone().unwrap()
    };
    assert!(crescent(&mut h).components().len() > 1, "the preset stays several components");
    assert!(has(&path_entries(&mut h, Tool::EllipseShape), "Fill Path…"));

    h.state_mut().run("path.delete", json!({"name": "work"})).unwrap();
    draw(h.state_mut(), [20.0, 20.0], [80.0, 80.0]);
    let count = crescent(&mut h).subpaths.len();
    assert!(has(&path_entries(&mut h, Tool::EllipseShape), "Fill Subpath…"));
    let ctx = h.ctx.clone();
    super::choose(h.state_mut(), &ctx, "path.fill");
    confirm_hosted(h.state_mut(), &ctx);
    let params = h.state().session.journal.iter().rev().find(|(id, _)| id == "path.fill").map(|(_, p)| p.clone()).expect("the row ran");
    assert_eq!(params["subpaths"], json!((1..count).collect::<Vec<_>>()));
}

/// #33967: drawing in another document keeps this one's Subpath rows; without the shape, after
/// Undo, they are gone.
#[test]
fn the_shape_drawn_last_is_kept_per_document_until_undo() {
    let mut h = path_mode(Tool::EllipseShape);
    // Apart from each other and from the handles of the path box a press near would drag instead of draw.
    for from in [10.0, 75.0, 140.0] {
        draw(h.state_mut(), [from, from], [from + 40.0, from + 40.0]);
    }
    assert_eq!(h.state().session.active().unwrap().doc.work_path.as_ref().unwrap().subpaths.len(), 3, "three shapes drawn");
    let app = h.state_mut();
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    draw(app, [20.0, 20.0], [80.0, 80.0]);
    assert!(app.session.active().unwrap().doc.work_path.is_some(), "drawn in the other document");
    assert!(app.session.set_active(0));
    h.run_steps(3);
    assert!(has(&path_entries(&mut h, Tool::EllipseShape), "Fill Subpath…"));

    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(h.state().session.active().unwrap().doc.work_path.as_ref().unwrap().subpaths.len(), 2);
    assert!(has(&path_entries(&mut h, Tool::EllipseShape), "Fill Path…"));
}

/// A Pen path being drawn wasn't measured in Path mode: no menu, with the Work Path active or no path.
#[test]
fn path_mode_opens_no_menu_while_a_pen_path_is_drawn() {
    for (tool, with_path) in [(Tool::EllipseShape, true), (Tool::EllipseShape, false), (Tool::Line, true), (Tool::Line, false)] {
        let mut app = pixel_layer();
        if with_path {
            work_path(&mut app);
            app.ui.selected_path = Some("work".into());
        }
        app.ui.tool_options.shape_mode = VectorMode::Path;
        assert!(open_here(&mut app, tool, [10.0, 10.0]), "{tool:?}, Work Path {with_path}");
        app.ui.canvas_tool_menu = None;
        // Off the Work Path, where the Pen would add an anchor to it instead.
        pen_clicks(&mut app, &[(4.0, 28.0), (14.0, 28.0)]);
        assert!(super::pen_pending(&app), "the Pen's path is being drawn");
        app.ui.tool = tool;
        assert!(!open_here(&mut app, tool, [10.0, 10.0]), "{tool:?}, Work Path {with_path}: a Pen path is being drawn");
    }
}

/// On a pixel layer with a path active or being drawn, which the reference wasn't measured with,
/// Shape mode opens no menu, as before.
#[test]
fn a_pixel_layer_with_a_path_opens_no_menu() {
    let mut app = pixel_layer();
    work_path(&mut app);
    app.ui.selected_path = Some("work".into());
    assert_eq!(crate::vector_ui::active_path_name(&app).as_deref(), Some("work"));
    let mut h = harness(app);
    assert_eq!(opened_at(&mut h, [16.0, 16.0]), (Value::Null, Value::Null), "an active Work Path");

    let mut app = pixel_layer();
    pen_clicks(&mut app, &[(2.0, 2.0), (20.0, 2.0), (20.0, 20.0)]);
    let mut app = ellipse_tool(app, VectorMode::Shape);
    assert!(super::pen_pending(&app), "the Pen's path is still being drawn");
    assert!(!open_here(&mut app, Tool::EllipseShape, [16.0, 16.0]), "a pending Pen path");
    assert!(app.ui.canvas_tool_menu.is_none());
}

/// #34022: a group, a smart object and a type layer list the pixel layer's rows, and only the measured
/// ones are live. An adjustment layer, which the reference wasn't measured on, opens no menu, as before.
#[test]
fn a_group_smart_object_and_type_layer_open_the_menu() {
    const RASTERIZE: &str = "Rasterize Layer";
    let kinds: [(&str, Value, bool); 3] = [
        ("layer.new.groupFromLayers", json!({}), false),
        ("layer.smartObjects.convertToSmartObject", json!({}), true),
        ("type.create", json!({"x": 4, "y": 20, "text": "A", "size": 12}), true),
    ];
    for (command, params, rasterizes) in kinds {
        let mut app = pixel_layer();
        app.run(command, params).unwrap();
        let layer = app.session.active().unwrap().active_layer;
        let mut h = harness(app);
        let entries = entries_at(&mut h, [2.0, 2.0]);
        assert_eq!(shown(&entries), menu(PIXEL_MENU), "{command}");
        let live: Vec<_> = entries.iter().filter(|e| e["enabled"] == json!(true)).filter_map(|e| e["label"].as_str()).collect();
        let expected = ["Blending Options…", "New Guides From Shape", RASTERIZE, "Free Transform", "Isolate Layers"];
        assert_eq!(live, expected.into_iter().filter(|label| rasterizes || *label != RASTERIZE).collect::<Vec<_>>(), "{command}");
        // The rows act on that layer: Rasterize Layer converts it, Free Transform moves the group.
        let app = h.state_mut();
        pick(app, if rasterizes { "layer.rasterize.layer" } else { "edit.freeTransform" });
        assert!(!app.ui.status_error, "{command}: {}", app.ui.status);
        let st = app.session.active().unwrap();
        assert_eq!(st.active_layer, layer, "{command}");
        let raster = matches!(st.doc.layer(layer.unwrap()).unwrap().content, photocraft_doc::LayerContent::Raster(_));
        let moved = app.ui.transform.as_ref().map(crate::transform_tool::moving_layers);
        assert_eq!((raster, moved), (rasterizes, (!rasterizes).then(|| vec![layer.unwrap()])), "{command}");
    }

    let mut app = app();
    app.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let mut h = harness(ellipse_tool(app, VectorMode::Shape));
    assert_eq!(opened_at(&mut h, [2.0, 2.0]), (Value::Null, Value::Null), "an adjustment layer");

    let mut app = pixel_layer();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    work_path(&mut app);
    app.ui.selected_path = Some("work".into());
    let mut h = harness(app);
    assert_eq!(opened_at(&mut h, [16.0, 16.0]), (Value::Null, Value::Null), "a smart object with an active Work Path");
}
