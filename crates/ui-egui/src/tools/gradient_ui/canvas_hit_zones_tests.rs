//! #17496: the live gradient's parts take presses as far out as the reference application's, at 100 % zoom: the start
//! handle as today (about 10 px; the theme marker's reach), the end handle about 22 px, a colour stop not at an end about 22 px along and across the line,
//! the line a band of 7 px each side, and a midpoint in a diamond about 18 px off the line on the side facing the top
//! of the screen (left of a vertical line). Each zone is read from what a drag that starts there does to the gradient,
//! through the real canvas.

use egui::Modifiers;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::testing::{frame, move_to, press, release, window};
use crate::state::Tool;
use photocraft_doc::LayerId;
use photocraft_engine::gradient_fill_cmds as cmds;

/// An 800 × 600 document at 100 % zoom with a Gradient Fill layer drawn from `from` to `to`.
fn document(from: [f64; 2], to: [f64; 2]) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    window(&mut app, egui::vec2(1600.0, 1100.0));
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.run("view.actualPixels", json!({})).unwrap();
    app.ui.tool = Tool::Gradient;
    press(&mut app, from, Modifiers::NONE);
    release(&mut app, to, Modifiers::NONE);
    let layer = app.session.active().unwrap().active_layer.expect("the fill layer is active");
    (app, layer)
}

/// The reference's line: (100, 300) to (700, 300).
fn reference() -> (Box<PhotocraftApp>, LayerId) {
    document([100.0, 300.0], [700.0, 300.0])
}

fn get(app: &mut PhotocraftApp) -> Value {
    app.run(cmds::GET, json!({})).unwrap()
}

fn point(g: &Value, key: &str) -> [f64; 2] {
    [g[key][0].as_f64().unwrap(), g[key][1].as_f64().unwrap()]
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5
}

/// What a drag that started at a point did to the gradient.
#[derive(Debug, PartialEq)]
enum Took {
    /// The start jumped to the pointer, the end stayed.
    Start,
    /// The end jumped to the pointer, the start stayed.
    End,
    /// Both ends moved by the drag.
    Line,
    /// A colour stop moved along the line.
    Stop,
    /// A midpoint moved.
    Midpoint,
    /// The tool drew a new line from the press to the release.
    Redraw,
    /// Something else.
    Other(String),
}

/// Drags from `at` by `by` (document points; screen points at 100 %), reads what it took, then undoes it.
fn drag(app: &mut PhotocraftApp, at: [f64; 2], by: [f64; 2]) -> Took {
    let before = get(app);
    let to = [at[0] + by[0], at[1] + by[1]];
    press(app, at, Modifiers::NONE);
    move_to(app, [at[0] + by[0] / 2.0, at[1] + by[1] / 2.0], Modifiers::NONE);
    move_to(app, to, Modifiers::NONE);
    release(app, to, Modifiers::NONE);
    for _ in 0..60 {
        frame(app);
    }
    let after = get(app);
    let (b0, b1, a0, a1) = (point(&before, "from"), point(&before, "to"), point(&after, "from"), point(&after, "to"));
    let took = if near(a0, at) && near(a1, to) {
        Took::Redraw
    } else if near(a0, to) && near(a1, b1) {
        Took::Start
    } else if near(a1, to) && near(a0, b0) {
        Took::End
    } else if near(a0, [b0[0] + by[0], b0[1] + by[1]]) && near(a1, [b1[0] + by[0], b1[1] + by[1]]) {
        Took::Line
    } else if after["midpoints"] != before["midpoints"] && after["stops"] == before["stops"] {
        Took::Midpoint
    } else if after["stops"] != before["stops"] {
        Took::Stop
    } else {
        Took::Other(format!("{before} -> {after}"))
    };
    if after != before {
        app.run("history.undo", json!({})).unwrap();
        assert_eq!(get(app), before, "undo restores the gradient");
    }
    took
}

