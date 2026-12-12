//! PhotoCraft selects image pasteboard bounds for its canvas and scrollbars (#16776, #17789).

use craft::behavior::CanvasView;
use craft::behavior::kurbo::{Point, Size};
use craft::ui::canvas::CoveredEdges;
use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::{PhotocraftApp, active_view, autoscroll_view};

#[test]
fn tool_autoscroll_exposes_the_last_pixels_above_the_scrollbars() {
    let rect = Rect::from_min_size(Pos2::new(20.0, 40.0), vec2(640.0, 480.0));
    let size = Size::new(996.0, 996.0);
    let bottom_right = Point::new(size.width, size.height);
    let last_pixel = Point::new(size.width - 0.5, size.height - 0.5);
    let step = vec2(10_000.0, 10_000.0);

    for covered in [CoveredEdges::default(), CoveredEdges::new(0.0, 0.0, 16.0, 16.0)] {
        let visible = covered.uncovered(rect);
        for zoom in [4.0, 8.0] {
            let mut view = CanvasView::new(rect, Point::new(498.0, 498.0), zoom);
            assert!(autoscroll_view(&mut view, step, size, covered));
            assert_eq!(view.rect, rect);
            assert_eq!(view.to_screen(bottom_right), visible.max);
            assert!(visible.contains(view.to_screen(last_pixel)));
            assert!(!autoscroll_view(&mut view, step, size, covered));
            assert!(autoscroll_view(&mut view, -step, size, covered));
            assert_eq!(view.to_screen(Point::ORIGIN), visible.min);
        }
    }

    let size = Size::new(70.0, 60.0);
    let covered = CoveredEdges::new(0.0, 0.0, 16.0, 16.0);
    let mut fitting = CanvasView::new(rect, Point::new(35.0, 30.0), 1.0);
    let before = fitting;
    assert!(!autoscroll_view(&mut fitting, step, size, covered));
    assert_eq!(fitting, before);
}

fn harness(size: [u32; 2]) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": size[0], "height": size[1]})).expect("new document");
    app.session.edit_prefs(|prefs| {
        prefs.tools.overscroll = false;
        prefs.general.animated_zoom = false;
    });
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_pixels_per_point(1.0).with_size(vec2(1200.0, 900.0)).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(6);
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = 1.0;
    view.center = [size[0] as f32 / 2.0, size[1] as f32 / 2.0];
    view.clear_pending();
    h.run_steps(4);
    h
}

fn wheel_to_end(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let at = active_view(h.state()).expect("shown canvas").rect.center();
    h.hover_at(at);
    h.run_steps(1);
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(-20_000.0, -20_000.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(8);
}

fn bar_rect(h: &Harness<'static, Box<PhotocraftApp>>, horizontal: bool) -> Rect {
    let canvas = active_view(h.state()).expect("shown canvas").rect;
    h.query_all_by_role(Role::ScrollBar)
        .map(|node| node.rect())
        .find(|rect| canvas.contains(rect.center()) && (rect.width() > rect.height()) == horizontal)
        .expect("the document canvas has both scrollbars")
}

fn press(h: &mut Harness<'static, Box<PhotocraftApp>>, at: Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.run_steps(1);
}

/// A centred document has its thumb centred on each track. Capture it and drag past the track end.
fn drag_bar_to_end(h: &mut Harness<'static, Box<PhotocraftApp>>, horizontal: bool) {
    let bar = bar_rect(h, horizontal);
    let start = bar.center();
    let end = if horizontal { Pos2::new(bar.right() + 2000.0, start.y) } else { Pos2::new(start.x, bar.bottom() + 2000.0) };
    h.hover_at(start);
    h.run_steps(1);
    press(h, start, true);
    h.hover_at(end);
    h.run_steps(1);
    press(h, end, false);
    h.run_steps(4);
}

fn assert_image_end(h: &Harness<'static, Box<PhotocraftApp>>, size: [u32; 2]) {
    let view = active_view(h.state()).expect("shown canvas");
    assert_eq!(view.zoom, 1.0);
    for (center, length, room) in [(view.center.x, size[0], view.rect.width()), (view.center.y, size[1], view.rect.height())] {
        let expected = f64::from(length) + (f64::from(room) / 2.0 - 100.0);
        assert!((center - expected).abs() < 0.1, "{size:?} image leaves 100 screen points visible: {center} != {expected}");
    }
    assert_eq!(h.state().session.active().expect("active document").history.past_len(), 0);
}

#[test]
fn wheel_reaches_the_image_strip_on_both_axes_with_overscroll_off() {
    for size in [[3000, 2000], [300, 2000], [3000, 300]] {
        let mut h = harness(size);
        wheel_to_end(&mut h);
        assert_image_end(&h, size);
    }
}

#[test]
fn scrollbar_thumbs_share_the_image_strip_range() {
    for size in [[3000, 2000], [300, 2000], [3000, 300]] {
        let mut h = harness(size);
        drag_bar_to_end(&mut h, true);
        drag_bar_to_end(&mut h, false);
        assert_image_end(&h, size);
    }
}

#[test]
fn a_fully_fitting_image_stays_centred_with_overscroll_off() {
    let mut h = harness([100, 80]);
    let assert_centred = |h: &Harness<'static, Box<PhotocraftApp>>| {
        let view = active_view(h.state()).expect("shown canvas");
        // The stored camera centre belongs to the whole canvas, including its scrollbar chrome.
        // The image stays centred in the visible area left above and to the left of those bars.
        let visible = Rect::from_min_max(view.rect.min, Pos2::new(bar_rect(h, false).left(), bar_rect(h, true).top()));
        assert!(visible.width() > 100.0 && visible.height() > 80.0, "the image fits on both axes");
        let image_centre = view.to_screen(craft::behavior::kurbo::Point::new(50.0, 40.0));
        assert!((image_centre - visible.center()).length() < 0.1, "image centre {image_centre:?}, visible canvas {visible:?}");
        assert_eq!(view.zoom, 1.0);
    };
    assert_centred(&h);
    wheel_to_end(&mut h);
    drag_bar_to_end(&mut h, true);
    drag_bar_to_end(&mut h, false);
    assert_centred(&h);
    assert_eq!(h.state().session.active().expect("active document").history.past_len(), 0);
}
