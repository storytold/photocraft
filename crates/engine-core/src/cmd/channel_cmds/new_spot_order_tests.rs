//! A new spot channel goes before the alpha channels and becomes the active channel; the other channels keep their own
//! eyes (#27562).

use serde_json::json;

use super::ChannelTarget;
use crate::Session;
use crate::channel_cmds::ChannelView;

fn document(channels: &[&str]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8, "background": "white"})).unwrap();
    for name in channels {
        s.execute("channel.new", json!({"name": name})).unwrap();
    }
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s
}

fn new_spot(s: &mut Session, name: &str) -> usize {
    let made = s.execute("channel.newSpot", json!({"name": name, "fromSelection": false})).unwrap();
    usize::try_from(made["channel"].as_u64().unwrap()).unwrap()
}

fn view(s: &Session) -> &ChannelView {
    &s.active().unwrap().channel_view
}

fn names(s: &Session) -> Vec<&str> {
    s.active().unwrap().doc.channels.iter().map(|c| c.name.as_str()).collect()
}

/// The alpha and spot channels whose eye is on.
fn shown(s: &Session) -> Vec<&str> {
    names(s).into_iter().enumerate().filter(|(i, _)| view(s).alpha_shown(*i)).map(|(_, name)| name).collect()
}

/// The name of the targeted alpha or spot channel.
fn active(s: &Session) -> Option<&str> {
    match view(s).target {
        ChannelTarget::Alpha(i) => names(s).get(i).copied(),
        _ => None,
    }
}

fn set_eye(s: &mut Session, channel: &str, visible: bool) {
    s.execute("channel.setVisible", json!({"channel": channel, "visible": visible})).unwrap();
}

#[test]
fn new_spot_channels_follow_each_other_before_the_alpha_channels() {
    let mut s = document(&["Alpha 1", "Alpha 2"]);
    assert_eq!(new_spot(&mut s, "First"), 0);
    assert_eq!(new_spot(&mut s, "Second"), 1);
    assert_eq!(names(&s), ["First", "Second", "Alpha 1", "Alpha 2"]);
    assert_eq!(active(&s), Some("Second"));
}

