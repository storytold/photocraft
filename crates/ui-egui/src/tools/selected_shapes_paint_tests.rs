//! #15586: with several shape layers selected, the options bar's Fill and Stroke edit all of them, not just the
//! active one, as one History step. A locked one is left alone.

use craft::behavior::{CancelReason, EditEvent, GestureId, Mixed};
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Fill, LayerContent, LayerId};
use serde_json::json;

use super::{edit_selected, selected_shape, take_back_gesture};
use crate::PhotocraftApp;
use crate::state::Tool;

/// Three stroked rectangles, the lowest locked, all selected.
fn three_selected_shapes() -> (Box<PhotocraftApp>, [LayerId; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let ids = [10, 70, 130].map(|x| {
        let r = app.run("shape.create", json!({"kind": "rect", "rect": [x, 10, 50, 50], "fill": "#ff0000", "stroke": {"width": 2, "color": "#00ff00"}}));
        LayerId(r.unwrap()["layer"].as_u64().unwrap())
    });
    app.run("layer.setProps", json!({"layer": ids[0].0, "locks": {"all": true}})).unwrap();
    app.run("layer.select", json!({"layer": ids[0].0})).unwrap();
    for id in &ids[1..] {
        app.run("layer.select", json!({"layer": id.0, "mode": "add"})).unwrap();
    }
    app.sync_views();
    (app, ids)
}

fn bar_with_three_selected() -> (Harness<'static, Box<PhotocraftApp>>, [LayerId; 3]) {
    let (mut app, ids) = three_selected_shapes();
    app.ui.tool = Tool::PathSelection;
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 300.0)).build_ui_state(|ui, app| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    (h, ids)
}

/// The Properties panel of the shape layer `active`.
fn properties(app: Box<PhotocraftApp>, active: LayerId) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(640.0, 800.0)).build_ui_state(
        move |ui, app| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("semibold".into()))) {
                crate::vector_ui::shape_properties(app, ui, active);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro_medium());
    h.run_steps(4);
    h
}

fn stroke_widths(h: &Harness<'static, Box<PhotocraftApp>>, ids: &[LayerId]) -> Vec<f32> {
    let st = h.state().session.active().unwrap();
    ids.iter()
        .map(|id| match &st.doc.layer(*id).unwrap().content {
            LayerContent::Shape(sh) => sh.stroke.as_ref().map_or(0.0, |s| s.width),
            _ => panic!("a shape layer"),
        })
        .collect()
}

#[test]
fn the_bars_stroke_width_edits_every_selected_unlocked_shape_in_one_step() {
    let (mut h, ids) = bar_with_three_selected();
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 3);
    let before = h.state().session.active().unwrap().history.past_len();
    h.get_by_label("Stroke width").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_label("Stroke width").type_text("9");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(stroke_widths(&h, &ids), vec![2.0, 9.0, 9.0], "both unlocked shapes take the width; the locked one keeps its own");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), before + 1, "one History step");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(stroke_widths(&h, &ids), vec![2.0, 2.0, 2.0], "one Undo restores both");
}

#[test]
fn widening_a_zero_width_stroke_keeps_its_paint() {
    let (mut h, ids) = bar_with_three_selected();
    let app = h.state_mut();
    app.run("shape.edit", json!({"layer": ids[1].0, "stroke": {"width": 0}})).unwrap();
    app.ui.tool_options.shape_stroke_color = [0.0, 0.0, 1.0, 1.0];
    h.run_steps(2);

    h.get_by_label("Stroke width").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_label("Stroke width").type_text("9");
    h.key_press(Key::Enter);
    h.run_steps(3);

    let doc = &h.state().session.active().unwrap().doc;
    let LayerContent::Shape(shape) = &doc.layer(ids[1]).unwrap().content else { panic!("a shape layer") };
    let stroke = shape.stroke.as_ref().unwrap();
    let Fill::Solid(color) = &stroke.paint else { panic!("a solid stroke") };
    assert_eq!(stroke.width, 9.0);
    assert_eq!(color.to_rgb(), [0.0, 1.0, 0.0]);
}