#[test]
fn the_end_handle_reaches_about_22_px_and_the_start_keeps_its_reach() {
    let (mut app, _) = reference();
    // Straight below the handles, where no other part of the line reaches.
    assert_eq!(drag(&mut app, [700.0, 321.0], [0.0, 40.0]), Took::End, "21 px below the end");
    assert_eq!(drag(&mut app, [721.0, 300.0], [0.0, 40.0]), Took::End, "21 px past the end");
    assert_eq!(drag(&mut app, [700.0, 326.0], [0.0, 40.0]), Took::Redraw, "26 px below the end");
    assert_eq!(drag(&mut app, [100.0, 291.0], [0.0, -40.0]), Took::Start, "9 px above the start");
    assert_ne!(drag(&mut app, [100.0, 283.0], [0.0, -40.0]), Took::Start, "17 px above the start");
}

#[test]
fn a_colour_stop_reaches_about_22_px_along_and_across_the_line() {
    let (mut app, _) = reference();
    // A third stop at 50 %, added by a click 15 px below the line (#17497).
    press(&mut app, [400.0, 315.0], Modifiers::NONE);
    release(&mut app, [400.0, 315.0], Modifiers::NONE);
    for _ in 0..60 {
        frame(&mut app);
    }
    assert_eq!(get(&mut app)["stops"].as_array().map(Vec::len), Some(3), "the click added the stop");
    for (at, what) in [([400.0, 279.0], "21 px above"), ([400.0, 321.0], "21 px below"), ([421.0, 300.0], "21 px along")] {
        assert_eq!(drag(&mut app, at, [-30.0, 0.0]), Took::Stop, "{what} the stop");
    }
    assert_eq!(drag(&mut app, [400.0, 330.0], [0.0, 40.0]), Took::Redraw, "30 px below the stop");
}

#[test]
fn the_line_band_reaches_7_px_each_side() {
    let (mut app, _) = reference();
    // A quarter of the way along: away from the handles and the midpoint at half.
    assert_eq!(drag(&mut app, [250.0, 306.0], [10.0, 20.0]), Took::Line, "6 px below the line");
    assert_eq!(drag(&mut app, [250.0, 294.0], [10.0, 20.0]), Took::Line, "6 px above the line");
    assert_ne!(drag(&mut app, [250.0, 310.0], [10.0, 20.0]), Took::Line, "10 px below the line");
}

#[test]
fn a_midpoint_is_taken_in_a_diamond_about_18_px_off_the_line_on_the_side_facing_the_top() {
    // Horizontal left to right and right to left: above the line. The midpoint of two stops sits half-way.
    for (from, to) in [([100.0, 300.0], [700.0, 300.0]), ([700.0, 300.0], [100.0, 300.0])] {
        let (mut app, _) = document(from, to);
        assert_eq!(drag(&mut app, [400.0, 282.0], [-60.0, 0.0]), Took::Midpoint, "18 px above the {from:?}-{to:?} line");
        assert_eq!(drag(&mut app, [400.0, 300.0], [-60.0, 20.0]), Took::Line, "on the {from:?}-{to:?} line at its midpoint");
        assert_ne!(drag(&mut app, [400.0, 318.0], [-60.0, 0.0]), Took::Midpoint, "18 px below the {from:?}-{to:?} line");
    }
    // Vertical, top to bottom: left of the line.
    let (mut app, _) = document([400.0, 100.0], [400.0, 500.0]);
    assert_eq!(drag(&mut app, [382.0, 300.0], [0.0, -60.0]), Took::Midpoint, "18 px left of the vertical line");
    assert_ne!(drag(&mut app, [418.0, 300.0], [0.0, -60.0]), Took::Midpoint, "18 px right of the vertical line");
    // 45 degrees, top left to bottom right: upper right of the line.
    let (mut app, _) = document([200.0, 100.0], [600.0, 500.0]);
    assert_eq!(drag(&mut app, [413.0, 287.0], [-40.0, -40.0]), Took::Midpoint, "upper right of the 45 degree line");
    assert_ne!(drag(&mut app, [387.0, 313.0], [-40.0, -40.0]), Took::Midpoint, "lower left of the 45 degree line");
}
