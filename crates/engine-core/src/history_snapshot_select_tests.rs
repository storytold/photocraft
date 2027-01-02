//! #30337: a click on a snapshot in the History panel shows the snapshot and lists no state for it. In linear history
//! the next step is then the only listed state; with Allow Non-Linear History the states stay.
//!
//! Each test builds a session and a document of its own. That is nearly all of its time, which is what the crate's
//! other tests of one command take (about 0.07 s in a debug build, 0.1 s on a busy machine).

use serde_json::json;

use crate::Session;

/// A document with the states "New", L1 and L2, and `Snapshot 1`, taken after L1: it holds Background and L1.
fn session() -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "L1"})).unwrap();
    let snap = s.execute("history.newSnapshot", json!({})).unwrap()["snapshot"].as_u64().unwrap();
    s.execute("layer.new.layer", json!({"name": "L2"})).unwrap();
    (s, snap)
}

fn click(s: &mut Session, snap: u64) {
    s.execute("history.selectSnapshot", json!({"snapshot": snap})).unwrap();
}

fn layer_names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.layers.iter().map(|l| l.name.clone()).collect()
}

/// The ids of the states the History panel lists, oldest first.
fn listed(s: &Session) -> Vec<u64> {
    let st = s.active().unwrap();
    st.history.row_ids().zip(super::listed_rows(st, 0)).filter(|(_, listed)| *listed).map(|(id, _)| id).collect()
}

/// The snapshot the document stands on.
fn on_snapshot(s: &Session) -> Option<u64> {
    super::current_snapshot(s.active().unwrap())
}

fn current(s: &Session) -> u64 {
    s.active().unwrap().history.current_id()
}

#[test]
fn a_click_shows_the_snapshot_and_lists_no_state_for_it() {
    let (mut s, snap) = session();
    let states = listed(&s);
    assert_eq!(layer_names(&s), ["Background", "L1", "L2"]);

    click(&mut s, snap);

    assert_eq!(layer_names(&s), ["Background", "L1"], "the document is the snapshot");
    assert_eq!(listed(&s), states, "the listed states are the same ones");
    assert_eq!(on_snapshot(&s), Some(snap), "the snapshot is the current item");
    assert!(!listed(&s).contains(&current(&s)), "no listed state is the current one");
    assert!(!s.is_enabled("edit.redo"), "Redo is greyed");
}

/// The states before the step are no rows while the document follows it. Not measured in the reference application:
/// they stay in the history as before this change, so Undo of the step lists them again.
#[test]
fn the_next_step_is_the_only_listed_state_in_linear_history() {
    let (mut s, snap) = session();
    let states = listed(&s);
    click(&mut s, snap);

    s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();

    let step = current(&s);
    assert_eq!(listed(&s), [step], "the states before it are no rows");
    assert_eq!(on_snapshot(&s), None);

    // Undo takes the step back to the snapshot, with the states as they were and the step as a later one.
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!((layer_names(&s), on_snapshot(&s)), (vec!["Background".to_owned(), "L1".to_owned()], Some(snap)));
    assert_eq!(listed(&s), [states, vec![step]].concat());
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!((listed(&s), on_snapshot(&s)), (vec![step], None));
}

/// A Type Mask being typed holds its states out of the list, which shows the state before them as the current one
/// (#13097): with the next step held that way, the list is still the snapshot's.
#[test]
fn the_states_stay_listed_while_the_next_step_is_held() {
    let (mut s, snap) = session();
    let states = listed(&s);
    click(&mut s, snap);
    s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();

    let st = s.active().unwrap();
    let held: Vec<u64> = st.history.row_ids().zip(super::listed_rows(st, 1)).filter(|(_, listed)| *listed).map(|(id, _)| id).collect();

    assert_eq!(held, [states, vec![current(&s)]].concat());
}

/// The click's own state is no row, so it takes no place in History States: at the limit the click pushes no state
/// off the list, also where the limit is one state.
#[test]
fn at_the_history_states_limit_a_click_drops_no_state() {
    for limit in [3, 1] {
        let (mut s, snap) = session();
        s.active_mut().unwrap().history.max_states = limit;
        // A step at the limit brings the list down to it.
        s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();
        let states = listed(&s);
        assert_eq!(states.len(), limit);

        click(&mut s, snap);

        assert_eq!((listed(&s), on_snapshot(&s)), (states, Some(snap)), "History States: {limit}");
        s.execute("layer.new.layer", json!({"name": "L4"})).unwrap();
        let step = current(&s);
        assert_eq!(listed(&s), [step], "History States: {limit}: the next step is the only one");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(on_snapshot(&s), Some(snap), "History States: {limit}: Undo returns to the snapshot");
        // Undo to its end and Redo to its end pass the same states.
        let mut back = vec![step, current(&s)];
        while s.is_enabled("edit.undo") {
            s.execute("edit.undo", json!({})).unwrap();
            back.push(current(&s));
        }
        let mut forward = vec![current(&s)];
        while s.is_enabled("edit.redo") {
            s.execute("edit.redo", json!({})).unwrap();
            forward.push(current(&s));
        }
        back.reverse();
        assert_eq!(forward, back, "History States: {limit}: Redo passes the states Undo passed");
    }
}

