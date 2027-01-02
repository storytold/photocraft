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

/// The alpha channel alone on the canvas stays so: CMYK's fourth channel does not show up in it. Grayscale instead
/// makes that channel the whole picture (#29064), which `extract_channel_tests` covers.
#[test]
fn an_active_alpha_channel_stays_active_and_shown_alone() {
    for conversion in CONVERSIONS.into_iter().filter(|(command, _)| *command != "image.mode.grayscale") {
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

/// Two conversions folded into one state by their `coalesce` key: undo leaves both, for Red.
#[test]
fn undo_of_coalesced_mode_changes_returns_to_the_first_view() {
    let mut s = session();
    target(&mut s, "red");
    let before = view(&s);
    let past = s.active().unwrap().history.past_len();
    for command in ["image.mode.cmyk", "image.mode.lab"] {
        s.execute(command, json!({"coalesce": "convert"})).unwrap();
    }
    assert_eq!(s.active().unwrap().history.past_len(), past + 1, "one state");
    assert!(s.undo());
    assert_eq!(view(&s), before);
    target(&mut s, "blue");
    assert!(s.redo());
    assert_whole_composite(&s, "redo");
}

/// An action played as a single history state keeps the view its conversion started from.
#[test]
fn undo_and_redo_of_an_action_that_changes_the_mode_follow_the_mode() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    // The last one ends in the mode it started from.
    for steps in [&["image.mode.cmyk"][..], &["image.mode.multichannel"], &["image.mode.grayscale", "image.mode.rgb"]] {
        let command = steps.join(", ");
        let steps = steps.iter().map(|id| ActionStep::new(*id, json!({}))).collect();
        let mut s = session();
        s.actions_mut().list.push(Action::new("Convert", steps)).unwrap();
        target(&mut s, "red");
        let before = view(&s);
        let past = s.active().unwrap().history.past_len();
        s.execute("actions.play", json!({"action": "Convert"})).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), past + 1, "{command}: one state");
        let after = view(&s);
        assert_ne!(after, before, "{command}");
        assert!(s.undo());
        assert_eq!(view(&s), before, "{command}");
        target(&mut s, "blue");
        assert!(s.redo());
        assert_eq!(view(&s), after, "{command}");
    }
}

/// A conversion folded into Delete Channel: redo makes both changes to the view.
#[test]
fn redo_of_a_mode_change_folded_into_another_step_targets_the_composite() {
    let mut s = session();
    target(&mut s, "red");
    let before = view(&s);
    s.execute("channel.delete", json!({"channel": "Alpha 1", "coalesce": "both"})).unwrap();
    s.execute("image.mode.cmyk", json!({"coalesce": "both"})).unwrap();
    assert!(s.undo());
    assert_eq!(view(&s), before);
    assert_eq!(s.active().unwrap().doc.channels.len(), 1, "one state");
    assert!(s.redo());
    assert_whole_composite(&s, "redo");
}

/// The history limit drops the conversions' own states while the action still plays: its one state goes back to Red all
/// the same.
#[test]
fn undo_of_an_action_past_the_history_limit_returns_to_the_first_view() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut s = session();
    let mut steps: Vec<_> = ["image.mode.cmyk", "image.mode.rgb"].iter().map(|id| ActionStep::new(*id, json!({}))).collect();
    steps.extend((1..5).map(|x| ActionStep::new("select.rect", json!({"x": x, "y": 0, "width": 9, "height": 9}))));
    s.actions_mut().list.push(Action::new("Round trip", steps)).unwrap();
    target(&mut s, "red");
    let before = view(&s);
    s.active_mut().unwrap().history.max_states = 2;
    s.execute("actions.play", json!({"action": "Round trip"})).unwrap();
    assert_ne!(view(&s), before);
    assert!(s.undo());
    assert_eq!(view(&s), before);
}

/// The same for a step before the action: its state is dropped while the action plays and comes back with the view its
/// undo returns to.
#[test]
fn an_action_past_the_history_limit_keeps_the_views_of_earlier_steps() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut s = session();
    let steps = ["image.mode.cmyk", "image.mode.rgb"].iter().map(|id| ActionStep::new(*id, json!({}))).collect();
    s.actions_mut().list.push(Action::new("Round trip", steps)).unwrap();
    // The current state and two to undo: the action and New Channel.
    s.active_mut().unwrap().history.max_states = 3;
    target(&mut s, "red");
    let before = view(&s);
    s.execute("channel.new", json!({})).unwrap();
    s.execute("actions.play", json!({"action": "Round trip"})).unwrap();
    assert!(s.undo(), "the action");
    assert!(s.undo(), "New Channel");
    assert_eq!(s.active().unwrap().doc.channels.len(), 1);
    assert_eq!(view(&s), before);
}

/// Folded conversions with different channel counts and a deleted channel between them: redo keeps the alpha channel
/// alone on the canvas.
#[test]
fn redo_of_folded_mode_changes_keeps_an_alpha_channel_shown_alone() {
    let mut s = session();
    s.execute("channel.new", json!({})).unwrap();
    target(&mut s, "Alpha 1");
    let fold = [("image.mode.cmyk", json!({"coalesce": "all"})), ("channel.delete", json!({"channel": "Alpha 2", "coalesce": "all"}))];
    for (command, params) in fold.into_iter().chain([("image.mode.rgb", json!({"coalesce": "all"}))]) {
        s.execute(command, params).unwrap();
    }
    let after = view(&s);
    assert_eq!((after.target, after.visible_colors(3)), (ChannelTarget::Alpha(0), 0));
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.channels.len(), 2, "one state");
    assert!(s.redo());
    let again = view(&s);
    assert_eq!((again.target, again.visible_colors(3), again.alpha_shown(0)), (ChannelTarget::Alpha(0), 0, true));
}

/// With History States at 1 the state before a coalesced run is held out of the list, and undo still takes the
/// channel view back to the one from before the mode change (#31119).
#[test]
fn undo_of_a_coalesced_mode_change_at_limit_one_restores_the_view() {
    let mut s = session();
    s.active_mut().unwrap().history.max_states = 1;
    target(&mut s, "red");
    let before = view(&s);
    s.execute("image.adjustments.invert", json!({"coalesce": "k"})).unwrap();
    s.execute("image.mode.cmyk", json!({"coalesce": "k"})).unwrap();
    assert_whole_composite(&s, "after the mode change");
    assert!(s.undo());
    assert_eq!(view(&s), before);
}
