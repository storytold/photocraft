//! Retouch strokes carry no pen data: their points must not claim a reported tilt, or a Pen Tilt
//! size control with minimum 0 would shrink every dab to nothing (#16714).

use super::*;

#[test]
fn retouch_points_report_no_tilt() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "depth": 8, "mode": "rgb"})).unwrap();
    for cmd in ["paint.cloneStamp", "paint.blur", "paint.dodge"] {
        let (stroke, _) = parse_brush(&s, &json!({"points": [[5, 5], [9, 9, 0.5]]}), cmd).unwrap();
        assert!(stroke.points.iter().all(|p| !p.tilt_present), "{cmd}: no pen, so no tilt reading");
    }
}
