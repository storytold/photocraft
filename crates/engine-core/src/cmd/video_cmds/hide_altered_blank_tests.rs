//! Hide Altered Video on a blank video layer: the layer has no footage, so it shows nothing (#30675).
use serde_json::json;

const TOGGLE: &str = "layer.videoLayers.showAlteredVideo";

/// The alpha of the active layer's displayed content at one pixel.
fn alpha(s: &crate::Session) -> f32 {
    let d = s.active().unwrap();
    let surface = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    surface.pixel(2, 2).last().copied().unwrap()
}

#[test]
fn hiding_altered_video_empties_a_blank_layer_and_keeps_its_paint() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.execute("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    s.execute("layer.videoLayers.insertBlankFrame", json!({})).unwrap();
    for frame in [0, 1] {
        s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
        crate::tests::fill_active(&mut s, None, "#00ff00");
    }

    s.execute(TOGGLE, json!({})).unwrap();
    for frame in [1, 0, 1] {
        s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
        assert_eq!(alpha(&s), 0.0, "hidden, frame {frame}");
    }

    s.execute(TOGGLE, json!({})).unwrap();
    for frame in [1, 0, 1] {
        s.execute("timeline.setFrame", json!({"frame": frame})).unwrap();
        assert_eq!(alpha(&s), 1.0, "shown again, frame {frame}");
    }
}
