//! A colour mode change replaces the colour channels: the composite of the new mode is the target
//! and every channel is shown, whichever colour channel was targeted before it (#29067).

use super::*;
use crate::channel_cmds::ChannelView;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
    s.execute("channel.new", json!({})).unwrap();
    s
}

fn target(s: &mut Session, channel: &str) {
    s.execute("channel.target", json!({"channel": channel})).unwrap();
}

fn view(s: &Session) -> ChannelView {
    s.active().unwrap().channel_view.clone()
}

fn assert_whole_composite(s: &Session, what: &str) {
    let st = s.active().unwrap();
    let colors = color_count(&st.doc);
    assert_eq!(st.channel_view.target, ChannelTarget::Composite, "{what}");
    assert_eq!(st.channel_view.visible_colors(colors), colors, "{what}: every colour channel is shown");
    assert!(st.channel_view.color_selection(colors).is_none_or(|c| c.len() == colors), "{what}: no single channel is selected");
}

const CONVERSIONS: [(&str, &str); 5] = [
    ("image.mode.cmyk", "{}"),
    ("image.mode.lab", "{}"),
    ("image.mode.grayscale", "{}"),
    ("edit.convertToProfile", r#"{"profile": "coated-cmyk"}"#),
    ("file.automate.conditionalModeChange", r#"{"to": "cmyk"}"#),
];

fn convert(s: &mut Session, (command, params): (&str, &str)) {
    let mode = s.active().unwrap().doc.mode;
    s.execute(command, serde_json::from_str(params).unwrap()).unwrap();
    assert_ne!(s.active().unwrap().doc.mode, mode, "{command} changes the mode");
}

#[test]
fn a_mode_change_targets_the_composite_instead_of_one_colour_channel() {
    for conversion in CONVERSIONS {
        for channel in ["red", "green", "blue"] {
            let mut s = session();
            target(&mut s, channel);
            convert(&mut s, conversion);
            assert_whole_composite(&s, &format!("{channel}, {}", conversion.0));
        }
    }
}

/// The alpha channel alone on the canvas stays so: CMYK's fourth channel does not show up in it.
#[test]
fn an_active_alpha_channel_stays_active_and_shown_alone() {
    for conversion in CONVERSIONS {
        let mut s = session();
        target(&mut s, "Alpha 1");
        convert(&mut s, conversion);
        let st = s.active().unwrap();
        assert_eq!(st.channel_view.target, ChannelTarget::Alpha(0), "{}", conversion.0);
        assert!(st.channel_view.alpha_shown(0), "{}", conversion.0);
        assert_eq!(st.channel_view.visible_colors(color_count(&st.doc)), 0, "{}", conversion.0);
    }
}

/// Undo returns to the old mode's channels as they were, not to the one at the new target's index;
/// redo targets the composite again, also from a channel picked after the undo.
#[test]
fn undo_and_redo_of_a_mode_change_follow_the_mode() {
    let mut s = session();
    target(&mut s, "green");
    let before = view(&s);
    convert(&mut s, CONVERSIONS[0]);
    target(&mut s, "black");
    assert!(s.undo());
    assert_eq!(view(&s), before);
    assert!(s.redo());
    assert_whole_composite(&s, "redo");
    assert!(s.undo());
    target(&mut s, "blue");
    assert!(s.redo());
    assert_whole_composite(&s, "redo after targeting Blue");
}

/// The same document mode keeps its channels, so a colour channel stays the target.
#[test]
fn a_profile_conversion_within_the_mode_keeps_the_colour_channel() {
    let mut s = session();
    target(&mut s, "green");
    let before = view(&s);
    s.execute("edit.convertToProfile", json!({"profile": "display-p3"})).unwrap();
    assert_eq!(view(&s), before);
}
