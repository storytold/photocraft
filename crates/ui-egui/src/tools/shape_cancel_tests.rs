//! #26853: a Stroke Style number scrub that is cancelled with Escape must leave a strokeless
//! shape strokeless. The shared StrokeButton forwards the editor's `Update` previews and its
//! `Cancel`; `stroke_cells` supplies the enabling width only on `Begin`/`Set`, so a preview
//! reaches both bars as a bare `StrokeStyle` change. The Shape bar (`options_bar`) and the Pen
//! Shape-mode bar (`pen_stroke_cells`) both add a stroke on that preview and must restore the
//! absence on `Cancel`. A committed preset pick (`Set`) still enables the stroke.
//!
//! The production fix records the selected layer at a gesture's `Begin` and restores that slot
//! on `Cancel` in all three consumers (`options_bar`, `pen_stroke_cells`, `pen_paint_swatches`),
//! so the same restore covers native CMYK paint: the restore serializes the stored `Color`
//! (its model intact) instead of the chip's RGB preview. The widget tests below prove the
//! stroke-absence path end to end; the CMYK restore is guarded at serialization level
//! (`cmyk_origin_restores_native_inks_and_absent_stroke`), since no pinned excerpt shows a
//! `PickedColor` carrying CMYK inks through a popup `Update`, so a CMYK popup-drag widget
//! test would need that producer plus a CMYK-document fixture.

use craft::behavior::{CancelReason, EditEvent, GestureId, Mixed};
use craft::draw::ui::VectorMode;
use craft::draw::ui::shape::ShapeChange;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use photocraft_doc::{LayerContent, ShapeLayer};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type Bar = Harness<'static, Box<PhotocraftApp>>;

/// The vector options bar for `tool` on a 400x300 RGB document with one strokeless rectangle
/// selected. The Pen bar is put in Shape mode through its own mode state.
fn bar_with_strokeless_shape(tool: Tool) -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    if tool == Tool::Pen {
        app.ui.tool_options.vector_mode = VectorMode::Shape;
    }
    app.sync_views();
    app.run("shape.create", json!({"rect": [20, 20, 80, 60], "fill": "#336699", "stroke": null})).unwrap();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1800.0, 700.0)).with_step_dt(0.25).with_context(ctx).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::screen_picker::tick(app, ui.ctx());
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            let tool = app.ui.tool;
            ui.horizontal(|ui| crate::vector_ui::options_bar(app, ui, tool));
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert!(the_shape(&h).stroke.is_none(), "the fixture starts strokeless");
    h
}

fn the_shape(h: &Bar) -> ShapeLayer {
    let st = h.state().session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
    shape.clone()
}

fn stroke_style_button<'h>(h: &'h Bar) -> egui_kittest::Node<'h> {
    h.get_by_role_and_label(Role::Button, "Stroke style")
}

/// The centre of a boxed accessible node named `Opacity` of `role` in the open Stroke
/// Options popover. The editor's `number(...)` renders a `Field` (its Label) around a
/// `NumberField` (the SpinButton); which of the two is the scrub handle is not stated in
/// the pinned `number()` body, so both are tried and the field's own value probes the
/// result.
fn opacity_node(h: &Bar, role: Role) -> Pos2 {
    h.query_all(egui_kittest::kittest::by().include_labels())
        .find(|n| {
            n.accesskit_node().bounding_box().is_some()
                && n.accesskit_node().role() == role
                && n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity")
        })
        .map(|n| n.rect().center())
        .unwrap_or_else(|| panic!("the Opacity {role:?} in the Stroke Options popover"))
}

/// The Opacity SpinButton's shown numeric value, if it reports one.
fn opacity_shown(h: &Bar) -> Option<f64> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity"))
        .and_then(|n| n.accesskit_node().numeric_value())
}

/// Presses at `at`, drags left 20 points in 5-point steps, and reports whether the
/// Opacity field's shown value fell below its 100.0% start while still held. The pointer
/// is left down at the end of the drag.
fn drag_opacity_left(h: &mut Bar, at: Pos2) -> bool {
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.hover_at(at);
    h.run_steps(1);
    h.event(button(at, true));
    h.run_steps(2);
    for i in 1..=4 {
        h.hover_at(Pos2::new(at.x - 5.0 * i as f32, at.y));
        h.run_steps(1);
    }
    opacity_shown(h).is_some_and(|v| v < 100.0)
}

/// Presses on the Opacity field, drags left from 100.0% (a scrub preview), then cancels
/// with Escape while still held and releases. The Label is tried first, then the
/// SpinButton: the preview witness below still requires the layer itself to change, so
/// a target that only moves the field display cannot pass vacuously.
fn scrub_style_then_escape(h: &mut Bar) {
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let mut at = opacity_node(h, Role::Label);
    let mut moved = drag_opacity_left(h, at);
    if !moved {
        // Release the Label drag, then try the field itself as the scrub node.
        h.event(button(Pos2::new(at.x - 20.0, at.y), false));
        h.run_steps(2);
        at = opacity_node(h, Role::SpinButton);
        moved = drag_opacity_left(h, at);
    }
    if !moved {
        h.event(button(Pos2::new(at.x - 20.0, at.y), false));
        h.run_steps(2);
        panic!(
            "no Opacity Update from either the Label or the SpinButton drag: field shown value is {:?}, layer stroke is {:?}",
            opacity_shown(h),
            the_shape(h).stroke
        );
    }
    // Witness: the preview reached the layer as a StrokeStyle change, not a width or dash
    // change: the added stroke's stored opacity fell below its 1.0 start while the dash
    // pattern stayed empty (a width scrub cannot move opacity, and no dash field is shown).
    let preview = the_shape(h).stroke.expect("the Opacity scrub preview added a stroke before Escape");
    assert!(preview.opacity > 0.0 && preview.opacity < 1.0, "the Opacity scrub moved stored opacity below 1.0, got {}", preview.opacity);
    assert!(preview.dashes.is_empty(), "the Opacity scrub left the dash pattern alone");
    h.key_press(Key::Escape);
    h.run_steps(2);
    h.event(button(Pos2::new(at.x - 20.0, at.y), false));
    h.run_steps(2);
}

