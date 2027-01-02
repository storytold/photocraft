//! #27556: in Grayscale and Indexed documents the one channel is slot 3 (⌘3) and the alpha channels follow from slot 4,
//! for the keys that target a channel and for those that load one.

use super::*;
use crate::actions_cmds::{Action, ActionList, ActionStep, ActionsExt, ActionsFile};
use crate::prefs::{LegacyChannelLayout, legacy_channel_slot};

const MODES: [&str; 2] = ["grayscale", "indexed"];

/// A 20×10 white `mode` document with `alphas` alpha channels, the composite targeted.
fn document(mode: &str, alphas: usize) -> Session {
    let mut s = crate::session();
    let new = if mode == "indexed" { "rgb" } else { mode };
    s.execute("file.new", json!({"width": 20, "height": 10, "mode": new, "background": "white"})).unwrap();
    if mode == "indexed" {
        s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    }
    for _ in 0..alphas {
        s.execute("channel.new", json!({})).unwrap();
    }
    s.execute("channel.target.composite", json!({})).unwrap();
    s
}

fn target(s: &Session) -> ChannelTarget {
    s.active().unwrap().channel_view.target
}

fn press(s: &mut Session, command: &str) -> std::result::Result<Value, String> {
    s.execute(command, json!({})).map_err(|e| e.to_string())
}

#[test]
fn slot_3_is_the_one_channel_and_the_alpha_channels_follow() {
    for mode in MODES {
        let mut s = document(mode, 6);
        for slot in 4..=9 {
            press(&mut s, &format!("channel.target.slot{slot}")).unwrap();
            assert_eq!(target(&s), ChannelTarget::Alpha(slot - 4), "{mode} slot {slot}");
        }
        for command in ["channel.target.slot3", "channel.target.composite"] {
            press(&mut s, "channel.target.slot4").unwrap();
            press(&mut s, command).unwrap();
            assert_eq!(target(&s), ChannelTarget::Composite, "{mode} {command}");
        }
    }
}

#[test]
fn without_an_alpha_channel_slot_3_works_and_slot_4_names_its_key() {
    for mode in MODES {
        let mut s = document(mode, 0);
        press(&mut s, "channel.target.slot3").unwrap();
        for (command, key) in [("channel.target.slot4", ["⌘4", "Ctrl+4"]), ("channel.load.slot4", ["⌥⌘4", "Ctrl+Alt+4"])] {
            let before = target(&s);
            let err = press(&mut s, command).unwrap_err();
            let key = key[usize::from(!cfg!(target_os = "macos"))];
            assert!(err.contains(&format!("no channel for {key}")), "{mode}: {err}");
            assert_eq!(target(&s), before, "{mode} {command}");
        }
    }
}

fn selected(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.selection.as_ref().map_or(0.0, |mask| mask.pixel(x, y)[0])
}

#[test]
fn the_loads_use_the_same_slots() {
    for mode in MODES {
        let mut s = document(mode, 1);
        s.edit("Fixture", |doc, _| {
            doc.channels[0].surface.fill_rect(Rect::new(0, 0, 20, 5), &[1.0]);
            Ok(())
        })
        .unwrap();
        press(&mut s, "channel.load.slot4").unwrap();
        assert!(selected(&s, 10, 2) > 0.5 && selected(&s, 10, 7) < 0.5, "{mode}: Alpha 1");
        press(&mut s, "channel.load.slot3").unwrap();
        assert!(selected(&s, 10, 2) > 0.5 && selected(&s, 10, 7) > 0.5, "{mode}: the white image");
    }
}

