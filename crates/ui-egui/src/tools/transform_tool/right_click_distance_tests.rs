//! #16729: distant secondary clicks apply Free Transform, including over Background pixels.

use super::*;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::kittest::Queryable;

fn click(h: &mut Harness, at: Pos2, button: PointerButton) {
    let view = crate::canvas::active_view(h.state()).unwrap();
    assert!(view.rect.contains(at), "the click must be inside the real canvas: {at:?}, {:?}", view.rect);
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: at, button, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.event(Event::PointerButton { pos: at, button, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}

fn started(size: u32, zoom: f32) -> Harness {
    started_at_scale(size, zoom, 1.0)
}

fn started_at_scale(size: u32, zoom: f32, scaling: f32) -> Harness {
    let fill = if size > 64 { photocraft_geom::Rect::new(400, 400, 500, 500) } else { photocraft_geom::Rect::new(8, 8, 24, 24) };
    let app = app_with_square(size, fill);
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(2000.0, 1300.0))
        .with_pixels_per_point(scaling)
        .with_max_steps(64)
        .with_step_dt(1.0 / 60.0)
        .build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            app
        });
    h.run_steps(4);
    h.state_mut().ui.views[0].zoom = zoom;
    h.state_mut().ui.views[0].zoom_from = None;
    let ctx = h.ctx.clone();
    begin(h.state_mut(), &ctx).unwrap();
    move_box(h.state_mut(), 8.0, 0.0);
    h.run_steps(3);
    h
}

fn right_of_box(h: &Harness, pixels: f32) -> Pos2 {
    let view = crate::canvas::active_view(h.state()).unwrap();
    let right = open(h.state()).session.quad().into_iter().map(|p| view.to_screen(p)).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    Pos2::new(right.x + pixels / h.ctx.pixels_per_point(), right.y)
}

#[test]
fn a_distant_secondary_click_over_background_applies_once_but_primary_stays_open() {
    for zoom in [0.5, 1.09] {
        let mut h = started(1024, zoom);
        let layer = h.state().session.active().unwrap().active_layer.unwrap();
        let before = frame_of(h.state(), layer).unwrap();
        let steps = h.state().session.active().unwrap().history.past_len();
        let at = right_of_box(&h, 225.0);
        let doc_at = crate::canvas::active_view(h.state()).unwrap().to_doc(at);
        assert!((0.0..1024.0).contains(&doc_at.x) && (0.0..1024.0).contains(&doc_at.y), "Background-only canvas, not pasteboard");
        click(&mut h, at, PointerButton::Primary);
        assert!(h.state().ui.transform.is_some(), "the primary Background policy stays unchanged");
        assert_eq!(h.state().session.active().unwrap().history.past_len(), steps);
        click(&mut h, at, PointerButton::Secondary);
        assert!(h.state().ui.transform.is_none(), "a distant secondary click applies");
        assert!(h.state().transform_preview.is_none());
        assert!(h.state().ui.canvas_tool_menu.is_none(), "the commit cannot open a canvas menu");
        let st = h.state().session.active().unwrap();
        assert_eq!(st.active_layer, Some(layer));
        assert_eq!(st.history.past_len(), steps + 1);
        assert_eq!(st.history.undo_label(), Some("Free Transform"));
        assert_eq!(frame_of(h.state(), layer), Some(before.translate(8, 0)));
        h.state_mut().run("edit.undo", json!({})).unwrap();
        assert_eq!(frame_of(h.state(), layer), Some(before));
    }
}

#[test]
fn nearby_pasteboard_secondary_keeps_the_box_but_distant_secondary_applies() {
    let mut h = started(64, 1.0);
    let steps = h.state().session.active().unwrap().history.past_len();
    let near = right_of_box(&h, 180.0);
    let doc_at = crate::canvas::active_view(h.state()).unwrap().to_doc(near);
    assert!(doc_at.x > 64.0, "the near click is already on the pasteboard");
    click(&mut h, near, PointerButton::Secondary);
    assert!(h.state().ui.transform.is_some());
    assert!(h.query_by_label("Scale").is_some(), "the near click opens the transform menu");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps);
    // Close the near menu without cancelling the transform.
    h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert!(h.state().ui.transform.is_some());
    let far = right_of_box(&h, 480.0);
    click(&mut h, far, PointerButton::Secondary);
    assert!(h.state().ui.transform.is_none());
    assert!(h.state().ui.canvas_tool_menu.is_none(), "the commit cannot open a canvas menu");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Free Transform"));
}

#[test]
fn the_rotated_box_uses_device_pixels_at_higher_display_scaling() {
    for scaling in [1.5, 2.0] {
        let mut h = started_at_scale(64, 0.5, scaling);
        h.state_mut().ui.transform.as_mut().unwrap().edit_box(|b| *b = b.turned_about_pivot(std::f64::consts::FRAC_PI_2));
        h.run_steps(4);
        assert!((h.ctx.pixels_per_point() - scaling).abs() < 0.01);
        let steps = h.state().session.active().unwrap().history.past_len();
        let near = right_of_box(&h, 200.0);
        click(&mut h, near, PointerButton::Secondary);
        assert!(h.state().ui.transform.is_some());
        assert!(h.query_by_label("Scale").is_some(), "200 device pixels stays inside the menu reach");
        h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
        h.event(Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
        h.run_steps(1);
        assert!(h.state().ui.transform.is_some());
        let far = right_of_box(&h, 225.0);
        click(&mut h, far, PointerButton::Secondary);
        assert!(h.state().ui.transform.is_none());
        assert!(h.state().ui.canvas_tool_menu.is_none(), "the commit cannot open a canvas menu");
        assert!(h.query_by_label("Scale").is_none(), "the distant click does not leave a menu");
        let history = &h.state().session.active().unwrap().history;
        assert_eq!(history.past_len(), steps + 1);
        assert_eq!(history.undo_label(), Some("Free Transform"));
    }
}

#[test]
fn an_auto_opened_frame_session_keeps_its_distant_menu() {
    let mut app = app_with_square(64, photocraft_geom::Rect::new(8, 8, 24, 24));
    let image = app.session.active().unwrap().active_layer.unwrap();
    let frame = LayerId(app.run("layer.new.frame", json!({"x":8,"y":8,"width":16,"height":16,"layer":image.0})).unwrap()["layer"].as_u64().unwrap());
    app.ui.tool = crate::state::Tool::Frame;
    crate::frame_tool::select(&mut app, frame, crate::frame_tool::Target::Frame);
    let mut h = harness(app, egui::vec2(2000.0, 1300.0));
    h.run_steps(4);
    let ctx = h.ctx.clone();
    begin_from_frame(h.state_mut(), &ctx).unwrap();
    move_box(h.state_mut(), 8.0, 0.0);
    h.run_steps(3);
    assert!(crate::frame_tool::frame_transform(open(h.state())));
    assert!(h.state().ui.frame_tool.auto_transform);
    let steps = h.state().session.active().unwrap().history.past_len();
    let id = open(h.state()).id;
    let far = right_of_box(&h, 480.0);
    click(&mut h, far, PointerButton::Secondary);
    assert_eq!(open(h.state()).id, id, "the same Frame session stays open");
    assert!(h.query_by_label("Scale").is_some(), "Frame keeps its existing unlimited menu reach");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps);
}
