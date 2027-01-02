//! #30339: Edit › Toggle Last State after a click on a History state swaps the clicked state with the state the document
//! was on before the click, and again. Cases not measured (several clicks in a row, a snapshot) and Use Legacy Undo
//! Shortcuts keep their behaviour.

use serde_json::json;

use crate::Session;
use crate::prefs::SavedPrefsExt;

const TOGGLE: &str = "edit.toggleLastState";

fn session(legacy: bool) -> Session {
    let mut s = crate::session();
    s.load_prefs_json(&json!({"useLegacyUndoShortcuts": legacy}).to_string()).unwrap();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    for id in ["layer.new.layer", "select.all", "select.deselect", "layer.new.layer", "select.all", "select.deselect"] {
        s.execute(id, json!({})).unwrap();
    }
    s
}

fn at(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn click(s: &mut Session, row: usize) {
    s.execute("history.selectState", json!({"state": row})).unwrap();
}

fn toggle(s: &mut Session) {
    s.execute(TOGGLE, json!({})).unwrap();
}

#[test]
fn after_a_click_it_swaps_the_clicked_state_and_the_one_before() {
    let mut s = session(false);
    let newest = at(&s);
    click(&mut s, 2);
    for want in [newest, 2, newest, 2] {
        toggle(&mut s);
        assert_eq!(at(&s), want);
    }
}

#[test]
fn it_works_for_a_click_on_a_later_state_too() {
    let mut s = session(false);
    for _ in 0..4 {
        s.execute("history.stepBackward", json!({})).unwrap();
    }
    assert_eq!(at(&s), 2);
    click(&mut s, 5);
    for want in [2, 5, 2] {
        toggle(&mut s);
        assert_eq!(at(&s), want);
    }
}

#[test]
fn several_clicks_in_a_row_keep_todays_behaviour() {
    let mut s = session(false);
    click(&mut s, 5);
    click(&mut s, 2);
    toggle(&mut s);
    assert_eq!(at(&s), 3, "redoes one step");
}

#[test]
fn a_third_click_in_a_row_stays_unarmed_too() {
    let mut s = session(false);
    click(&mut s, 5);
    click(&mut s, 2);
    click(&mut s, 0);
    toggle(&mut s);
    assert_eq!(at(&s), 1, "redoes one step");
}

#[test]
fn a_new_step_ends_it() {
    let mut s = session(false);
    click(&mut s, 2);
    s.execute("layer.new.layer", json!({})).unwrap();
    let newest = at(&s);
    toggle(&mut s);
    assert_eq!(at(&s), newest - 1, "undoes the new step");
    toggle(&mut s);
    assert_eq!(at(&s), newest);
}

#[test]
fn undo_after_a_click_ends_it() {
    let mut s = session(false);
    click(&mut s, 3);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(at(&s), 2);
    // Greyed after Undo (#29663): nothing moves.
    assert!(!s.is_enabled(TOGGLE));
}

#[test]
fn a_click_on_the_current_state_arms_nothing() {
    let mut s = session(false);
    let newest = at(&s);
    click(&mut s, newest);
    toggle(&mut s);
    assert_eq!(at(&s), newest - 1);
}

/// A click on the current state moves nothing, so the click after it is the first of a run and arms the swap.
#[test]
fn a_click_after_a_click_on_the_current_state_still_arms_the_swap() {
    let mut s = session(false);
    let newest = at(&s);
    click(&mut s, newest);
    click(&mut s, 3);
    toggle(&mut s);
    assert_eq!(at(&s), newest, "back to the state before the real click, not one redo step");
    toggle(&mut s);
    assert_eq!(at(&s), 3);
}

/// A second click on the clicked row is a click of the run: it keeps today's behaviour (redo one step).
#[test]
fn clicking_the_clicked_state_again_leaves_the_swap_disarmed() {
    let mut s = session(false);
    click(&mut s, 2);
    click(&mut s, 2);
    toggle(&mut s);
    assert_eq!(at(&s), 3, "redoes one step, not back to the state before the click");
}

#[test]
fn a_click_after_a_fallback_toggle_stays_unarmed() {
    // Kept under its first name: a plain-step toggle leaves no click record, so the click after it arms the swap
    // like any first click (#30339); the toggle's own step does not count as an earlier click.
    let mut s = session(false);
    let newest = at(&s);
    toggle(&mut s);
    assert_eq!(at(&s), newest - 1, "no click yet: the toggle undoes the step");
    toggle(&mut s);
    assert_eq!(at(&s), newest, "and redoes it");
    click(&mut s, 2);
    for want in [newest, 2, newest] {
        toggle(&mut s);
        assert_eq!(at(&s), want);
    }
}

#[test]
fn toggling_back_brings_the_targeted_alpha_channel_back_with_it() {
    use crate::channel_cmds::ChannelTarget;
    let mut s = session(false);
    let before = at(&s);
    s.execute("channel.new", json!({})).unwrap();
    let with_channel = at(&s);
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Alpha(0));
    click(&mut s, before);
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Composite);
    toggle(&mut s);
    assert_eq!(at(&s), with_channel);
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Alpha(0), "the channel is targeted again, as Redo does");
}

#[test]
fn with_legacy_undo_shortcuts_it_is_unchanged() {
    let mut s = session(true);
    click(&mut s, 2);
    toggle(&mut s);
    assert_eq!(at(&s), 3, "the legacy toggle redoes one step, as before");
    toggle(&mut s);
    assert_eq!(at(&s), 4, "and goes on redoing");
}