fn escape_restores_absent_stroke(tool: Tool) {
    let mut h = bar_with_strokeless_shape(tool);
    let original_fill = the_shape(&h).fill.clone();
    stroke_style_button(&h).click();
    h.run_steps(3);
    scrub_style_then_escape(&mut h);
    let shape = the_shape(&h);
    assert!(shape.stroke.is_none(), "{tool:?}: Escape left a stroke on a shape that had none");
    assert_eq!(shape.fill, original_fill, "{tool:?}: Escape changed the fill");
}

#[test]
fn escape_after_stroke_style_preview_restores_absent_stroke_in_shape_bar() {
    escape_restores_absent_stroke(Tool::Rectangle);
}

#[test]
fn escape_after_stroke_style_preview_restores_absent_stroke_in_pen_bar() {
    escape_restores_absent_stroke(Tool::Pen);
}

#[test]
fn committed_stroke_style_pick_enables_stroke_in_both_bars() {
    for tool in [Tool::Rectangle, Tool::Pen] {
        let mut h = bar_with_strokeless_shape(tool);
        stroke_style_button(&h).click();
        h.run_steps(3);
        h.get_by_role_and_label(Role::ListItem, "Dotted").click();
        h.run_steps(3);
        let stroke = the_shape(&h).stroke.expect("a committed style pick enables the stroke");
        assert_eq!(stroke.dashes, [0.0, 2.0], "{tool:?}: the committed pick's dash pattern");
        assert_eq!(stroke.dash_offset, 0.0, "{tool:?}: the committed pick left dash_offset alone");
    }
}

#[test]
fn escape_restores_tool_defaults_in_shape_bar() {
    let mut h = bar_with_strokeless_shape(Tool::Rectangle);
    let before = {
        let o = &h.state().ui.tool_options;
        (
            o.shape_fill,
            o.shape_fill_color,
            o.shape_fill_cmyk,
            o.shape_fill_gradient.clone(),
            o.shape_stroke_color,
            o.shape_stroke_cmyk,
            o.shape_stroke_gradient.clone(),
            o.stroke_width,
            o.shape_stroke.clone(),
        )
    };
    stroke_style_button(&h).click();
    h.run_steps(3);
    scrub_style_then_escape(&mut h);
    let o = &h.state().ui.tool_options;
    assert_eq!(
        (
            o.shape_fill,
            o.shape_fill_color,
            o.shape_fill_cmyk,
            o.shape_fill_gradient.clone(),
            o.shape_stroke_color,
            o.shape_stroke_cmyk,
            o.shape_stroke_gradient.clone(),
            o.stroke_width,
            o.shape_stroke.clone()
        ),
        before,
        "Escape left the previewed stroke style/width/paint in the next shape's tool defaults"
    );
    assert!(the_shape(&h).stroke.is_none());
}

#[test]
fn escape_without_a_selection_restores_defaults_and_edits_no_document() {
    let mut h = bar_with_no_shape();
    h.state_mut().ui.tool_options.stroke_width = 0.0;
    let revision = h.state().session.active().unwrap().revision;
    stroke_style_button(&h).click();
    h.run_steps(3);
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let mut at = opacity_node(&h, Role::Label);
    let mut moved = drag_opacity_left(&mut h, at);
    if !moved {
        h.event(button(Pos2::new(at.x - 20.0, at.y), false));
        h.run_steps(2);
        at = opacity_node(&h, Role::SpinButton);
        moved = drag_opacity_left(&mut h, at);
    }
    assert!(moved, "the Opacity drag previewed a style change with no selection");
    // Witness: the preview leaked into the next shape's defaults (zero width forced to 3.0
    // and/or the style opacity moved), so a no-op Cancel cannot pass.
    let o = &h.state().ui.tool_options;
    assert!(o.stroke_width == 3.0 || o.shape_stroke.opacity < 1.0, "preview wrote tool defaults: width {} opacity {}", o.stroke_width, o.shape_stroke.opacity);
    h.key_press(Key::Escape);
    h.run_steps(2);
    h.event(button(Pos2::new(at.x - 20.0, at.y), false));
    h.run_steps(2);
    let o = &h.state().ui.tool_options;
    assert_eq!(o.stroke_width, 0.0, "Escape returned the prior stroke width");
    assert_eq!(o.shape_stroke.opacity, 1.0, "Escape returned the prior stroke style");
    assert_eq!(h.state().session.active().unwrap().revision, revision, "no document edit happened with no selection");
}

/// The vector options bar for the Rectangle tool on a fresh document with no shape layer.
fn bar_with_no_shape() -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Rectangle;
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1800.0, 700.0)).with_step_dt(0.25).with_context(ctx).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::screen_picker::tick(app, ui.ctx());
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            let tool = app.ui.tool;
            ui.horizontal(|ui| crate::vector_ui::options_bar(app, ui, tool));
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

