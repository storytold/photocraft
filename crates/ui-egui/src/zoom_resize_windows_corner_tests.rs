//! #27195: with Resize Windows to Fit on, a zoom that resizes a floating document window keeps its top-left corner
//! while the new size fits in the free area, and moves the window up or left only as far as needed otherwise.

use egui::{Context, Pos2, Rect, Vec2, vec2};
use serde_json::json;

use super::zoom_fit_fill_floating_window_tests::{floating_at_scale, pass, window_rect};
use crate::PhotocraftApp;

/// The stand-in screen and the main window's corner on it, in [`floating_at_scale`].
const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1920.0, 1080.0));
const APP_ORIGIN: Vec2 = vec2(160.0, 90.0);

type Windows = std::rc::Rc<std::cell::RefCell<egui::ViewportIdMap<Rect>>>;

/// The floating 800 x 1200 document and the free area on the screen.
struct Desk {
    app: Box<PhotocraftApp>,
    ctx: Context,
    windows: Windows,
    area: Rect,
}

impl Desk {
    /// The document at 25 %, its window wrapped to it.
    fn new() -> Self {
        Self::at_scale(1.0)
    }

    /// [`Desk::new`] at the Interface UI Scale `scale`, in whose points every rect is.
    fn at_scale(scale: f32) -> Self {
        let (app, ctx, windows) = floating_at_scale(true, scale);
        let area = app.document_arrange_area.expect("the document area is laid out").translate(APP_ORIGIN / scale);
        let mut desk = Self { app, ctx, windows, area };
        desk.zoom_to(0.25);
        desk
    }

    /// Passes until the window has settled; it must not go back to where it was, or keep moving.
    fn passes(&mut self) {
        for _ in 0..8 {
            pass(&mut self.app, &self.ctx, &self.windows);
        }
        let settled = self.rect();
        for _ in 0..3 {
            pass(&mut self.app, &self.ctx, &self.windows);
            assert_eq!(self.rect(), settled, "the window stays where the zoom put it");
        }
    }

    fn zoom_to(&mut self, zoom: f32) -> Rect {
        self.app.ui.views[0].zoom = zoom;
        self.passes();
        self.rect()
    }

    fn run(&mut self, command: &str) -> Rect {
        crate::menus::invoke(&mut self.app, &self.ctx, command, json!({})).unwrap();
        self.passes();
        self.rect()
    }

    /// The user drags the window so its top-left corner is at `at`.
    fn move_to(&mut self, at: Pos2) -> Rect {
        let size = self.rect().size();
        *self.windows.borrow_mut().values_mut().next().unwrap() = Rect::from_min_size(at, size);
        self.passes();
        assert_eq!(self.rect(), Rect::from_min_size(at, size), "the window stands where it was dragged");
        self.rect()
    }

