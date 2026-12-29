//! #31785: Replace Footage adopts the frame rate the new footage supplies and leaves the timeline's alone.

use super::*;

#[test]
fn replacing_footage_adopts_only_a_supplied_rate_and_leaves_the_timeline_alone() {
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.gif");
    write_gif(clip.to_str().unwrap(), 8, 8, &[([255, 0, 0], 4), ([0, 255, 0], 4)]);
    let still = dir.path().join("still.gif");
    write_gif(still.to_str().unwrap(), 8, 8, &[([0, 0, 255], 0)]);
    let timed_still = dir.path().join("timed-still.gif");
    write_gif(timed_still.to_str().unwrap(), 8, 8, &[([0, 0, 255], 5)]);
    let png = dir.path().join("still.png");
    write_png(png.to_str().unwrap(), 8, 8, "#0000ff");

    let mut s = session();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    // A layer rate that differs from the timeline's and from every rate the footage below supplies.
    s.execute("layer.videoLayers.interpretFootage", json!({"fps": 12.0})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let rates = |s: &Session| {
        let doc = &s.active().unwrap().doc;
        (doc.layer(id).unwrap().video.as_ref().unwrap().fps, doc.timeline.as_ref().unwrap().fps)
    };
    let before = rates(&s);
    let count = frames(&s, id);
    s.execute("layer.videoLayers.replaceFootage", json!({"path":clip})).unwrap();
    assert_eq!(rates(&s), (25.0, before.1));
    assert_ne!(frames(&s, id), count);
    assert!(s.undo());
    assert_eq!(rates(&s), before);
    assert_eq!(frames(&s, id), count);
    assert!(s.redo());
    assert_eq!(rates(&s), (25.0, before.1));
    assert_eq!(frames(&s, id), 2);
    // Untimed stills (a zero-delay GIF's 10 fps is only a fallback, and a PNG has no rate) keep it.
    for untimed in [&still, &png] {
        s.execute("layer.videoLayers.replaceFootage", json!({"path":untimed})).unwrap();
        assert_eq!(rates(&s), (25.0, before.1));
        assert_eq!(frames(&s, id), 1);
        assert!(s.undo());
        assert_eq!(rates(&s), (25.0, before.1));
        assert_eq!(frames(&s, id), 2);
    }
    // A single frame with a stated delay is timed footage.
    s.execute("layer.videoLayers.replaceFootage", json!({"path":timed_still})).unwrap();
    assert_eq!(rates(&s), (20.0, before.1));
    assert_eq!(frames(&s, id), 1);
}
