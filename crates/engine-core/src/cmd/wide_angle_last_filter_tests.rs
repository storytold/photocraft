//! #27521: repeat the constrained warp on the current layer, using the original settings.

use super::*;

const LAST: &str = "filter.lastFilter";

fn picture() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(8, 6, 48, 36)), "#e04400");
    s
}

fn settings() -> Value {
    json!({
        "model": "fisheye", "focalLength": 15, "cropFactor": 1.5, "scale": 90,
        "constraints": [{"a": [8, 10], "b": [55, 15], "orientation": "horizontal"}]
    })
}

fn pixels(s: &Session, id: LayerId) -> Surface {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().clone()
}

#[test]
fn repeat_warps_the_active_layer_like_a_direct_run() {
    for switch in [false, true] {
        let mut s = picture();
        if switch {
            s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        }
        let first = s.active().unwrap().active_layer.unwrap();
        let mut params = settings();
        params["layer"] = json!(first.0);
        s.execute(WIDE, params).unwrap();
        let original = pixels(&s, first);
        if switch {
            s.execute("layer.new.layer", json!({})).unwrap();
            crate::tests::fill_active(&mut s, Some(Rect::new(10, 8, 54, 25)), "#007766");
        }
        let target = s.active().unwrap().active_layer.unwrap();
        let before = pixels(&s, target);
        let steps = s.active().unwrap().history.past_len();
        assert!(s.is_enabled(LAST));
        s.execute(LAST, json!({})).unwrap();
        let after = pixels(&s, target);
        assert_ne!(after, before);
        if switch {
            assert_eq!(pixels(&s, first), original);
        }
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Adaptive Wide Angle"));
        assert!(s.undo());
        s.execute(WIDE, settings()).unwrap();
        assert_eq!(after, pixels(&s, target));
    }
}

#[test]
fn repeat_respects_the_mask_and_channel_refusal() {
    let mut s = picture();
    s.execute(WIDE, settings()).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.new", json!({"fill": "black"})).unwrap();
    for channel in [json!("mask"), json!(0)] {
        s.execute("channel.target", json!({"channel": channel})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.past_len();
        assert!(!s.is_enabled(LAST));
        assert_eq!(s.disabled_reason(LAST), s.disabled_reason(WIDE));
        assert!(s.execute(LAST, json!({})).is_err());
        assert_eq!(s.active().unwrap().doc, before);
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}
