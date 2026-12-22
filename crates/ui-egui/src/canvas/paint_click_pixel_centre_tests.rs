//! #18236: native mouse Brush samples use physical pixel centres before the canvas transform.

use crate::app::framework::BuildApp as _;
use craft::behavior::kurbo::Point;
use craft::behavior::{CanvasView, PointerKind};
use craft::ui::canvas::CanvasSpace;
use egui::{Pos2, Rect, vec2};
use photocraft_paint::{BrushSettings, GrayTile, TipShape};

use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 60, "height": 60, "background": "white"})).unwrap();
    app.ui.tool = Tool::Brush;
    app.ui.brush_tool = Tool::Brush;
    *app.session.tools.brush = BrushSettings { size: 1.0, tip: TipShape::Sampled(GrayTile::from_fn(1, 1, |_, _| 1.0)).into(), ..Default::default() };
    app.background_jobs = false;
    app
}

fn context(zoom: f64, scale: f32, center: Point) -> ToolContext<'static> {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0));
    let view = CanvasView::new(rect, center, CanvasView::points_per_unit(zoom, scale));
    ToolContext::new(rect, Some(CanvasSpace::new(view, scale)))
}

#[test]
fn mouse_brush_uses_half_a_physical_pixel_at_each_zoom_and_scroll() {
    let app = app();
    for scale in [1.0, 1.25, 2.0] {
        for center in [Point::new(30.0, 30.0), Point::new(40.0, 20.0)] {
            for zoom in [1.0, 8.0] {
                let cx = context(zoom, scale, center);
                let screen = cx.space().unwrap().view.to_screen(Point::new(30.0, 30.0));
                let pointer = ToolPointer::new(screen, PointerButton::Primary, 0.0);
                let point = brush_doc_point(&app, &cx, &pointer, Tool::Brush, false).unwrap();
                for value in point {
                    assert!((value - (30.0 + 0.5 / zoom)).abs() < 1e-5, "scale {scale}, zoom {zoom}, centre {center:?}: {point:?}");
                }
            }
        }
    }
}

#[test]
fn eight_screen_pixels_at_800_percent_begin_half_a_step_inside_the_document_pixel() {
    let app = app();
    for scale in [1.0, 1.25, 2.0] {
        let cx = context(8.0, scale, Point::new(30.0, 30.0));
        let corner = cx.space().unwrap().view.to_screen(Point::new(30.0, 30.0));
        for step in 0..8 {
            let screen = corner + vec2(step as f32 / scale, 0.0);
            let pointer = ToolPointer::new(screen, PointerButton::Primary, f64::from(step));
            let point = brush_doc_point(&app, &cx, &pointer, Tool::Brush, false).unwrap();
            assert!((point[0] - (30.0 + 1.0 / 16.0 + f64::from(step) / 8.0)).abs() < 1e-5, "scale {scale}, step {step}: {point:?}");
        }
    }
}

#[test]
fn pen_touch_secondary_brush_and_other_tools_keep_their_subpixel_positions() {
    let app = app();
    let cx = context(8.0, 2.0, Point::new(30.0, 30.0));
    let screen = cx.space().unwrap().view.to_screen(Point::new(30.125, 30.375));
    for (tool, kind, button) in [
        (Tool::Brush, PointerKind::Pen, PointerButton::Primary),
        (Tool::Brush, PointerKind::Touch, PointerButton::Primary),
        (Tool::Brush, PointerKind::Mouse, PointerButton::Secondary),
        (Tool::Pencil, PointerKind::Mouse, PointerButton::Primary),
        (Tool::Eraser, PointerKind::Mouse, PointerButton::Primary),
        (Tool::PaintBucket, PointerKind::Mouse, PointerButton::Primary),
    ] {
        let pointer = ToolPointer::new(screen, button, 0.0).kind(kind);
        assert_eq!(brush_doc_point(&app, &cx, &pointer, tool, false), doc_point(&cx, screen), "{tool:?}, {kind:?}, {button:?}");
    }
}

