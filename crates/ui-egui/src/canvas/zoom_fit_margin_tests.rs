//! #17924 (EPIC-ZOOM-TOOL #12065): Fit on Screen leaves 11 screen pixels around the document inside the part of the
//! canvas the scroll bars leave (10 in a Bitmap document), centres it there, and counts the margin in screen pixels at
//! any display scaling. #27039: it enlarges a document smaller than the view until it fills it, up to the greatest zoom,
//! while a fit the app places a view with stops at 100 %.

use craft::behavior::canvas::ZoomScheme;
use craft::behavior::geometry::CropBox;
use craft::behavior::kurbo::{Point, Rect};
use craft::ui::canvas::{ViewCommands, ViewRequest};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{control, ctx, shown, view, window};

/// A pixel either way: the view's centre lands on whole device pixels.
const PIXEL: f64 = 1.0;

fn app(width: u32, height: u32, bitmap: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"path": "general.animatedZoom", "value": false})).unwrap();
    window(&mut app, egui::vec2(1400.0, 900.0));
    app.run("file.new", json!({"width": width, "height": height})).unwrap();
    if bitmap {
        app.run("image.mode.grayscale", json!({})).unwrap();
        app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    }
    app.sync_views();
    app
}

/// The gaps between the document and the canvas's left, top, right and bottom edges after View › Fit on Screen, in
/// screen pixels, the device zoom it fitted at, and the canvas's size in screen pixels.
fn fitted(app: &mut PhotocraftApp) -> ([f64; 4], f64, (f64, f64)) {
    shown(app);
    let context = ctx(app);
    crate::menus::invoke(app, &context, "view.fitOnScreen", json!({})).unwrap();
    shown(app);
    let v = view(app).expect("the canvas shows the document");
    let ppp = f64::from(context.pixels_per_point());
    let size = app.session.active().unwrap().doc.size;
    let (a, b) = (v.to_screen(Point::ZERO), v.to_screen(Point::new(f64::from(size.width), f64::from(size.height))));
    let gaps = [a.x - v.rect.left(), a.y - v.rect.top(), v.rect.right() - b.x, v.rect.bottom() - b.y].map(|g| f64::from(g) * ppp);
    (gaps, v.zoom * ppp, (f64::from(v.rect.width()) * ppp, f64::from(v.rect.height()) * ppp))
}

#[test]
fn fit_on_screen_leaves_eleven_pixels_inside_the_scroll_bars_and_centres_the_document_there() {
    for (width, height) in [(3000, 2000), (2000, 3000)] {
        let mut app = app(width, height, false);
        let ([left, top, right, bottom], device, (w, h)) = fitted(&mut app);
        let bars = right - left;
        assert!(bars > PIXEL, "{width} x {height}: the scroll bars' strip is no room for the document: {left} .. {right}");
        assert!((bottom - top - bars).abs() <= PIXEL, "{width} x {height}: centred in what the bars leave: {top} .. {bottom}, bars {bars}");
        assert!((left.min(top) - 11.0).abs() <= PIXEL, "{width} x {height}: 11 px on the fitted side: {left}, {top}");
        let formula = ((w - bars - 22.0) / f64::from(width)).min((h - bars - 22.0) / f64::from(height));
        assert!((device / formula - 1.0).abs() < 1e-3, "{width} x {height}: fits at {device}, the formula gives {formula}");
    }
}

#[test]
fn a_bitmap_document_fits_with_ten_pixels() {
    let mut app = app(3000, 2000, true);
    let ([left, top, ..], ..) = fitted(&mut app);
    assert!((left.min(top) - 10.0).abs() <= PIXEL, "10 px on the fitted side in Bitmap: {left}, {top}");
}

#[test]
fn the_margin_is_the_same_in_screen_pixels_at_any_display_scaling() {
    let app = app(3000, 2000, false);
    let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1500.0, 950.0));
    for ppp in [1.0_f32, 1.25, 2.0] {
        let target = super::view_target(&app, 0, ppp, 16.0);
        let mut v = app.ui.views[0].canvas_view(canvas, ppp, false, 1.0);
        ViewRequest::Command(ViewCommands::FitOnScreen).apply(&mut v, &target, None, ppp, &ZoomScheme::PHOTOSHOP);
        let a = v.to_screen(Point::ZERO);
        let gap = f64::from((a.x - canvas.left()).min(a.y - canvas.top()) * ppp);
        assert!((gap - 11.0).abs() < 1e-3, "at {ppp} pixels per point the margin is {gap} px");
    }
}

