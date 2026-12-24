use super::{ControlsPress, begin_controls, box_start, frame, quick_mask_frame};
use crate::{PhotocraftApp, state::Tool};
use craft::behavior::{geometry::quad::BoxState, kurbo::Rect};
use serde_json::json;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    app.ui.view.extras = true;
    app
}

fn quick_mask(app: &mut PhotocraftApp, on: bool) {
    assert_eq!(app.run("select.editInQuickMaskMode", json!({"on": on})).unwrap()["quickMask"], on);
}

fn frame_for_mask(app: &mut PhotocraftApp) -> Option<Rect> {
    let layer = frame(app).map(|bounds| box_start(app, bounds).1);
    quick_mask_frame(app, 0, layer.as_ref())
}

#[test]
fn quick_mask_entered_without_selection_frames_the_canvas_in_either_display_mode() {
    let mut app = app();
    quick_mask(&mut app, true);
    let canvas = Some(Rect::new(0.0, 0.0, 200.0, 100.0));
    assert_eq!(frame_for_mask(&mut app), canvas);
    assert!(frame(&app).is_none(), "the Background still has no interactive layer frame");

    app.run("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
    // An untouched mask switched to Selected Areas selects the canvas (#17849), so the frame is still the canvas.
    assert!(!app.session.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.content_bounds().is_empty());
    assert_eq!(frame_for_mask(&mut app), canvas);

    quick_mask(&mut app, false);
    assert_eq!(frame_for_mask(&mut app), None);
    // Leaving with the canvas selected (Selected Areas, #17849) leaves a selection the Move tool frames as usual.
    assert_eq!(frame(&app), canvas);
}

/// Paints `value` (0 masks, 1 unmasks) into the Quick Mask channel over `rect`.
fn paint_mask(app: &mut PhotocraftApp, rect: photocraft_geom::Rect, value: f32) {
    app.session
        .edit("Paint mask", |doc, _| {
            doc.quick_mask.as_mut().unwrap().surface.fill_rect(rect, &[value]);
            Ok(())
        })
        .unwrap();
}

#[test]
fn quick_mask_entered_without_selection_frames_what_is_left_once_painted() {
    // #23809: masking the left half leaves live content only on the right half.
    let mut app = app();
    quick_mask(&mut app, true);
    let canvas = Rect::new(0.0, 0.0, 200.0, 100.0);
    paint_mask(&mut app, photocraft_geom::Rect::new(0, 0, 100, 100), 0.0);
    let painted = frame_for_mask(&mut app).expect("a frame round the live half");
    assert!(painted.area() < canvas.area(), "the frame shrinks to the unmasked half: {painted:?}");
    assert!(painted.x0 >= 100.0, "the masked half is outside the frame: {painted:?}");
}

#[test]
fn quick_mask_entered_without_selection_in_selected_areas_frames_the_painted_area() {
    let mut app = app();
    quick_mask(&mut app, true);
    app.run("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
    // The switch selects the canvas (#17849): clear it, then select just the painted area.
    paint_mask(&mut app, photocraft_geom::Rect::new(0, 0, 200, 100), 0.0);
    paint_mask(&mut app, photocraft_geom::Rect::new(20, 10, 60, 40), 1.0);
    let painted = frame_for_mask(&mut app).expect("a frame round the painted area");
    assert!(
        painted.x0 >= 20.0 && painted.y0 >= 10.0 && painted.x1 <= 60.0 && painted.y1 <= 40.0,
        "the frame is inside the painted area, not the canvas: {painted:?}"
    );
}

#[test]
fn quick_mask_frames_live_mask_content_only_with_move_controls_visible() {
    let mut app = app();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    quick_mask(&mut app, true);
    assert!(app.session.active().unwrap().doc.selection.is_none());
    assert_eq!(frame_for_mask(&mut app), Some(Rect::new(50.0, 25.0, 150.0, 75.0)));
    assert!(quick_mask_frame(&app, 1, None).is_none(), "the overlay belongs to the active document");

    app.session
        .edit("Extend mask", |doc, _| {
            doc.quick_mask.as_mut().unwrap().surface.fill_rect(photocraft_geom::Rect::new(130, 70, 170, 90), &[1.0]);
            Ok(())
        })
        .unwrap();
    assert_eq!(frame_for_mask(&mut app), Some(Rect::new(50.0, 25.0, 170.0, 90.0)));

    app.ui.tool = Tool::Pencil;
    assert!(frame_for_mask(&mut app).is_none());
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = false;
    assert!(frame_for_mask(&mut app).is_none());
    app.ui.tool_options.move_show_transform = true;
    app.ui.view.extras = false;
    assert!(frame_for_mask(&mut app).is_none());
    app.ui.view.extras = true;
    app.run("channel.setVisible", json!({"channel": "quickMask", "visible": false})).unwrap();
    assert!(frame_for_mask(&mut app).is_none());
}

#[test]
fn quick_mask_frame_does_not_start_free_transform_on_the_background() {
    let mut app = app();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    quick_mask(&mut app, true);
    assert!(frame_for_mask(&mut app).is_some());
    let ctx = app.ctx().clone();
    let mut h = egui_kittest::Harness::builder().with_context(ctx).with_size(egui::vec2(900.0, 600.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let start = crate::canvas::testing::to_screen(h.state_mut(), [50.0, 25.0]);
    h.hover_at(start);
    h.event(egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    let end = start + egui::vec2(20.0, 10.0);
    h.hover_at(end);
    h.run_steps(2);
    assert!(h.state().ui.transform.is_none());
    h.event(egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(2);
    assert!(h.state().ui.transform.is_none());
}

#[test]
fn coincident_frames_keep_one_box_and_layer_controls_keep_their_original_target() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let expected = Some(Rect::new(50.0, 25.0, 150.0, 75.0));
    assert_eq!(frame(&app), expected);

    quick_mask(&mut app, true);
    assert_eq!(quick_mask_frame(&app, 0, None), expected, "the mask would draw here without the layer frame");
    assert_eq!(frame(&app), expected);
    assert!(frame_for_mask(&mut app).is_none(), "one box already covers both frames");
    quick_mask(&mut app, false);

    let ctx = app.ctx().clone();
    assert_eq!(begin_controls(&mut app, &ctx), ControlsPress::Started);
    let transform = app.ui.transform.as_ref().unwrap();
    assert_eq!(Some(transform.session.rect()), expected);
    assert!(transform.target.is_none(), "out of Quick Mask, the handles still transform the layer");
}

#[test]
fn quick_mask_compares_the_rendered_smart_object_corners() {
    for (transform, coincident) in [(json!({"rotate": 30}), false), (json!({"matrix": [0, 1, -1, 0, 150, -50]}), true)] {
        let mut app = app();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 60, "y": 30, "width": 80, "height": 40})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run("edit.transform", transform).unwrap();

        let layer_bounds = frame(&app).unwrap();
        // The exact quarter-turn rotates the original rectangle about (100, 50).
        let mask_bounds = if coincident { Rect::new(80.0, 10.0, 120.0, 90.0) } else { layer_bounds };
        let selection =
            json!({"x": mask_bounds.x0 as i32, "y": mask_bounds.y0 as i32, "width": mask_bounds.width() as i32, "height": mask_bounds.height() as i32});
        app.run("select.rect", selection).unwrap();
        quick_mask(&mut app, true);

        assert_eq!(quick_mask_frame(&app, 0, None), Some(mask_bounds));
        let bounds = frame(&app).unwrap();
        assert_eq!(bounds, layer_bounds, "Quick Mask leaves the underlying layer frame unchanged");
        let quad = box_start(&mut app, bounds).1.quad;
        let mask_quad = BoxState::from_rect(mask_bounds).quad;
        assert_ne!(quad, mask_quad, "the Smart Object turns the layer's box");
        if coincident {
            assert_eq!(quad, [mask_quad[1], mask_quad[2], mask_quad[3], mask_quad[0]], "a quarter-turn reorders the same four corners");
            assert_eq!(frame_for_mask(&mut app), None);
        } else {
            assert_ne!(quad[0].y, quad[1].y, "the layer's top edge is oblique even when its content bounds match the mask");
            assert_eq!(frame_for_mask(&mut app), Some(mask_bounds));
        }
    }
}
