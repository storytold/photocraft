//! A blank video layer starts with five seconds to paint, or a longer existing timeline (#30667).

use super::*;

const BLANK: &str = "layer.videoLayers.newBlankVideoLayer";

#[test]
fn a_short_timeline_with_an_extreme_stored_rate_reports_the_layer_limit() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8,"height":6})).unwrap();
    s.edit("Imported rate", |doc, _| {
        doc.timeline = Some(Timeline::new(3, f32::MAX));
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.timeline.clone();
    let message = s.execute(BLANK, json!({})).unwrap_err().to_string();
    assert!(message.contains("video layer") && !message.contains("timeline is"), "{message}");
    assert_eq!(s.active().unwrap().doc.timeline, before);
}

#[test]
fn the_blank_stack_and_timeline_grow_together_and_undo_together() {
    for (fps, duration, end, expected) in [(30.0, 0, 0, 150), (30.0, 30, 30, 150), (23.976, 24, 12, 120), (24.0, 200, 183, 200)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
        if duration > 0 {
            s.execute("timeline.create", json!({"fps":fps,"duration":duration})).unwrap();
            s.execute("timeline.setProps", json!({"workStart":2,"workEnd":end})).unwrap();
            s.execute("timeline.setFrame", json!({"frame":5})).unwrap();
        }
        let before = s.active().unwrap().doc.timeline.clone();
        let steps = s.active().unwrap().history.past_len();
        s.execute(BLANK, json!({})).unwrap();
        let st = s.active().unwrap();
        let id = st.active_layer.unwrap();
        let video = st.doc.layer(id).unwrap().video.as_ref().unwrap();
        let t = st.doc.timeline.as_ref().unwrap();
        assert_eq!(video.frames.len(), expected);
        assert_eq!(video.frames.len(), t.duration);
        assert_eq!(video.fps, t.fps);
        assert_eq!(t.current, before.as_ref().map_or(0, |old| old.current));
        assert_eq!(t.work_start, before.as_ref().map_or(0, |old| old.work_start));
        assert_eq!(t.work_end, if end == duration { expected } else { end });
        assert_eq!(st.history.past_len(), steps + 1);
        s.undo();
        let doc = &s.active().unwrap().doc;
        assert!(doc.layer(id).is_none());
        assert_eq!(doc.timeline, before);
    }
}

#[test]
fn a_loaded_timeline_over_the_limit_is_refused_before_allocating_the_stack() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    s.edit("Loaded timeline", |doc, _| {
        doc.timeline = Some(Timeline::new(crate::timeline_cmds::MAX_DURATION + 1, 30.0));
        Ok(())
    })
    .unwrap();
    let revision = s.active().unwrap().revision;
    assert!(s.execute(BLANK, json!({})).is_err());
    assert_eq!(s.active().unwrap().revision, revision);
}
