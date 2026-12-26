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
            // A foreground the inks don't have yet, so that painting ink 0 changes it and its rollback shows.
            s.execute("tools.setColors", json!({"foreground": "#d0d0d0", "background": "#a0a0a0"})).unwrap();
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

/// A Multichannel document with ink 1 hidden and `Plates`, the recording of one all-inks stroke, with the history key
/// `coalesce` when it is given. The stroke is painted and every ink is still the target.
fn recorded_all_inks_stroke(coalesce: Option<&str>) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#404040", "background": "#a0a0a0"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("channel.setVisible", json!({"channel": 1, "visible": false})).unwrap();
    s.execute("actions.allowToolRecording", json!({"enabled": true})).unwrap();
    s.execute("actions.record", json!({"name": "Plates"})).unwrap();
    // The stroke names its colour, since the Channels panel's target decides which foreground a stroke takes.
    let mut params = json!({"points": [[4, 8], [12, 8]], "size": 6, "color": "#404040"});
    if let Some(key) = coalesce {
        params["coalesce"] = json!(key);
    }
    s.execute("paint.stroke", params).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    s
}

/// An all-inks stroke is recorded as one step that names every ink, so it writes the same inks again, hidden ones
/// included, played in its action or run on its own, as a droplet runs its steps.
#[test]
fn a_recorded_all_inks_stroke_writes_every_ink_again() {
    for coalesce in [None, Some("gesture")] {
        let mut s = recorded_all_inks_stroke(coalesce);
        let steps = s.actions().list.actions()[0].steps.clone();
        assert_eq!(steps.len(), 1, "one stroke, one step");
        assert_eq!(steps[0].params.get("coalesce").and_then(Value::as_str), coalesce, "only the caller's own key is kept");
        let recorded = [0, 1, 2].map(|ink| plane(&s, ink));
        s.execute("history.undo", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": 0})).unwrap();
        let before = [0, 1, 2].map(|ink| plane(&s, ink));
        let past = s.active().unwrap().history.past_len();

        for (command, params) in [("actions.play", json!({"action": "Plates"})), (steps[0].command.as_str(), steps[0].params.clone())] {
            let played = s.execute(command, params).unwrap();
            assert!(played.get("failed").is_none(), "{command}, {coalesce:?}: {played}");
            let now = [0, 1, 2].map(|ink| plane(&s, ink));
            assert!(now.iter().zip(&before).all(|(now, before)| now != before), "{command}, {coalesce:?}: every ink is written");
            assert!(now == recorded, "{command}, {coalesce:?}: as the recorded stroke wrote them");
            let st = s.active().unwrap();
            assert_eq!(st.history.past_len(), past + 1, "{command}: one History step");
            assert!(!st.channel_view.all_inks && !st.channel_view.alpha_shown(1), "{command}: the target and the eyes stay");
            s.execute("history.undo", json!({})).unwrap();
        }

        // Without inks there is nothing it could mean, so it doesn't fall back to the layer's pixels.
        s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        s.execute(&steps[0].command, steps[0].params.clone()).unwrap_err();
        assert!(std::sync::Arc::ptr_eq(&doc, &s.active().unwrap().doc), "nothing is written");
    }
}

/// A step on one ink is refused once its ink is hidden, like the stroke run directly, whatever a caller writes into
/// the step: a history key of the runs over every ink does not make it one.
#[test]
fn a_hand_made_plate_step_does_not_admit_a_hidden_ink() {
    for key in ["mine", "inks:x"] {
        let mut s = recorded_all_inks_stroke(None);
        let step = json!({"points": [[4, 8], [12, 8]], "size": 6, "target": {"channel": 1}, "coalesce": key});
        s.execute("actions.insert", json!({"action": "Plates", "at": 0, "id": "paint.stroke", "params": step})).unwrap();
        let before = [0, 1, 2].map(|ink| plane(&s, ink));

        let played = s.execute("actions.play", json!({"action": "Plates"})).unwrap();
        assert_eq!(played["failed"]["error"], BRUSH_CHANNEL_HIDDEN, "{key}: {played}");
        assert_eq!(played["failed"]["step"], 0, "{key}: {played}");
        assert!([0, 1, 2].map(|ink| plane(&s, ink)) == before, "nothing is written");
    }
}

/// A plate key exempts nothing when the action is played: a spot channel of an RGB document and an Eraser stroke on an
/// ordinary alpha channel are refused once hidden, key or not.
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