#[test]
fn cmyk_origin_restores_native_inks_and_absent_stroke() {
    use photocraft_doc::{Color, ColorMode, Fill, ShapeStroke};

    let cyan = Color { mode: ColorMode::Cmyk, c: [0.8, 0.2, 0.1, 0.3], alpha: 1.0 };
    let origin = super::GestureOrigin {
        doc: Some(photocraft_doc::DocId(1)),
        layer: Some(photocraft_doc::LayerId(2)),
        fill: Some(Fill::Solid(cyan)),
        stroke: None,
        slot: Some(false),
        tool_defaults: None,
        preview_slot_recorded: false,
        preview_field: None,
        begin_field: None,
    };
    // A CMYK fill restores as the stored colour object, not an RGBA array.
    assert_eq!(super::origin_edit(&origin, false), json!({"fill": cyan}));
    // An absent stroke restores as no stroke, not a default-width stroke.
    assert_eq!(super::origin_edit(&origin, true), json!({"stroke": null}));
    // A CMYK stroke paint likewise keeps its native channels and the stored width.
    let stroked = super::GestureOrigin { stroke: Some(ShapeStroke { width: 2.5, paint: Fill::Solid(cyan), ..ShapeStroke::default() }), ..origin.clone() };
    let edit = super::origin_edit(&stroked, true);
    assert_eq!(edit["stroke"]["color"], json!(cyan));
    assert_eq!(edit["stroke"]["width"], json!(2.5));
    // And the exact fill serialization itself preserves the model for any solid.
    assert_eq!(crate::shape_paint_ui::fill_param_exact(&Fill::Solid(cyan)), json!(cyan));
}

#[test]
fn shape_edit_cancel_round_trip_keeps_stored_pattern_and_gradient_interpolation() {
    use photocraft_doc::{Color, Fill, GradientStyle, effects::GradientInterpolation};

    // A shape whose fill and stroke paint are native records the serializer emits in
    // full: a Pattern with identity, orientation, link and phase, and a gradient with
    // an interpolation record.
    let pattern = Fill::Pattern { name: "Bricks".into(), id: "bricks-7".into(), scale: 1.5, angle: -30.0, link: false, phase: (3.0, -4.0) };
    let mut interpolation = GradientInterpolation::new("smooth", 42.0, vec![(0.0, Color::BLACK), (1.0, Color::WHITE)]);
    interpolation.midpoints = vec![0.25];
    interpolation.opacity_stops = vec![(0.5, 0.5)];
    interpolation.opacity_midpoints = vec![0.75];
    let gradient = Fill::Gradient {
        stops: vec![(0.0, Color::BLACK), (1.0, Color::WHITE)],
        angle: 45.0,
        scale: 1.0,
        aspect_ratio: 1.0,
        style: GradientStyle::Linear,
        reverse: false,
        opacity_stops: Vec::new(),
        midpoints: Vec::new(),
        offset: (0.0, 0.0),
        dither: false,
        align: true,
        interpolation: Some(Box::new(interpolation)),
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("shape.create", json!({"rect": [20, 20, 80, 60], "fill": "#336699", "stroke": {"width": 3, "color": "#000000"}})).unwrap();
    let (doc_id, layer) = {
        let st = app.session.active().unwrap();
        (st.doc.id, st.active_layer.unwrap())
    };
    let fill_of = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        match &st.doc.layer(layer).unwrap().content {
            LayerContent::Shape(sh) => sh.fill.clone(),
            _ => panic!("a shape layer"),
        }
    };
    let stroke_paint_of = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        match &st.doc.layer(layer).unwrap().content {
            LayerContent::Shape(sh) => sh.stroke.as_ref().map(|s| s.paint.clone()),
            _ => panic!("a shape layer"),
        }
    };
    // The pattern and the gradient land in the stored shape exactly as emitted.
    app.run("shape.edit", json!({"layer": layer.0, "fill": crate::shape_paint_ui::fill_param_exact(&pattern), "stroke": {"width": 3, "color": crate::shape_paint_ui::fill_param_exact(&gradient)}})).unwrap();
    assert_eq!(fill_of(&app), Some(pattern.clone()), "shape.edit stored the complete pattern record");
    assert_eq!(stroke_paint_of(&app), Some(gradient.clone()), "shape.edit stored the complete gradient interpolation record");
    // A preview flattening the fill to a plain colour, then a Cancel restore through
    // the same origin_edit the bars send, brings the stored native records back.
    let origin = super::GestureOrigin {
        doc: Some(doc_id),
        layer: Some(layer),
        fill: Some(pattern.clone()),
        stroke: Some(photocraft_doc::ShapeStroke { width: 3.0, paint: gradient.clone(), ..photocraft_doc::ShapeStroke::default() }),
        slot: Some(false),
        tool_defaults: None,
        preview_slot_recorded: false,
        preview_field: None,
        begin_field: None,
    };
    app.run("shape.edit", json!({"layer": layer.0, "fill": [0.2, 0.4, 0.6, 1.0]})).unwrap();
    assert_ne!(fill_of(&app), Some(pattern.clone()), "the preview edit flattened the pattern");
    let mut restore = super::origin_edit(&origin, false);
    restore["layer"] = json!(layer.0);
    app.run("shape.edit", restore).unwrap();
    assert_eq!(fill_of(&app), Some(pattern), "the cancel restore put the stored pattern record back");
    // Old payloads without the new fields still parse with their previous defaults.
    app.run("shape.edit", json!({"layer": layer.0, "fill": {"pattern": "Bricks", "scale": 150.0}})).unwrap();
    assert_eq!(
        fill_of(&app),
        Some(Fill::Pattern { name: "Bricks".into(), id: String::new(), scale: 1.5, angle: 0.0, link: true, phase: (0.0, 0.0) }),
        "an old pattern payload keeps the previous defaults"
    );
}

