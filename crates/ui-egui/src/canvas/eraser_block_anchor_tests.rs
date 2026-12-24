//! #17667: the Eraser's Block square is the 16 screen pixels around the pointer, from 7 before the pointer's
//! screen pixel to 8 after it, mapped to document pixels with each edge rounded on its own.
//!
//! The pointer is on screen pixel `s` of a view at `zoom` whose document origin lies on a screen-pixel edge: its
//! document point is `s / zoom`, and the 1 px Pencil pixel `p` at that screen point is the document pixel under the
//! screen pixel's centre, as the reference was measured.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::shown;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// An opaque 240 × 240 layer with the Eraser in Block mode.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 240, "height": 240, "background": "transparent"})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.ui.tool = Tool::Eraser;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.ui.tool_options.eraser_mode = "block".into();
    app
}

/// The first and last erased column and row, after checking that every pixel is erased or untouched.
fn erased_span(app: &PhotocraftApp) -> ([i32; 2], [i32; 2]) {
    let st = app.session.active().unwrap();
    let s = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone();
    let (mut xs, mut ys) = ([i32::MAX, i32::MIN], [i32::MAX, i32::MIN]);
    for y in 0..240 {
        for x in 0..240 {
            let a = s.rgba(x, y)[3];
            assert!(a == 0.0 || a == 1.0, "partial alpha {a} at ({x},{y})");
            if a == 0.0 {
                xs = [xs[0].min(x), xs[1].max(x)];
                ys = [ys[0].min(y), ys[1].max(y)];
            }
        }
    }
    (xs, ys)
}

/// The span a Block click on screen pixel `s` (both axes) erases at `zoom`, and the Pencil pixel `p` there.
fn click(zoom: f64, s: i32) -> ([i32; 2], [i32; 2], i32) {
    let mut app = app();
    let at = f64::from(s) / zoom;
    app.run("paint.pencil", json!({"points": [[at, at]], "erase": true, "block": true, "zoom": zoom})).unwrap();
    let (xs, ys) = erased_span(&app);
    (xs, ys, ((f64::from(s) + 0.5) / zoom).floor() as i32)
}

/// Four screen points one screen pixel apart near document pixel 100.
fn points(zoom: f64) -> std::ops::Range<i32> {
    let s0 = (100.0 * zoom).round() as i32;
    s0..s0 + 4
}

#[test]
fn the_square_reaches_the_measured_pixels_before_and_after_the_pointer() {
    for (zoom, before, after) in [(0.25, 30, 33), (0.5, 15, 16), (1.0, 7, 8), (2.0, 3, 4)] {
        for s in points(zoom) {
            let (xs, ys, p) = click(zoom, s);
            assert_eq!(xs, [p - before, p + after], "columns at {zoom} zoom, screen pixel {s}, Pencil pixel {p}");
            assert_eq!(ys, xs, "rows match columns at {zoom} zoom, screen pixel {s}");
        }
    }
}

#[test]
fn a_click_on_pixel_100_at_100_percent_erases_93_to_108() {
    let mut app = app();
    tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 100.0 }, Modifiers::NONE);
    assert_eq!(app.session.journal.last().map(|(id, _)| id.as_str()), Some("paint.pencil"));
    assert_eq!(erased_span(&app), ([93, 108], [93, 108]));
}

