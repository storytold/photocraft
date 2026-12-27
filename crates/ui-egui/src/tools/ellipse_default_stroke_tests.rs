//! #13228, #31020: original synthetic host/control inputs cover the shape tools' starting stroke and legacy isolation.
#![cfg(not(target_arch = "wasm32"))]

use craft::draw::ui::VectorMode;
use egui::{Key, Modifiers};
use photocraft_doc::{Color, Fill, LayerContent, LineCap, LineJoin, ShapeLayer, StrokeAlign};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::{Tool, ToolOptions};

const SHAPE_TOOLS: [Tool; 7] = [Tool::EllipseShape, Tool::Rectangle, Tool::Line, Tool::Triangle, Tool::Polygon, Tool::Star, Tool::CustomShape];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app
}

fn set(app: &mut PhotocraftApp, params: Value) {
    let reply = testing::control(app, "ui.set", params);
    assert_eq!(reply["ok"], true, "{reply}");
}

fn select(app: &mut PhotocraftApp, tool: Tool) {
    set(app, json!({"tool": tool.id()}));
}

fn reset(app: &mut PhotocraftApp, all: bool) {
    let reply = testing::control(app, "ui.menu.invoke", json!({"id": if all { "tool.resetAll" } else { "tool.reset" }, "params": {"confirmed": true}}));
    assert_eq!(reply["ok"], true, "{reply}");
}

fn drag(app: &mut PhotocraftApp) -> Value {
    testing::press(app, [400.0, 300.0], Modifiers::NONE);
    testing::move_to(app, [600.0, 400.0], Modifiers::NONE);
    testing::release(app, [600.0, 400.0], Modifiers::NONE);
    app.run("shape.info", json!({})).unwrap()
}

fn shape(app: &PhotocraftApp) -> &ShapeLayer {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a native shape drag creates a shape layer") };
    shape
}

fn gradient() -> Fill {
    Fill::gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], 90.0, 1.0, photocraft_doc::GradientStyle::Linear, false)
}