/// No more of the clicks' states than History States allows stay out of its count, so clicks alone cannot make the
/// history grow without end: past that, a click pushes the oldest state off, as every step does.
#[test]
fn past_history_states_clicks_a_click_drops_the_oldest_state() {
    let (mut s, snap) = session();
    let first = s.active().unwrap().snapshots()[0].id;
    s.active_mut().unwrap().history.max_states = 2;
    s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();
    let states = listed(&s);
    assert_eq!(states.len(), 2);
    click(&mut s, snap);
    click(&mut s, first);
    assert_eq!(listed(&s), states, "two clicks at History States 2 drop nothing");

    click(&mut s, snap);

    assert_eq!(listed(&s), states[1..]);
}

/// With Allow Non-Linear History the states stay listed after the next step. The click's own state stays too and is
/// no row: at the History States limit that step pushes one state off the list, as any step does, not two.
#[test]
fn at_the_limit_with_non_linear_history_the_next_step_drops_one_state() {
    let (mut s, snap) = session();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.active_mut().unwrap().history.max_states = 3;
    s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();
    let states = listed(&s);
    assert_eq!(states.len(), 3);
    click(&mut s, snap);

    s.execute("layer.new.layer", json!({"name": "L4"})).unwrap();

    assert_eq!(listed(&s), [&states[1..], &[current(&s)]].concat());
}

/// Not measured in the reference application: Undo right after the click does what it did before this change.
#[test]
fn undo_right_after_the_click_returns_to_the_state_before_it() {
    let (mut s, snap) = session();
    let (states, before) = (listed(&s), current(&s));
    click(&mut s, snap);

    s.execute("edit.undo", json!({})).unwrap();

    assert_eq!(layer_names(&s), ["Background", "L1", "L2"]);
    assert_eq!((listed(&s), current(&s), on_snapshot(&s)), (states, before, None));
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!((layer_names(&s), on_snapshot(&s)), (vec!["Background".to_owned(), "L1".to_owned()], Some(snap)), "Redo shows the snapshot again");
}

/// Not measured in the reference application: a click on another snapshot is a step of its own, as before this
/// change. It adds no row either, and its Undo returns to the first snapshot.
#[test]
fn a_click_on_another_snapshot_adds_no_row_and_its_undo_returns_to_the_first_one() {
    let (mut s, snap) = session();
    let first = s.active().unwrap().snapshots()[0].id;
    let states = listed(&s);
    click(&mut s, snap);

    click(&mut s, first);

    assert_eq!(layer_names(&s), ["Background"], "the document is the first snapshot");
    assert_eq!((listed(&s), on_snapshot(&s)), (states.clone(), Some(first)));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!((layer_names(&s), listed(&s), on_snapshot(&s)), (vec!["Background".to_owned(), "L1".to_owned()], states, Some(snap)));
}

/// Not measured in the reference application: a state set as the History Brush's source stays a row when the next
/// step starts the list anew, as the history keeps it when it would fall off at the History States limit.
#[test]
fn a_state_set_as_the_history_brush_source_stays_listed_after_the_next_step() {
    let (mut s, snap) = session();
    s.execute("history.setSource", json!({"state": 1})).unwrap();
    let source = s.active().unwrap().history.row_id(1).unwrap();
    click(&mut s, snap);

    s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();

    assert_eq!(listed(&s), [source, current(&s)]);
}

/// A duplicate's first state is its History Brush source without anyone having set it, and the history lets it fall
/// off at the limit: it goes from the list with the other states.
#[test]
fn a_history_brush_source_that_nobody_set_goes_with_the_other_states() {
    use crate::history_source_cmds::{HistorySource, source};
    let (mut s, _) = session();
    s.execute("image.duplicate", json!({})).unwrap();
    let opened = s.active().unwrap().snapshots()[0].id;
    click(&mut s, opened);
    assert_eq!(source(s.active().unwrap()), Some(HistorySource::State(0)), "the duplicate's first state is the source");

    s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();

    assert_eq!(listed(&s), [current(&s)]);
}

/// Takes the snapshot with this id off the list.
type Remove = fn(&mut Session, u64);

/// The two ways a snapshot goes: deleted, or replaced by a new one of its name.
const GONE: [(&str, Remove); 2] = [
    ("deleted", |s, snap| {
        s.execute("history.deleteSnapshot", json!({"snapshot": snap})).unwrap();
    }),
    ("replaced", |s, _| {
        s.execute("history.newSnapshot", json!({"name": "Snapshot 1", "replaceExisting": true})).unwrap();
    }),
];