/// Index is the whole image, not the first plane of its colours: in a red document the two load differently.
#[test]
fn loading_index_loads_the_composite() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 10, "mode": "rgb", "background": "white"})).unwrap();
    s.edit("Fixture", |doc, _| {
        let background = doc.background_mut().and_then(|layer| layer.surface_mut()).ok_or_else(|| EngineError::Other("no background".into()))?;
        background.fill_rect(Rect::new(0, 0, 20, 10), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    s.execute("select.loadSelection", json!({"channel": "composite"})).unwrap();
    let composite = selected(&s, 10, 5);
    s.execute("select.deselect", json!({})).unwrap();
    press(&mut s, "channel.load.slot3").unwrap();
    assert_eq!(selected(&s, 10, 5), composite);
    assert!(composite < 1.0, "red's own plane is fully selected, the composite is not");
}

/// Duotone and Bitmap also show one row; they weren't measured and keep their numbers.
#[test]
fn the_unmeasured_single_row_modes_keep_slot_3_for_the_first_alpha_channel() {
    let s = document("grayscale", 1);
    let mut doc = s.active().unwrap().doc.as_ref().clone();
    for mode in [ColorMode::Duotone, ColorMode::Bitmap] {
        doc.mode = mode;
        assert_eq!(targeting::slot_target(&doc, 2), Some(ChannelTarget::Composite), "{mode:?}");
        assert_eq!(targeting::slot_target(&doc, 3), Some(ChannelTarget::Alpha(0)), "{mode:?}");
    }
}

/// Keeps `steps` as an action, saves and loads the list as `actions.json` does, and plays it.
fn play_saved(s: &mut Session, steps: Vec<ActionStep>) -> Value {
    s.actions_mut().list.push(Action::new("Saved", steps)).unwrap();
    reload_and_play(s)
}

fn reload_and_play(s: &mut Session) -> Value {
    let text = s.actions().list.to_file().to_json().unwrap();
    s.actions_mut().list = ActionList::load(ActionsFile::from_json(&text).unwrap()).0;
    let last = s.actions().list.actions().len() - 1;
    s.execute("actions.play", json!({"action": last})).unwrap()
}

/// Alpha 1 selects the top half, Alpha 2 the left half, the white image everything.
fn two_alphas(mode: &str) -> Session {
    let mut s = document(mode, 2);
    s.edit("Fixture", |doc, _| {
        doc.channels[0].surface.fill_rect(Rect::new(0, 0, 20, 5), &[1.0]);
        doc.channels[1].surface.fill_rect(Rect::new(0, 0, 10, 10), &[1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// Whether the top right and the bottom left are selected.
fn halves(s: &Session) -> (bool, bool) {
    (selected(s, 15, 2) > 0.5, selected(s, 5, 7) > 0.5)
}

/// A step saved before #27556 has no mark: slot 3 was the first alpha channel then, and still is for that step.
#[test]
fn an_older_action_reaches_the_channels_it_was_recorded_for() {
    for mode in MODES {
        for params in [json!({}), Value::Null] {
            for (slot, alpha, half) in [(3, 0, (true, false)), (4, 1, (false, true))] {
                let mut s = two_alphas(mode);
                let played = play_saved(&mut s, vec![ActionStep::new(format!("channel.target.slot{slot}"), params.clone())]);
                assert!(played.get("failed").is_none(), "{mode}: {played}");
                assert_eq!(target(&s), ChannelTarget::Alpha(alpha), "{mode} slot {slot}");
                let played = play_saved(&mut s, vec![ActionStep::new(format!("channel.load.slot{slot}"), params.clone())]);
                assert!(played.get("failed").is_none(), "{mode}: {played}");
                assert_eq!(halves(&s), half, "{mode} load {slot}");
            }
        }
        let mut s = document(mode, 0);
        let played = play_saved(&mut s, vec![ActionStep::new("channel.target.slot3", json!({}))]);
        assert_eq!(played["failed"]["step"], 0, "{mode}: there was no alpha channel to reach: {played}");
    }
}

#[test]
fn an_action_recorded_or_inserted_now_keeps_the_new_numbers() {
    for mode in MODES {
        let mut s = two_alphas(mode);
        s.execute("actions.record", json!({"name": "New"})).unwrap();
        press(&mut s, "channel.target.slot4").unwrap();
        press(&mut s, "channel.load.slot4").unwrap();
        s.execute("actions.stop", json!({})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        press(&mut s, "channel.target.composite").unwrap();
        let played = reload_and_play(&mut s);
        assert!(played.get("failed").is_none(), "{mode}: {played}");
        assert_eq!((target(&s), halves(&s)), (ChannelTarget::Alpha(0), (true, false)), "{mode}");

        s.execute("actions.insert", json!({"action": "New", "id": "channel.target.slot3"})).unwrap();
        let played = reload_and_play(&mut s);
        assert!(played.get("failed").is_none(), "{mode}: {played}");
        assert_eq!(target(&s), ChannelTarget::Composite, "{mode}: the inserted step");
    }
}

/// The numbers of the other modes didn't move, so an old and a new step reach the same channel there.
#[test]
fn an_action_reaches_the_same_rgb_channel_with_either_numbering() {
    for params in [json!({}), json!({"_alphaFrom": 4})] {
        let mut s = two_alphas("rgb");
        for (slot, expected) in [(3, ChannelTarget::Color(0)), (6, ChannelTarget::Alpha(0))] {
            let played = play_saved(&mut s, vec![ActionStep::new(format!("channel.target.slot{slot}"), params.clone())]);
            assert!(played.get("failed").is_none(), "{played}");
            assert_eq!(target(&s), expected, "{params} slot {slot}");
        }
        play_saved(&mut s, vec![ActionStep::new("channel.load.slot6", params.clone())]);
        assert_eq!(halves(&s), (true, false), "{params}");
    }
}

#[test]
fn a_legacy_digit_past_9_has_no_slot() {
    for layout in [LegacyChannelLayout::Color, LegacyChannelLayout::Gray] {
        assert_eq!(legacy_channel_slot(layout, 9), Some(11), "{layout:?}");
        for digit in [10, usize::MAX - 1, usize::MAX] {
            assert_eq!(legacy_channel_slot(layout, digit), None, "{layout:?} {digit}");
        }
    }
}

/// Record Again with empty settings keeps the numbering of the step it replaces, for a new step and an older one.
#[test]
fn recording_a_channel_step_again_keeps_its_numbering() {
    for mode in MODES {
        for (stored, slot, alpha) in [(json!({"_alphaFrom": 4}), 4, 0), (json!({}), 3, 0), (json!({}), 4, 1)] {
            let mut s = two_alphas(mode);
            for command in ["target", "load"] {
                s.actions_mut().list.push(Action::new("Again", vec![ActionStep::new(format!("channel.{command}.slot{slot}"), stored.clone())])).unwrap();
                s.execute("actions.recordAgain", json!({"action": "Again", "step": 0, "params": {}})).unwrap();
                let step = s.actions().list.actions().last().unwrap().steps[0].clone();
                assert_eq!(step.params.get("_alphaFrom"), stored.get("_alphaFrom"), "{mode} {command} slot {slot}");
                s.execute("select.deselect", json!({})).ok();
                press(&mut s, "channel.target.composite").unwrap();
                let played = reload_and_play(&mut s);
                assert!(played.get("failed").is_none(), "{mode}: {played}");
                if command == "target" {
                    assert_eq!(target(&s), ChannelTarget::Alpha(alpha), "{mode} slot {slot}");
                } else {
                    assert_eq!(halves(&s), if alpha == 0 { (true, false) } else { (false, true) }, "{mode} load slot {slot}");
                }
                s.actions_mut().list = ActionList::default();
            }
        }
    }
}
