//! #15159: the Frame options-bar stroke opens the full picker and offers only supported paints.
use super::*;
use crate::canvas::{ToolEvent, testing, tool_event, tool_event_response};
use crate::i18n::Lang;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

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
    let original = before.doc.layer(frame).unwrap().frame.as_ref().unwrap();
    let frame_stroke = original.stroke.clone();
    let frame_bounds = original.bounds();
    let history = before.history.entries();
    app.ui.frame_tool.stroke_style.width = 2.5;
    app.ui.frame_tool.stroke_style.align = photocraft_doc::StrokeAlign::Outside;
    crate::paint_picker::remember(&mut app, [1.0, 0.0, 0.0]);
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1600.0, 720.0)).build_ui_state(
        |ui, app| {
            let _language = crate::i18n::language_scope(Lang::EN);
            let _ = craft::ui::shell::AppShell::embedded(craft::ui::runtime::env::WindowKey::new("options"))
                .options_bar(true, |app| Some(crate::panels::region_versions::options_bar(app)), |ui, _, app| crate::panels::options_bar(app, ui))
                .options_bar_layout(|app| Some(crate::panels::region_versions::options_bar_layout(app)))
                .show(ui, app);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    assert_eq!(h.get_by_label("Stroke Color").accesskit_node().value().as_deref(), Some("No Color"));

    for confirm in [false, true] {
        h.get_by_label("Stroke Color").click();
        h.run_steps(3);
        assert!(h.query_by_label("Gradient").is_none());
        assert!(h.query_by_label("Pattern").is_none());
        h.get_by_label("Color Picker…").click();
        h.run_steps(3);
        let dialog = crate::color_picker_ui::top(h.state()).expect("the full picker opened");
        crate::color_picker_ui::testing::set_color(h.state_mut(), dialog, "#ff0000");
        h.event(egui::Event::PointerGone);
        h.run_steps(4);
        let ctx = h.ctx.clone();
        if confirm {
            let preferences = h.state().session.prefs.settings_rev();
            let options_bar = crate::panels::region_versions::options_bar(h.state());
            crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
            assert_eq!(h.state().session.prefs.settings_rev(), preferences, "red was already the most recent color");
            assert_ne!(crate::panels::region_versions::options_bar(h.state()), options_bar, "the Frame stroke invalidates the options bar");
        } else {
            crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
            assert!(h.state().ui.frame_tool.stroke.is_none());
        }
        h.run_steps(4);
    }

    let red = crate::shape_paint_ui::srgba([1.0, 0.0, 0.0, 1.0]).to_hex();
    assert_eq!(h.get_by_label("Stroke Color").accesskit_node().value().as_deref(), Some(red.as_str()), "the swatch refreshes without input to the bar");
    let app = h.state();
    assert_eq!(selected(app).map(|layer| layer.id), Some(frame));
    let stroke = app.ui.frame_tool.stroke.as_ref().expect("the next frame has a stroke");
    assert_eq!((stroke.width, stroke.align), (2.5, photocraft_doc::StrokeAlign::Outside));
    assert_eq!(stroke.paint, photocraft_doc::Fill::Solid(photocraft_doc::Color::rgba(1.0, 0.0, 0.0, 1.0)));
    let state = app.session.active().unwrap();
    assert_eq!(state.doc.layer(frame).unwrap().frame.as_ref().unwrap().stroke, frame_stroke);
    assert_eq!(state.history.entries(), history);

    let expected = stroke.clone();
    let app = h.state_mut();
    // Draw well away from the original frame and the contextual task bar below it.
    testing::shown(app);
    assert!(!app.dialog_open(), "the picker has closed before canvas input");
    assert!(frame_at(app, [200.0, 150.0]).is_none(), "the drag starts clear of the original frame");
    tool_event(app, ToolEvent::Down { x: 200.0, y: 150.0, pressure: 1.0 }, modifiers);
    let drag = tool_event_response(app, ToolEvent::Move { x: 250.0, y: 190.0, pressure: 1.0 }, modifiers);
    assert!(drag.readout.is_some(), "the canvas is drawing a new frame");
    tool_event(app, ToolEvent::Move { x: 300.0, y: 230.0, pressure: 1.0 }, modifiers);
    tool_event(app, ToolEvent::Up { x: 300.0, y: 230.0 }, modifiers);
    let next = selected(app).expect("the next frame is selected");
    assert_ne!(next.id, frame);
    let next = next.frame.as_ref().unwrap();
    assert_eq!(next.bounds(), Rect::new(200, 150, 300, 230));
    assert_eq!(next.stroke.as_ref(), Some(&expected));

    let original = app.session.active().unwrap().doc.layer(frame).unwrap().frame.as_ref().unwrap();
    assert_eq!(original.bounds(), frame_bounds);
    assert_eq!(original.stroke, frame_stroke);
}
