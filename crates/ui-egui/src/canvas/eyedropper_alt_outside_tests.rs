//! #28261: an Alt drag of the Eyedropper out of the image area puts the colour the window shows under the pointer into
//! the background, as a plain drag does for the foreground (#11755). Over the pasteboard inside the image area it takes
//! the pasteboard's colour (#32951). A painting tool's Alt eyedropper outside the image area keeps picking nothing
//! there. The drags go through the canvas tool host, as the mouse does.

use egui::{Color32, Modifiers, Pos2, vec2};

use super::ring_drawn_tests::{BLUE, RED, app, ring_with};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const ALT: Modifiers = Modifiers::ALT;
const WHITE: Color32 = Color32::WHITE;
const PANEL: Color32 = Color32::from_rgb(83, 83, 83);
const OTHER: Color32 = Color32::from_rgb(10, 200, 30);

fn color(c: [f32; 4]) -> Color32 {
    let [r, g, b] = [c[0], c[1], c[2]].map(|v| (v * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

fn background(app: &PhotocraftApp) -> Color32 {
    color(app.session.tools.background)
}

fn foreground(app: &PhotocraftApp) -> Color32 {
    color(app.session.tools.foreground)
}

/// The window's frame as the running drag last grabbed it, `c` all over: a headless run has no renderer to grab from.
fn window_shows(app: &mut PhotocraftApp, c: Color32) {
    app.canvas_tools.eyedropper.frame = Some(std::sync::Arc::new(egui::ColorImage::filled([4096, 4096], c)));
}

fn doc_at(app: &PhotocraftApp, pos: Pos2) -> [f64; 2] {
    let p = testing::view(app).expect("the canvas shows the document").to_doc(pos);
    [p.x, p.y]
}

fn move_to(app: &mut PhotocraftApp, pos: Pos2, mods: Modifiers) {
    let at = doc_at(app, pos);
    testing::move_to(app, at, mods);
}

fn release(app: &mut PhotocraftApp, pos: Pos2, mods: Modifiers) {
    let at = doc_at(app, pos);
    testing::release(app, at, mods);
}

/// `tool` with the button down on the red half, Alt held, and a window point over the vertical scroll bar: outside the
/// image area and off the image.
fn pressed(tool: Tool) -> (Box<PhotocraftApp>, Pos2) {
    let mut app = app(tool);
    testing::press(&mut app, [100.0, 100.0], ALT);
    let view = testing::view(&app).expect("the canvas shows the document");
    let bar = view.rect.right_center() - vec2(3.0, 0.0);
    (app, bar)
}

#[test]
fn an_alt_drag_outside_the_image_area_sets_the_background_live_and_at_the_release() {
    let (mut app, bar) = pressed(Tool::Eyedropper);
    let steps = app.session.active().unwrap().history.past_len();
    assert_eq!(background(&app), RED, "the press samples the image");
    window_shows(&mut app, PANEL);
    move_to(&mut app, bar, ALT);
    assert_eq!(background(&app), PANEL, "the drag follows the window's colour under the pointer");
    assert!(ring_with(&mut app, bar, PANEL), "the ring shows that colour");
    window_shows(&mut app, OTHER);
    release(&mut app, bar, ALT);
    assert_eq!(background(&app), OTHER, "the release point wins");
    assert_eq!(foreground(&app), BLUE, "the foreground stays");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "no history step");
}

#[test]
fn an_alt_drag_onto_the_pasteboard_takes_its_colour_not_the_windows() {
    let mut app = app(Tool::Eyedropper);
    // Zoomed out, so the pasteboard surrounds the page inside the image area.
    testing::shown(&mut app);
    app.ui.views[0].zoom *= 0.5;
    app.ui.views[0].clear_pending();
    testing::shown(&mut app);
    testing::press(&mut app, [100.0, 100.0], ALT);
    window_shows(&mut app, PANEL);
    testing::move_to(&mut app, [-40.0, 150.0], ALT);
    testing::release(&mut app, [-40.0, 150.0], ALT);
    assert_eq!((foreground(&app), background(&app)), (BLUE, app.ui.theme.tokens().canvas));
}

#[test]
fn a_painting_tools_alt_eyedropper_reads_no_window_colour() {
    let (mut app, bar) = pressed(Tool::Brush);
    window_shows(&mut app, PANEL);
    move_to(&mut app, bar, ALT);
    release(&mut app, bar, ALT);
    assert_eq!((foreground(&app), background(&app)), (RED, WHITE), "the press took the image, and nothing after it");
}
