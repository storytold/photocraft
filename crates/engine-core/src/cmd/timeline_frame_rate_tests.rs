//! #32231: a new timeline frame rate keeps the timeline's length in seconds, as one History state;
//! the frame count follows the rate.

use serde_json::{Value, json};

use crate::Session;

/// A document with a 150-frame, 30 fps timeline: 5 seconds.
fn five_seconds() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("timeline.create", json!({"duration": 150, "fps": 30.0})).unwrap();
    s
}

/// The timeline as (fps, duration, workStart, workEnd).
fn props(s: &mut Session) -> (f64, u64, u64, u64) {
    let t = s.execute("timeline.info", json!({})).unwrap()["timeline"].clone();
    let n = |k| t[k].as_u64().unwrap();
    (t["fps"].as_f64().unwrap(), n("duration"), n("workStart"), n("workEnd"))
}

/// Runs `timeline.setProps` and returns the History states it added.
fn added(s: &mut Session, p: Value) -> Vec<String> {
    let before = s.active().unwrap().history.entries().len();
    s.execute("timeline.setProps", p.clone()).unwrap_or_else(|e| panic!("{p}: {e}"));
    s.active().unwrap().history.entries()[before..].to_vec()
}

#[test]
fn a_new_frame_rate_keeps_the_length_in_seconds() {
    let mut s = five_seconds();
    let states = added(&mut s, json!({"fps": 24.0}));
    assert_eq!(props(&mut s), (24.0, 120, 0, 120), "still 5 seconds, now at 24 fps");
    assert_eq!(states, ["Set Timeline Frame Rate"]);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(props(&mut s), (30.0, 150, 0, 150), "Undo restores the rate, the length and the work area");
}

#[test]
fn a_locked_bottom_video_layer_keeps_the_frame_count() {
    let mut s = five_seconds();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    // Moved to the bottom with transparency and position locked, the layer has the Background's
    // traits, so the track list leaves it out; its frames must still stay in reach.
    let st = s.active_mut().unwrap();
    let mut doc = (*st.doc).clone();
    let at = doc.layers.iter().position(|l| l.video.is_some()).unwrap();
    let mut video = doc.layers.remove(at);
    video.locks.transparency = true;
    video.locks.position = true;
    doc.layers.insert(0, video);
    *st.doc_mut() = std::sync::Arc::new(doc);
    assert!(s.active().unwrap().doc.background().is_some_and(|b| b.video.is_some()), "the video layer is taken for the Background");
    s.execute("timeline.setProps", json!({"fps": 24.0})).unwrap();
    assert_eq!(props(&mut s), (24.0, 150, 0, 150), "the frame count stays");
}

#[test]
fn the_current_frame_rate_alone_changes_nothing() {
    let mut s = five_seconds();
    s.execute("timeline.setProps", json!({"workEnd": 60})).unwrap();
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    // A loaded work area past the end would be clamped by any mutation.
    let mut doc = (*st.doc).clone();
    doc.timeline.as_mut().unwrap().work_end = 400;
    *st.doc_mut() = std::sync::Arc::new(doc);
    let before = s.active().unwrap();
    let (revision, timeline, dirty) = (before.revision, before.doc.timeline.clone(), before.is_dirty());
    assert!(added(&mut s, json!({"fps": 30.0})).is_empty());
    let after = s.active().unwrap();
    assert_eq!((after.revision, after.doc.timeline.clone(), after.is_dirty()), (revision, timeline, dirty));
}

#[test]
fn only_a_new_frame_rate_reframes_the_timeline() {
    let mut s = five_seconds();
    assert!(added(&mut s, json!({"fps": 30.0})).is_empty(), "the rate it already has changes nothing");
    assert_eq!(props(&mut s), (30.0, 150, 0, 150));
    assert_eq!(added(&mut s, json!({"fps": 24.0, "duration": 60})), ["Set Timeline Frame Rate"]);
    assert_eq!(props(&mut s), (24.0, 60, 0, 60), "`duration` in the same call is the frame count");
    assert!(added(&mut s, json!({"duration": 90, "workEnd": 45})).is_empty(), "a length or work area change is no state");
    assert_eq!(props(&mut s), (24.0, 90, 0, 45));
    s.execute("timeline.setProps", json!({"fps": 48.0})).unwrap();
    assert_eq!(props(&mut s), (48.0, 180, 0, 45), "a work area narrowed at its end keeps its frames");
    s.execute("timeline.setProps", json!({"workStart": 30, "workEnd": 180})).unwrap();
    s.execute("timeline.setProps", json!({"fps": 96.0})).unwrap();
    assert_eq!(props(&mut s), (96.0, 360, 30, 180), "so does one narrowed at its start");
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    assert_eq!(props(&mut s), (96.0, 480, 30, 180), "five seconds of blank footage at 96 fps");
    s.execute("timeline.setProps", json!({"fps": 24.0})).unwrap();
    assert_eq!(props(&mut s), (24.0, 480, 30, 180), "a video layer's frames all stay in reach");
}

/// A rate whose frame count would pass the limit is refused with nothing changed, not cut short.
#[test]
fn a_rate_that_pushes_the_length_past_the_frame_limit_is_refused() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("timeline.create", json!({"duration": 9_000, "fps": 30.0})).unwrap();
    let before = (props(&mut s), s.active().unwrap().history.entries().len());
    let e = s.execute("timeline.setProps", json!({"fps": 5000.0})).expect_err("1,500,000 frames are too many");
    assert!(matches!(e, crate::EngineError::BadParams { .. }), "{e}");
    assert!(e.to_string().contains("seconds"), "names the longest length: {e}");
    assert_eq!((props(&mut s), s.active().unwrap().history.entries().len()), before, "nothing changes");
    // A shorter timeline, or an explicit `duration`, still takes the rate.
    s.execute("timeline.setProps", json!({"fps": 5000.0, "duration": 1_000})).unwrap();
    assert_eq!(props(&mut s).0, 5000.0);
    s.execute("timeline.setProps", json!({"fps": 30.0})).unwrap();
    assert_eq!(props(&mut s).1, 6);
}
