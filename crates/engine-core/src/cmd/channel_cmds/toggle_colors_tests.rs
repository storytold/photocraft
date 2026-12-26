//! The key left of 1 (`channel.toggleColors`, #29289) shows the colour channels under the channel that is active, or
//! hides them again, as the reference application does.

use super::*;
use crate::mask_view_cmds::MaskViewMode;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s
}

/// Runs the command and returns which colour channels are shown.
fn toggle(s: &mut Session) -> Vec<bool> {
    let target = s.active().unwrap().channel_view.target;
    let list = s.execute("channel.toggleColors", json!({})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, target, "the active channel stays active");
    list["colors"].as_array().unwrap().iter().map(|c| c["visible"] == true).collect()
}

#[test]
fn an_active_alpha_gets_and_loses_the_picture_under_it() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    assert_eq!(toggle(&mut s), [true; 3]);
    assert!(s.active().unwrap().channel_view.alpha_shown(0), "the alpha is still drawn");
    assert_eq!(toggle(&mut s), [false; 3]);
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no history step");
    // One eye on: the rest join it first.
    s.execute("channel.setVisible", json!({"channel": "green", "visible": true})).unwrap();
    assert_eq!(toggle(&mut s), [true; 3]);
}

#[test]
fn colour_channels_with_nothing_else_shown_never_go_dark() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert_eq!(toggle(&mut s), [true; 3], "Red alone gets the others");
    assert_eq!(toggle(&mut s), [true; 3]);
    // A layer mask that is not shown doesn't count, active or not.
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert_eq!(toggle(&mut s), [true; 3]);
}

#[test]
fn a_shown_spot_channel_is_part_of_the_picture_unless_it_is_the_target() {
    let mut s = session();
    s.execute("channel.newSpot", json!({"name": "Ink"})).unwrap();
    assert!(s.active().unwrap().channel_view.alpha_shown(1), "New Spot Channel shows it");
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("channel.setVisible", json!({"channel": "Alpha 1", "visible": false})).unwrap();
    let rev = s.active_tracked().unwrap().revision();
    assert_eq!(toggle(&mut s), [true; 3], "the colours stay with only a spot ink shown");
    assert_eq!(s.active_tracked().unwrap().revision(), rev, "and nothing changed");
    // Part of the picture too when the colours are not all shown: they come back.
    s.execute("channel.setVisible", json!({"channel": "green", "visible": false})).unwrap();
    assert_eq!(toggle(&mut s), [true; 3]);
    // As the target it is the channel the press works under, as an alpha is.
    s.execute("channel.target", json!({"channel": "Ink"})).unwrap();
    // Targeting it hides the colours: the first press shows them, the second hides them again.
    assert_eq!(toggle(&mut s), [true; 3]);
    assert_eq!(toggle(&mut s), [false; 3]);
    assert!(s.active().unwrap().channel_view.alpha_shown(1), "the ink stays");
}

#[test]
fn a_press_that_changes_nothing_leaves_the_tracked_revision_alone() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let rev = |s: &Session| s.active_tracked().unwrap().revision();
    let before = rev(&s);
    assert_eq!(toggle(&mut s), [true; 3]);
    assert_eq!(rev(&s), before, "nothing changed, so the revision didn't move");
}

#[test]
fn a_floating_selection_stays_floating() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 2})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    let steps = s.active().unwrap().history.past_len();
    toggle(&mut s);
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "the piece is still floating");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no step for the move");
}

#[test]
fn a_shown_layer_mask_switches_between_overlay_and_gray() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let mode = |s: &Session| crate::mask_view_cmds::current(s.active().unwrap()).map(|v| v.mode);
    s.execute("layer.toggleMaskOverlay", json!({})).unwrap();
    toggle(&mut s);
    assert_eq!(mode(&s), Some(MaskViewMode::Gray), "the mask alone");
    assert_eq!(toggle(&mut s), [true; 3]);
    assert_eq!(mode(&s), Some(MaskViewMode::Overlay), "the picture is back under the mask");
    // Leaving the mask view from the mask alone gives the normal picture.
    toggle(&mut s);
    s.execute("layer.toggleMaskOverlay", json!({})).unwrap();
    let st = s.active().unwrap();
    assert!(st.channel_view.is_plain(&st.doc));
    // With an alpha shown too, the colours go and both stay.
    s.execute("layer.toggleMaskOverlay", json!({})).unwrap();
    s.execute("channel.setVisible", json!({"channel": "Alpha 1", "visible": true})).unwrap();
    assert_eq!(toggle(&mut s), [false; 3]);
    assert_eq!(mode(&s), Some(MaskViewMode::Overlay));
    assert!(s.active().unwrap().channel_view.alpha_shown(0));
    assert_eq!(toggle(&mut s), [true; 3]);
}

#[test]
fn the_quick_mask_counts_as_a_shown_channel() {
    let mut s = session();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(toggle(&mut s), [false; 3]);
    assert_eq!(toggle(&mut s), [true; 3]);
}

#[test]
fn it_is_refused_without_a_document() {
    let mut s = crate::session();
    assert!(!s.is_enabled("channel.toggleColors"));
    assert!(s.execute("channel.toggleColors", json!({})).is_err());
}