/// The zoom the active document's canvas shows, in device pixels per document pixel.
fn device_zoom(app: &PhotocraftApp) -> f64 {
    view(app).expect("the canvas shows the document").zoom * f64::from(ctx(app).pixels_per_point())
}

#[test]
fn fit_on_screen_enlarges_a_small_document_to_fill_the_view() {
    for (width, height) in [(500, 500), (10, 10), (200, 20)] {
        let mut app = app(width, height, false);
        let ([left, top, right, bottom], device, _) = fitted(&mut app);
        assert!(device > 1.0, "{width} x {height}: enlarged past 100 %: {device}");
        assert!((left.min(top) - 11.0).abs() <= PIXEL, "{width} x {height}: 11 px on the fitted side: {left}, {top}");
        assert!(right.min(bottom) >= 11.0 - PIXEL, "{width} x {height}: all of it shows: {right}, {bottom}");
    }
}

#[test]
fn fit_on_screen_stops_at_the_greatest_zoom() {
    let mut app = app(1, 1, false);
    let (_, device, _) = fitted(&mut app);
    assert!((device - ZoomScheme::PHOTOSHOP.max_device()).abs() < 1e-3, "1 x 1 fits at {device}");
}

#[test]
fn a_small_document_turned_in_the_view_still_fits_whole() {
    let mut app = app(400, 100, false);
    shown(&mut app);
    control(&mut app, "ui.set", json!({"rotation": 90.0}));
    fitted(&mut app);
    let v = view(&app).unwrap();
    assert!(device_zoom(&app) > 1.0);
    for corner in [(0.0, 0.0), (400.0, 0.0), (0.0, 100.0), (400.0, 100.0)] {
        assert!(v.rect.contains(v.to_screen(Point::from(corner))), "corner {corner:?} shows in the turned view");
    }
}

#[test]
fn a_small_document_opens_and_crops_at_no_more_than_100_percent() {
    let mut app = app(500, 400, false);
    shown(&mut app);
    assert!((device_zoom(&app) - 1.0).abs() < 1e-6, "opens at 100 %: {}", device_zoom(&app));
    // New Document, a floating window and a committed crop place this fit.
    fitted(&mut app);
    app.ui.views[0].place(ViewCommands::FitOnScreen);
    shown(&mut app);
    assert!((device_zoom(&app) - 1.0).abs() < 1e-6, "a placed fit stops at 100 %: {}", device_zoom(&app));

    fitted(&mut app);
    app.ui.tool = crate::state::Tool::Crop;
    app.canvas_tools.crop.tool.crop_to(CropBox::new(Rect::new(0.0, 0.0, 200.0, 100.0), 0.0));
    assert!(crate::crop_ui::apply(&mut app));
    shown(&mut app);
    assert_eq!(app.session.active().unwrap().doc.size.width, 200);
    assert!((device_zoom(&app) - 1.0).abs() < 1e-6, "a committed crop stops at 100 %: {}", device_zoom(&app));
}

#[test]
fn an_action_step_and_the_automation_interface_fit_as_the_menu_does() {
    let mut app = app(500, 400, false);
    // Animated Zoom on: the control fit must not ease, so the first frame after it shows the zoom.
    app.run("prefs.set", json!({"path": "general.animatedZoom", "value": true})).unwrap();
    let (_, menu, _) = fitted(&mut app);
    assert!(menu > 1.0);
    for step in [true, false] {
        app.run("view.actualPixels", json!({})).unwrap();
        shown(&mut app);
        assert!((device_zoom(&app) - 1.0).abs() < 1e-6);
        if step {
            app.run("view.fitOnScreen", json!({})).unwrap();
            shown(&mut app);
        } else {
            control(&mut app, "ui.set", json!({"fit": true}));
            crate::canvas::testing::frame(&mut app);
        }
        assert!((device_zoom(&app) / menu - 1.0).abs() < 1e-6, "action step {step}: {} instead of {menu}", device_zoom(&app));
    }
}
