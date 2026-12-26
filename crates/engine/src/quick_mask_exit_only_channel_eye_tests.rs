//! Leaving Quick Mask turns the eye of a Multichannel document's only channel on again (#28415).

use serde_json::json;

use photocraft_engine::Session;
use photocraft_engine::channel_cmds::ChannelView;

/// A Multichannel document with part of it selected.
fn inks(mode: &str) -> Session {
    let mut s = photocraft_engine::session();
    s.execute("file.new", json!({"width": 24, "height": 12, "mode": mode})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 6, "y": 3, "width": 12, "height": 6})).unwrap();
    s
}

/// The same document with every channel but `keep` deleted, and `keep` active.
fn only(keep: &str) -> Session {
    let mut s = inks("rgb");
    if keep == "Alpha 1" {
        s.execute("channel.new", json!({"name": keep, "fill": "black"})).unwrap();
    }
    for other in ["Cyan", "Magenta", "Yellow"].into_iter().filter(|name| *name != keep) {
        s.execute("channel.delete", json!({"channel": other})).unwrap();
    }
    assert_eq!(s.active().unwrap().doc.channels.len(), 1);
    s.execute("channel.target", json!({"channel": 0})).unwrap();
    s
}

fn quick_mask(s: &mut Session, on: bool) {
    s.execute("select.editInQuickMaskMode", json!({"on": on})).unwrap();
}

fn set_eye(s: &mut Session, channel: usize, visible: bool) {
    s.execute("channel.setVisible", json!({"channel": channel, "visible": visible})).unwrap();
}

fn eye(s: &Session, channel: usize) -> bool {
    s.active().unwrap().channel_view.alpha_shown(channel)
}

fn view(s: &Session) -> ChannelView {
    s.active().unwrap().channel_view.clone()
}

fn selection_bounds(s: &Session) -> Option<photocraft_geom::Rect> {
    s.active().unwrap().doc.selection.as_ref().map(|sel| sel.content_bounds())
}

#[test]
fn the_only_channels_eye_is_on_after_quick_mask() {
    for channel in ["Cyan", "Magenta", "Yellow", "Alpha 1"] {
        for visible in [false, true] {
            let mut s = only(channel);
            let (before, selected) = (view(&s), selection_bounds(&s));
            assert!(selected.is_some() && eye(&s, 0));
            quick_mask(&mut s, true);
            set_eye(&mut s, 0, visible);
            assert_eq!(eye(&s, 0), visible, "{channel}: the eye can go off in Quick Mask");
            quick_mask(&mut s, false);
            assert!(eye(&s, 0), "{channel}, eye {visible} in Quick Mask");
            assert_eq!(view(&s), before, "{channel} is active again, and nothing else shows");
            assert_eq!(selection_bounds(&s), selected, "{channel}: the selection is back");
        }
    }
}

#[test]
fn undoing_the_exit_brings_the_hidden_eye_back() {
    let mut s = only("Cyan");
    quick_mask(&mut s, true);
    set_eye(&mut s, 0, false);
    quick_mask(&mut s, false);
    assert!(s.undo());
    assert!(s.active().unwrap().doc.quick_mask.is_some());
    assert!(!eye(&s, 0));
}

#[test]
fn with_several_channels_the_eyes_stay_as_they_were() {
    let mut three = inks("rgb");
    three.execute("channel.target", json!({"channel": "Cyan"})).unwrap();
    let mut ink_and_alpha = inks("grayscale");
    ink_and_alpha.execute("channel.new", json!({"name": "Alpha 1", "fill": "black"})).unwrap();
    for (name, mut s) in [("three inks", three), ("ink and alpha", ink_and_alpha)] {
        let n = s.active().unwrap().doc.channels.len();
        for hidden in 0..n {
            quick_mask(&mut s, true);
            (0..n).for_each(|i| set_eye(&mut s, i, i != hidden));
            quick_mask(&mut s, false);
            for i in 0..n {
                assert_eq!(eye(&s, i), i != hidden, "{name}: channel {i} with {hidden} hidden");
            }
        }
    }
}