#[test]
fn begin_slot_names_the_edited_property_for_a_cancel_without_a_single_before() {
    use craft::color_ui::ui::Paint;
    use craft::draw::ui::shape::ShapeChange;

    // A Cancel with `before: None` or `Mixed::Different` has no `proposal`, so the slot
    // recorded at `Begin` (from its `Mixed::Same` before) is what the restore uses.
    assert_eq!(super::slot_of(&ShapeChange::Fill(Paint::None)), Some(false));
    assert_eq!(super::slot_of(&ShapeChange::StrokeWidth(2.0)), Some(true));
    assert_eq!(super::slot_of(&ShapeChange::Sides(6)), None);
}

#[test]
fn cancel_slot_falls_through_when_no_slot_is_known() {
    // Non-slot changes (Radii, Sides, Weight, FillOn) and both-unknown before values must
    // fall through to legacy Cancel handling, not be swallowed by a held origin.
    assert_eq!(super::cancel_slot(None, None), None);
    assert_eq!(super::cancel_slot(None, Some(true)), Some(true));
    assert_eq!(super::cancel_slot(Some(false), Some(true)), Some(false));
}

#[test]
fn shape_by_id_finds_the_origin_layer_without_the_active_selection() {
    let h = bar_with_strokeless_shape(Tool::Rectangle);
    let st = h.state().session.active().unwrap();
    let (doc, layer) = (st.doc.id, st.active_layer.unwrap());
    let found = super::shape_by_id(&h.state().session, doc, layer).expect("the origin layer by id");
    assert_eq!(found.fill, the_shape(&h).fill);
    assert!(found.stroke.is_none());
    assert!(super::shape_by_id(&h.state().session, doc, photocraft_doc::LayerId(u64::MAX)).is_none());
    // A document that is no longer active is not addressable by id, so restore_origin falls
    // through to legacy handling instead of swallowing the Cancel.
    assert!(super::shape_by_id(&h.state().session, photocraft_doc::DocId(u64::MAX), layer).is_none());
}

#[test]
fn cmyk_fill_preview_then_restore_keeps_native_channels() {
    use photocraft_doc::{Color, ColorMode, Fill, LayerContent};
    use serde_json::json;

    // A concrete native-colour edit: a CMYK solid fill, flattened by an RGB preview edit,
    // then restored through the same origin_edit the bars send on Cancel.
    let cyan = Color { mode: ColorMode::Cmyk, c: [0.8, 0.2, 0.1, 0.3], alpha: 1.0 };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "mode": "cmyk"})).unwrap();
    app.run("shape.create", json!({"rect": [20, 20, 80, 60], "fill": cyan, "stroke": null})).unwrap();
    let (doc_id, layer) = {
        let st = app.session.active().unwrap();
        (st.doc.id, st.active_layer.unwrap())
    };
    let fill_of = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        match &st.doc.layer(layer).unwrap().content {
            LayerContent::Shape(sh) => sh.fill.clone(),
            _ => panic!("a shape layer"),
        }
    };
    assert_eq!(fill_of(&app), Some(Fill::Solid(cyan)), "the fixture starts with native CMYK ink");
    app.run("shape.edit", json!({"layer": layer.0, "fill": [0.2, 0.4, 0.6, 1.0]})).unwrap();
    assert_ne!(fill_of(&app), Some(Fill::Solid(cyan)), "the preview edit flattened the ink to RGB");
    let origin = super::GestureOrigin {
        doc: Some(doc_id),
        layer: Some(layer),
        fill: Some(Fill::Solid(cyan)),
        stroke: None,
        slot: Some(false),
        tool_defaults: None,
        preview_slot_recorded: false,
        preview_field: None,
        begin_field: None,
    };
    let mut restore = super::origin_edit(&origin, false);
    restore["layer"] = json!(layer.0);
    app.run("shape.edit", restore).unwrap();
    assert_eq!(fill_of(&app), Some(Fill::Solid(cyan)), "the cancel restore put the native CMYK ink back");
}

#[test]
fn first_concrete_update_names_slot_and_field_width_versus_paint() {
    // First concrete paint/stroke Update wins over Begin: a width scrub is `stroke-w`, a fill
    // pick is `fill`, and a later preview cannot move either.
    assert_eq!(super::preview_record(Some(true), Some("stroke"), false, Some(true), Some("stroke-w")), (Some(true), Some("stroke-w"), true));
    assert_eq!(super::preview_record(Some(true), Some("stroke-w"), true, Some(false), Some("fill")), (Some(true), Some("stroke-w"), true));
    // With no Begin slot, the first Update's field is the slot and the history field.
    assert_eq!(super::preview_record(None, None, false, Some(true), Some("stroke-w")), (Some(true), Some("stroke-w"), true));
    assert_eq!(super::preview_record(None, None, false, Some(false), Some("fill")), (Some(false), Some("fill"), true));
    // A non-paint Update (geometry: no slot, no field) does not consume the first preview.
    assert_eq!(super::preview_record(Some(true), None, false, None, None), (Some(true), None, false));
    assert_eq!(super::preview_record(None, None, false, None, None), (None, None, false));
    // Begin fallback fields are the paint_field of the Begin value itself.
    use craft::color_ui::ui::Paint;
    use craft::draw::ui::shape::ShapeChange;
    assert_eq!(super::paint_field(&ShapeChange::StrokeWidth(2.0)), Some("stroke-w"));
    assert_eq!(super::paint_field(&ShapeChange::Fill(Paint::None)), Some("fill"));
    assert_eq!(super::paint_field(&ShapeChange::Sides(6)), None);
}

