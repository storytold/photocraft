//! #18435: in a run started with Use Legacy Undo Shortcuts, ⌘Z (`edit.toggleLastState`) toggles
//! one step, held off the History list while it is undone, and takes a run of Step Backward /
//! Step Forward moves back as one state change. The Edit menu's first entry names what it does.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::edit_cmds::legacy_toggle_label;
use crate::prefs::SavedPrefsExt;

/// ⌘Z, ⌥⌘Z and ⇧⌘Z in a legacy run: the commands the keys run.
const TOGGLE: &str = "edit.toggleLastState";
const BACK: &str = "history.stepBackward";
const FORWARD: &str = "history.stepForward";

/// The measured history, oldest first; the last one is current. The reference's Select Canvas
/// is Select All's step here.
const STEPS: [&str; 8] = ["New", "Select All", "Fill", "Deselect", "Invert", "Gaussian Blur", "New Layer", "New Channel"];

/// A session whose preferences loaded with the box on (`legacy`) or off: the run's undo keys.
fn run(legacy: bool) -> Session {
    let mut s = crate::session();
    s.load_prefs_json(&json!({"useLegacyUndoShortcuts": legacy}).to_string()).unwrap();
    assert_eq!(s.prefs().legacy_undo_keys, legacy);
    s
}

/// The measured document: `New | Select All | Fill | Deselect | Invert | Gaussian Blur | New
/// Layer | New Channel`, made by the commands that record those steps.
fn measured(legacy: bool) -> Session {
    let mut s = run(legacy);
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    press(&mut s, "select.all");
    // Edit › Fill is the shell's: the engine records the same step.
    s.edit("Fill", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 64, 64), &[0.2, 0.4, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    for id in ["select.deselect", "image.adjustments.invert", "filter.blur.gaussianBlur", "layer.new.layer", "channel.new"] {
        press(&mut s, id);
    }
    assert_eq!(listed(&s), names(&STEPS), "the measured history");
    assert_eq!(current(&s), "New Channel");
    s
}

fn names(steps: &[&str]) -> Vec<String> {
    steps.iter().map(|step| (*step).to_string()).collect()
}

/// Every row of the History list: the earlier states and the current one, then the later
/// (greyed) ones.
fn listed(s: &Session) -> Vec<String> {
    let st = s.active().unwrap();
    st.history.entries().into_iter().chain(st.history.redo_labels().map(str::to_string)).collect()
}

/// The current state's name.
fn current(s: &Session) -> String {
    let st = s.active().unwrap();
    st.history.entries()[st.history.past_len()].clone()
}

/// The history `document.inspect` reports.
fn inspected_history(s: &mut Session) -> Vec<String> {
    let inspected = s.execute("document.inspect", json!({})).unwrap();
    serde_json::from_value(inspected["history"].clone()).unwrap()
}

/// The document's alpha channels: New Channel adds one.
fn channel_count(s: &Session) -> usize {
    s.active().unwrap().doc.channels.len()
}

fn press(s: &mut Session, id: &str) {
    s.execute(id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
}

#[test]
fn the_measured_sequence_gives_the_measured_states_and_labels() {
    let mut s = measured(true);
    assert_eq!(legacy_toggle_label(&s), "Undo New Channel");
    // Key, current state after it, the Edit menu's first entry after it.
    let sequence = [
        (TOGGLE, "New Layer", "Redo New Channel"),
        (TOGGLE, "New Channel", "Undo New Channel"),
        (BACK, "New Layer", "Undo State Change"),
        (BACK, "Gaussian Blur", "Undo State Change"),
        (TOGGLE, "New Channel", "Redo State Change"),
        (TOGGLE, "Gaussian Blur", "Undo State Change"),
        (FORWARD, "New Layer", "Undo State Change"),
        (TOGGLE, "New Channel", "Redo State Change"),
        (TOGGLE, "New Layer", "Undo State Change"),
    ];
    for (n, (key, state, label)) in sequence.into_iter().enumerate() {
        press(&mut s, key);
        let at = format!("press {} ({key})", n + 1);
        assert_eq!(current(&s), state, "{at}");
        assert_eq!(legacy_toggle_label(&s), label, "{at}");
        // Only the first ⌘Z takes a state off the list; nothing adds one.
        let rows = if n == 0 { &STEPS[..7] } else { &STEPS[..] };
        assert_eq!(listed(&s), names(rows), "{at}");
    }
}

#[test]
fn an_undone_step_is_held_off_the_list_and_a_step_discards_it() {
    let mut s = measured(true);
    let channels = channel_count(&s);
    press(&mut s, TOGGLE);
    assert!(!inspected_history(&mut s).contains(&"New Channel".to_string()), "not in document.inspect's history");
    assert_eq!(s.active().unwrap().history.redo_labels().count(), 0, "nor a greyed row");
    assert!(channel_count(&s) < channels, "the step is undone");
    assert!(!s.is_enabled(FORWARD), "Step Forward has no later state");
    assert!(s.execute(FORWARD, json!({})).is_err());

    // ⌘Z brings the same step back.
    press(&mut s, TOGGLE);
    assert_eq!(inspected_history(&mut s), names(&STEPS));
    assert_eq!(channel_count(&s), channels);

    // Undone again, then a Step Backward: it is gone for good.
    press(&mut s, TOGGLE);
    press(&mut s, BACK);
    assert_eq!(current(&s), "Gaussian Blur");
    assert_eq!(listed(&s), names(&STEPS[..7]), "one state fewer");
    press(&mut s, FORWARD);
    assert_eq!(current(&s), "New Layer");
    assert!(!s.is_enabled(FORWARD), "no later state to step to");
    assert!(channel_count(&s) < channels);
}

#[test]
fn a_toggle_after_a_click_in_the_history_list_redoes_as_today() {
    let mut s = measured(true);
    press(&mut s, BACK);
    // A click on Deselect ends the run of steps.
    s.execute("history.selectState", json!({"state": 3})).unwrap();
    assert_eq!(current(&s), "Deselect");
    assert_eq!(legacy_toggle_label(&s), "Redo Invert");
    press(&mut s, TOGGLE);
    assert_eq!(current(&s), "Invert");
    assert_eq!(listed(&s), names(&STEPS), "the later states stay listed");
}

#[test]
fn with_the_box_off_toggle_last_state_and_the_steps_stay_as_today() {
    let mut s = measured(false);
    // Toggle Last State undoes, leaving the step greyed, then redoes it.
    press(&mut s, TOGGLE);
    assert_eq!(current(&s), "New Layer");
    assert_eq!(listed(&s), names(&STEPS), "the undone step stays listed");
    assert!(s.is_enabled(FORWARD));
    press(&mut s, TOGGLE);
    assert_eq!(current(&s), "New Channel");
    // Steps are no state change: Toggle Last State redoes one step.
    press(&mut s, BACK);
    press(&mut s, BACK);
    assert_eq!(current(&s), "Gaussian Blur");
    press(&mut s, TOGGLE);
    assert_eq!(current(&s), "New Layer");
    let history = &s.active().unwrap().history;
    assert!(history.step_run().is_none() && history.held_label().is_none(), "no legacy bookkeeping");
    assert_eq!(listed(&s), names(&STEPS));
}

#[test]
fn limit_one_legacy_toggle_names_the_step_it_undoes() {
    let mut s = run(true);
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.active_mut().unwrap().history.max_states = 1;
    s.edit("Fill", |doc, _| {
        doc.name = "F".into();
        Ok(())
    })
    .unwrap();
    assert_eq!(legacy_toggle_label(&s), "Undo Fill");
    press(&mut s, TOGGLE);
    assert_eq!(legacy_toggle_label(&s), "Redo Fill");
    press(&mut s, TOGGLE);
    assert_eq!(legacy_toggle_label(&s), "Undo Fill");
}
