//! #19850, the engine half: after Image › Mode › Multichannel every ink channel starts with its eye
//! on. The target stays where the conversion put it (the composite, or a targeted alpha channel):
//! with an ink targeted, pixel edits would find no layer to paint. How the Channels panel highlights
//! the rows is tested beside it in `ui-egui`.

use photocraft_engine::{Session, channel_cmds::ChannelTarget};
use serde_json::json;

/// The test document of the issue at `depth` bits: the left half red, the right half blue.
fn document(mode: &str, depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Halves"})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    s.execute("edit.fill", json!({"contents": "foreground"})).unwrap();
    s.execute("select.rect", json!({"x": 100, "y": 0, "width": 100, "height": 100})).unwrap();
    s.tools.foreground = [0.0, 0.0, 1.0, 1.0];
    s.execute("edit.fill", json!({"contents": "foreground"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s
}

fn convert(s: &mut Session) -> Vec<String> {
    s.execute("image.mode.multichannel", json!({})).unwrap()["channels"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_string()).collect()
}

#[test]
fn every_ink_has_its_eye_on_and_is_active_after_the_conversion() {
    for (mode, depth, inks) in
        [("rgb", 8, vec!["Cyan", "Magenta", "Yellow"]), ("cmyk", 8, vec!["Cyan", "Magenta", "Yellow", "Black"]), ("rgb", 16, vec!["Cyan", "Magenta", "Yellow"])]
    {
        let mut s = document(mode, depth);
        let names = convert(&mut s);
        assert_eq!(names, inks, "{mode}/{depth}: the ink names");
        let st = s.active().unwrap();
        let v = &st.channel_view;
        for (i, name) in inks.iter().enumerate() {
            assert!(
                v.alpha_shown(i),
                "{mode}/{depth}: {name}'s eye is on (got {} visible of {})",
                (0..inks.len()).filter(|k| v.alpha_shown(*k)).count(),
                inks.len()
            );
        }
        // The target stays on the composite: with an ink targeted, pixel edits would find no layer
        // to paint and report success. The panel highlights every ink row while it is.
        assert!(matches!(v.target, ChannelTarget::Composite), "{mode}/{depth}: the target stays on the composite (got {:?})", v.target);
    }
}

#[test]
fn an_alpha_channel_present_before_the_conversion_keeps_its_place_and_eye() {
    // From CMYK, with an alpha channel present (the issue's second case): the inks come first and
    // the alpha channel follows them, visible as it was.
    let mut s = document("cmyk", 8);
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    let names = convert(&mut s);
    assert_eq!(names, ["Cyan", "Magenta", "Yellow", "Black"]);
    let st = s.active().unwrap();
    let v = &st.channel_view;
    assert_eq!(st.doc.channels.len(), 5);
    assert_eq!(st.doc.channels[4].name, "Alpha 1");
    for (i, channel) in st.doc.channels.iter().enumerate() {
        assert!(v.alpha_shown(i), "channel {i} ({}) is visible", channel.name);
    }
    // `channel.new` targets the new channel, and it stays targeted across the conversion (#7002):
    // the eyes are what this item changes.
    assert!(matches!(v.target, ChannelTarget::Alpha(4)), "Alpha 1 stays the target (got {:?})", v.target);
}

#[test]
fn a_document_with_a_single_channel_keeps_todays_behaviour() {
    // Not measured: a Multichannel document with a single channel. It is listed for the scope of
    // this test only, to show the measured cases are the ones with several inks.
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 20, "height": 20, "mode": "grayscale", "depth": 8, "background": "white"})).unwrap();
    let names = convert(&mut s);
    assert_eq!(names.len(), 1, "one ink");
}

#[test]
fn undoing_the_conversion_gives_back_the_channels_view() {
    // The conversion turns every ink's eye on. Undo brings the RGB document back with its alpha
    // channel at index 0 again: the view is the one from before the conversion, composite target
    // and the alpha channel's own eye, not what the conversion left behind.
    let mut s = document("rgb", 8);
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("channel.setVisible", json!({"channel": "Alpha 1", "visible": false})).unwrap();
    let before = s.active().unwrap().channel_view.clone();
    convert(&mut s);
    assert!(matches!(s.active().unwrap().channel_view.target, ChannelTarget::Composite), "the target does not move in the conversion");
    let view = &s.active().unwrap().channel_view;
    assert_eq!((0..3).filter(|i| view.alpha_shown(*i)).count(), 3, "every ink's eye is on after the conversion");
    assert!(!view.alpha_shown(3), "and the alpha channel keeps the eye it had: off");
    s.execute("edit.undo", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.channels.len(), 1, "undo gives back the RGB document and its alpha channel");
    assert_eq!(st.channel_view.target, ChannelTarget::Composite, "undo gives back the composite target");
    assert_eq!(st.channel_view.alpha_visible, before.alpha_visible, "undo gives back the alpha channel's eye");
}