#[test]
fn pattern_restore_keeps_identity_orientation_link_and_phase() {
    use photocraft_doc::{Fill, ShapeStroke};

    let pattern = Fill::Pattern { name: "Bricks".into(), id: "bricks-7".into(), scale: 1.5, angle: -30.0, link: false, phase: (3.0, -4.0) };
    let exact = crate::shape_paint_ui::fill_param_exact(&pattern);
    assert_eq!(exact, json!({"pattern": "Bricks", "id": "bricks-7", "scale": 150.0, "angle": -30.0, "link": false, "phase": [3.0, -4.0]}));
    // The same complete record restores through a stroke, not only a fill.
    let origin = super::GestureOrigin {
        doc: Some(photocraft_doc::DocId(1)),
        layer: Some(photocraft_doc::LayerId(2)),
        fill: None,
        stroke: Some(ShapeStroke { width: 2.0, paint: pattern.clone(), ..ShapeStroke::default() }),
        slot: Some(true),
        tool_defaults: None,
        preview_slot_recorded: false,
        preview_field: None,
        begin_field: None,
    };
    assert_eq!(super::origin_edit(&origin, true)["stroke"]["color"], exact);
    assert_eq!(super::origin_edit(&origin, false), json!({"fill": null}));
}

#[test]
fn gradient_restore_keeps_interpolation() {
    use photocraft_doc::{Color, Fill, GradientStyle, effects::GradientInterpolation};

    let mut interpolation = GradientInterpolation::new("smooth", 42.0, vec![(0.0, Color::BLACK), (1.0, Color::WHITE)]);
    interpolation.midpoints = vec![0.25];
    interpolation.opacity_stops = vec![(0.5, 0.5)];
    interpolation.opacity_midpoints = vec![0.75];
    let gradient = Fill::Gradient {
        stops: vec![(0.0, Color::BLACK), (1.0, Color::WHITE)],
        angle: 45.0,
        scale: 1.0,
        aspect_ratio: 1.0,
        style: GradientStyle::Linear,
        reverse: false,
        opacity_stops: Vec::new(),
        midpoints: Vec::new(),
        offset: (0.0, 0.0),
        dither: false,
        align: true,
        interpolation: Some(Box::new(interpolation)),
    };
    let exact = crate::shape_paint_ui::fill_param_exact(&gradient);
    let record = &exact["gradient"]["interpolation"];
    assert_eq!(record["method"], json!("smooth"));
    assert_eq!(record["smoothness"], json!(42.0));
    assert_eq!(record["midpoints"], json!([0.25]));
    assert_eq!(record["opacity_stops"], json!([[0.5, 0.5]]));
    assert_eq!(record["opacity_midpoints"], json!([0.75]));
    assert_eq!(record["stops"][0][0], json!(0.0));
    assert_eq!(record["stops"][1][0], json!(1.0));
    // A gradient with no interpolation record writes none.
    let plain = crate::shape_paint_ui::paint_param(&Fill::gradient(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], 90.0, 1.0, GradientStyle::Linear, false));
    assert!(plain["gradient"].get("interpolation").is_none());
}

/// The vector options bar for `tool` on a document with one rectangle selected, stroked at
/// 3 px in black. The Pen bar is put in Shape mode through its own mode state.
fn bar_with_stroked_shape(tool: Tool) -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = tool;
    if tool == Tool::Pen {
        app.ui.tool_options.vector_mode = VectorMode::Shape;
    }
    app.sync_views();
    app.run("shape.create", json!({"rect": [20, 20, 80, 60], "fill": "#336699", "stroke": {"width": 3, "color": "#000000"}})).unwrap();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1800.0, 700.0)).with_step_dt(0.25).with_context(ctx).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::screen_picker::tick(app, ui.ctx());
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            let tool = app.ui.tool;
            ui.horizontal(|ui| crate::vector_ui::options_bar(app, ui, tool));
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    assert_eq!(the_shape(&h).stroke.as_ref().map(|s| s.width), Some(3.0), "the fixture starts at 3 px");
    h
}

/// The width field has no scrub handle in either bar: `StrokeCells::bar_field` (pinned
/// craft-libs 85407fa) renders only a captionless body, and a body drag selects text, so a
/// pointer scrub cannot initiate a width preview through the widget. The tests below therefore
/// drive the actual `Begin`/`Update`/`Cancel` consumer in `shape_options` (the same
/// `remember_origin`/`record_preview_slot`/`edit_selected`/`restore_origin` sequence, prefixes
/// and `shape.edit` seam the bars run), with direct events labelled as such. The widget still
/// proves typed width commits (`typed_width_commits_in_shape_bar`,
/// `pen_typed_width_commits_to_defaults_without_writing_a_layer`).

fn stroked_shape_app() -> PhotocraftApp {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("shape.create", json!({"rect": [20, 20, 80, 60], "fill": "#336699", "stroke": {"width": 3, "color": "#000000"}})).unwrap();
    *app
}

fn shape_of(app: &PhotocraftApp) -> ShapeLayer {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("a shape layer") };
    shape.clone()
}

fn defaults_snapshot(
    app: &PhotocraftApp,
) -> (
    bool,
    [f32; 4],
    Option<[f32; 4]>,
    Option<photocraft_doc::Fill>,
    [f32; 4],
    Option<[f32; 4]>,
    Option<photocraft_doc::Fill>,
    f32,
    crate::shape_stroke_ui::StrokeOptions,
) {
    let o = &app.ui.tool_options;
    (
        o.shape_fill,
        o.shape_fill_color,
        o.shape_fill_cmyk,
        o.shape_fill_gradient.clone(),
        o.shape_stroke_color,
        o.shape_stroke_cmyk,
        o.shape_stroke_gradient.clone(),
        o.stroke_width,
        o.shape_stroke.clone(),
    )
}