#[test]
fn in_multichannel_a_new_ink_follows_the_inks_and_is_the_only_one_active() {
    let mut s = document(&[]);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("channel.new", json!({"name": "Saved"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(view(&s).all_inks);
    assert_eq!(new_spot(&mut s, "Varnish"), 3);
    assert_eq!(names(&s), ["Cyan", "Magenta", "Yellow", "Varnish", "Saved"]);
    assert_eq!((active(&s), view(&s).all_inks), (Some("Varnish"), false));
    assert_eq!(shown(&s), ["Cyan", "Magenta", "Yellow", "Varnish"]);
}

/// An edit straight after it changes the ink and leaves the layer alone.
#[test]
fn the_next_edit_goes_to_the_new_spot_channel() {
    let mut s = document(&["Alpha 1"]);
    let i = new_spot(&mut s, "Ink");
    let ink = |s: &Session| s.active().unwrap().doc.channels[i].surface.sample_channel(4, 4, 0);
    let before = ink(&s);
    s.execute("image.adjustments.invert", json!({})).unwrap();
    assert_eq!(ink(&s), 1.0 - before);
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    assert_eq!(layer.rgba(4, 4), [1.0; 4], "the layer stays white");
}

#[test]
fn every_channel_keeps_its_own_eye_and_the_colors_show() {
    let mut s = document(&["Hidden", "Seen"]);
    set_eye(&mut s, "Seen", true);
    new_spot(&mut s, "Ink");
    assert_eq!(shown(&s), ["Ink", "Seen"]);
    assert_eq!(view(&s).visible_colors(3), 3);
    // Also from a lone colour channel, which had hidden the two others.
    let mut s = document(&["Hidden"]);
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    new_spot(&mut s, "Ink");
    assert_eq!((view(&s).visible_colors(3), shown(&s), active(&s)), (3, vec!["Ink"], Some("Ink")));
}

/// A layer mask shown alone would hide the colours and the ink; a mask shown as a tint over the picture stays.
#[test]
fn a_mask_shown_alone_gives_way_to_the_picture() {
    for (mode, stays) in [("gray", false), ("overlay", true)] {
        let mut s = document(&["Alpha 1"]);
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("view.layerMask", json!({"mode": mode})).unwrap();
        assert!(view(&s).layer_mask.is_some());
        new_spot(&mut s, "Ink");
        assert_eq!((view(&s).layer_mask.is_some(), view(&s).visible_colors(3), shown(&s)), (stays, 3, vec!["Ink"]), "{mode}");
        assert!(s.undo());
        assert!(view(&s).layer_mask.is_some(), "{mode}: undo shows the mask again");
    }
}

/// RGB, Red, Green and Blue have 2 to 5; the new spot channel takes the 6 `Alpha 1` had.
#[test]
fn the_number_shortcuts_follow_the_new_order() {
    let mut s = document(&["Alpha 1"]);
    new_spot(&mut s, "Spot Color 1");
    for (slot, name) in [(7, "Alpha 1"), (6, "Spot Color 1")] {
        s.execute(&format!("channel.target.slot{slot}"), json!({})).unwrap();
        assert_eq!(active(&s), Some(name), "slot {slot}");
    }
}

#[test]
fn undo_brings_back_the_earlier_channel_and_eyes() {
    for earlier in [json!("Alpha 2"), json!("red"), json!("composite")] {
        let mut s = document(&["Alpha 1", "Alpha 2"]);
        s.execute("channel.target", json!({"channel": earlier})).unwrap();
        set_eye(&mut s, "Alpha 1", true);
        let (before, steps) = (view(&s).clone(), s.active().unwrap().history.past_len());
        new_spot(&mut s, "Ink");
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one history state");
        assert!(s.undo());
        assert_eq!((names(&s), view(&s)), (vec!["Alpha 1", "Alpha 2"], &before), "from {earlier}");
    }
}

/// Redo moves the eyes and the target the user has then with their channels.
#[test]
fn after_redo_every_eye_and_the_target_belong_to_their_own_channel() {
    let mut s = document(&["Alpha 1", "Alpha 2"]);
    set_eye(&mut s, "Alpha 2", true);
    new_spot(&mut s, "Ink");
    assert!(s.undo());
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    assert!(s.redo());
    assert_eq!((shown(&s), active(&s)), (vec!["Ink", "Alpha 1"], Some("Alpha 1")));
}

/// Two spot channels made as one coalesced history row: Undo brings back the view from before
/// the row, Redo moves the eyes and the target for both.
#[test]
fn coalesced_new_spot_channels_keep_their_view_for_undo_and_redo() {
    let mut s = document(&["Alpha 1"]);
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    set_eye(&mut s, "Alpha 1", false);
    let (before, steps) = (view(&s).clone(), s.active().unwrap().history.past_len());
    for name in ["First", "Second"] {
        let made = s.execute("channel.newSpot", json!({"name": name, "fromSelection": false, "coalesce": "spots"})).unwrap();
        assert!(made["channel"].is_u64());
    }
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one history state");
    assert!(s.undo());
    assert_eq!((names(&s), view(&s)), (vec!["Alpha 1"], &before));
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    assert!(s.redo());
    assert_eq!((names(&s), active(&s)), (vec!["First", "Second", "Alpha 1"], Some("Alpha 1")));
    assert_eq!(view(&s).target, ChannelTarget::Alpha(2));
}

/// The same when the row began with a step that has no view to keep.
#[test]
fn a_new_spot_channel_that_joins_an_earlier_step_keeps_its_view_for_undo_and_redo() {
    let mut s = document(&["Alpha 1"]);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    let (before, steps) = (view(&s).clone(), s.active().unwrap().history.past_len());
    s.execute("layer.renameLayer", json!({"name": "Paper", "coalesce": "both"})).unwrap();
    s.execute("channel.newSpot", json!({"name": "Ink", "fromSelection": false, "coalesce": "both"})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one history state");
    assert!(s.undo());
    assert_eq!((names(&s), view(&s)), (vec!["Alpha 1"], &before));
    assert!(s.redo());
    assert_eq!((names(&s), shown(&s)), (vec!["Ink", "Alpha 1"], vec!["Ink"]));
}

/// Redo looks for the saved ink among the channels there were when Quick Mask was left, not among the ones left at the end.
#[test]
fn redo_of_leaving_quick_mask_and_deleting_an_ink_in_one_state_targets_the_saved_ink() {
    let mut s = document(&[]);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "Yellow"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    s.execute("select.editInQuickMaskMode", json!({"on": false, "coalesce": "leave"})).unwrap();
    s.execute("channel.delete", json!({"channel": "Cyan", "coalesce": "leave"})).unwrap();
    assert_eq!((active(&s), s.active().unwrap().history.past_len()), (Some("Yellow"), steps + 1));
    assert!(s.undo() && s.redo());
    assert_eq!((names(&s), active(&s)), (vec!["Magenta", "Yellow"], Some("Yellow")));
}

/// Deleting the current state goes back like Undo, also with Allow Non-Linear History, which deletes only that state,
/// and when another layer is active by then: the view belongs to the layer of the state before.
#[test]
fn deleting_the_state_of_a_new_spot_channel_brings_the_view_back() {
    for (non_linear, target) in [(false, "Alpha 1"), (true, "Alpha 1"), (false, "mask"), (true, "mask")] {
        let mut s = document(&["Alpha 1"]);
        s.execute("history.options", json!({"allowNonLinearHistory": non_linear})).unwrap();
        s.execute("layer.new.layer", json!({"name": "Plain"})).unwrap();
        let plain = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.new.layer", json!({"name": "Masked"})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": target})).unwrap();
        let before = view(&s).clone();
        new_spot(&mut s, "Ink");
        let row = s.active().unwrap().history.past_len();
        s.execute("layer.select", json!({"layer": plain.0})).unwrap();
        s.execute("history.deleteState", json!({"state": row})).unwrap();
        assert_eq!((names(&s), view(&s)), (vec!["Alpha 1"], &before), "non-linear {non_linear}, from {target}");
    }
}

/// With Allow Non-Linear History a new state goes after the later ones, which stay: Undo leaves it for the last of them.
#[test]
fn undo_to_a_later_state_that_stayed_brings_the_view_back() {
    let mut s = document(&["Alpha 1"]);
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.undo());
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    set_eye(&mut s, "Alpha 1", true);
    let before = view(&s).clone();
    new_spot(&mut s, "Ink");
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.layers.len(), 2, "the state that stayed");
    assert_eq!((names(&s), view(&s)), (vec!["Alpha 1"], &before));
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    assert!(s.redo());
    assert_eq!((names(&s), active(&s)), (vec!["Ink", "Alpha 1"], Some("Alpha 1")));
}

