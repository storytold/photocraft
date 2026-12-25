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

        // A soft drag, so dabs overlap.
        let p: Value = json!({"points": [[8.0, 12.0], [16.0, 12.0]], "size": 10, "hardness": 0.3, "exposure": 50});
        s.execute(cmd, p.clone()).unwrap();
        let after = tones(&s.active().unwrap().doc);
        assert!(before.iter().zip(&after).all(|(b, a)| if burn { a < b } else { a > b }), "{cmd}: {before:?} -> {after:?}");

        // One targeted ink has a live stroke; it shows what the release commits.
        s.execute("channel.target", json!({"channel": {"alpha": 1}})).unwrap();
        let live = LiveDab::begin(&s, cmd, &p).unwrap().into_commit(&s).unwrap().surface;
        s.execute(cmd, p).unwrap();
        let doc = &s.active().unwrap().doc;
        let one = tones(doc);
        assert!(if burn { one[1] < after[1] } else { one[1] > after[1] }, "{cmd}: {after:?} -> {one:?}");
        assert_eq!((one[0], one[2]), (after[0], after[2]), "{cmd}: the other inks stay");
        let area = doc.bounds();
        assert_eq!(live.read_region(area), doc.channels[1].surface.read_region(area), "{cmd}: the live stroke is the commit");
    }
}