/// Drives one width gesture through the bar consumer named by `prefix`: `Begin` at 3 px,
/// an `Update` preview to 7 px (a real `shape.edit` when a shape is selected, a tool-default
/// change when none is), then `Cancel` (Escape) or `Commit` under the same gesture id.
/// `pen_bar` mirrors `pen_stroke_cells`, whose `Cancel` prefers the stroke slot; the Shape
/// bar derives the slot from the `Cancel`'s own `before`.
fn drive_width_gesture(app: &mut PhotocraftApp, prefix: &str, pen_bar: bool, cancel: bool) {
    let original = super::selected_shape(&app.session).and_then(|s| s.stroke);
    let target = super::selected_shape(&app.session);
    let id = GestureId::new(1);
    let begin = EditEvent::begin(id, Mixed::Same(ShapeChange::StrokeWidth(3.0)), "Stroke width".into(), None);
    super::remember_origin(
        app,
        prefix,
        &begin,
        target.as_ref(),
        super::begin_slot(&begin, super::slot_of),
        super::begin_field(&begin, super::paint_field),
        Some(super::tool_defaults_of(&app.ui.tool_options)),
    );
    let update = EditEvent::update(id, ShapeChange::StrokeWidth(7.0));
    super::record_preview_slot(app, prefix, &update, super::proposal(&update).and_then(super::slot_of), super::proposal(&update).and_then(super::paint_field));
    if target.is_none() {
        app.ui.tool_options.stroke_width = 7.0;
    } else if let Some(s) = &target {
        assert!(
            super::edit_selected(app, s, json!({"stroke": {"width": 7.0}}), super::field_of(&ShapeChange::StrokeWidth(7.0)), &update),
            "the width preview edit ran"
        );
        let previewed = shape_of(app).stroke.clone().expect("the previewed stroke");
        assert_eq!(previewed.width, 7.0, "the width preview reached the layer");
        assert_eq!(previewed.paint, original.as_ref().map(|o| o.paint.clone()).unwrap(), "the width preview left the paint alone");
    }
    if cancel {
        let cancel_event = EditEvent::cancel(id, CancelReason::Escape, Some(Mixed::Same(ShapeChange::StrokeWidth(3.0))));
        let preferred = if pen_bar { Some(true) } else { super::proposal(&cancel_event).and_then(super::slot_of) };
        assert!(
            super::restore_origin(app, prefix, &cancel_event, preferred, super::proposal(&cancel_event).and_then(super::paint_field)),
            "the Cancel restored the gesture origin"
        );
    } else {
        let commit = EditEvent::commit(id, Mixed::Same(ShapeChange::StrokeWidth(3.0)), ShapeChange::StrokeWidth(7.0));
        let _ = super::take_origin(app, prefix, &commit);
        app.ui.tool_options.stroke_width = 7.0;
        if let Some(s) = &target {
            assert!(
                super::edit_selected(app, s, json!({"stroke": {"width": 7.0}}), super::field_of(&ShapeChange::StrokeWidth(7.0)), &commit),
                "the width commit edit ran"
            );
        }
    }
}

#[test]
fn width_update_then_cancel_restores_original_stroke_via_shape_bar_consumer() {
    let mut app = stroked_shape_app();
    let original = shape_of(&app).clone();
    let past_before = app.session.active().unwrap().history.past_len();
    drive_width_gesture(&mut app, "photocraft.shape-options-gesture", false, true);
    assert_eq!(shape_of(&app), original, "Cancel restored the original stroke exactly");
    assert!(app.session.active().unwrap().history.past_len() <= past_before + 1, "preview and cancel coalesce into one step");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(shape_of(&app).stroke, original.stroke, "undo after Cancel did not surface the preview");
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(shape_of(&app).stroke, original.stroke, "redo after Cancel did not resurrect the preview");
}

#[test]
fn width_update_then_cancel_restores_original_stroke_via_pen_bar_consumer() {
    let mut app = stroked_shape_app();
    let original = shape_of(&app).clone();
    let past_before = app.session.active().unwrap().history.past_len();
    drive_width_gesture(&mut app, "photocraft.pen-stroke-cells-gesture", true, true);
    assert_eq!(shape_of(&app), original, "Cancel restored the original stroke exactly in the Pen bar");
    assert!(app.session.active().unwrap().history.past_len() <= past_before + 1, "Pen preview and cancel coalesce into one step");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(shape_of(&app).stroke, original.stroke, "undo after Cancel did not surface the preview in the Pen bar");
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(shape_of(&app).stroke, original.stroke, "redo after Cancel did not resurrect the preview in the Pen bar");
}

/// Commit control for the same consumer path: a committed width stays at 7 px in one step.
#[test]
fn width_update_then_commit_keeps_new_width_via_shape_bar_consumer() {
    let mut app = stroked_shape_app();
    let past_before = app.session.active().unwrap().history.past_len();
    drive_width_gesture(&mut app, "photocraft.shape-options-gesture", false, false);
    assert_eq!(shape_of(&app).stroke.as_ref().map(|s| s.width), Some(7.0), "the committed width stayed");
    assert!(app.session.active().unwrap().history.past_len() <= past_before + 1, "preview and commit coalesce into one step");
}