    fn rect(&self) -> Rect {
        window_rect(&self.app, &self.windows)
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0
}

#[test]
fn a_zoom_keeps_the_top_left_corner_while_the_window_fits() {
    let mut desk = Desk::new();
    let start = desk.move_to(desk.area.min + vec2(40.0, 30.0));
    let before = desk.app.ui.views[0].zoom;

    let grown = desk.run("view.zoomIn");
    let after = desk.app.ui.views[0].zoom;
    assert!(desk.area.contains_rect(grown), "the case needs a window that fits: {grown:?} in {:?}", desk.area);
    assert_eq!(grown.min, start.min, "zooming in keeps the corner");
    let growth = grown.height() - start.height();
    assert!(near(growth, 1200.0 * (after - before)), "the window grew with the image: {growth}");

    let shrunk = desk.run("view.zoomOut");
    assert!(shrunk.height() < grown.height());
    assert_eq!(shrunk.min, start.min, "zooming out keeps the corner");
}

#[test]
fn a_window_that_would_leave_the_free_area_moves_only_as_far_as_needed() {
    // Near the bottom only: it moves up, and its left edge stays.
    let mut desk = Desk::new();
    let size = desk.rect().size();
    let start = desk.move_to(Pos2::new(desk.area.min.x + 40.0, desk.area.max.y - size.y - 5.0));
    let grown = desk.run("view.zoomIn");
    assert!(near(grown.max.y, desk.area.max.y), "flush with the bottom edge: {grown:?} in {:?}", desk.area);
    assert_eq!(grown.min.x, start.min.x);

    // Near the right only: it moves left, and its top edge stays.
    let mut desk = Desk::new();
    let start = desk.move_to(Pos2::new(desk.area.max.x - size.x - 5.0, desk.area.min.y + 20.0));
    let grown = desk.zoom_to(0.5);
    assert!(grown.width() > start.width() + 5.0);
    assert!(near(grown.max.x, desk.area.max.x), "flush with the right edge: {grown:?} in {:?}", desk.area);
    assert_eq!(grown.min.y, start.min.y);
}

#[test]
fn the_first_resize_moves_a_window_left_of_or_above_the_free_area_into_it() {
    let mut desk = Desk::new();
    desk.move_to(desk.area.min - vec2(30.0, 20.0));
    let grown = desk.run("view.zoomIn");
    assert!(near(grown.min.x, desk.area.min.x) && near(grown.min.y, desk.area.min.y), "{grown:?} in {:?}", desk.area);
}

/// A window dragged past the edge of the screen, its top-left corner on no monitor.
#[test]
fn a_window_whose_corner_is_off_the_screen_is_resized_and_comes_back() {
    let mut desk = Desk::new();
    let start = desk.move_to(Pos2::new(-60.0, 300.0));
    let grown = desk.run("view.zoomIn");
    assert!(grown.height() > start.height(), "{start:?} -> {grown:?}");
    assert!(near(grown.min.x, desk.area.min.x), "{grown:?} in {:?}", desk.area);
    assert_eq!(grown.min.y, start.min.y);
}

/// The monitor's size is taken at the Interface UI Scale: at 200 % half as many points fit on the screen.
#[test]
fn a_large_zoom_keeps_the_window_on_the_screen_at_another_interface_scale() {
    let mut desk = Desk::at_scale(2.0);
    let small = desk.rect();
    let large = desk.zoom_to(8.0);
    assert!(large.width() > small.width());
    let screen = Rect::from_min_max(SCREEN.min, (SCREEN.max.to_vec2() / 2.0).to_pos2());
    assert!(screen.expand(1.0).contains_rect(large), "{large:?} on {screen:?}");
}

/// The size is capped by the monitor, not by the free area, so a large zoom may outgrow the free area; the window
/// still stays on the screen. A further zoom that leaves its size alone leaves its place alone too.
#[test]
fn a_window_larger_than_the_free_area_stays_on_the_screen() {
    let mut desk = Desk::new();
    desk.move_to(desk.area.center());
    let large = desk.zoom_to(4.0);
    assert!(large.width() > desk.area.width() && large.height() > desk.area.height(), "{large:?} outgrows {:?}", desk.area);
    assert!(SCREEN.contains_rect(large), "{large:?}");

    let dragged = desk.move_to(large.min + vec2(0.0, 10.0));
    assert_eq!(desk.zoom_to(5.0), dragged, "no resize, no move");
}

#[test]
fn fit_and_fill_screen_leave_the_window_settled_at_its_new_size() {
    let mut desk = Desk::new();
    let small = desk.move_to(desk.area.min + vec2(40.0, 30.0));
    let fitted = desk.run("view.fitOnScreen");
    assert!(fitted.height() > small.height());
    let filled = desk.run("view.fillScreen");
    assert!(filled.width() > fitted.width());
}

#[test]
fn a_window_that_shows_the_whole_image_centres_it() {
    let mut desk = Desk::new();
    desk.move_to(desk.area.min);
    desk.app.ui.views[0].center = [100.0, 100.0];
    desk.run("view.zoomIn");
    assert_eq!(desk.app.ui.views[0].center, [400.0, 600.0]);
}
