//! Synthetic command-created shapes and normal canvas/dialog events for #13310's size-prefill slice.
//! Geometry, tool writeback and the remaining Polygon controls are deliberately outside this slice.

use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use super::tests::{app, click, confirm_by_id, only_dialog, set};
use super::*;
use crate::state::Tool;

fn open_polygon(app: &mut PhotocraftApp) -> DialogId {
    app.sync_views();
    click(app, Tool::Polygon, [350.0, 280.0]);
    crate::dialogs::testing::show(app);
    only_dialog(app)
}

fn fields(app: &PhotocraftApp) -> Value {
    app.framework.dialogs.get::<CreateShapeDialog>().and_then(CreateShapeDialog::json_fields).unwrap()
}

fn assert_size(app: &PhotocraftApp, width: f64, height: f64) {
    let f = fields(app);
    for (field, expected) in [("width", width), ("height", height)] {
        let actual = f[field].as_f64().unwrap();
        assert!((actual - expected).abs() <= 0.001, "{field}: {actual} versus {expected}");
    }
}

fn remember_size(app: &mut PhotocraftApp) {
    let id = open_polygon(app);
    set(app, id, json!({"width": 150, "height": 80, "fromCenter": true, "starRatio": 50}));
    confirm_by_id(app, id);
}

fn path_size(app: &PhotocraftApp) -> (f64, f64) {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("shape") };
    let (left, top, right, bottom) = shape.path.control_bounds().unwrap();
    (right - left, bottom - top)
}

#[test]
fn a_selected_polygon_uses_its_actual_path_box_instead_of_the_live_rect_or_last_ok() {
    let mut app = app();
    remember_size(&mut app);
    app.run("shape.create", json!({"kind": "polygon", "rect": [40, 40, 200, 100], "sides": 5, "starRatio": 0.5, "fillsBox": false})).unwrap();
    let (width, height) = path_size(&app);
    assert!(width < 200.0 && height < 100.0, "an inscribed star distinguishes path and live boxes");
    open_polygon(&mut app);
    assert_size(&app, width, height);
    let f = fields(&app);
    assert_eq!((f["fromCenter"].clone(), f["starRatio"].clone()), (json!(true), json!(50.0)));
}

#[test]
fn pixel_and_new_document_dimensions_ignore_sdk_memory_without_resetting_other_fields() {
    let mut app = app();
    remember_size(&mut app);
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let id = open_polygon(&mut app);
    assert_size(&app, 100.0, 100.0);
    let f = fields(&app);
    assert_eq!((f["fromCenter"].clone(), f["starRatio"].clone()), (json!(true), json!(50.0)), "SDK memory was recalled, not bypassed");
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    open_polygon(&mut app);
    assert_size(&app, 100.0, 100.0);
    assert_eq!(fields(&app)["fromCenter"], true);
}

#[test]
fn nonpolygon_shapes_keep_the_original_remembered_dimensions_and_position_mode() {
    for kind in ["rect", "ellipse", "triangle", "path", "group"] {
        let mut app = app();
        remember_size(&mut app);
        if kind == "group" {
            app.run("layer.new.group", json!({"name": "Unmeasured group"})).unwrap();
        } else if kind == "path" {
            // A non-live shape is just as unmeasured as a different live shape kind.
            app.run("shape.create", json!({"kind": "rect", "rect": [20, 20, 60, 40]})).unwrap();
            let path = {
                let st = app.session.active().unwrap();
                let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("shape") };
                serde_json::to_value(&shape.path).unwrap()
            };
            app.run("shape.create", json!({"kind": "path", "path": path})).unwrap();
        } else {
            app.run("shape.create", json!({"kind": kind, "rect": [20, 20, 60, 40]})).unwrap();
        }
        open_polygon(&mut app);
        assert_size(&app, 150.0, 80.0);
        let f = fields(&app);
        assert_eq!((f["fromCenter"].clone(), f["starRatio"].clone()), (json!(true), json!(50.0)), "{kind}");
    }
}