/// The state that stayed can hold other channels than the one the new step started from. Undo and Redo take the eyes and the
/// target to the place of their own channel all the same.
#[test]
fn undo_to_a_later_state_with_other_channels_keeps_the_target_on_its_channel() {
    let spot = |name: &str| ("channel.newSpot", json!({"name": name, "fromSelection": false}));
    let delete = ("channel.delete", json!({"channel": "Alpha 1"}));
    let swap = ("channel.move", json!({"channel": "Alpha 2", "to": 0}));
    let stays = [
        (spot("First"), vec!["First", "Alpha 1", "Alpha 2"]),
        (("channel.new", json!({"name": "Alpha 3"})), vec!["Alpha 1", "Alpha 2", "Alpha 3"]),
        (delete.clone(), vec!["Alpha 2"]),
        (swap.clone(), vec!["Alpha 2", "Alpha 1"]),
    ];
    let steps = [
        (spot("Ink"), vec!["Ink", "Alpha 1", "Alpha 2"], vec!["Ink", "Alpha 2"]),
        (delete, vec!["Alpha 2"], vec!["Alpha 2"]),
        (swap, vec!["Alpha 2", "Alpha 1"], vec!["Alpha 2"]),
    ];
    for (((first, params), stayed), ((step, step_params), made, seen)) in stays.iter().flat_map(|a| steps.iter().map(move |b| (a, b))) {
        let mut s = document(&["Alpha 1", "Alpha 2"]);
        s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
        s.execute(first, params.clone()).unwrap();
        assert!(s.undo());
        s.execute("channel.target", json!({"channel": "Alpha 2"})).unwrap();
        s.execute(step, step_params.clone()).unwrap();
        assert!(s.undo());
        assert_eq!((names(&s), shown(&s), active(&s)), (stayed.clone(), vec!["Alpha 2"], Some("Alpha 2")), "{first}, {step}, undone");
        assert!(s.redo());
        assert_eq!((names(&s), shown(&s), active(&s)), (made.clone(), seen.clone(), Some("Alpha 2")), "{first}, {step}, redone");
        // Without the state that stayed, Redo makes both changes at once.
        let between = s.active().unwrap().history.past_len() - 1;
        s.execute("history.deleteState", json!({"state": between})).unwrap();
        assert!(s.undo());
        assert_eq!(names(&s), ["Alpha 1", "Alpha 2"]);
        s.execute("channel.target", json!({"channel": "Alpha 2"})).unwrap();
        assert!(s.redo());
        assert_eq!((names(&s), active(&s)), (made.clone(), Some("Alpha 2")), "{first}, {step}, joined");
    }
}

