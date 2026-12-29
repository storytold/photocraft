//! Hide Altered Video on a blank video layer: the layer has no footage, so it shows nothing (#30675).
use serde_json::json;

const TOGGLE: &str = "layer.videoLayers.showAlteredVideo";

/// The active layer's displayed content at one pixel; the last value is its alpha.
fn pixel(s: &crate::Session) -> Vec<f32> {
    let d = s.active().unwrap();
    let surface = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    surface.pixel(2, 2)
}

#[test]
fn hiding_altered_video_empties_a_blank_layer_and_keeps_its_paint() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.execute("timeline.create", json!({"duration": 2, "fps": 30})).unwrap();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    let painted = ["#00ff00", "#0000ff"].iter().enumerate().map(|(frame, colour)| {
        s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
        crate::tests::fill_active(&mut s, None, colour);
        pixel(&s)
    });
    let painted: Vec<_> = painted.collect();
    assert_ne!(painted[0], painted[1]);

    s.execute(TOGGLE, json!({})).unwrap();
    for frame in [1, 0, 1] {
        s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
        assert_eq!(pixel(&s).last(), Some(&0.0), "hidden, frame {frame}");
    }

    s.execute(TOGGLE, json!({})).unwrap();
    for frame in [1_usize, 0, 1] {
        s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
        assert_eq!(pixel(&s), painted[frame], "shown again, frame {frame}");
    }
}