fn starting_stroke(app: &PhotocraftApp) {
    let options = &app.ui.tool_options;
    assert_eq!(options.stroke_width, 1.0);
    assert_eq!(options.shape_stroke_color, [0.0, 0.0, 0.0, 1.0]);
    assert!(options.shape_stroke_gradient.is_none(), "black is a real solid colour, not a disguised gradient");
    assert_eq!(options.shape_stroke.align, StrokeAlign::Center);
    assert_eq!(options.shape_stroke.cap, LineCap::Butt);
    assert_eq!(options.shape_stroke.join, LineJoin::Miter);
    assert!(options.shape_stroke.dashes.is_empty());
    assert!(options.shape_fill);
    assert_eq!(options.shape_fill_color, [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn a_partial_switch_patch_uses_the_destination_stroke_and_rejection_changes_neither_group() {
    let mut app = app();
    select(&mut app, Tool::EllipseShape);
    select(&mut app, Tool::Pen);
    set(&mut app, json!({"shapeStroke": {"width": 6, "cap": "round"}}));
    let before = (*app.ui.tool_options).clone();
    let rejected = testing::control(&mut app, "ui.set", json!({"tool": Tool::EllipseShape.id(), "shapeStroke": {"opacity": "invalid"}}));
    assert_eq!(rejected["ok"], false);
    assert_eq!(app.ui.tool, Tool::Pen);
    assert_eq!(*app.ui.tool_options, before);
    set(&mut app, json!({"tool": Tool::EllipseShape.id(), "shapeStroke": {"opacity": 0.5}}));
    assert_eq!(app.ui.tool_options.stroke_width, 1.0);
    assert_eq!(app.ui.tool_options.shape_stroke.cap, LineCap::Butt);
    select(&mut app, Tool::Pen);
    assert_eq!(app.ui.tool_options.stroke_width, 6.0);
    assert_eq!(app.ui.tool_options.shape_stroke.cap, LineCap::Round);
}

#[test]
fn picker_cancel_and_tool_less_stroke_patch_share_one_control_drain() {
    let mut app = app();
    select(&mut app, Tool::EllipseShape);
    set(&mut app, json!({"shapeStroke": {"width": 4, "opacity": 100}}));
    select(&mut app, Tool::Pen);
    set(&mut app, json!({"shapeStroke": {"width": 6, "cap": "round", "opacity": 75}}));
    let opened = testing::control(&mut app, "ui.dialog.open", json!({"kind": "colorPicker", "target": "foreground"}));
    assert_eq!(opened["ok"], true, "{opened}");
    testing::frame(&mut app);
    testing::frame(&mut app);
    assert_eq!(app.ui.tool, Tool::Eyedropper);
    assert_eq!(app.ui.tool_options.stroke_width, 4.0);
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = app.with_control(rx);
    let (cancel, cancelled) = crate::control::ControlRequest::new("ui.dialog.cancel", json!({"dialog": opened["result"]["dialog"]}));
    let (patch, patched) = crate::control::ControlRequest::new("ui.set", json!({"shapeStroke": {"opacity": 50}}));
    tx.send(cancel).unwrap();
    tx.send(patch).unwrap();
    let ctx = app.ctx().clone();
    app.drain_control(&ctx);
    assert_eq!(cancelled.try_recv().unwrap()["ok"], true);
    assert_eq!(patched.try_recv().unwrap()["ok"], true);
    assert_eq!(app.ui.tool, Tool::Pen);
    assert_eq!(app.ui.tool_options.stroke_width, 6.0);
    assert_eq!(app.ui.tool_options.shape_stroke.opacity, 0.5);
    app.sync_views();
    assert_eq!(app.ui.tool_options.stroke_width, 6.0);
    assert_eq!(app.ui.tool_options.shape_stroke.opacity, 0.5);
    select(&mut app, Tool::EllipseShape);
    assert_eq!(app.ui.tool_options.stroke_width, 4.0);
    assert_eq!(app.ui.tool_options.shape_stroke.cap, LineCap::Butt);
    assert_eq!(app.ui.tool_options.shape_stroke.opacity, 1.0);
}

#[test]
fn a_pen_stroke_set_first_is_not_the_shape_tools_starting_stroke() {
    for stroke in [json!(null), json!({"width": 6, "cap": "round"})] {
        let mut first = app();
        select(&mut first, Tool::Pen);
        set(&mut first, json!({"shapeStroke": stroke}));
        let pen_width = first.ui.tool_options.stroke_width;
        let ctx = first.ctx().clone();
        crate::tool_memory::persist(&mut first, &ctx);
        let saved = first.session.prefs().tool_options.clone();
        let mut restored = app();
        restored.session.prefs.edit(|prefs| prefs.tool_options = saved);
        crate::tool_memory::restore(&mut restored);
        for app in [&mut first, &mut restored] {
            select(app, Tool::EllipseShape);
            starting_stroke(app);
            select(app, Tool::Pen);
            assert_eq!(app.ui.tool_options.stroke_width, pen_width);
        }
    }
}

#[test]
fn legacy_presets_edit_only_the_selected_group_and_cannot_replace_internal_memory() {
    let mut app = app();
    select(&mut app, Tool::EllipseShape);
    select(&mut app, Tool::Pen);
    set(&mut app, json!({"shapeStroke": {"width": 6, "cap": "round"}}));
    for memory in [json!({}), json!({"shape_stroke_memory": null})] {
        let mut options = json!({"stroke_width": 0});
        options.as_object_mut().unwrap().extend(memory.as_object().unwrap().clone());
        let name = app.run("tool.presets.new", json!({"name": "Stroke off", "tool": Tool::EllipseShape.id(), "options": {"toolOptions": options}})).unwrap();
        crate::preset_panels::tool_presets::select(&mut app, name["name"].as_str().unwrap());
        assert_eq!(app.ui.tool_options.stroke_width, 0.0);
        assert!(app.ui.tool_options.shape_stroke_memory.is_some());
        let captured = crate::preset_panels::tool_presets::new_params(&app, Tool::EllipseShape);
        assert!(captured["options"]["toolOptions"].get("shape_stroke_memory").is_none());
        select(&mut app, Tool::Pen);
        assert_eq!(app.ui.tool_options.stroke_width, 6.0);
        assert_eq!(app.ui.tool_options.shape_stroke.cap, LineCap::Round);
        select(&mut app, Tool::EllipseShape);
        assert_eq!(app.ui.tool_options.stroke_width, 0.0);
    }
}

#[test]
fn a_legacy_stroke_switched_off_stays_off_after_serializing_saved_preferences() {
    use photocraft_engine::prefs::{SavedPrefs, SavedPrefsExt};

    let mut first = app();
    first.session.prefs.edit(|prefs| prefs.tool_options = json!({"stroke_width": 6}));
    crate::tool_memory::restore(&mut first);
    select(&mut first, Tool::EllipseShape);
    assert_eq!(first.ui.tool_options.stroke_width, 6.0, "the explicit legacy stroke was loaded");
    assert_eq!(first.ui.tool_options.shape_stroke_color, [1.0; 4], "with the colour the older build left out as its default");
    set(&mut first, json!({"shapeStroke": null}));
    let ctx = first.ctx().clone();
    crate::tool_memory::persist(&mut first, &ctx);
    let written = serde_json::to_string(&first.session.saved_prefs()).unwrap();
    let saved: SavedPrefs = serde_json::from_str(&written).unwrap();

    let mut restarted = app();
    restarted.session.set_saved_prefs(saved);
    crate::tool_memory::restore(&mut restarted);
    select(&mut restarted, Tool::EllipseShape);
    assert!(drag(&mut restarted)["stroke"].is_null(), "an explicit No Color survives the settings file's null stripping");
}

#[test]
fn every_fresh_shape_tool_shows_and_draws_a_black_one_pixel_stroke() {
    for tool in SHAPE_TOOLS {
        let mut app = app();
        app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
        app.session.tools.background = [0.0, 0.0, 1.0, 1.0];
        select(&mut app, tool);
        starting_stroke(&app);
        let inspected = testing::control(&mut app, "ui.inspect", json!({}));
        assert_eq!(inspected["result"]["toolOptions"]["stroke_width"], 1.0);
        assert_eq!(inspected["result"]["toolOptions"]["shape_stroke_color"], json!([0.0, 0.0, 0.0, 1.0]));
        let history = app.session.active().unwrap().history.past_len();
        let info = drag(&mut app);
        assert_eq!(info["stroke"]["width"], 1.0);
        assert_eq!(info["stroke"]["align"], "center");
        assert_eq!(info["stroke"]["cap"], "butt");
        assert_eq!(info["stroke"]["join"], "miter");
        let created = shape(&app);
        assert_eq!(created.fill, Some(Fill::Solid(Color::BLACK)));
        let stroke = created.stroke.as_ref().unwrap();
        assert_eq!(stroke.paint, Fill::Solid(Color::BLACK));
        assert!(stroke.dashes.is_empty());
        assert_eq!(app.session.active().unwrap().history.past_len(), history + 1);
    }
}

#[test]
fn combined_switch_and_explicit_no_color_remains_off_across_rectangle_and_other_tool_round_trips() {
    let mut app = app();
    set(&mut app, json!({"tool": Tool::EllipseShape.id(), "shapeStroke": null}));
    assert_eq!(app.ui.tool_options.stroke_width, 0.0, "the explicit override lands after selecting the new group");
    assert!(drag(&mut app)["stroke"].is_null());
    select(&mut app, Tool::Pen);
    select(&mut app, Tool::Rectangle);
    assert_eq!(app.ui.tool_options.stroke_width, 0.0, "Rectangle shares the intentional No Color");
    assert!(drag(&mut app)["stroke"].is_null());
    select(&mut app, Tool::EllipseShape);
    set(&mut app, json!({"shapeStroke": {"width": 4, "cap": "round", "join": "bevel", "dashes": [2, 1]}}));
    select(&mut app, Tool::Pen);
    assert_eq!(app.ui.tool_options.stroke_width, 0.0);
    select(&mut app, Tool::Rectangle);
    assert_eq!(app.ui.tool_options.stroke_width, 4.0);
    assert_eq!(app.ui.tool_options.shape_stroke.cap, LineCap::Round);
    assert_eq!(app.ui.tool_options.shape_stroke.dashes, [2.0, 1.0]);
}

#[test]
fn reset_tool_resets_only_the_shape_tools_and_reset_all_recreates_both_starting_groups() {
    let mut app = app();
    select(&mut app, Tool::Pen);
    set(&mut app, json!({"shapeStroke": {"width": 6, "cap": "round"}}));
    select(&mut app, Tool::EllipseShape);
    reset(&mut app, false);
    starting_stroke(&app);
    assert_eq!(drag(&mut app)["stroke"]["width"], 1.0);
    select(&mut app, Tool::Pen);
    assert_eq!(app.ui.tool_options.stroke_width, 6.0, "Ellipse Reset Tool preserved the other group's custom style");
    assert_eq!(app.ui.tool_options.shape_stroke.cap, LineCap::Round);
    for tool in SHAPE_TOOLS {
        select(&mut app, tool);
        set(&mut app, json!({"shapeStroke": {"width": 5, "cap": "round", "join": "bevel", "dashes": [2, 1]}}));
        app.ui.tool_options.shape_stroke_color = [0.2, 0.4, 0.6, 1.0];
        app.ui.tool_options.shape_stroke_gradient = Some(gradient());
        reset(&mut app, false);
        starting_stroke(&app);
    }
    set(&mut app, json!({"shapeStroke": null}));
    reset(&mut app, true);
    starting_stroke(&app);
    select(&mut app, Tool::Pen);
    assert_eq!(app.ui.tool_options.stroke_width, 0.0);
    assert_eq!(app.ui.tool_options.shape_stroke_color, [1.0; 4]);
}

#[test]
fn a_fresh_and_returned_pen_does_not_inherit_the_shape_tools_default() {
    let mut app = app();
    for pen in [Tool::Pen, Tool::FreeformPen, Tool::CurvaturePen] {
        select(&mut app, Tool::EllipseShape);
        starting_stroke(&app);
        select(&mut app, pen);
        assert_eq!(app.ui.tool_options.stroke_width, 0.0, "{pen:?}");
        assert_eq!(app.ui.tool_options.shape_stroke_color, [1.0; 4], "{pen:?}");
    }
}

#[test]
fn a_changed_shape_stroke_survives_a_restart_with_an_untouched_pen() {
    // Once with the shape tool active at quit, once put aside for the Pen.
    for quit_with in [Tool::Rectangle, Tool::Pen] {
        let mut first = app();
        select(&mut first, Tool::Rectangle);
        set(&mut first, json!({"shapeStroke": {"width": 4}}));
        first.ui.tool_options.shape_stroke_gradient = Some(gradient());
        select(&mut first, quit_with);
        let ctx = first.ctx().clone();
        crate::tool_memory::persist(&mut first, &ctx);
        let saved = first.session.prefs().tool_options.clone();
        let mut restored = app();
        restored.session.prefs.edit(|prefs| prefs.tool_options = saved);
        crate::tool_memory::restore(&mut restored);
        select(&mut restored, Tool::Rectangle);
        assert_eq!(restored.ui.tool_options.stroke_width, 4.0, "{quit_with:?}");
        assert_eq!(restored.ui.tool_options.shape_stroke_color, [0.0, 0.0, 0.0, 1.0], "{quit_with:?}");
        assert!(restored.ui.tool_options.shape_stroke_gradient.is_some(), "{quit_with:?}");
        select(&mut restored, Tool::Pen);
        assert_eq!(restored.ui.tool_options.stroke_width, 0.0, "{quit_with:?}");
    }
}

#[test]
fn open_pen_shapes_still_use_the_foreground_fallback_after_selecting_ellipse() {
    let mut app = app();
    select(&mut app, Tool::EllipseShape);
    select(&mut app, Tool::Pen);
    app.ui.tool_options.vector_mode = VectorMode::Shape;
    let foreground = [0.2, 0.6, 0.3, 1.0];
    app.session.tools.foreground = foreground;
    testing::click(&mut app, [100.0, 150.0], Modifiers::NONE);
    testing::click(&mut app, [240.0, 180.0], Modifiers::NONE);
    testing::key(&mut app, Key::Enter, Modifiers::NONE);
    let stroke = shape(&app).stroke.as_ref().unwrap();
    assert_eq!(stroke.width, 1.0);
    assert_eq!(stroke.paint, Fill::Solid(Color::rgba(foreground[0], foreground[1], foreground[2], foreground[3])));
    assert_eq!(app.ui.tool_options.stroke_width, 0.0, "the fallback is not saved as the Pen's or Ellipse's tool stroke");
}

#[test]
fn legacy_explicit_custom_strokes_and_zero_width_are_not_replaced_on_restore() {
    for width in [0.0, 3.0] {
        let options = ToolOptions {
            stroke_width: width,
            shape_stroke_color: [0.2, 0.4, 0.6, 1.0],
            shape_stroke: crate::shape_stroke_ui::StrokeOptions { cap: LineCap::Round, dashes: vec![2.0, 1.0], ..Default::default() },
            ..Default::default()
        };
        let mut saved = serde_json::to_value(&options).unwrap();
        saved.as_object_mut().unwrap().remove("shape_stroke_memory");
        let mut app = app();
        app.session.prefs.edit(|prefs| {
            prefs.tool_options = saved;
            prefs.selected_tool = json!(Tool::EllipseShape);
        });
        crate::tool_memory::restore(&mut app);
        assert_eq!(app.ui.tool_options.stroke_width, width);
        assert_eq!(app.ui.tool_options.shape_stroke_color, options.shape_stroke_color);
        assert_eq!(app.ui.tool_options.shape_stroke.cap, LineCap::Round);
        let info = drag(&mut app);
        if width == 0.0 {
            assert!(info["stroke"].is_null());
        } else {
            assert_eq!(info["stroke"]["width"], f64::from(width));
        }
        select(&mut app, Tool::Pen);
        assert_eq!(app.ui.tool_options.stroke_width, width, "legacy records retain their established shared style");
        select(&mut app, Tool::EllipseShape);
        reset(&mut app, false);
        starting_stroke(&app);
        select(&mut app, Tool::Pen);
        assert_eq!(app.ui.tool_options.stroke_width, width, "resetting a legacy Ellipse preserves the other tools' previous style");
    }
}

#[test]
fn no_color_and_the_pens_custom_style_survive_the_actual_tool_memory_restart_path() {
    let mut first = app();
    select(&mut first, Tool::Pen);
    set(&mut first, json!({"shapeStroke": {"width": 5, "cap": "round"}}));
    select(&mut first, Tool::EllipseShape);
    set(&mut first, json!({"shapeStroke": null}));
    let ctx = first.ctx().clone();
    crate::tool_memory::persist(&mut first, &ctx);
    let (saved, selected) = (first.session.prefs().tool_options.clone(), first.session.prefs().selected_tool.clone());
    let mut restored = app();
    restored.session.prefs.edit(|prefs| {
        prefs.tool_options = saved;
        prefs.selected_tool = selected;
    });
    crate::tool_memory::restore(&mut restored);
    assert_eq!(restored.ui.tool, Tool::EllipseShape);
    assert_eq!(restored.ui.tool_options.stroke_width, 0.0);
    select(&mut restored, Tool::Pen);
    assert_eq!(restored.ui.tool_options.stroke_width, 5.0);
    assert_eq!(restored.ui.tool_options.shape_stroke.cap, LineCap::Round);
    select(&mut restored, Tool::Rectangle);
    assert_eq!(restored.ui.tool_options.stroke_width, 0.0);
}

#[test]
fn a_stroke_set_while_another_tool_is_active_reaches_the_next_shape() {
    for tool in [Tool::Move, Tool::PathSelection] {
        let mut app = app();
        select(&mut app, Tool::EllipseShape);
        select(&mut app, tool);
        set(&mut app, json!({"shapeStroke": {"width": 3, "cap": "round"}}));
        select(&mut app, Tool::Rectangle);
        let info = drag(&mut app);
        assert_eq!(info["stroke"]["width"], 3.0, "{tool:?}");
        assert_eq!(info["stroke"]["cap"], "round", "{tool:?}");
    }
}

#[test]
fn a_legacy_explicit_zero_alone_keeps_the_ellipse_off_until_reset() {
    for saved in [
        json!({"stroke_width": 0.0}),
        json!({"stroke_width": 0.0, "feather": "invalid"}),
        json!({"stroke_width": "damaged", "shape_stroke_color": [0.2, 0.4, 0.6, 1.0]}),
    ] {
        let mut app = app();
        app.session.prefs.edit(|prefs| {
            prefs.tool_options = saved;
            prefs.selected_tool = json!(Tool::EllipseShape);
        });
        crate::tool_memory::restore(&mut app);
        assert_eq!(app.ui.tool_options.stroke_width, 0.0, "an invalid setting must not switch the older build's stroke on");
        assert!(drag(&mut app)["stroke"].is_null());
        reset(&mut app, false);
        starting_stroke(&app);
    }
}

#[test]
fn frame_sync_of_temporary_tool_changes_preserves_both_stroke_groups() {
    let mut app = app();
    select(&mut app, Tool::EllipseShape);
    set(&mut app, json!({"shapeStroke": {"width": 4}}));
    // Spring-loaded/temporary tool paths can change this field without going through an explicit toolbar selection.
    app.ui.tool = Tool::Pen;
    testing::frame(&mut app);
    assert_eq!(app.ui.tool_options.stroke_width, 0.0);
    app.ui.tool = Tool::Rectangle;
    testing::frame(&mut app);
    assert_eq!(app.ui.tool_options.stroke_width, 4.0);
    app.ui.tool = Tool::Pen;
    testing::frame(&mut app);
    assert_eq!(app.ui.tool_options.stroke_width, 0.0);
}
