//! Insert Blank Frame keeps the length of the timeline (#30674).

use photocraft_doc::{Timeline, VideoData};
use serde_json::json;

use crate::Session;

const INSERT: &str = "layer.videoLayers.insertBlankFrame";
const DUPLICATE: &str = "layer.videoLayers.duplicateFrame";
const DELETE: &str = "layer.videoLayers.deleteFrame";
const FRAMES: usize = 5;

/// A blank video layer as long as the timeline, each frame painted in its own grey.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    s.execute("timeline.create", json!({"duration": FRAMES, "fps": 30})).unwrap();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    for (frame, colour) in ["#101010", "#303030", "#505050", "#707070", "#909090"].iter().enumerate() {
        go_to(&mut s, frame);
        crate::tests::fill_active(&mut s, None, colour);
    }
    // Moving the playhead stores the last fill in its frame.
    go_to(&mut s, 0);
    s
}

fn go_to(s: &mut Session, frame: usize) {
    s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
}

fn timeline(s: &Session) -> Timeline {
    s.active().unwrap().doc.timeline.clone().unwrap()
}

fn video(s: &Session) -> &VideoData {
    let state = s.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap().video.as_ref().unwrap()
}

/// One pixel of every frame of the clip, also of those past the timeline's end.
fn pixels(s: &Session) -> Vec<Vec<f32>> {
    video(s).frames.iter().map(|frame| frame.pixel(2, 2)).collect()
}

#[test]
fn inserting_keeps_the_frame_count_and_the_work_area() {
    for work_area in [None, Some((1, 3))] {
        let mut s = session();
        if let Some((start, end)) = work_area {
            s.execute("timeline.setProps", json!({"workStart": start, "workEnd": end})).unwrap();
        }
        let before = timeline(&s);
        for inserted in 1..=3 {
            s.execute(INSERT, json!({})).unwrap();
            let after = timeline(&s);
            assert_eq!((after.duration, after.work_start, after.work_end), (before.duration, before.work_start, before.work_end));
            assert_eq!(video(&s).frames.len(), FRAMES + inserted);
            assert_eq!(after.current, inserted, "on the blank frame");
        }
    }
}

#[test]
fn a_frame_pushed_past_the_end_comes_back() {
    let mut s = session();
    let before = pixels(&s);
    s.execute(INSERT, json!({})).unwrap();
    s.execute(INSERT, json!({})).unwrap();
    assert_eq!(pixels(&s)[3..], before[1..], "every painted frame is still in the clip");
    // The playhead is on the second blank frame, then on the first.
    s.execute(DELETE, json!({})).unwrap();
    assert_eq!(timeline(&s).duration, FRAMES, "deleting one of two leaves a frame past the end");
    go_to(&mut s, 1);
    s.execute(DELETE, json!({})).unwrap();
    assert_eq!((pixels(&s), timeline(&s).duration), (before, FRAMES));
}

#[test]
fn undo_restores_the_clip_and_the_timeline() {
    let mut s = session();
    let before = (pixels(&s), timeline(&s));
    s.execute(INSERT, json!({})).unwrap();
    assert!(s.undo());
    assert_eq!((pixels(&s), timeline(&s)), before);
}

/// The blank frame after the last one lies past the end, so the playhead stays on the last frame of the timeline.
#[test]
fn inserting_after_the_last_frame_keeps_the_playhead_in_the_timeline() {
    let mut s = session();
    go_to(&mut s, FRAMES - 1);
    let before = pixels(&s);
    s.execute(INSERT, json!({})).unwrap();
    assert_eq!((timeline(&s).current, timeline(&s).duration), (FRAMES - 1, FRAMES));
    assert_eq!(pixels(&s)[..FRAMES], before, "the frame shown is not the new one");
}

/// Passes without the fix too.
#[test]
fn duplicate_frame_still_lengthens_the_timeline() {
    let mut s = session();
    s.execute(DUPLICATE, json!({})).unwrap();
    assert_eq!((timeline(&s).duration, timeline(&s).work_end), (FRAMES + 1, FRAMES + 1));
}

/// Passes without the fix too: a clip may not end past the longest timeline.
#[test]
fn the_frame_limit_still_applies() {
    let limit = crate::timeline_cmds::MAX_DURATION;
    let mut s = session();
    s.edit("Move the clip to the limit", |doc, active| {
        doc.timeline.as_mut().unwrap().duration = limit;
        doc.timeline.as_mut().unwrap().current = limit - 1;
        doc.layer_mut(active.unwrap()).unwrap().video.as_mut().unwrap().start = limit - FRAMES;
        Ok(())
    })
    .unwrap();
    let error = s.execute(INSERT, json!({})).unwrap_err().to_string();
    assert!(error.contains("limited"), "{error}");
    assert_eq!(video(&s).frames.len(), FRAMES);
}

/// The clip already ends past the timeline, so its new footage does not push the end out.
#[test]
fn replaced_footage_plays_to_its_end() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["1.png", "2.png", "3.png", "4.png", "5.png", "6.png"] {
        super::tests::write_png(dir.path().join(name).to_str().unwrap(), 8, 8, "#0000ff");
    }
    let mut s = session();
    for _ in 0..2 {
        s.execute(INSERT, json!({})).unwrap();
    }
    assert_eq!((video(&s).frames.len(), timeline(&s).duration), (FRAMES + 2, FRAMES));
    s.execute("layer.videoLayers.replaceFootage", json!({"path": dir.path()})).unwrap();
    assert_eq!(video(&s).frames.len(), FRAMES + 1);
    assert_eq!((timeline(&s).duration, timeline(&s).work_end), (FRAMES + 1, FRAMES + 1));
}
