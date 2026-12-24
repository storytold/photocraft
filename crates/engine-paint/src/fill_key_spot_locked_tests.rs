//! #28475: Alt+Backspace does nothing on a targeted spot channel while the active layer has Lock all
//! or Lock image pixels. The Brush and Edit > Fill still write there.

use serde_json::{Value, json};

use crate::Session;

const KEY: &str = "edit.fillForeground";

/// A layer with `locks` and a spot channel, which is the target.
fn session(locks: Value) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.lockLayers", locks).unwrap();
    s.execute("channel.newSpot", json!({"color": "#ff0000"})).unwrap();
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#808080"})).unwrap();
    s
}

fn spot(s: &Session) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    doc.channels[0].surface.read_region(doc.bounds())
}

/// Whether running `command` changes the spot channel, with one history step.
fn writes(s: &mut Session, command: &str, params: Value) -> bool {
    let (before, steps) = (spot(s), s.active().unwrap().history.past_len());
    let ran = s.execute(command, params);
    assert_eq!(s.active().unwrap().history.past_len(), steps + usize::from(ran.is_ok()), "{command}: {ran:?}");
    spot(s) != before
}

#[test]
fn a_locked_layer_keeps_the_key_off_the_spot_channel() {
    for locks in [json!({"all": true}), json!({"pixels": true})] {
        let mut s = session(locks.clone());
        assert!(!s.is_enabled(KEY), "{locks}");
        assert!(!writes(&mut s, KEY, json!({})), "{locks}");
        assert!(writes(&mut s, "paint.stroke", json!({"points": [[8, 8]], "size": 5})), "{locks}: the Brush paints");
        assert!(writes(&mut s, "edit.fill", json!({"contents": "foreground"})), "{locks}: Edit > Fill fills");
    }
}

#[test]
fn a_locked_group_locks_the_layer_in_it() {
    let mut s = session(json!({"all": false}));
    assert!(s.is_enabled(KEY));
    let layer = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.groupLayers", json!({})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    s.execute("layer.select", json!({"layer": layer})).unwrap();
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    assert!(!s.is_enabled(KEY));
    assert!(!writes(&mut s, KEY, json!({})));
}

#[test]
fn other_locks_and_a_hidden_layer_let_the_key_fill() {
    let mut s = session(json!({"transparency": true}));
    assert!(writes(&mut s, KEY, json!({})), "Lock transparent pixels");
    let mut s = session(json!({"all": false}));
    s.execute("layer.hideLayers", json!({})).unwrap();
    assert!(writes(&mut s, KEY, json!({})), "a hidden layer");
}
