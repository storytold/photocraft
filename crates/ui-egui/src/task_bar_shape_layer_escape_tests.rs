//! #34356: Escape during a shape task bar drag restores the value the drag began with, in the same history step.

use craft::behavior::{CancelReason, EditEvent, GestureId, Mixed};
use craft::color_ui::ui::Paint;
use craft::draw::ui::shape::ShapeChange;
use egui::Key;
use egui_kittest::Harness;
use photocraft_doc::vector::LiveShape;
use photocraft_doc::{Color, LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> (AppHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 120, 80], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    (h, LayerId(id))
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn shape(h: &AppHarness, id: LayerId) -> photocraft_doc::ShapeLayer {
    match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Shape(sh) => sh.clone(),
        _ => panic!("not a shape layer"),
    }
}

fn fill_color(h: &AppHarness, id: LayerId) -> Option<[f32; 4]> {
    crate::shape_paint_ui::color_of(shape(h, id).fill.as_ref().unwrap())
}

fn red() -> Paint {
    Paint::Solid(craft::theme::Srgba::new(1.0, 0.0, 0.0, 1.0))
}

fn blue() -> Paint {
    Paint::Solid(craft::theme::Srgba::new(0.0, 0.0, 1.0, 1.0))
}

/// Begin(red) → Update(blue) → Cancel(before: red) on one gesture id restores red in the same history step.
#[test]
fn escape_on_a_fill_drag_restores_the_first_colour_in_one_step() {
    let (mut h, id) = harness();
    let t = super::target(h.state()).unwrap();
    let ctx = h.ctx.clone();
    let gradients = [photocraft_doc::Fill::Solid(Color::rgba(0.0, 0.0, 0.0, 1.0)), photocraft_doc::Fill::Solid(Color::rgba(0.0, 0.0, 0.0, 1.0))];
    let before = history(&h);
    let id0 = GestureId::new(1);
    let events = vec![
        EditEvent::<Paint>::begin(id0, Mixed::Same(red()), std::sync::Arc::from("Fill"), None),
        EditEvent::update(id0, blue()),
        EditEvent::cancel(id0, CancelReason::Dismissed, Some(Mixed::Same(red()))),
    ];
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], events.into_iter().map(super::Change::Fill).collect());
    assert_eq!(fill_color(&h, id), Some([1.0, 0.0, 0.0, 1.0]), "the fill comes back to red");
    assert_eq!(history(&h), before + 1, "the drag and its cancel stay one history step");
}

/// A cancel with no shared start value (the target changed) changes nothing.
#[test]
fn a_cancel_without_a_first_value_is_ignored() {
    let (mut h, id) = harness();
    let t = super::target(h.state()).unwrap();
    let ctx = h.ctx.clone();
    let gradients = [photocraft_doc::Fill::Solid(Color::rgba(0.0, 0.0, 0.0, 1.0)), photocraft_doc::Fill::Solid(Color::rgba(0.0, 0.0, 0.0, 1.0))];
    let before = history(&h);
    let cancel = EditEvent::cancel(GestureId::new(2), CancelReason::Dismissed, None);
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], vec![super::Change::Fill(cancel)]);
    assert_eq!(fill_color(&h, id), Some([1.0, 0.0, 0.0, 1.0]), "the fill stays red");
    assert_eq!(history(&h), before, "no history step");
}

/// Escape on a stroke width drag in the Cells branch restores the width the drag began with.
#[test]
fn escape_on_a_stroke_width_drag_restores_the_first_width_in_one_step() {
    let (mut h, id) = harness();
    h.state_mut().run("shape.edit", json!({"layer": id.0, "stroke": {"color": "#000000", "width": 4.0}})).unwrap();
    h.run_steps(3);
    let t = super::target(h.state()).unwrap();
    let ctx = h.ctx.clone();
    let black = photocraft_doc::Fill::Solid(Color::rgba(0.0, 0.0, 0.0, 1.0));
    let gradients = [black.clone(), black];
    let before = history(&h);
    let id0 = GestureId::new(3);
    let events = vec![
        EditEvent::begin(id0, Mixed::Same(ShapeChange::StrokeWidth(4.0)), std::sync::Arc::from("Stroke width"), None),
        EditEvent::update(id0, ShapeChange::StrokeWidth(12.0)),
        EditEvent::cancel(id0, CancelReason::Dismissed, Some(Mixed::Same(ShapeChange::StrokeWidth(4.0)))),
    ];
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], events.into_iter().map(super::Change::Cells).collect());
    assert_eq!(shape(&h, id).stroke.map(|s| s.width), Some(4.0), "the width comes back to 4");
    assert_eq!(history(&h), before + 1, "the drag and its cancel stay one history step");
}

