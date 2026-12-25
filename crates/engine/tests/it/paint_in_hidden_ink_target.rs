//! #28468: a hidden spot channel or ink that is the only target refuses the Brush, the Eraser and Fill.

use photocraft_engine::Session;
use photocraft_engine::actions_cmds::ActionsExt;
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

            // The gate sees each plate's own call: one that refuses ink 1 fails the stroke after ink 0 was painted,
            // and the ink planes, the History and the all-inks target stay as they were.
            let before = [0, 1, 2].map(|ink| plane(&s, ink));
            let steps = s.active().unwrap().history.past_len();
            s.authorize = Some(|id, params| {
                let ink1 = params.pointer("/target/channel").and_then(Value::as_u64) == Some(1);
                if id == "paint.stroke" && ink1 { Err(photocraft_engine::EngineError::Other("ink 1 denied".into())) } else { Ok(()) }
            });
            let error = s.execute("paint.stroke", json!({"points": [[4, 8], [12, 8]], "size": 6})).unwrap_err();
            s.authorize = None;
            assert_eq!(error.to_string(), "ink 1 denied");
            for (ink, before) in before.iter().enumerate() {
                assert!(plane(&s, ink) == *before, "the failed stroke leaves ink {ink} as it was");
            }
            assert_eq!(s.active().unwrap().history.past_len(), steps, "no History step");
            assert!(s.active().unwrap().channel_view.all_inks, "every ink is still the target");
        }
    }
}

/// The plate steps a recorded all-inks stroke leaves are played one plate at a time: a hidden ink is still painted,
/// where the same step without the mark of its run is refused like a stroke on one hidden ink.
#[test]
fn a_recorded_all_inks_stroke_is_played_on_a_hidden_ink() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#404040", "background": "#a0a0a0"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("channel.setVisible", json!({"channel": 1, "visible": false})).unwrap();
    s.execute("actions.allowToolRecording", json!({"enabled": true})).unwrap();
    s.execute("actions.record", json!({"name": "Plates"})).unwrap();
    s.execute("paint.stroke", json!({"points": [[4, 8], [12, 8]], "size": 6})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    assert_eq!(s.actions().list.actions()[0].steps.len(), 3, "one step per ink");
    s.execute("history.undo", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    let before = [0, 1, 2].map(|ink| plane(&s, ink));

    let played = s.execute("actions.play", json!({"action": "Plates"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(!s.active().unwrap().channel_view.alpha_shown(1), "its eye stays off");
    for (ink, before) in before.iter().enumerate() {
        assert!(plane(&s, ink) != *before, "the played step writes ink {ink}");
    }

    s.execute("history.undo", json!({})).unwrap();
    for index in 0..3 {
        let mut step = s.actions().list.actions()[0].steps[index].clone();
        step.params.as_object_mut().unwrap().remove("coalesce");
        s.actions_mut().list.replace_step(0, index, step).unwrap();
    }
    let played = s.execute("actions.play", json!({"action": "Plates"})).unwrap();
    assert_eq!(played["failed"]["error"], BRUSH_CHANNEL_HIDDEN, "{played}");
    assert_eq!(played["failed"]["step"], 1, "{played}");
}

/// The key of a plate run exempts only a Brush stroke on an ink of a Multichannel document when it is played: a spot
/// channel of an RGB document and an Eraser stroke on an ordinary alpha channel are refused once hidden, key or not.
#[test]
fn a_plate_key_does_not_admit_a_hidden_spot_channel_or_alpha_channel_in_another_mode() {
    for (indicates, erase, why) in [("spot", false, BRUSH_CHANNEL_HIDDEN), ("spot", true, ERASER_ALPHA_HIDDEN), ("masked", true, ERASER_ALPHA_HIDDEN)] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
        s.execute("channel.new", json!({"name": "Ink", "fill": "black"})).unwrap();
        s.execute("channel.options", json!({"channel": "Ink", "indicates": indicates})).unwrap();
        s.execute("tools.setColors", json!({"foreground": "#404040", "background": "#a0a0a0"})).unwrap();
        s.execute("channel.target", json!({"channel": 0})).unwrap();
        s.execute("actions.allowToolRecording", json!({"enabled": true})).unwrap();
        s.execute("actions.record", json!({"name": "Keyed"})).unwrap();
        let params = json!({"points": [[4, 8], [12, 8]], "size": 6, "erase": erase, "coalesce": "inks:paint.stroke:recorded"});
        s.execute("paint.stroke", params).unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        assert_eq!(s.actions().list.actions()[0].steps[0].params["coalesce"], "inks:paint.stroke:recorded");
        s.execute("history.undo", json!({})).unwrap();
        s.execute("channel.setVisible", json!({"channel": 0, "visible": false})).unwrap();
        let before = plane(&s, 0);

        let played = s.execute("actions.play", json!({"action": "Keyed"})).unwrap();
        assert_eq!(played["failed"]["error"], why, "{indicates}, erase {erase}: {played}");
        assert!(plane(&s, 0) == before, "nothing is written");
    }
}
