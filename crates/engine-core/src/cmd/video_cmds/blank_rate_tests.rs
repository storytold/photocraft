//! The frame rate New Blank Video Layer gives a new timeline (#30668).

use serde_json::json;

use crate::Session;

const BLANK: &str = "layer.videoLayers.newBlankVideoLayer";

fn document(width: u32, height: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height})).unwrap();
    s
}

/// The timeline rate and the new layer's own rate, as stored (f32).
fn rates(s: &Session) -> (f32, f32) {
    let d = s.active().unwrap();
    let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
    (d.doc.timeline.as_ref().unwrap().fps, layer.video.as_ref().unwrap().fps)
}

#[test]
fn hd_document_gets_29_97_fps() {
    let mut s = document(1920, 1080);
    s.execute(BLANK, json!({})).unwrap();
    assert_eq!(rates(&s), (29.97, 29.97));
}

/// Other sizes are not measured and keep 30 fps. Passes on main too.
#[test]
fn other_sizes_keep_30_fps() {
    for (w, h) in [(400, 300), (1280, 720), (1080, 1920), (3840, 2160), (1920, 1081), (1, 1)] {
        let mut s = document(w, h);
        s.execute(BLANK, json!({})).unwrap();
        assert_eq!(rates(&s), (30.0, 30.0), "{w}x{h}");
    }
}

/// An existing timeline keeps its rate, and the layer takes it. Passes on main too.
#[test]
fn an_existing_timeline_keeps_its_rate() {
    for (w, h) in [(1920, 1080), (400, 300)] {
        let mut s = document(w, h);
        s.execute("timeline.create", json!({"duration": 12, "fps": 24.0})).unwrap();
        s.execute(BLANK, json!({})).unwrap();
        assert_eq!(rates(&s), (24.0, 24.0), "{w}x{h}");
    }
}
