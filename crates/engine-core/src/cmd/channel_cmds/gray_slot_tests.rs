//! #27556: in Grayscale and Indexed documents the one channel is slot 3 (⌘3) and the alpha channels follow from slot 4,
//! for the keys that target a channel and for those that load one.

use super::*;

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