/// Pen with no selected shape: a width preview moves only the next shape's default, and
/// Cancel restores the exact defaults without writing any layer.
#[test]
fn pen_width_update_then_cancel_restores_defaults_without_writing_a_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Pen;
    app.ui.tool_options.vector_mode = VectorMode::Shape;
    app.ui.tool_options.stroke_width = 5.0;
    app.ui.tool_options.shape_stroke_color = [0.1, 0.2, 0.3, 1.0];
    let before = defaults_snapshot(&app);
    let revision = app.session.active().unwrap().revision;
    drive_width_gesture(&mut app, "photocraft.pen-stroke-cells-gesture", true, true);
    assert_eq!(defaults_snapshot(&app), before, "Cancel restored the exact Pen defaults");
    assert_eq!(app.session.active().unwrap().revision, revision, "no layer was written with no selection");
    assert!(app.session.active().unwrap().doc.walk().iter().all(|(_, _, l)| !matches!(l.content, LayerContent::Shape(_))), "no shape layer was created");
}

#[test]
fn typed_width_commits_in_shape_bar() {
    let mut h = bar_with_stroked_shape(Tool::Rectangle);
    let past_before = h.state().session.active().unwrap().history.past_len();
    h.get_all_by_role(Role::SpinButton).next().expect("the stroke width").click();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("7".into()));
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(the_shape(&h).stroke.as_ref().map(|s| s.width), Some(7.0), "the typed width committed");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), past_before + 1, "the committed width is one history step");
}

/// The Pen Shape-mode options bar on a fresh document with no shape layer.
fn pen_bar_with_no_shape() -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.ui.tool = Tool::Pen;
    app.ui.tool_options.vector_mode = VectorMode::Shape;
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1800.0, 700.0)).with_step_dt(0.25).with_context(ctx).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::screen_picker::tick(app, ui.ctx());
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            let tool = app.ui.tool;
            ui.horizontal(|ui| crate::vector_ui::options_bar(app, ui, tool));
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn tool_defaults_snapshot(
    h: &Bar,
) -> (
    bool,
    [f32; 4],
    Option<[f32; 4]>,
    Option<photocraft_doc::Fill>,
    [f32; 4],
    Option<[f32; 4]>,
    Option<photocraft_doc::Fill>,
    f32,
    crate::shape_stroke_ui::StrokeOptions,
) {
    let o = &h.state().ui.tool_options;
    (
        o.shape_fill,
        o.shape_fill_color,
        o.shape_fill_cmyk,
        o.shape_fill_gradient.clone(),
        o.shape_stroke_color,
        o.shape_stroke_cmyk,
        o.shape_stroke_gradient.clone(),
        o.stroke_width,
        o.shape_stroke.clone(),
    )
}

fn no_shape_layers(h: &Bar) -> bool {
    h.state().session.active().unwrap().doc.walk().iter().all(|(_, _, l)| !matches!(l.content, LayerContent::Shape(_)))
}

#[test]
fn pen_typed_width_commits_to_defaults_without_writing_a_layer() {
    let mut h = pen_bar_with_no_shape();
    h.state_mut().ui.tool_options.stroke_width = 5.0;
    h.run_steps(2);
    let revision = h.state().session.active().unwrap().revision;
    h.get_by_role_and_label(Role::SpinButton, "Stroke width").click();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("9".into()));
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().ui.tool_options.stroke_width, 9.0, "the typed width committed to the defaults");
    assert_eq!(h.state().session.active().unwrap().revision, revision, "committing a default wrote no layer");
    assert!(no_shape_layers(&h), "no shape layer was created");
}

/// The Pen Fill / Stroke paint chip (a colour well, as in `pen_shape_mode_options_tests`).
fn pen_chip<'h>(h: &'h Bar, label: &'h str) -> egui_kittest::Node<'h> {
    h.get_by_role_and_label(Role::ColorWell, label)
}

/// Clicks the open chip popover's swatch `name` (a list item "<name>, <hex>" in the Swatches
/// list), opening its group first. This is a committed pick, not a preview drag.
fn pen_click_swatch(h: &mut Bar, name: &str) {
    let prefix = format!("{name}, #");
    let found = |h: &Bar| h.query_all_by_role(Role::ListItem).any(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.starts_with(&prefix)));
    if !found(h) {
        let group = name.split(' ').next().unwrap_or(name);
        if h.query_by_role_and_label(Role::Button, group).is_none() {
            h.get_by_role_and_label(Role::RadioButton, "Solid").click();
            h.run_steps(2);
        }
        if !found(h) {
            h.get_by_role_and_label(Role::Button, group).click();
            h.run_steps(2);
        }
    }
    h.query_all_by_role(Role::ListItem)
        .find(|n| n.accesskit_node().label().as_deref().is_some_and(|l| l.starts_with(&prefix)))
        .unwrap_or_else(|| panic!("the swatch {name}"))
        .click();
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(2);
}

/// Commit control for the Pen no-shape paint chips: a swatch pick through the actual chip
/// popover writes the tool defaults only — the session revision is unchanged and no shape
/// layer is created.
#[test]
fn pen_paint_chip_pick_commits_to_defaults_without_writing_a_layer() {
    let mut h = pen_bar_with_no_shape();
    h.state_mut().ui.tool_options.shape_fill_color = [0.9, 0.1, 0.1, 1.0];
    h.state_mut().ui.tool_options.shape_stroke_color = [0.1, 0.1, 0.9, 1.0];
    h.run_steps(2);
    let revision = h.state().session.active().unwrap().revision;
    pen_chip(&h, "Fill:").click();
    h.run_steps(4);
    pen_click_swatch(&mut h, "RGB Green");
    assert_eq!(h.state().ui.tool_options.shape_fill_color, [0.0, 1.0, 0.0, 1.0], "the committed Fill pick set the next shape's fill");
    assert!(h.state().ui.tool_options.shape_fill, "the committed Fill pick enables the fill");
    pen_chip(&h, "Stroke:").click();
    h.run_steps(4);
    pen_click_swatch(&mut h, "RGB Blue");
    assert_eq!(h.state().ui.tool_options.shape_stroke_color, [0.0, 0.0, 1.0, 1.0], "the committed Stroke pick set the next shape's stroke paint");
    assert_eq!(h.state().session.active().unwrap().revision, revision, "committing paint defaults wrote no layer");
    assert!(no_shape_layers(&h), "no shape layer was created");
}