#[test]
fn physical_ruler_fields_keep_their_units_and_confirm_in_document_pixels() {
    let mut app = app();
    app.session.prefs.edit(|p| p.units_and_rulers.rulers = photocraft_engine::prefs::Unit::Inches);
    app.run("shape.create", json!({"kind": "polygon", "rect": [20, 20, 144, 72], "sides": 6, "fillsBox": true})).unwrap();
    let (width, height) = path_size(&app);
    let dpi = f64::from(app.session.active().unwrap().doc.resolution_dpi);
    let id = open_polygon(&mut app);
    assert_size(&app, width / dpi, height / dpi);
    let f = fields(&app);
    assert_eq!(f["widthUnit"], serde_json::to_value(crate::sizing::pref_unit(photocraft_engine::prefs::Unit::Inches)).unwrap());
    assert_eq!(f["widthUnit"], f["heightUnit"]);
    confirm_by_id(&mut app, id);
    let actual = path_size(&app);
    assert!((actual.0 - width).abs() <= 0.001 && (actual.1 - height).abs() <= 0.001, "document-pixel size: {actual:?}");
}

#[test]
fn cancel_keeps_the_selected_layer_document_history_and_tool_settings() {
    let mut app = app();
    app.run("shape.create", json!({"kind": "polygon", "rect": [20, 20, 120, 60], "sides": 7})).unwrap();
    let before = app.session.active().unwrap();
    let doc = before.doc.clone();
    let selected = before.active_layer;
    let history = before.history.entries();
    // Choosing the tool brings in the shape tools' stroke; the dialog itself must change no option.
    crate::tool_memory::select(&mut app, crate::state::Tool::Polygon);
    let tools = serde_json::to_value(&app.ui.tool_options).unwrap();
    let id = open_polygon(&mut app);
    set(&mut app, id, json!({"width": 250, "height": 90, "fromCenter": true}));
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert!(app.framework.dialogs.is_empty());
    let after = app.session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &after.doc));
    assert_eq!(after.active_layer, selected);
    assert_eq!(after.history.entries(), history);
    assert_eq!(serde_json::to_value(&app.ui.tool_options).unwrap(), tools);
}

#[test]
fn the_pixel_only_sdk_constructor_falls_back_to_complete_recall_when_units_are_absent() {
    let mut app = app();
    remember_size(&mut app);
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    // The SDK supports omitting document units. Our defensive path must still open that
    // original dialog, and cannot publish just one of the requested dimensions.
    let options = CreateShapeOptions::initial(ShapeKind::Polygon, Point::new(30.0, 40.0));
    let dialog = polygon_dialog(&app, options);
    let id = app.framework.dialogs.open(dialog);
    crate::dialogs::testing::show(&mut app);
    assert_eq!(only_dialog(&app), id);
    assert_size(&app, 150.0, 80.0);
    assert_eq!(fields(&app)["fromCenter"], true);
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
}

#[test]
fn rounded_polygon_prefill_follows_the_curve_without_the_thick_stroke() {
    let mut sizes = Vec::new();
    for (radius, stroke) in [(0, 0), (20, 0), (20, 36)] {
        let mut app = app();
        app.run(
            "shape.create",
            json!({
                "kind": "polygon", "rect": [40, 40, 160, 130], "sides": 3, "cornerRadius": radius,
                "fill": "#335599", "stroke": {"width": stroke, "color": "#112233"}
            }),
        )
        .unwrap();
        let st = app.session.active().unwrap();
        let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("shape") };
        if stroke > 0 {
            assert_eq!(shape.stroke.as_ref().unwrap().width, 36.0);
        }
        let lines = photocraft_vector::flatten_path(&shape.path, 0.001);
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in lines.iter().flat_map(|line| &line.pts) {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        let (w, h) = (x1 - x0, y1 - y0);
        let hull = path_size(&app);
        if radius > 0 {
            assert!(hull.0 - w > 0.05 || hull.1 - h > 0.05, "the authored curve distinguishes the control hull");
        }
        open_polygon(&mut app);
        let f = fields(&app);
        let size = (f["width"].as_f64().unwrap(), f["height"].as_f64().unwrap());
        assert!((size.0 - w).abs() < 0.02 && (size.1 - h).abs() < 0.02, "{size:?} vs sampled {w} by {h}");
        sizes.push(size);
    }
    assert!(sizes[1].0 < sizes[0].0 || sizes[1].1 < sizes[0].1);
    assert_eq!(sizes[1], sizes[2], "the thick stroke is not part of the outline dimensions");
}
