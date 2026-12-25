//! #33245: a Multichannel ink stores ink density, and Burn darkens the picture there (more ink) while Dodge lightens
//! it, in every ink and in the live preview.

use super::LiveDab;
use crate::Session;
use serde_json::{Value, json};

/// The tone (0 = full ink, 1 = paper) of every ink at the centre.
fn tones(doc: &photocraft_doc::Document) -> Vec<f32> {
    doc.channels.iter().filter(|c| c.spot.is_some()).map(|c| 1.0 - c.surface.rgba(12, 12)[0]).collect()
}

#[test]
fn burn_darkens_and_dodge_lightens_every_ink() {
    for (cmd, burn) in [("paint.burn", true), ("paint.dodge", false)] {
        let mut s: Session = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 24, "depth": 8, "mode": "rgb", "background": "white"})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#c89678"})).unwrap();
        s.execute("image.mode.multichannel", json!({})).unwrap();
        let before = tones(&s.active().unwrap().doc);
        assert!(before.len() == 3 && before.iter().all(|v| (0.05..0.95).contains(v)), "{before:?}");

        // The canvas names the first ink while every ink is targeted.
        let p: Value = json!({"points": [[12.0, 12.0]], "size": 10, "hardness": 1.0, "exposure": 50, "target": {"channel": 0}});
        let live = tones(&LiveDab::begin(&s, cmd, &p).unwrap().doc);
        s.execute(cmd, p).unwrap();
        let after = tones(&s.active().unwrap().doc);
        assert!(before.iter().zip(&after).all(|(b, a)| if burn { a < b } else { a > b }), "{cmd}: {before:?} -> {after:?}");
        assert_eq!(live[0], after[0], "{cmd}: the preview of the first ink is what the release commits");
    }
}