/// Escape on a Stroke colour drag that began on a width-0 stroke brings the width back to 0 too, although the
/// first edit made it 3 and the bar rebuilt its target from the shape before the cancel.
#[test]
fn escape_on_a_stroke_colour_drag_restores_a_zero_width() {
    let (mut h, id) = harness();
    h.state_mut().run("shape.edit", json!({"layer": id.0, "stroke": {"color": "#000000", "width": 0.0}})).unwrap();
    h.run_steps(3);
    let ctx = h.ctx.clone();
    let black = photocraft_doc::Fill::Solid(Color::rgba(0.0, 0.0, 0.0, 1.0));
    let gradients = [black.clone(), black];
    let before = history(&h);
    let id0 = GestureId::new(5);
    let t = super::target(h.state()).unwrap();
    let first = vec![EditEvent::<Paint>::begin(id0, Mixed::Same(red()), std::sync::Arc::from("Stroke"), None), EditEvent::update(id0, blue())];
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], first.into_iter().map(super::Change::Stroke).collect());
    assert_eq!(shape(&h, id).stroke.map(|s| s.width), Some(3.0), "the drag made the stroke visible");
    let t = super::target(h.state()).unwrap();
    let cancel = EditEvent::<Paint>::cancel(id0, CancelReason::Dismissed, Some(Mixed::Same(red())));
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], vec![super::Change::Stroke(cancel)]);
    assert_eq!(shape(&h, id).stroke.map(|s| s.width), Some(0.0), "the width comes back to 0");
    assert_eq!(history(&h), before + 1, "the drag and its cancel stay one history step");
}

fn black_fills() -> [photocraft_doc::Fill; 2] {
    [photocraft_doc::Fill::Solid(Color::rgba(0.0, 0.0, 0.0, 1.0)), photocraft_doc::Fill::Solid(Color::rgba(0.0, 0.0, 0.0, 1.0))]
}

/// Escape on a Fill drag over a CMYK fill puts the stored CMYK colour back, not the RGB preview the chip showed.
#[test]
fn escape_on_a_fill_drag_restores_the_stored_colour_model() {
    let (mut h, id) = harness();
    let cmyk = Color { mode: photocraft_doc::ColorMode::Cmyk, c: [0.2, 0.4, 0.6, 0.1], alpha: 1.0 };
    h.state_mut().run("shape.edit", json!({"layer": id.0, "fill": cmyk})).unwrap();
    h.run_steps(3);
    let stored = shape(&h, id).fill.unwrap();
    assert_eq!(stored, photocraft_doc::Fill::Solid(cmyk), "the fill is stored as CMYK");
    let preview = crate::shape_paint_ui::paint_of(Some(&stored));
    let ctx = h.ctx.clone();
    let gradients = black_fills();
    let id0 = GestureId::new(6);
    let t = super::target(h.state()).unwrap();
    let first = vec![EditEvent::<Paint>::begin(id0, Mixed::Same(preview.clone()), std::sync::Arc::from("Fill"), None), EditEvent::update(id0, blue())];
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], first.into_iter().map(super::Change::Fill).collect());
    assert_eq!(fill_color(&h, id), Some([0.0, 0.0, 1.0, 1.0]), "the drag changed the fill");
    let t = super::target(h.state()).unwrap();
    let cancel = EditEvent::<Paint>::cancel(id0, CancelReason::Dismissed, Some(Mixed::Same(preview)));
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], vec![super::Change::Fill(cancel)]);
    assert_eq!(shape(&h, id).fill, Some(stored), "the CMYK colour comes back as stored");
}

/// A cancel that restores what the layer already holds runs no edit: no empty history step.
#[test]
fn a_cancel_restoring_what_the_layer_holds_adds_no_step() {
    let (mut h, id) = harness();
    let ctx = h.ctx.clone();
    let gradients = black_fills();
    let id0 = GestureId::new(7);
    let t = super::target(h.state()).unwrap();
    // The gesture's start is seen, but no edit of it reached the document.
    let seen = EditEvent::<Paint>::update(id0, red());
    let _ = super::gesture_start(&ctx, &t, "fill", &seen);
    let before = history(&h);
    let cancel = EditEvent::<Paint>::cancel(id0, CancelReason::Dismissed, Some(Mixed::Same(red())));
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], vec![super::Change::Fill(cancel)]);
    assert_eq!(fill_color(&h, id), Some([1.0, 0.0, 0.0, 1.0]), "the fill stays red");
    assert_eq!(history(&h), before, "no history step");
}

