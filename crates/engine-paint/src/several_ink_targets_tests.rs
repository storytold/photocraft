//! Painting and filling several inks, spot channels and alpha channels targeted together (#28470).
use serde_json::{Value, json};

use crate::Session;

/// An RGB document with the spot channel "Ink" without ink and the white "Alpha 1".
fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.execute("channel.newSpot", json!({"name": "Ink", "color": "#ff0000"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    s
}

fn target(s: &mut Session, first: Value, second: Value) {
    s.execute("channel.target", json!({"channel": first})).unwrap();
    s.execute("channel.target", json!({"channel": second, "extend": true})).unwrap();
}

/// The 8-bit levels of every spot and alpha channel in the middle: 0 is full ink.
fn levels(s: &Session) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    let level = |c: &photocraft_doc::AlphaChannel| {
        let v = c.surface.sample_channel(4, 4, 0);
        (if c.spot.is_some() { 1.0 - v } else { v }) * 255.0
    };
    doc.channels.iter().map(|c| level(c).round()).collect()
}

fn image(s: &Session) -> [f32; 3] {
    let doc = &s.active().unwrap().doc;
    [0, 1, 2].map(|c| (doc.layers[0].surface().unwrap().sample_channel(4, 4, c) * 255.0).round())
}

#[test]
fn a_brush_click_paints_each_targeted_channel_in_one_step() {
    let mut s = document();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    // Cyan, Magenta, Yellow, Ink, Alpha 1.
    for (first, second) in [(0, 2), (0, 4), (3, 4)] {
        target(&mut s, json!({"alpha": first}), json!({"alpha": second}));
        let (before, steps) = (levels(&s), s.active().unwrap().history.past_len());
        // The canvas names the first of the channels.
        let click = json!({"points": [[4, 4]], "size": 6, "hardness": 1.0, "color": "#000000", "target": {"channel": first}});
        let live = super::LiveStroke::begin(&s, &click).unwrap();
        s.execute("paint.stroke", click).unwrap();
        let want: Vec<_> = before.iter().enumerate().map(|(i, v)| if i == first || i == second { 0.0 } else { *v }).collect();
        assert_eq!(levels(&s), want);
        for (shown, painted) in live.doc.channels.iter().zip(&s.active().unwrap().doc.channels) {
            assert_eq!(shown.surface.sample_channel(4, 4, 0), painted.surface.sample_channel(4, 4, 0), "the live stroke shows {}", shown.name);
        }
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
        assert!(s.active().unwrap().channel_view.several_alphas().is_some(), "still targeted");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(levels(&s), before);
    }
}

/// Black, White and 50% Gray reach every target; the foreground goes to the image and the channel takes black.
#[test]
fn a_fill_writes_the_colour_channels_and_the_spot_channel() {
    let mut s = document();
    target(&mut s, json!("composite"), json!({"alpha": 0}));
    for (contents, level) in [("black", 0.0), ("white", 255.0), ("gray", 128.0)] {
        let steps = s.active().unwrap().history.past_len();
        s.execute("edit.fill", json!({"contents": contents, "target": "pixels"})).unwrap();
        assert_eq!((image(&s), levels(&s)), ([level; 3], vec![level, 255.0]), "{contents}");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    }
    s.execute("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    for (id, params) in [("edit.fillForeground", json!({})), ("paint.bucket", json!({"x": 4, "y": 4, "color": "#ff0000"}))] {
        s.execute("edit.fill", json!({"contents": "white"})).unwrap();
        s.execute(id, params).unwrap();
        assert_eq!((image(&s), levels(&s)), ([255.0, 0.0, 0.0], vec![0.0, 255.0]), "{id}");
    }
    target(&mut s, json!({"alpha": 0}), json!("red"));
    s.execute("edit.fill", json!({"contents": "white"})).unwrap();
    assert_eq!((image(&s), levels(&s)), ([255.0, 0.0, 0.0], vec![255.0, 255.0]), "red only");
    s.execute("edit.fill", json!({"contents": "black"})).unwrap();
    assert_eq!((image(&s), levels(&s)), ([0.0, 0.0, 0.0], vec![0.0, 255.0]));
    target(&mut s, json!({"alpha": 0}), json!({"alpha": 1}));
    s.execute("edit.fill", json!({"contents": "gray"})).unwrap();
    assert_eq!((image(&s), levels(&s)), ([0.0, 0.0, 0.0], vec![128.0, 128.0]));
}

/// The targeted channels get the same level of a colour, and each pass is journaled as one channel: played back with
/// all of them targeted, it does not paint them again.
#[test]
fn a_translucent_colour_gives_equal_levels_and_plays_back_the_same() {
    // Every ink, then Ink and Alpha 1.
    for targets in [vec![0, 1, 2, 3], vec![3, 4]] {
        let mut s = document();
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        s.execute("image.mode.multichannel", json!({})).unwrap();
        if targets.len() == 2 {
            target(&mut s, json!({"alpha": 3}), json!({"alpha": 4}));
        }
        let from = s.journal.len();
        s.execute("paint.stroke", json!({"points": [[4, 4]], "size": 6, "hardness": 1.0, "opacity": 0.5, "color": "#dc1e1e"})).unwrap();
        let painted = levels(&s);
        assert!(painted[3] > 0.0 && painted[3] < 255.0);
        if targets.len() == 2 {
            assert_eq!(painted[3], painted[4]);
        }
        let steps = s.journal[from..].to_vec();
        assert_eq!(steps.len(), targets.len());
        s.execute("edit.undo", json!({})).unwrap();
        for (id, params) in steps {
            s.execute(&id, params).unwrap();
        }
        assert_eq!(levels(&s), painted, "{targets:?}");
    }
}