#[test]
fn cancelling_a_width_drag_restores_each_shapes_own_stroke() {
    // In Properties: a drag on the options bar's Stroke width selects its text (#16814).
    let (mut app, ids) = three_selected_shapes();
    app.run("shape.edit", json!({"layer": ids[1].0, "stroke": {"width": 7}})).unwrap();
    let no_stroke = app.run("shape.create", json!({"kind": "rect", "rect": [10, 80, 50, 50], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    for id in ids {
        app.run("layer.select", json!({"layer": id.0, "mode": "add"})).unwrap();
    }
    app.sync_views();
    let active = app.session.active().unwrap().active_layer.unwrap();
    let mut h = properties(app, active);

    let start = h.get_by_label("Stroke width").rect().center();
    let end = start + vec2(45.0, 0.0);
    h.event(Event::PointerMoved(start));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    for dx in [10.0, 25.0, 45.0] {
        h.event(Event::PointerMoved(start + vec2(dx, 0.0)));
        h.run_steps(1);
    }
    let widths = stroke_widths(&h, &[ids[1], ids[2], LayerId(no_stroke)]);
    assert!(widths[0] > 7.0 && widths.iter().all(|width| *width == widths[0]), "the drag previews across all unlocked shapes: {widths:?}");

    h.key_press(Key::Escape);
    h.run_steps(2);
    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);

    assert_eq!(stroke_widths(&h, &ids), vec![2.0, 7.0, 2.0]);
    let doc = &h.state().session.active().unwrap().doc;
    let LayerContent::Shape(shape) = &doc.layer(LayerId(no_stroke)).unwrap().content else { panic!("a shape layer") };
    assert!(shape.stroke.is_none(), "the preview had added a stroke");
}

#[test]
fn a_stroke_color_change_preserves_each_selected_shapes_width() {
    let (mut h, ids) = bar_with_three_selected();
    let app = h.state_mut();
    app.run("shape.edit", json!({"layer": ids[1].0, "stroke": {"width": 7}})).unwrap();
    crate::shape_options::edit_selected_shapes(app, ids[2], &json!({"stroke": {"width": 2, "color": "#0000ff"}}), None).unwrap();

    assert_eq!(stroke_widths(&h, &ids), vec![2.0, 7.0, 2.0]);
    let doc = &h.state().session.active().unwrap().doc;
    for id in &ids[1..] {
        let LayerContent::Shape(shape) = &doc.layer(*id).unwrap().content else { panic!("a shape layer") };
        let photocraft_doc::Fill::Solid(color) = &shape.stroke.as_ref().unwrap().paint else { panic!("a solid stroke") };
        assert_eq!(color.to_rgb(), [0.0, 0.0, 1.0]);
    }
}

#[test]
fn properties_uses_the_next_stroke_paint_for_shapes_without_a_stroke() {
    let (mut app, ids) = three_selected_shapes();
    app.run("shape.edit", json!({"layer": ids[1].0, "stroke": null})).unwrap();
    app.ui.tool_options.shape_stroke_color = [0.0, 0.0, 1.0, 1.0];
    let mut h = properties(app, ids[2]);

    h.get_by_label("Stroke width").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_label("Stroke width").type_text("9");
    h.key_press(Key::Enter);
    h.run_steps(3);

    assert_eq!(stroke_widths(&h, &ids), vec![2.0, 9.0, 9.0]);
    let doc = &h.state().session.active().unwrap().doc;
    let LayerContent::Shape(shape) = &doc.layer(ids[1]).unwrap().content else { panic!("a shape layer") };
    let Fill::Solid(color) = &shape.stroke.as_ref().unwrap().paint else { panic!("a solid stroke") };
    assert_eq!(color.to_rgb(), [0.0, 0.0, 1.0]);
}

#[test]
fn confirming_the_active_shapes_color_applies_it_to_the_other_selected_shapes() {
    let (mut app, ids) = three_selected_shapes();
    app.run("shape.edit", json!({"layer": ids[1].0, "stroke": {"width": 7, "color": "#0000ff"}})).unwrap();
    let dialog = crate::shape_fill_ui::open_paint(&mut app, crate::shape_fill_ui::Paint::Stroke, Some(ids[2]), false, [0.0; 4]).unwrap();
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();

    assert!(!app.ui.status_error, "{}", app.ui.status);
    let doc = &app.session.active().unwrap().doc;
    let LayerContent::Shape(shape) = &doc.layer(ids[1]).unwrap().content else { panic!("a shape layer") };
    let stroke = shape.stroke.as_ref().unwrap();
    let Fill::Solid(color) = &stroke.paint else { panic!("a solid stroke") };
    assert_eq!(color.to_rgb(), [0.0, 1.0, 0.0]);
    assert_eq!(stroke.width, 7.0);
}

#[test]
fn cancelling_a_paint_or_style_gesture_restores_each_shapes_own_look() {
    let (mut app, ids) = three_selected_shapes();
    let fill = json!({"gradient": {"stops": [[0, "#ff0000"], [1, "#0000ff"]]}});
    app.run("shape.edit", json!({"layer": ids[1].0, "fill": fill, "stroke": {"width": 7, "color": "#0000ff", "dashes": [4, 2]}})).unwrap();
    let looks = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        ids.map(|id| match &st.doc.layer(id).unwrap().content {
            LayerContent::Shape(shape) => (shape.fill.clone(), shape.stroke.clone()),
            _ => panic!("a shape layer"),
        })
    };
    let (own, steps) = (looks(&app), app.session.active().unwrap().history.past_len());
    assert_ne!(own[1], own[2]);

    let edits = [
        ("fill", json!({"fill": [0, 1, 0, 1]})),
        ("stroke", json!({"stroke": {"color": [1, 1, 0, 1], "width": 2}})),
        ("stroke-style", json!({"stroke": {"dashes": [1, 1]}})),
    ];
    for (n, (field, patch)) in edits.into_iter().enumerate() {
        let gesture = GestureId::new(900 + n as u64);
        let shape = selected_shape(&app.session).unwrap();
        for _ in 0..2 {
            assert!(edit_selected(&mut app, &shape, patch.clone(), field, &EditEvent::update(gesture, ())), "{}", app.ui.status);
        }
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "{field}: the gesture is one History step");
        let shown = looks(&app);
        assert!(shown[0] == own[0] && shown[1] != own[1] && shown[2] != own[2], "{field}: the gesture previews on both unlocked shapes");

        let cancel = EditEvent::cancel(gesture, CancelReason::Escape, Some(Mixed::Same(())));
        take_back_gesture(&mut app, &cancel);
        assert!(edit_selected(&mut app, &shape, patch, field, &cancel));
        assert_eq!(looks(&app), own, "{field}: each shape has its own look again");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps, "{field}: the cancelled gesture left no History step");
    }
}
