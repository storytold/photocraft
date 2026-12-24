//! Edit › Fill on a layer mask or an alpha channel refuses the colour-only blend modes, Behind, Clear and Preserve
//! Transparency (#27910), as on the Quick Mask (#17489). The target and the history stay as they were; other modes,
//! History contents and the Preserve fill keys still fill it.

use crate::Session;
use serde_json::{Value, json};

const REFUSED_MODES: [&str; 8] = ["hue", "saturation", "color", "luminosity", "darkerColor", "lighterColor", "behind", "clear"];

/// The Channels panel targets under test, and the `target` param that names each.
fn targets() -> [(&'static str, Value); 2] {
    [("mask", json!("mask")), ("alpha", json!({"channel": 0}))]
}

/// An RGB document with a pixel layer whose mask, or a new alpha channel, is targeted in the Channels panel and
/// filled 50 % grey.
fn session(target: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12, "background": "transparent"})).unwrap();
    if target == "mask" {
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    } else {
        s.execute("channel.new", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    }
    s.execute("edit.fill", json!({"contents": "gray"})).unwrap();
    s
}

fn plane(s: &Session, target: &str) -> Vec<f32> {
    let st = s.active().unwrap();
    let surface = if target == "mask" { &st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface } else { &st.doc.channels[0].surface };
    surface.read_region(st.doc.bounds())
}

fn history_len(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn refused_options_leave_the_target_and_the_history_unchanged() {
    let mut cases: Vec<Value> = REFUSED_MODES.iter().map(|m| json!({"contents": "black", "mode": m})).collect();
    cases.push(json!({"contents": "black", "preserveTransparency": true}));
    for (name, target) in targets() {
        let mut s = session(name);
        let (before, steps) = (plane(&s, name), history_len(&s));
        for params in &cases {
            let mut named = params.clone();
            named["target"] = target.clone();
            // The Channels panel's target (filled in by the session) and an explicit one.
            for p in [params.clone(), named] {
                assert!(s.execute("edit.fill", p.clone()).is_err(), "{name} {p}: refused");
                assert!(plane(&s, name) == before, "{name} {p}: the target is unchanged");
                assert_eq!(history_len(&s), steps, "{name} {p}: no history state");
            }
        }
    }
}

#[test]
fn other_options_and_the_preserve_fill_keys_still_fill() {
    for (name, _) in targets() {
        for (id, params) in [
            ("edit.fill", json!({"contents": "black", "mode": "multiply"})),
            ("edit.fill", json!({"contents": "black", "preserveTransparency": false})),
            ("edit.fillForegroundPreserve", json!({})),
            ("edit.fillBackgroundPreserve", json!({})),
        ] {
            let mut s = session(name);
            s.tools.foreground = [0.0, 0.0, 0.0, 1.0];
            s.tools.background = [0.0, 0.0, 0.0, 1.0];
            let before = plane(&s, name);
            s.execute(id, params.clone()).unwrap_or_else(|e| panic!("{name} {id} {params}: {e}"));
            assert!(plane(&s, name) != before, "{name} {id} {params}: the target changed");
        }
        let mut s = session(name);
        s.execute("edit.fill", json!({"contents": "black"})).unwrap();
        s.execute("edit.fill", json!({"contents": "history", "state": history_len(&s) - 1})).unwrap_or_else(|e| panic!("{name} history: {e}"));
    }
}

/// A refusal comes after the moved piece of a mask dropped, so the drop is taken back with it.
#[test]
fn a_refused_fill_leaves_a_floating_mask_piece_floating() {
    for (id, params) in [
        ("edit.fill", json!({"contents": "black", "target": "mask", "mode": "hue"})),
        ("edit.fillHistory", json!({"target": "mask", "preserveTransparency": true})),
        ("edit.fillForeground", json!({"target": "mask", "mode": "hue"})),
    ] {
        let mut s = session("mask");
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
        s.execute("select.float", json!({"dx": 3, "dy": 0, "target": "mask"})).unwrap();
        let (before, steps) = (plane(&s, "mask"), history_len(&s));
        assert!(s.execute(id, params).is_err(), "{id}: refused");
        assert!(s.active().unwrap().floating.is_some(), "{id}: the piece still floats");
        assert!(plane(&s, "mask") == before, "{id}: the mask is unchanged");
        assert_eq!(history_len(&s), steps, "{id}: no history state");
    }
}
