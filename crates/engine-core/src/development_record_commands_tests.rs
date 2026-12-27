//! Plugins › Development's recording of the commands a person runs (#29389).

use serde_json::{Value, json};

use crate::development_record_cmds::{RECORD_COMMANDS, RECORD_EVENTS, STOP};

fn commands(text: &str) -> Vec<String> {
    let lines: Vec<Value> = serde_json::from_str(text).unwrap();
    lines.iter().map(|line| line["command"].as_str().unwrap().to_owned()).collect()
}

/// Starts with no document open, goes on over New and Close, and keeps only what a person ran, undo left out.
#[test]
fn records_a_persons_commands_across_documents_as_a_json_array() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut s = crate::session();
    s.execute(RECORD_COMMANDS, json!({"path": path.to_str().unwrap()})).unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("image.adjustments.invert", json!({})).unwrap();
    s.execute("layer.new.layerViaCopy", json!({})).unwrap();
    s.authorize = Some(|_, _| Ok(()));
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    s.authorize = None;
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.execute(RECORD_COMMANDS, json!({"path": path.to_str().unwrap()})).is_err(), "one recording at a time");
    s.execute("image.adjustments.levels", json!({"gamma": 1.5})).unwrap();
    // Live: the lines are there before the array ends.
    assert!(std::fs::read_to_string(&path).unwrap().contains("levels"));
    s.execute("file.close", json!({"discard": true})).unwrap();
    s.execute(STOP, json!({})).unwrap();

    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(commands(&text), ["file.new", "image.adjustments.invert", "layer.new.layerViaCopy", "image.adjustments.levels", "file.close"]);
    let lines: Vec<Value> = serde_json::from_str(&text).unwrap();
    assert_eq!(lines[3]["params"]["gamma"], 1.5);
    assert_eq!(text.lines().count(), lines.len() + 2, "one object per line between the brackets");
}

#[test]
fn a_write_error_ends_the_recording_and_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut s = crate::session();
    s.execute(RECORD_COMMANDS, json!({"path": path.to_str().unwrap()})).unwrap();
    s.break_development_recording(std::fs::File::open(&path).unwrap());
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    assert_eq!(s.development.kind(), None);
    assert!(s.development.take_failure().unwrap().contains("Action.json"));
}

/// A command that was taken back with the one that ran it is no step; a job of an earlier recording isn't one either.
#[test]
fn a_taken_back_step_and_an_earlier_recordings_job_are_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut s = crate::session();
    s.execute(RECORD_COMMANDS, json!({"path": path.to_str().unwrap()})).unwrap();
    s.begin_recorded_command("job");
    let earlier = s.development.admitted();
    s.end_recorded_command("job");
    assert!(earlier.is_some());
    s.execute(STOP, json!({})).unwrap();
    s.execute(RECORD_COMMANDS, json!({"path": path.to_str().unwrap()})).unwrap();

    s.begin_recorded_command("outer");
    let from = s.journal.len();
    s.note_recorded_step("inner", &json!({}));
    s.rewind_journal(from);
    s.end_recorded_command("outer");
    s.begin_recorded_job(earlier);
    s.note_recorded_step("job", &json!({}));
    s.end_recorded_command("job");
    s.execute(STOP, json!({})).unwrap();
    assert_eq!(commands(&std::fs::read_to_string(&path).unwrap()), Vec::<String>::new());
}

/// A filter that ends in the background, with another document in front by then, is written with its own document's state.
#[test]
fn a_background_filter_is_recorded_with_its_own_document() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let document = s.active().unwrap().doc.id.0;
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    assert!(s.set_active(0));
    s.execute(RECORD_EVENTS, json!({"path": path.to_str().unwrap()})).unwrap();
    let blur = "filter.blur.gaussianBlur";
    let crate::jobs::Started::Job(id) = s.start(blur, json!({"radius": 2})).unwrap() else { panic!("{blur} ran inline") };
    assert!(s.set_active(1));
    s.wait_job(id).unwrap();
    s.execute(STOP, json!({})).unwrap();

    let lines: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert_eq!((&lines[0]["event"], &lines[0]["command"]), (&json!("command"), &json!(blur)));
    assert_eq!((&lines[1]["event"], &lines[1]["document"]), (&json!("history"), &json!(document)));
    assert_eq!((&lines[2]["command"], &lines[2]["params"]["radius"]), (&json!(blur), &json!(2)));
}

