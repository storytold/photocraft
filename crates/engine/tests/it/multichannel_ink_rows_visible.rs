//! #19850, the engine half: after Image › Mode › Multichannel every ink channel starts with its eye
//! on and every ink is the target, as every colour channel is while the composite is targeted in RGB.
//! Before, the conversion started every ink's eye off and left the target on the composite. How the Channels
//! panel draws the rows (active, upright names) is tested beside it in `ui-egui`.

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
        assert!(v.all_inks, "{mode}/{depth}: every ink is the target, not the composite slot (got {:?})", v.target);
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
    // The conversion turns every ink's eye on and targets every ink. Undo brings the RGB document
    // back with its alpha channel at index 0 again: the view is the one from before the conversion,
    // composite target and the alpha channel's own eye (off), not what the conversion left behind.
    let mut s = document("rgb", 8);
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("channel.setVisible", json!({"channel": "Alpha 1", "visible": false})).unwrap();
    let before = s.active().unwrap().channel_view.clone();
    convert(&mut s);
    let view = s.active().unwrap().channel_view.clone();
    assert!(view.all_inks, "every ink is the target after the conversion");
    assert_eq!((0..3).filter(|i| view.alpha_shown(*i)).count(), 3, "every ink's eye is on after the conversion");
    assert!(!view.alpha_shown(3), "and the alpha channel keeps the eye it had: off");
    s.execute("edit.undo", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.channels.len(), 1, "undo gives back the RGB document and its alpha channel");
    assert_eq!(st.channel_view.target, ChannelTarget::Composite, "undo gives back the composite target");
    assert!(!st.channel_view.all_inks, "and no longer every ink");
    assert_eq!(st.channel_view.alpha_visible, before.alpha_visible, "undo gives back the alpha channel's eye");
    let after = view.clone();
    s.execute("edit.redo", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.channels.len(), 4, "redo gives back the three inks and the alpha channel");
    assert_eq!(st.channel_view, after, "redo gives back the view the conversion left: every ink targeted and shown");
}

/// The first sample of each ink plate at (x, y), in plate order.
fn plates(s: &Session, x: i32, y: i32) -> Vec<f32> {
    s.active().unwrap().doc.channels.iter().filter(|c| c.spot.is_some()).map(|c| c.surface.pixel(x, y)[0]).collect()
}

#[test]
fn a_fill_right_after_the_conversion_changes_every_ink_plate() {
    for (mode, depth) in [("rgb", 8), ("cmyk", 8), ("rgb", 16)] {
        let mut s = document(mode, depth);
        convert(&mut s);
        assert!(plates(&s, 50, 50).len() >= 3);
        if depth != 8 {
            // Fill into every channel is not supported above 8 bit (`multichannel_fill_tests`): refused, no plate changes.
            let before = plates(&s, 50, 50);
            let steps = s.active().unwrap().history.past_len();
            assert!(s.execute("edit.fill", json!({"color": "#000000"})).is_err(), "{mode}/{depth}");
            assert_eq!(plates(&s, 50, 50), before, "{mode}/{depth}: no ink plate changed");
            assert_eq!(s.active().unwrap().history.past_len(), steps, "{mode}/{depth}: no history step");
            continue;
        }
        // Two different fills: a plate the fill missed holds the same value after both.
        s.execute("edit.fill", json!({"color": "#ffffff"})).unwrap();
        let white = plates(&s, 50, 50);
        s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
        let black = plates(&s, 50, 50);
        for (i, (w, b)) in white.iter().zip(&black).enumerate() {
            assert_ne!(w, b, "{mode}/{depth}: ink plate {i} follows the fill");
        }
    }
}

/// The Fill dialog sends the canvas's target, which names the first ink while every ink is targeted (as the brushes
/// send it): Fill still writes every plate.
#[test]
fn a_fill_sent_with_the_first_ink_target_changes_every_ink_plate() {
    let mut s = document("rgb", 8);
    convert(&mut s);
    let first = json!({"channel": 0});
    s.execute("edit.fill", json!({"color": "#ffffff", "target": first})).unwrap();
    let white = plates(&s, 50, 50);
    s.execute("edit.fill", json!({"color": "#000000", "target": first})).unwrap();
    let black = plates(&s, 50, 50);
    for (i, (w, b)) in white.iter().zip(&black).enumerate() {
        assert_ne!(w, b, "ink plate {i} follows the fill");
    }
}

