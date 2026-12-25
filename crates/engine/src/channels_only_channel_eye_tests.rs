//! The eye of a Multichannel document's only channel stays on outside Quick Mask (#28414).

use serde_json::{Value, json};

use photocraft_engine::Session;

fn document(mode: &str) -> Session {
    let mut s = photocraft_engine::session();
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": mode})).unwrap();
    s
}

/// A Multichannel document reduced to `ink` alone.
fn only(ink: &str) -> Session {
    let mut s = document("rgb");
    s.execute("image.mode.multichannel", json!({})).unwrap();
    for other in ["Cyan", "Magenta", "Yellow"].into_iter().filter(|name| *name != ink) {
        s.execute("channel.delete", json!({"channel": other})).unwrap();
    }
    assert_eq!(s.active().unwrap().doc.channels.len(), 1);
    s
}

/// What a click on the eye sends: the opposite of the eye's state.
fn click_eye(s: &mut Session, channel: usize) {
    let visible = !eye(s, channel);
    s.execute("channel.setVisible", json!({"channel": channel, "visible": visible})).unwrap();
}

fn eye(s: &Session, channel: usize) -> bool {
    s.active().unwrap().channel_view.alpha_shown(channel)
}

fn quick_mask(s: &mut Session, on: bool) {
    s.execute("select.editInQuickMaskMode", json!({"on": on})).unwrap();
}

#[test]
fn the_only_channels_eye_stays_on_outside_quick_mask() {
    for ink in ["Cyan", "Magenta", "Yellow"] {
        let mut s = only(ink);
        s.execute("channel.setVisible", json!({"channel": 0, "visible": true})).unwrap();
        for params in [json!({"channel": 0, "visible": false}), json!({"channel": 0}), json!({"channel": ink, "visible": false})] {
            let reply: Value = s.execute("channel.setVisible", params.clone()).unwrap();
            assert!(eye(&s, 0), "{ink}: {params}");
            assert!(!reply.is_null(), "the reply lists the channels");
        }
    }
}

#[test]
fn in_quick_mask_the_only_channels_eye_goes_off_and_on() {
    let mut s = only("Cyan");
    s.execute("channel.setVisible", json!({"channel": 0, "visible": true})).unwrap();
    quick_mask(&mut s, true);
    let target = s.active().unwrap().channel_view.target;
    click_eye(&mut s, 0);
    assert!(!eye(&s, 0));
    click_eye(&mut s, 0);
    assert!(eye(&s, 0));
    assert_eq!(s.active().unwrap().channel_view.target, target, "the Quick Mask stays active");
    quick_mask(&mut s, false);
    click_eye(&mut s, 0);
    assert!(eye(&s, 0), "the eye is held on again after Quick Mask");
}

#[test]
fn an_eye_with_other_channels_or_in_another_mode_still_toggles() {
    let mut inks = document("rgb");
    inks.execute("image.mode.multichannel", json!({})).unwrap();
    let mut ink_and_alpha = only("Cyan");
    ink_and_alpha.execute("channel.new", json!({})).unwrap();
    let mut rgb = document("rgb");
    rgb.execute("channel.new", json!({})).unwrap();
    let mut gray = document("grayscale");
    gray.execute("channel.new", json!({})).unwrap();
    for (name, mut s) in [("inks", inks), ("ink and alpha", ink_and_alpha), ("rgb", rgb), ("grayscale", gray)] {
        for channel in 0..s.active().unwrap().doc.channels.len() {
            let before = eye(&s, channel);
            click_eye(&mut s, channel);
            assert_eq!(eye(&s, channel), !before, "{name}: channel {channel}");
            click_eye(&mut s, channel);
            assert_eq!(eye(&s, channel), before, "{name}: channel {channel}");
        }
    }
}