/// The states are told apart by their ids: one row for a command after stepping back in a non-linear history, two for a
/// Play of two steps that pushes the oldest states off the list, none for a purge that leaves the document where it is.
#[test]
fn a_command_is_written_with_the_states_it_added() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut s = crate::session();
    let invert = "image.adjustments.invert";
    s.edit_prefs(|p| p.actions.create_single_history_state = false);
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    for _ in 0..3 {
        s.execute(invert, json!({})).unwrap();
    }
    s.edit_prefs(|p| p.history_options.allow_non_linear_history = true);
    s.execute("history.stepBackward", json!({})).unwrap();
    s.execute("history.stepBackward", json!({})).unwrap();
    s.actions_mut().list.push(Action::new("Twice", vec![ActionStep::new(invert, json!({})), ActionStep::new(invert, json!({}))])).unwrap();

    s.execute(RECORD_EVENTS, json!({"path": path.to_str().unwrap()})).unwrap();
    s.execute(invert, json!({})).unwrap();
    let states = s.active().unwrap().history.past_len();
    s.edit_prefs(|p| p.performance.history_states = states as _);
    s.execute("actions.play", json!({"action": "Twice"})).unwrap();
    assert!(s.active().unwrap().history.past_len() < states, "the oldest states are gone");
    s.execute("edit.purge.histories", json!({})).unwrap();
    s.execute(STOP, json!({})).unwrap();

    let lines: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let history: Vec<_> = lines.iter().filter(|line| line["event"] == "history").map(|line| line["command"].as_str().unwrap()).collect();
    assert_eq!(history, [invert, "actions.play", "actions.play"], "{lines:?}");
}

/// A file the shell opens in the background gets the state it opens in.
#[test]
fn an_opened_file_is_recorded_with_its_first_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let bytes = photocraft_io::export(&s.active().unwrap().doc, "a.psd", &Default::default()).unwrap().bytes;
    s.execute(RECORD_EVENTS, json!({"path": path.to_str().unwrap()})).unwrap();
    let source = crate::jobs::OpenSource::Bytes(std::sync::Arc::new(bytes));
    let crate::jobs::Started::Job(id) = s.start_open_for_user("a.psd", source).unwrap() else { panic!("it opened inline") };
    s.wait_job(id).unwrap();
    s.execute(STOP, json!({})).unwrap();

    let opened = s.active().unwrap().doc.id.0;
    let lines: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!((&lines[0]["event"], &lines[0]["document"], &lines[0]["command"]), (&json!("history"), &json!(opened), &json!("file.open")), "{lines:?}");
}

/// A recording that ended well is stopped as such; why the one before it broke off is told with it.
#[test]
fn stopping_a_good_recording_succeeds_after_a_broken_one() {
    let dir = tempfile::tempdir().unwrap();
    let (broken, good) = (dir.path().join("broken.json"), dir.path().join("good.json"));
    let mut s = crate::session();
    s.execute(RECORD_COMMANDS, json!({"path": broken.to_str().unwrap()})).unwrap();
    s.break_development_recording(std::fs::File::open(&broken).unwrap());
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute(RECORD_COMMANDS, json!({"path": good.to_str().unwrap()})).unwrap();
    let stopped = s.execute(STOP, json!({})).unwrap();
    assert_eq!(stopped["path"], good.to_str().unwrap());
    assert!(stopped["warning"].as_str().unwrap().contains("broken.json"));
}

/// A filter that runs on every ink of a Multichannel document is the one step it is in an action (#27246).
#[test]
fn a_filter_on_every_ink_is_one_command() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Action.json");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    s.execute(RECORD_COMMANDS, json!({"path": path.to_str().unwrap()})).unwrap();
    s.execute("filter.blur.boxBlur", json!({"radius": 3})).unwrap();
    s.execute(STOP, json!({})).unwrap();

    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(commands(&text), ["filter.blur.boxBlur"]);
    let lines: Vec<Value> = serde_json::from_str(&text).unwrap();
    assert!(lines[0]["params"].get("target").is_none(), "played elsewhere it finds the inks there");
}
