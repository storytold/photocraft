//! #26574: Shift on a corner handle of a user slice keeps the slice's ratio, as measured in the reference application:
//! the bottom-right handle of slice A [100,100,250,200] (150 x 100) dragged by (+60,+10) gives [100,100,265,210].
//! Edge handles and drags without Shift keep the plain resize.

use egui::Modifiers;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{move_to, press, release};
use crate::state::Tool;

/// A 600 x 400 document with user slice A selected, Slice Select on and snapping off.
fn app() -> (Box<PhotocraftApp>, u32) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    let a = app.run("slice.new", json!({"rect": [100, 100, 150, 100]})).unwrap();
    app.ui.slices.selected = a["number"].as_u64().map(|n| n as usize);
    app.ui.tool = Tool::SliceSelect;
    app.ui.extras.snap = false;
    (app, a["slice"].as_u64().unwrap() as u32)
}

/// Drags the handle at `from` by (+60,+10) with `mods` held throughout, and returns A's rectangle after.
fn drag(from: [f64; 2], mods: Modifiers) -> Rect {
    let (mut app, a) = app();
    let to = [from[0] + 60.0, from[1] + 10.0];
    press(&mut app, from, mods);
    move_to(&mut app, [from[0] + 30.0, from[1] + 5.0], mods);
    move_to(&mut app, to, mods);
    release(&mut app, to, mods);
    app.session.active().unwrap().doc.slices.get(a).unwrap().rect
}

fn near(a: i32, b: i32) -> bool {
    (a - b).abs() <= 1
}

#[test]
fn shift_on_the_bottom_right_corner_keeps_three_to_two_with_the_top_left_fixed() {
    let resized = drag([250.0, 200.0], Modifiers::SHIFT);
    assert_eq!((resized.x0, resized.y0), (100, 100), "the opposite corner stays: {resized:?}");
    assert!(near(resized.x1, 265) && near(resized.y1, 210), "{resized:?}");
    let (w, h) = (i64::from(resized.width()), i64::from(resized.height()));
    assert!((w * 2 - h * 3).abs() <= 3, "still 3 : 2: {resized:?}");
}

#[test]
fn without_shift_or_on_an_edge_the_resize_follows_the_pointer() {
    let plain = drag([250.0, 200.0], Modifiers::NONE);
    assert!((plain.x0, plain.y0) == (100, 100) && near(plain.x1, 310) && near(plain.y1, 210), "no Shift: {plain:?}");
    let edge = drag([250.0, 150.0], Modifiers::SHIFT);
    assert!((edge.x0, edge.y0, edge.y1) == (100, 100, 200) && near(edge.x1, 310), "the right edge with Shift: {edge:?}");
}