/// A snapshot that is gone leaves the state that stood on it a row where the list shows that state: no snapshot's row
/// stands for it. It is still a state that a click made, so the step after it starts the list anew, and the list
/// stays as it is when the snapshot goes after that step.
#[test]
fn a_state_whose_snapshot_is_gone_is_a_row_and_the_next_step_still_starts_the_list_anew() {
    let delete = |s: &mut Session, snap: u64| s.execute("history.deleteSnapshot", json!({"snapshot": snap})).unwrap();
    let (mut s, snap) = session();
    let states = listed(&s);
    click(&mut s, snap);
    let stood = current(&s);

    delete(&mut s, snap);

    assert_eq!(on_snapshot(&s), None);
    assert_eq!(listed(&s), [states, vec![stood]].concat(), "the state is a row");
    s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();
    assert_eq!(listed(&s), [current(&s)], "the next step is the only listed state");

    let (mut s, snap) = session();
    click(&mut s, snap);
    s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();
    delete(&mut s, snap);
    assert_eq!(listed(&s), [current(&s)], "gone after the step, the list stays");
}

/// Such a state takes its place in History States again: at the limit the next step pushes the oldest state off.
/// Allow Non-Linear History keeps every state listed, which shows the count.
#[test]
fn a_state_whose_snapshot_is_gone_counts_in_history_states_again() {
    for (case, remove) in GONE {
        let (mut s, snap) = session();
        s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
        click(&mut s, snap);
        remove(&mut s, snap);
        let rows = listed(&s);
        s.active_mut().unwrap().history.max_states = rows.len();

        s.execute("layer.new.layer", json!({"name": "L3"})).unwrap();

        assert_eq!(listed(&s), [&rows[1..], &[current(&s)]].concat(), "{case}");
    }
}

/// The list reads the snapshots themselves: a state whose snapshot left them without the history hearing of it is a
/// row too, so the document never stands on a state that no row shows.
#[test]
fn a_state_is_a_row_whenever_its_snapshot_is_not_among_the_snapshots() {
    let (mut s, snap) = session();
    let states = listed(&s);
    click(&mut s, snap);
    let stood = current(&s);

    s.active_mut().unwrap().snapshots_mut().retain(|kept| kept.id != snap);

    assert_eq!((listed(&s), on_snapshot(&s)), ([states, vec![stood]].concat(), None));
}

fn play(s: &mut Session, name: &str, steps: Vec<crate::actions_cmds::ActionStep>) {
    use crate::actions_cmds::{Action, ActionsExt};
    s.actions_mut().list.push(Action::new(name, steps)).unwrap();
    s.execute("actions.play", json!({"action": name})).unwrap();
}

/// An action played as one history state puts the history from before its steps back. When one of its steps replaced
/// the snapshot a state of that history stood on, the state takes its place in History States as after any other
/// replacement: the action's one state, at the limit, pushes the oldest state off.
#[test]
fn a_state_whose_snapshot_an_action_replaced_counts_in_history_states_again() {
    use crate::actions_cmds::ActionStep;
    let (mut s, snap) = session();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    let states = listed(&s);
    s.active_mut().unwrap().history.max_states = states.len();
    click(&mut s, snap);
    let stood = current(&s);
    let steps = vec![
        ActionStep::new("layer.new.layer", json!({"name": "L3"})),
        ActionStep::new("history.newSnapshot", json!({"name": "Snapshot 1", "replaceExisting": true})),
    ];

    play(&mut s, "Replace", steps);

    assert_eq!(listed(&s), [states[2], stood, current(&s)], "History States is three: the action's state, the one it follows and one before");
}

/// An action played as one history state whose first step is the click: its one state is a row like any other, and
/// at the History States limit it pushes the oldest state off.
#[test]
fn an_action_that_starts_with_the_click_takes_its_place_in_history_states() {
    use crate::actions_cmds::ActionStep;
    let (mut s, snap) = session();
    let states = listed(&s);
    s.active_mut().unwrap().history.max_states = states.len();
    let steps = vec![ActionStep::new("history.selectSnapshot", json!({"snapshot": snap})), ActionStep::new("layer.new.layer", json!({"name": "L3"}))];

    play(&mut s, "From Snapshot", steps);

    assert_eq!(listed(&s), [&states[1..], &[current(&s)]].concat());
}

/// A script's `coalesce` key can join the click to the step before it. That step's state is then no state of a click:
/// it stays a row.
#[test]
fn a_click_joined_to_the_step_before_it_leaves_that_state_listed() {
    let (mut s, snap) = session();
    s.execute("layer.new.layer", json!({"name": "L3", "coalesce": "joined"})).unwrap();
    let states = listed(&s);

    s.execute("history.selectSnapshot", json!({"snapshot": snap, "coalesce": "joined"})).unwrap();

    assert_eq!(layer_names(&s), ["Background", "L1"], "the document is the snapshot");
    assert_eq!((listed(&s), on_snapshot(&s)), (states, None));
}