/// The popup's actual colour field, labelled "Saturation and brightness" (pinned craft-libs
/// 85407fa `crates/color-ui/tests/it/paint_chip.rs`): dragging it emits `Update` previews
/// with host echoes before the pointer releases.
fn saturation_brightness_rect(h: &Bar) -> egui::Rect {
    h.query_all(egui_kittest::kittest::by().include_labels())
        .find(|n| {
            n.accesskit_node().bounding_box().is_some() && n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Saturation and brightness")
        })
        .map(|n| n.rect())
        .unwrap_or_else(|| panic!("the Saturation and brightness field in the open chip popup"))
}

/// Presses at `rect.min + rect.size() * 0.2` and drags by `rect.size() * 0.6` in steps,
/// leaving the pointer down at the end.
fn drag_saturation_brightness_held(h: &mut Bar, rect: egui::Rect) -> Pos2 {
    let start = rect.min + rect.size() * 0.2;
    let end = start + rect.size() * 0.6;
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.hover_at(start);
    h.run_steps(1);
    h.event(button(start, true));
    h.run_steps(2);
    for i in 1..=4 {
        h.hover_at(start + (end - start) * (i as f32 / 4.0));
        h.run_steps(1);
    }
    end
}

fn release_pointer(h: &mut Bar, at: Pos2) {
    h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

/// Opens the Pen no-shape chip `label` on a nontrivial solid start, drags its
/// Saturation-and-brightness field while held, and witnesses the preview moved the
/// corresponding default before Escape.
fn pen_chip_drag_preview(
    label: &str,
    is_stroke: bool,
) -> (
    Bar,
    Pos2,
    [f32; 4],
    (
        bool,
        [f32; 4],
        Option<[f32; 4]>,
        Option<photocraft_doc::Fill>,
        [f32; 4],
        Option<[f32; 4]>,
        Option<photocraft_doc::Fill>,
        f32,
        crate::shape_stroke_ui::StrokeOptions,
    ),
    u64,
) {
    let mut h = pen_bar_with_no_shape();
    let start: [f32; 4] = if is_stroke { [0.6, 0.2, 0.4, 1.0] } else { [0.2, 0.4, 0.6, 1.0] };
    if is_stroke {
        // A zero width shows the stroke chip as No Color, whose popup has no
        // Saturation and brightness field; a solid stroke needs a positive width.
        h.state_mut().ui.tool_options.stroke_width = 3.0;
        h.state_mut().ui.tool_options.shape_stroke_color = start;
        h.state_mut().ui.tool_options.shape_stroke_gradient = None;
    } else {
        h.state_mut().ui.tool_options.shape_fill = true;
        h.state_mut().ui.tool_options.shape_fill_color = start;
        h.state_mut().ui.tool_options.shape_fill_gradient = None;
    }
    h.run_steps(2);
    let before = tool_defaults_snapshot(&h);
    let revision = h.state().session.active().unwrap().revision;
    pen_chip(&h, label).click();
    h.run_steps(4);
    let field_rect = saturation_brightness_rect(&h);
    let end = drag_saturation_brightness_held(&mut h, field_rect);
    let previewed = if is_stroke { h.state().ui.tool_options.shape_stroke_color } else { h.state().ui.tool_options.shape_fill_color };
    assert_ne!(previewed, start, "{label}: the Saturation and brightness drag previewed a different paint while held");
    (h, end, start, before, revision)
}

fn pen_chip_drag_then_escape_restores(label: &str, is_stroke: bool) {
    let (mut h, end, _start, before, revision) = pen_chip_drag_preview(label, is_stroke);
    h.key_press(Key::Escape);
    h.run_steps(2);
    release_pointer(&mut h, end);
    assert_eq!(tool_defaults_snapshot(&h), before, "{label}: Escape restored the exact Pen defaults");
    assert_eq!(h.state().session.active().unwrap().revision, revision, "{label}: Escape wrote no document edit with no selection");
    assert!(no_shape_layers(&h), "{label}: no shape layer was created");
}

#[test]
fn pen_fill_chip_drag_then_escape_restores_defaults_without_writing_a_layer() {
    pen_chip_drag_then_escape_restores("Fill:", false);
}

#[test]
fn pen_stroke_chip_drag_then_escape_restores_defaults_without_writing_a_layer() {
    pen_chip_drag_then_escape_restores("Stroke:", true);
}

/// Commit control for the same widget: releasing the Saturation-and-brightness drag
/// (no Escape) commits the previewed paint to the defaults only.
#[test]
fn pen_paint_chip_drag_release_commits_to_defaults_without_writing_a_layer() {
    for (label, is_stroke) in [("Fill:", false), ("Stroke:", true)] {
        let (mut h, end, start, _before, revision) = pen_chip_drag_preview(label, is_stroke);
        release_pointer(&mut h, end);
        let committed = if is_stroke { h.state().ui.tool_options.shape_stroke_color } else { h.state().ui.tool_options.shape_fill_color };
        assert_ne!(committed, start, "{label}: releasing the drag committed the previewed paint to the defaults");
        assert_eq!(h.state().session.active().unwrap().revision, revision, "{label}: committing a paint default wrote no layer");
        assert!(no_shape_layers(&h), "{label}: no shape layer was created");
    }
}
