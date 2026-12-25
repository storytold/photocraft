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

        // A soft drag, so dabs overlap. The canvas names the first ink while every ink is targeted; a script names none.
        let p: Value = json!({"points": [[8.0, 12.0], [16.0, 12.0]], "size": 10, "hardness": 0.3, "exposure": 50});
        let mut canvas = p.clone();
        canvas["target"] = json!({"channel": 0});
        let live = LiveDab::begin(&s, cmd, &canvas).unwrap().into_commit(&s).unwrap().surface;
        s.execute(cmd, p).unwrap();
        let doc = &s.active().unwrap().doc;
        let after = tones(doc);
        assert!(before.iter().zip(&after).all(|(b, a)| if burn { a < b } else { a > b }), "{cmd}: {before:?} -> {after:?}");
        let area = doc.bounds();
        assert_eq!(live.read_region(area), doc.channels[0].surface.read_region(area), "{cmd}: the live stroke of the first ink is the commit");
    }
}
