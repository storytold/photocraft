//! Strokes with the colour channels and an alpha channel targeted together (#28560).
use serde_json::json;

use crate::Session;

/// One Pencil click paints both in one step. The alpha channel takes black, not the red foreground.
#[test]
fn a_pencil_click_paints_the_colour_channels_and_the_alpha_channel_in_one_step() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("channel.target", json!({"channel": {"alpha": 0}, "extend": true})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    let sample = |s: &Session| {
        let doc = &s.active().unwrap().doc;
        let layer = doc.layers[0].surface().unwrap();
        ([0, 1, 2].map(|c| layer.sample_channel(4, 4, c)), doc.channels[0].surface.sample_channel(4, 4, 0))
    };
    let before = (sample(&s), s.active().unwrap().history.past_len());

    s.execute("paint.pencil", json!({"points": [[4, 4]], "size": 4, "target": "pixels"})).unwrap();
    assert_eq!(sample(&s), ([1.0, 0.0, 0.0], 0.0));
    assert_eq!(s.active().unwrap().history.past_len(), before.1 + 1);
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Pencil"));
    assert_eq!(s.tools.foreground, [1.0, 0.0, 0.0, 1.0], "the shown colours stay");

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(sample(&s), before.0);
}
