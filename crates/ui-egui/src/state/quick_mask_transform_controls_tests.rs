use super::{ControlsPress, begin_controls, frame, quick_mask_frame};
use crate::{PhotocraftApp, state::Tool};
use craft::behavior::kurbo::Rect;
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

fn frame_for_mask(app: &PhotocraftApp) -> Option<Rect> {
    quick_mask_frame(app, 0, frame(app))
}

#[test]
fn quick_mask_entered_without_selection_frames_the_canvas_in_either_display_mode() {
    let mut app = app();
    quick_mask(&mut app, true);
    let canvas = Some(Rect::new(0.0, 0.0, 200.0, 100.0));
    assert_eq!(frame_for_mask(&app), canvas);
    assert!(frame(&app).is_none(), "the Background still has no interactive layer frame");

    app.run("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
    assert!(app.session.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.content_bounds().is_empty());
    assert_eq!(frame_for_mask(&app), canvas);

    quick_mask(&mut app, false);
    assert_eq!(frame_for_mask(&app), None);
    assert!(frame(&app).is_none());
}

#[test]
fn quick_mask_frames_live_mask_content_only_with_move_controls_visible() {
    let mut app = app();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    quick_mask(&mut app, true);
    assert!(app.session.active().unwrap().doc.selection.is_none());
    assert_eq!(frame_for_mask(&app), Some(Rect::new(50.0, 25.0, 150.0, 75.0)));
    assert!(quick_mask_frame(&app, 1, None).is_none(), "the overlay belongs to the active document");

    app.session
        .edit("Extend mask", |doc, _| {
            doc.quick_mask.as_mut().unwrap().surface.fill_rect(photocraft_geom::Rect::new(130, 70, 170, 90), &[1.0]);
            Ok(())
        })
        .unwrap();
    assert_eq!(frame_for_mask(&app), Some(Rect::new(50.0, 25.0, 170.0, 90.0)));

    app.ui.tool = Tool::Pencil;
    assert!(frame_for_mask(&app).is_none());
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = false;
    assert!(frame_for_mask(&app).is_none());
    app.ui.tool_options.move_show_transform = true;
    app.ui.view.extras = false;
    assert!(frame_for_mask(&app).is_none());
    app.ui.view.extras = true;
    app.run("channel.setVisible", json!({"channel": "quickMask", "visible": false})).unwrap();
    assert!(frame_for_mask(&app).is_none());
}

#[test]
fn quick_mask_frame_does_not_start_free_transform_on_the_background() {
    let mut app = app();
    app.run("select.rect", json!({"x": 50, "y": 25, "width": 100, "height": 50})).unwrap();
    quick_mask(&mut app, true);
    assert!(frame_for_mask(&app).is_some());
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
    assert!(frame_for_mask(&app).is_none(), "one box already covers both frames");
    quick_mask(&mut app, false);

    let ctx = app.ctx().clone();
    assert_eq!(begin_controls(&mut app, &ctx), ControlsPress::Started);
    let transform = app.ui.transform.as_ref().unwrap();
    assert_eq!(Some(transform.session.rect()), expected);
    assert!(transform.target.is_none(), "out of Quick Mask, the handles still transform the layer");
}