#[test]
fn a_fill_after_the_conversion_is_one_undo_step() {
    let mut s = document("rgb", 8);
    convert(&mut s);
    let before = plates(&s, 50, 50);
    let steps = s.active().unwrap().history.past_len();
    s.execute("edit.fill", json!({"color": "#808080"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one step for every plate");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(plates(&s, 50, 50), before, "undo gives back every plate");
}

#[test]
fn targeting_one_ink_edits_that_ink_alone_and_shows_only_it() {
    let mut s = document("rgb", 8);
    convert(&mut s);
    s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    {
        let v = &s.active().unwrap().channel_view;
        assert!(!v.all_inks, "one ink is the target now");
        assert_eq!(v.target, ChannelTarget::Alpha(1));
        assert_eq!((0..3).map(|i| v.alpha_shown(i)).collect::<Vec<_>>(), [false, true, false], "only Magenta is visible");
    }
    let before = plates(&s, 50, 50);
    let gray = if before[1] < 0.5 { "#ffffff" } else { "#000000" };
    s.execute("edit.fill", json!({"color": gray})).unwrap();
    let after = plates(&s, 50, 50);
    assert_ne!(before[1], after[1], "Magenta changed");
    assert_eq!(before[0], after[0], "Cyan did not");
    assert_eq!(before[2], after[2], "Yellow did not");
}

#[test]
fn targeting_the_composite_after_one_ink_restores_all_ink_targets_and_eyes() {
    let mut s = document("rgb", 8);
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    convert(&mut s);
    s.execute("channel.target", json!({"channel": "Magenta"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();

    let st = s.active().unwrap();
    let view = &st.channel_view;
    let first_ink = st.doc.channels.iter().position(|channel| channel.spot.is_some()).unwrap();
    assert_eq!(view.target, ChannelTarget::Alpha(first_ink));
    assert!(view.all_inks, "the composite row restores the all-ink editing route");
    for (i, channel) in st.doc.channels.iter().enumerate() {
        assert_eq!(view.alpha_shown(i), channel.spot.is_some(), "{} visibility follows its ink status", channel.name);
    }

    s.execute("edit.fill", json!({"color": "#ffffff"})).unwrap();
    let white = plates(&s, 50, 50);
    s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
    let black = plates(&s, 50, 50);
    assert!(white.iter().zip(black).all(|(white, black)| *white != black), "composite-target fills reach every ink");
}

#[test]
fn a_brush_stroke_right_after_the_conversion_marks_every_ink_plate() {
    let mut s = document("rgb", 8);
    convert(&mut s);
    // Two strokes of opposite tone along the same line: a plate the stroke missed is the same after both.
    s.execute("paint.stroke", json!({"points": [[20, 50], [80, 50]], "size": 9, "color": "#ffffff"})).unwrap();
    let white = plates(&s, 50, 50);
    s.execute("paint.stroke", json!({"points": [[20, 50], [80, 50]], "size": 9, "color": "#000000"})).unwrap();
    let black = plates(&s, 50, 50);
    for (i, (w, b)) in white.iter().zip(&black).enumerate() {
        assert_ne!(w, b, "ink plate {i} follows the stroke");
    }
}

#[test]
fn converting_with_one_colour_channel_targeted_targets_one_ink() {
    // CMYK with the Black channel targeted: Black is one ink after the conversion, not every ink.
    let mut s = document("cmyk", 8);
    s.active_mut().unwrap().channel_view.target = ChannelTarget::Color(3);
    convert(&mut s);
    let v = &s.active().unwrap().channel_view;
    assert!(!v.all_inks, "a colour-channel target does not become every ink");
    assert_eq!(v.target, ChannelTarget::Alpha(3), "Black is the target");
}