/// History panel › Delete of a state between two others makes one step of the two steps beside it.
#[test]
fn deleting_a_state_between_two_others_joins_what_their_steps_keep() {
    // The first new spot channel's state goes while it is an earlier state, the current one and a later one.
    for undone in 0..=2 {
        let mut s = document(&["Alpha 1"]);
        s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
        s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
        let before = view(&s).clone();
        new_spot(&mut s, "First");
        let first = s.active().unwrap().history.past_len();
        new_spot(&mut s, "Second");
        for _ in 0..undone {
            assert!(s.undo());
        }
        s.execute("history.deleteState", json!({"state": first})).unwrap();
        assert!(undone > 0 || s.undo());
        assert_eq!((names(&s), view(&s)), (vec!["Alpha 1"], &before), "{undone} undone");
        assert!(s.redo());
        assert_eq!((names(&s), active(&s)), (vec!["First", "Second", "Alpha 1"], Some("Alpha 1")), "{undone} undone");
    }

    // A state that kept no view, before the one of a new spot channel.
    let mut s = document(&["Alpha 1"]);
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let between = s.active().unwrap().history.past_len();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    let before = view(&s).clone();
    new_spot(&mut s, "Ink");
    s.execute("history.deleteState", json!({"state": between})).unwrap();
    assert!(s.undo());
    assert_eq!((names(&s), view(&s)), (vec!["Alpha 1"], &before));
}

/// Not measured, so kept: in Quick Mask the mask stays what is edited, and leaving it targets the ink from before.
#[test]
fn in_quick_mask_the_mask_stays_active_and_the_saved_ink_moves_with_its_channel() {
    let mut s = document(&["Alpha 1"]);
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    new_spot(&mut s, "Ink");
    assert_eq!((view(&s).target, shown(&s)), (ChannelTarget::Composite, vec!["Ink"]));

    let mut s = document(&[]);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    // An alpha channel saved as the target on entry sits after the inks, so the new ink moves it down.
    s.execute("channel.new", json!({"name": "Saved"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    new_spot(&mut s, "Varnish");
    s.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();
    assert_eq!(active(&s), Some("Saved"));
}