/// Where 16 screen pixels are not whole document pixels, the square's width follows the pointer's sub-pixel
/// position, and it always holds the Pencil pixel.
#[test]
fn the_width_follows_the_pointer_where_16_screen_pixels_are_not_whole_pixels() {
    let widths = |zoom: f64| {
        points(zoom)
            .map(|s| {
                let (xs, _, p) = click(zoom, s);
                assert!(xs[0] <= p && p <= xs[1], "the square at {zoom} zoom, screen pixel {s}, holds Pencil pixel {p}: {xs:?}");
                xs[1] - xs[0] + 1
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(widths(3.0), [5, 6].into(), "300 %");
    assert_eq!(widths(4.0), [4].into(), "400 %");
}

/// On a display scaled to 125 %, the square is 16 logical pixels: 20 document pixels at 100 % zoom and 10 at 200 %
/// (point zooms 0.8 and 1.6), wherever the pointer is.
#[test]
fn a_scaled_display_keeps_16_logical_pixels() {
    for (point_zoom, width) in [(0.8, 20), (1.6, 10)] {
        for s in points(point_zoom) {
            let (xs, ys, p) = click(point_zoom, s);
            assert_eq!((xs[1] - xs[0] + 1, ys[1] - ys[0] + 1), (width, width), "point zoom {point_zoom}, screen pixel {s}");
            assert!(xs[0] <= p && p <= xs[1], "point zoom {point_zoom}, screen pixel {s}: {xs:?} holds {p}");
        }
    }
}

/// Shows the document at `zoom`, once the first frames have fitted it to the window.
fn zoom_to(app: &mut PhotocraftApp, zoom: f32) {
    shown(app);
    app.ui.views[0].zoom = zoom;
    app.ui.views[0].clear_pending();
    shown(app);
    assert_eq!(app.current_zoom(), zoom);
}

/// The columns, rows and 1 px Pencil pixels of a Block click through the Eraser with the pointer's screen pixel
/// starting at document point `at` (both axes), in a view at `zoom` on a display scaled by `ppp`.
fn eraser_click(zoom: f32, ppp: f32, at: f64) -> ([i32; 2], [i32; 2], i32) {
    let mut app = app();
    shown(&mut app);
    app.canvas_tools.frames.as_mut().unwrap().pixels_per_point(ppp);
    zoom_to(&mut app, zoom);
    assert_eq!(app.canvas_ppp(), ppp, "the canvas is on the scaled display");
    tool_event(&mut app, ToolEvent::Down { x: at, y: at, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: at, y: at }, Modifiers::NONE);
    let (xs, ys) = erased_span(&app);
    (xs, ys, (at + 0.5 / f64::from(zoom)).floor() as i32)
}

/// #21054: at 33.33 %, from the zoom steps or typed, the square is 47 pixels, 23 on each side of the Pencil pixel,
/// wherever in a document pixel the view puts the pointer.
#[test]
fn a_click_at_33_percent_erases_23_pixels_on_each_side_of_the_pencil_pixel() {
    for zoom in [1.0 / 3.0, 0.3333] {
        for at in [100.0, 100.3, 100.7, 103.0] {
            let (xs, ys, p) = eraser_click(zoom, 1.0, at);
            assert_eq!(xs, [p - 23, p + 23], "columns at {zoom} zoom, pointer {at}, Pencil pixel {p}");
            assert_eq!(ys, xs, "rows at {zoom} zoom, pointer {at}");
        }
    }
}

/// #21054: at 66.67 % one screen pixel is 1.5 document pixels, so the measured width alternates between 23 and 24
/// from one screen pixel to the next, from 10 or 11 pixels before the Pencil pixel to 12 after it.
#[test]
fn a_click_at_67_percent_erases_23_or_24_pixels_by_the_pointer_position() {
    for zoom in [2.0 / 3.0, 0.6667] {
        for origin in [99.0, 99.1, 99.6] {
            let widths: Vec<i32> = (0..4)
                .map(|s| {
                    let at = origin + 1.5 * f64::from(s);
                    let (xs, ys, p) = eraser_click(zoom, 1.0, at);
                    assert_eq!(ys, xs, "rows at {zoom} zoom, pointer {at}");
                    assert!(xs[0] < p && p < xs[1], "the square at {zoom} zoom, pointer {at}, holds Pencil pixel {p}: {xs:?}");
                    xs[1] - xs[0] + 1
                })
                .collect();
            assert!(widths == [23, 24, 23, 24] || widths == [24, 23, 24, 23], "widths at {zoom} zoom from {origin}: {widths:?}");
        }
    }
}

/// A display scaled to 150 % has the same points per document pixel at 100 % and 50 % zoom as an unscaled one at
/// 66.67 % and 33.33 %. Its square keeps the measured 16 logical pixels there: 24 and 48 document pixels.
#[test]
fn a_display_scaled_to_150_percent_keeps_whole_logical_pixels() {
    for (zoom, width) in [(1.0, 24), (0.5, 48)] {
        for at in [100.0, 101.0] {
            let (xs, ys, _) = eraser_click(zoom, 1.5, at);
            assert_eq!((xs[1] - xs[0] + 1, ys[1] - ys[0] + 1), (width, width), "{zoom} zoom, pointer {at}");
        }
    }
}

/// Erase to History sends its Block through another command: it gets the same square and accepts the same parameters.
#[test]
fn erase_to_history_at_33_percent_covers_47_pixels() {
    let mut app = app();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    zoom_to(&mut app, 1.0 / 3.0);
    app.ui.tool_options.erase_to_history = true;
    let red = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let s = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone();
        (0..240).filter(|&x| s.rgba(x, 100)[0] == 1.0).count()
    };
    assert_eq!(red(&app), 240);
    tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 100.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 100.0 }, Modifiers::NONE);
    assert_eq!(app.session.journal.last().map(|(id, _)| id.as_str()), Some("paint.historyBrush"));
    assert_eq!(240 - red(&app), 47);
}
