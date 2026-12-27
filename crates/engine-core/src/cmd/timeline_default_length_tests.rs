//! #32228: a new timeline is 150 frames at 30 fps (5 seconds), with the work area over the full length and the
//! playhead at 0; an explicit `duration` or `fps` is used as given.

use serde_json::json;

#[test]
fn a_new_timeline_lasts_five_seconds_unless_told_otherwise() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let t = &s.execute("timeline.create", json!({})).unwrap()["timeline"];
    assert_eq!((t["duration"].as_u64(), t["fps"].as_f64()), (Some(150), Some(30.0)), "{t}");
    assert_eq!((t["workStart"].as_u64(), t["workEnd"].as_u64(), t["current"].as_u64()), (Some(0), Some(150), Some(0)), "{t}");

    let t = &s.execute("timeline.create", json!({"duration": 48, "fps": 24.0})).unwrap()["timeline"];
    assert_eq!((t["duration"].as_u64(), t["fps"].as_f64()), (Some(48), Some(24.0)), "{t}");
}
