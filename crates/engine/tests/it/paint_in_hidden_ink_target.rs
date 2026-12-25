//! #28468: a hidden spot channel or ink that is the only target refuses the Brush, the Eraser and Fill.

use photocraft_engine::Session;
use photocraft_engine::hidden_target::{BRUSH_CHANNEL_HIDDEN, ERASER_ALPHA_HIDDEN, FILL_CHANNEL_HIDDEN};
use serde_json::{Value, json};

fn plane(s: &Session, channel: usize) -> Vec<f32> {
    let doc = &s.active().unwrap().doc;
    doc.channels[channel].surface.read_region(doc.bounds())
}

fn edits() -> [(&'static str, Value, &'static str); 4] {
    [
        ("paint.stroke", json!({"points": [[4, 8], [12, 8]], "size": 6}), BRUSH_CHANNEL_HIDDEN),
        ("paint.stroke", json!({"points": [[4, 8], [12, 8]], "size": 6, "erase": true}), ERASER_ALPHA_HIDDEN),
        ("edit.fill", json!({"contents": "gray"}), FILL_CHANNEL_HIDDEN),
        ("edit.fillForeground", json!({}), FILL_CHANNEL_HIDDEN),
    ]
}

#[test]
fn a_hidden_spot_or_ink_is_refused_alone_and_painted_with_every_ink() {
    for multichannel in [false, true] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
        if multichannel {
            s.execute("image.mode.multichannel", json!({})).unwrap();
        } else {
            s.execute("channel.new", json!({"name": "Ink", "fill": "black"})).unwrap();
            s.execute("channel.options", json!({"channel": "Ink", "indicates": "spot"})).unwrap();
        }
        s.execute("tools.setColors", json!({"foreground": "#404040", "background": "#a0a0a0"})).unwrap();
        s.execute("channel.target", json!({"channel": 0})).unwrap();
        s.execute("channel.setVisible", json!({"channel": 0, "visible": false})).unwrap();
        let (before, steps) = (plane(&s, 0), s.active().unwrap().history.past_len());
        for (command, params, why) in edits() {
            assert_eq!(s.execute(command, params).unwrap_err().to_string(), why, "{command}, multichannel {multichannel}");
        }
        assert!(plane(&s, 0) == before, "nothing is written");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "no History step");

        if multichannel {
            // Every ink is the target now; its eyes come on with it, so one that isn't the first goes off again.
            s.execute("channel.target", json!({"channel": "composite"})).unwrap();
            for hidden in [0, 1] {
                s.execute("channel.setVisible", json!({"channel": hidden, "visible": false})).unwrap();
            }
            for (command, params, _) in edits() {
                let before = [0, 1, 2].map(|ink| plane(&s, ink));
                s.execute(command, params).unwrap();
                assert!(s.active().unwrap().channel_view.all_inks && !s.active().unwrap().channel_view.alpha_shown(1));
                for (ink, before) in before.iter().enumerate() {
                    assert!(plane(&s, ink) != *before, "{command} writes ink {ink}");
                }
            }
        }
    }
}
