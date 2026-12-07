//! #15159: the Frame options-bar stroke opens the full picker and offers only supported paints.
use super::*;
use crate::canvas::{ToolEvent, tool_event};
use crate::i18n::Lang;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

#[test]
fn frame_stroke_picker_applies_only_to_the_next_frame() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = Tool::Frame;
    let modifiers = egui::Modifiers::NONE;
    tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 20.0, pressure: 1.0 }, modifiers);
    tool_event(&mut app, ToolEvent::Move { x: 70.0, y: 55.0, pressure: 1.0 }, modifiers);
    tool_event(&mut app, ToolEvent::Move { x: 120.0, y: 90.0, pressure: 1.0 }, modifiers);
    tool_event(&mut app, ToolEvent::Up { x: 120.0, y: 90.0 }, modifiers);
    let frame = selected(&app).expect("a selected frame").id;
    app.run("layer.frame.set", json!({"layer": frame.0, "stroke": {"color": [0.0, 0.0, 1.0, 1.0], "width": 6.0, "align": "inside"}})).unwrap();
    let before = app.session.active().unwrap();
    let frame_stroke = before.doc.layer(frame).unwrap().frame.as_ref().unwrap().stroke.clone();
    let history = before.history.entries();
    app.ui.frame_tool.stroke_style.width = 2.5;
    app.ui.frame_tool.stroke_style.align = photocraft_doc::StrokeAlign::Outside;
    let mut h =
        Harness::builder().with_size(egui::vec2(1200.0, 720.0)).with_context_setup(|ctx| PhotocraftApp::setup_context(ctx, Default::default())).build_ui_state(
            |ui, app| {
                let _language = crate::i18n::language_scope(Lang::EN);
                ui.horizontal(|ui| super::options_bar(app, ui, Tool::Frame));
                crate::dialogs::run(app, ui);
            },
            app,
        );
    h.run_steps(4);

    for confirm in [false, true] {
        h.get_by_label("Stroke Color").click();
        h.run_steps(3);
        assert!(h.query_by_label("Gradient").is_none());
        assert!(h.query_by_label("Pattern").is_none());
        h.get_by_label("Color Picker…").click();
        h.run_steps(3);
        let dialog = crate::color_picker_ui::top(h.state()).expect("the full picker opened");
        crate::color_picker_ui::testing::set_color(h.state_mut(), dialog, "#ff0000");
        let ctx = h.ctx.clone();
        if confirm {
            crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
        } else {
            crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
            assert!(h.state().ui.frame_tool.stroke.is_none());
        }
        h.run_steps(4);
    }

    let app = h.state();
    let stroke = app.ui.frame_tool.stroke.as_ref().expect("the next frame has a stroke");
    assert_eq!((stroke.width, stroke.align), (2.5, photocraft_doc::StrokeAlign::Outside));
    assert_eq!(stroke.paint, photocraft_doc::Fill::Solid(photocraft_doc::Color::rgba(1.0, 0.0, 0.0, 1.0)));
    let state = app.session.active().unwrap();
    assert_eq!(state.doc.layer(frame).unwrap().frame.as_ref().unwrap().stroke, frame_stroke);
    assert_eq!(state.history.entries(), history);

    let expected = stroke.clone();
    let app = h.state_mut();
    crate::canvas::testing::frame(app);
    tool_event(app, ToolEvent::Down { x: 150.0, y: 110.0, pressure: 1.0 }, modifiers);
    tool_event(app, ToolEvent::Move { x: 195.0, y: 145.0, pressure: 1.0 }, modifiers);
    tool_event(app, ToolEvent::Move { x: 240.0, y: 180.0, pressure: 1.0 }, modifiers);
    tool_event(app, ToolEvent::Up { x: 240.0, y: 180.0 }, modifiers);
    let next = selected(app).expect("the next frame is selected");
    assert_ne!(next.id, frame);
    assert_eq!(next.frame.as_ref().unwrap().stroke.as_ref(), Some(&expected));
}