/// A cancel of a gesture that began on another layer does not write to the layer the bar shows now.
#[test]
fn a_cancel_of_a_gesture_from_another_layer_is_ignored() {
    let (mut h, first) = harness();
    let ctx = h.ctx.clone();
    let gradients = black_fills();
    let id0 = GestureId::new(8);
    let t = super::target(h.state()).unwrap();
    let begin = EditEvent::<Paint>::begin(id0, Mixed::Same(red()), std::sync::Arc::from("Fill"), None);
    let _ = super::gesture_start(&ctx, &t, "fill", &begin);
    let second = h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#0000ff"})).unwrap()["layer"].as_u64().unwrap();
    h.state_mut().sync_views();
    h.run_steps(3);
    let t2 = super::target(h.state()).unwrap();
    assert_eq!(t2.layer, LayerId(second), "the new shape is the bar's target");
    assert_ne!(t2.layer, first);
    let before = history(&h);
    let cancel = EditEvent::<Paint>::cancel(id0, CancelReason::Dismissed, Some(Mixed::Same(red())));
    super::apply(h.state_mut(), &ctx, &t2, &gradients, [None; 2], vec![super::Change::Fill(cancel)]);
    assert_eq!(fill_color(&h, LayerId(second)), Some([0.0, 0.0, 1.0, 1.0]), "the other layer keeps its fill");
    assert_eq!(history(&h), before, "no history step");
}

/// Escape on a stroke width drag that began on a shape with no stroke takes the stroke away again.
#[test]
fn escape_on_a_stroke_width_drag_restores_an_absent_stroke() {
    let (mut h, id) = harness();
    assert!(shape(&h, id).stroke.is_none(), "the shape starts with no stroke");
    let ctx = h.ctx.clone();
    let gradients = black_fills();
    let id0 = GestureId::new(9);
    let t = super::target(h.state()).unwrap();
    let first = vec![
        EditEvent::begin(id0, Mixed::Same(ShapeChange::StrokeWidth(0.0)), std::sync::Arc::from("Stroke width"), None),
        EditEvent::update(id0, ShapeChange::StrokeWidth(6.0)),
    ];
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], first.into_iter().map(super::Change::Cells).collect());
    assert_eq!(shape(&h, id).stroke.map(|s| s.width), Some(6.0), "the drag made a stroke");
    let t = super::target(h.state()).unwrap();
    let cancel = EditEvent::cancel(id0, CancelReason::Dismissed, Some(Mixed::Same(ShapeChange::StrokeWidth(0.0))));
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], vec![super::Change::Cells(cancel)]);
    assert!(shape(&h, id).stroke.is_none(), "the shape has no stroke again");
}

/// Escape on a radius drag restores the radius the drag began with.
#[test]
fn escape_on_a_radius_drag_restores_the_first_radius_in_one_step() {
    let (mut h, id) = harness();
    let t = super::target(h.state()).unwrap();
    let ctx = h.ctx.clone();
    let black = photocraft_doc::Fill::Solid(Color::rgba(0.0, 0.0, 0.0, 1.0));
    let gradients = [black.clone(), black];
    let before = history(&h);
    let id0 = GestureId::new(4);
    let events = vec![
        EditEvent::begin(id0, Mixed::Same(Some(0.0)), std::sync::Arc::from("Corner radius"), None),
        EditEvent::update(id0, Some(18.0)),
        EditEvent::cancel(id0, CancelReason::Dismissed, Some(Mixed::Same(Some(0.0)))),
    ];
    super::apply(h.state_mut(), &ctx, &t, &gradients, [None; 2], events.into_iter().map(|event| super::Change::Radius(None, event)).collect());
    let LayerContent::Shape(sh) = &h.state().session.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a shape") };
    let radii = match sh.live {
        Some(LiveShape::Rect { radii, .. }) => radii,
        ref other => panic!("not a live rectangle: {other:?}"),
    };
    assert_eq!(radii, [0.0; 4], "the radius comes back to 0");
    assert_eq!(history(&h), before + 1, "the drag and its cancel stay one history step");
}

/// A real Escape key press during a live drag still ends the gesture; the bar stays usable.
#[test]
fn the_bar_shows_and_escape_keeps_it() {
    let (mut h, _) = harness();
    assert!(super::shown_rect(h.state(), &h.ctx).is_some(), "the shape's bar shows");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(super::shown_rect(h.state(), &h.ctx).is_some(), "the bar still shows after Escape");
}
