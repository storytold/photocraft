//! The Eraser's Block mode with Erase to History ignores Smoothing, as its plain erase does (#28496).

use photocraft_geom::Rect;
use serde_json::{Value, json};

const CANVAS: Rect = Rect::new(0, 0, 400, 300);

/// Which pixels a drag from 100,100 to 300,200 changes on a red layer whose source state is blue.
/// Every changed pixel is the source's blue, or empty for a plain erase.
fn changed_by_drag(command: &str, mode: &Value, smoothing: Value) -> Vec<bool> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": CANVAS.width(), "height": CANVAS.height(), "background": "transparent"})).unwrap();
    s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("tools.setBrush", json!({"brush": {"smoothing": smoothing}})).unwrap();
    let mut stroke = json!({"size": 13, "hardness": 100, "zoom": 1, "points": [[100, 100], [150, 125], [200, 150], [250, 175], [300, 200]]});
    stroke.as_object_mut().unwrap().extend(mode.as_object().unwrap().clone());
    s.execute(command, stroke).unwrap();
    let surface = crate::active_layer_of(&s).unwrap().surface().unwrap();
    surface.read_region(CANVAS).as_chunks::<4>().0.iter().map(|px| *px != [1.0, 0.0, 0.0, 1.0]).collect()
}

fn at(mask: &[bool], x: i32, y: i32) -> bool {
    mask[(y * CANVAS.width() as i32 + x) as usize]
}

#[test]
fn block_erase_to_history_restores_what_the_plain_block_erases_at_any_smoothing() {
    let off = json!({"enabled": true, "amount": 0.0, "pulledString": false});
    let erased = changed_by_drag("paint.pencil", &json!({"erase": true, "block": true}), off);
    assert!(at(&erased, 300, 200), "the plain block covers the release point");
    for amount in [0.0, 0.5, 1.0] {
        for pulled_string in [false, true] {
            let smoothing = json!({"enabled": true, "amount": amount, "pulledString": pulled_string});
            let restored = changed_by_drag("paint.historyBrush", &json!({"eraseToHistory": true, "block": true, "state": 1}), smoothing);
            assert!(restored == erased, "the same pixels at {amount}, pulled string {pulled_string}");
        }
    }
}

#[test]
fn the_other_history_strokes_are_still_smoothed() {
    for mode in [json!({"eraseToHistory": true, "state": 1}), json!({"eraseToHistory": true, "pencil": true, "state": 1}), json!({"state": 1})] {
        let reaches_release = |amount: f32| {
            let smoothing = json!({"enabled": true, "amount": amount, "pulledString": true});
            at(&changed_by_drag("paint.historyBrush", &mode, smoothing), 300, 200)
        };
        assert!(reaches_release(0.0), "{mode}: unsmoothed, the stroke reaches the release point");
        assert!(!reaches_release(1.0), "{mode}: the pulled string holds the stroke back");
    }
}
