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

use craft::draw::ui::VectorMode;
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
        (o.shape_fill, o.shape_fill_color, o.shape_fill_cmyk, o.shape_fill_gradient.clone(), o.shape_stroke_color, o.shape_stroke_cmyk, o.shape_stroke_gradient.clone(), o.stroke_width, o.shape_stroke.clone())
    };
    stroke_style_button(&h).click();
    h.run_steps(3);
    scrub_style_then_escape(&mut h);
    let o = &h.state().ui.tool_options;
    assert_eq!(
        (o.shape_fill, o.shape_fill_color, o.shape_fill_cmyk, o.shape_fill_gradient.clone(), o.shape_stroke_color, o.shape_stroke_cmyk, o.shape_stroke_gradient.clone(), o.stroke_width, o.shape_stroke.clone()),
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
    };
    // A CMYK fill restores as the stored colour object, not an RGBA array.
    assert_eq!(super::origin_edit(&origin, false), json!({"fill": cyan}));
    // An absent stroke restores as no stroke, not a default-width stroke.
    assert_eq!(super::origin_edit(&origin, true), json!({"stroke": null}));
    // A CMYK stroke paint likewise keeps its native channels and the stored width.
    let stroked = super::GestureOrigin {
        stroke: Some(ShapeStroke { width: 2.5, paint: Fill::Solid(cyan), ..ShapeStroke::default() }),
        ..origin.clone()
    };
    let edit = super::origin_edit(&stroked, true);
    assert_eq!(edit["stroke"]["color"], json!(cyan));
    assert_eq!(edit["stroke"]["width"], json!(2.5));
    // And the exact fill serialization itself preserves the model for any solid.
    assert_eq!(crate::shape_paint_ui::fill_param_exact(&Fill::Solid(cyan)), json!(cyan));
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
    let origin = super::GestureOrigin { doc: Some(doc_id), layer: Some(layer), fill: Some(Fill::Solid(cyan)), stroke: None, slot: Some(false), tool_defaults: None };
    let mut restore = super::origin_edit(&origin, false);
    restore["layer"] = json!(layer.0);
    app.run("shape.edit", restore).unwrap();
    assert_eq!(fill_of(&app), Some(Fill::Solid(cyan)), "the cancel restore put the native CMYK ink back");
}