#[test]
fn a_native_100_percent_click_paints_only_the_clicked_pixel_after_scrolling() {
    for center in [[30.0, 30.0], [40.0, 20.0]] {
        let mut app = app();
        app.sync_views();
        let ctx = app.ctx().clone();
        let mut h = egui_kittest::Harness::builder().with_context(ctx).with_size(vec2(900.0, 600.0)).with_pixels_per_point(1.0).build_app(
            |ui, app: &mut PhotocraftApp| {
                if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                    egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
                }
            },
            app,
        );
        PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
        h.run_steps(4);
        let view = &mut h.state_mut().ui.views[0];
        view.zoom = 1.0;
        view.center = center;
        view.clear_pending();
        h.run_steps(2);
        let at = crate::canvas::testing::to_screen(h.state(), [30.0, 30.0]);
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
        h.run_steps(4);
        let surface = h.state().session.active().unwrap().doc.layers[0].surface().unwrap();
        for y in 29..=31 {
            for x in 29..=31 {
                assert_eq!(surface.rgba(x, y)[0], if (x, y) == (30, 30) { 0.0 } else { 1.0 }, "pixel {x},{y}, scroll {center:?}");
            }
        }
    }
}

#[test]
fn scripted_and_injected_document_coordinates_remain_exact() {
    let mut scripted = app();
    scripted.run("paint.stroke", json!({"points": [[30.0, 30.0, 1.0]], "seed": 0})).unwrap();
    let surface = scripted.session.active().unwrap().doc.layers[0].surface().unwrap();
    assert!(surface.rgba(29, 29)[0] < 1.0 && surface.rgba(30, 30)[0] > 0.0, "a script's pixel-corner dab remains a corner dab");

    let mut injected = app();
    crate::canvas::testing::frame(&mut injected);
    let ctx = injected.ctx().clone();
    let (request, _) = crate::control::ControlRequest::new(
        "ui.pointer",
        json!({"events": [
            {"kind": "down", "x": 30.125, "y": 30.375}, {"kind": "up", "x": 30.125, "y": 30.375}
        ]}),
    );
    let crate::control::Reply::Done(reply) = crate::control::handle(&mut injected, &ctx, &request) else { panic!("immediate ui.pointer reply") };
    assert_eq!(reply["ok"], true, "{reply}");
    for _ in 0..16 {
        crate::canvas::testing::frame(&mut injected);
        if craft::ui::runtime::windows::WindowHost::of(&ctx).injected_idle() {
            break;
        }
    }
    let (_, point) = injected.last_stroke_end.unwrap();
    assert!((point[0] - 30.125).abs() < 1e-5 && (point[1] - 30.375).abs() < 1e-5, "document coordinates stay exact: {point:?}");
}

#[test]
fn stationary_pen_release_with_proximity_exit_keeps_its_endpoint() {
    let mut app = app();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = egui_kittest::Harness::builder().with_context(ctx).with_size(vec2(900.0, 600.0)).with_pixels_per_point(1.0).build_app(
        |ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = 1.0;
    view.center = [30.0, 30.0];
    view.clear_pending();
    h.run_steps(2);
    let endpoint = [30.125, 30.375];
    let at = crate::canvas::testing::to_screen(h.state(), endpoint);
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(1);
    let feed = crate::stylus::StylusFeed::of(&h.ctx);
    feed.set(Some(crate::stylus::PenSample { pressure: 0.7, ..Default::default() }));
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    let stroke = stroking(h.state()).expect("the press starts a Brush stroke");
    assert!(stroke.pen, "the active stroke acquired its pen identity at press");
    assert_eq!(stroke.points.len(), 1);
    let press_point = [stroke.points[0][0], stroke.points[0][1]];

    // The platform clears the pen feed before dispatching this release.
    feed.set(None);
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run_steps(4);
    let (_, [x, y, _]) = h.state().last_stroke_end.expect("the stroke commits");
    assert_eq!([x, y], press_point, "release must not add a shifted endpoint");
}
