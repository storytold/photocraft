//! #17699: the Eraser in Pencil mode (and the Pencil) keeps the tip's Hardness for the measured
//! rim: one click of a 50 px tip in an 8-bit RGB document erases 1976 pixels at hardness 100 and
//! 1960 at hardness 0, as the reference application does.

use serde_json::json;

use crate::Session;

fn erased_by_click(hardness: f64) -> usize {
    let mut s: Session = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 200, "background": "transparent"})).unwrap();
    s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    s.execute("tools.setBrush", json!({"brush": {"size": 50, "hardness": hardness}})).unwrap();
    s.execute("paint.pencil", json!({"erase": true, "points": [[100.3, 100.3]]})).unwrap();
    let layer = crate::active_layer_of(&s).unwrap().surface().unwrap();
    (0..200).flat_map(|y| (0..200).map(move |x| (x, y))).filter(|&(x, y)| layer.rgba(x, y)[3] < 1.0).count()
}

#[test]
fn pencil_mode_eraser_takes_the_tip_hardness() {
    assert_eq!(erased_by_click(1.0), 1976);
    assert_eq!(erased_by_click(0.0), 1960);
}

#[test]
fn erase_to_history_keeps_the_hard_rim_with_a_soft_tip() {
    let mut s: Session = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 200, "background": "transparent"})).unwrap();
    s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    // The options bar sends the hardness with the stroke; History row 1 is the blue fill.
    let p = json!({"points": [[100.3, 100.3]], "size": 50, "hardness": 0, "eraseToHistory": true, "pencil": true, "state": 1});
    s.execute("paint.historyBrush", p).unwrap();
    let layer = crate::active_layer_of(&s).unwrap().surface().unwrap();
    let restored = (0..200).flat_map(|y| (0..200).map(move |x| (x, y))).filter(|&(x, y)| layer.rgba(x, y)[2] > 0.5).count();
    assert_eq!(restored, 1976);
}
