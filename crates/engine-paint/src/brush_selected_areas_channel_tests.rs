//! #17641: ordinary Brush foreground follows Selected Areas alpha polarity, without changing
//! the channel's selection-strength storage or the other tools' colour rules.

use crate::Session;
use serde_json::{Value, json};

fn session(indicates: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 32, "background": "white"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": indicates})).unwrap();
    s
}

fn params(x: f64, extra: &Value) -> Value {
    let mut p = json!({"points": [[x, 12.5]], "size": 7, "hardness": 1, "opacity": 1, "flow": 1});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    p
}

fn paint_and_load(indicates: &str, command: &str, extra: &Value) -> [f32; 3] {
    let mut s = session(indicates);
    for (gray, x) in [(0.0, 12.5), (1.0, 32.5)] {
        s.tools.foreground = [gray, gray, gray, 1.0];
        s.tools.background = [gray, gray, gray, 1.0];
        let p = params(x, extra);
        let live = crate::brush_cmds::LiveStroke::begin_with(&s, command, &p).unwrap();
        s.execute(command, p).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(
            live.doc.channels[0].surface.read_region(doc.bounds()),
            doc.channels[0].surface.read_region(doc.bounds()),
            "live {command} matches committed paint"
        );
    }
    s.execute("select.loadSelection", json!({"channel": "Alpha 1"})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
    [selection.sample_channel(12, 12, 0), selection.sample_channel(32, 12, 0), selection.sample_channel(52, 12, 0)]
}

#[test]
fn ordinary_brush_and_live_preview_follow_the_alpha_display_polarity() {
    assert_eq!(paint_and_load("selected", "paint.stroke", &json!({})), [1.0, 0.0, 0.0], "black selects; white clears selection strength");
    assert_eq!(paint_and_load("masked", "paint.stroke", &json!({})), [0.0, 1.0, 0.0], "Masked Areas retains white selection strength");
}

#[test]
fn alpha_display_options_preserve_stored_and_loaded_selection_strength() {
    let mut s = session("masked");
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 8, "height": 8})).unwrap();
    s.execute("select.saveSelection", json!({"channel": "Alpha 1", "operation": "replace"})).unwrap();
    let area = s.active().unwrap().doc.bounds();
    let before = s.active().unwrap().doc.channels[0].surface.read_region(area);
    let selected = s.active().unwrap().doc.selection.as_ref().unwrap().read_region(area);
    for indicates in ["selected", "selected", "masked"] {
        s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": indicates})).unwrap();
        assert_eq!(s.active().unwrap().doc.channels[0].surface.read_region(area), before);
        assert_eq!(s.active().unwrap().doc.selection.as_ref().unwrap().read_region(area), selected);
        s.execute("select.loadSelection", json!({"channel": "Alpha 1"})).unwrap();
        assert_eq!(s.active().unwrap().doc.selection.as_ref().unwrap().read_region(area), selected);
    }
}

#[test]
fn other_brush_tool_paths_keep_their_existing_alpha_rules() {
    assert_eq!(paint_and_load("selected", "paint.stroke", &json!({"erase": true})), [1.0, 0.0, 0.0], "Eraser remains inverted once");
    for extra in [json!({"mode": "clear"}), json!({"mode": "clear", "erase": true})] {
        assert_eq!(paint_and_load("selected", "paint.stroke", &extra), [0.0, 1.0, 0.0], "Clear retains the background colour");
    }
    assert_eq!(paint_and_load("selected", "paint.pencil", &json!({})), [0.0, 1.0, 0.0], "Pencil retains its colour rule");

    let mut s = session("selected");
    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": "spot"})).unwrap();
    s.tools.foreground = [1.0; 4];
    s.execute("paint.stroke", params(12.5, &json!({}))).unwrap();
    assert_eq!(s.active().unwrap().doc.channels[0].surface.sample_channel(12, 12, 0), 1.0, "spot ink is unchanged");

    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
    s.execute("paint.stroke", params(12.5, &json!({}))).unwrap();
    assert_eq!(s.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.sample_channel(12, 12, 0), 1.0, "Quick Mask retains its stored foreground rule");
}
