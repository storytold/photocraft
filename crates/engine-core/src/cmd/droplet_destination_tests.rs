//! The Create Droplet Destination (#13711): the droplet stores `destination` (none, folder or
//! saveAndClose), and `file.automate.runDroplet` runs it: Save and Close overwrites each input in
//! its own format, Folder writes its copy as before, None keeps each document open and changed in
//! the app and writes nothing (a headless session refuses it). A droplet written before the change
//! (no `destination` stored, an `output` folder) still runs as Folder.

use super::*;

use crate::actions_cmds::ActionsExt;
use crate::preset_store::PresetStoreExt;

/// The fixture folder for one test, like `droplet_play_options_tests.rs`: a `tempfile` folder that
/// is taken away when the returned `TempDir` goes out of scope at the end of the test, even if the
/// test panics. The caller keeps the pair: the `TempDir` only to hold, the `String` to name paths.
fn tmp(name: &str) -> (tempfile::TempDir, String) {
    let root = tempfile::tempdir().expect("a fixture folder");
    let d = root.path().join(name);
    std::fs::create_dir_all(&d).expect("the fixture folder");
    (root, d.to_string_lossy().into_owned())
}

/// A 4x2 gray PNG at `path` (or a JPEG of it, by extension); the run's steps rotate it, so the
/// written shape tells what ran.
fn input_picture(path: &str) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "background": "#808080"})).unwrap();
    crate::file_cmds::save_doc(&s.active().unwrap().doc, path, None).unwrap();
}

/// `dir/Rotate.pcdroplet` for one rotation step, with `extra` merged into the command params.
fn droplet(dir: &str, extra: Value) -> String {
    let mut p = json!({"path": format!("{dir}/Rotate"), "steps": [["image.imageRotation.90cw", {}]], "shim": false});
    if let Value::Object(map) = extra {
        p.as_object_mut().unwrap().extend(map);
    }
    let r = crate::session().execute("file.automate.createDroplet", p).unwrap();
    r["path"].as_str().unwrap().to_string()
}

/// A session with an attached preset store: the desktop and web apps attach one once loaded
/// (`crate::preset_store`); headless CLI/MCP sessions and plain tests never do.
fn app_session() -> Session {
    let mut s = crate::session();
    s.attach_preset_store(crate::preset_store::open(Box::new(crate::preset_store::MemBackend::default())));
    s
}

/// #13711: createDroplet stores the Destination the form chose, and an Override Action "Save As"
/// Commands tick, in the droplet; a call that names neither keeps storing no such keys (as before).
#[test]
fn create_droplet_stores_destination_and_the_override_tick() {
    let (_tmp, dir) = tmp("store");
    let dp = droplet(&dir, json!({"destination": "saveAndClose", "overrideSaveAs": true, "output": format!("{dir}/out")}));
    let v: Value = serde_json::from_slice(&std::fs::read(&dp).unwrap()).unwrap();
    assert_eq!(v["options"]["destination"], json!("saveAndClose"), "the destination rides in the droplet");
    assert_eq!(v["options"]["overrideSaveAs"], json!(true), "the tick rides in the droplet");
    assert!(v["options"].get("output").is_none(), "a saveAndClose droplet stores no output folder");

    let none_dp = droplet(&dir, json!({"path": format!("{dir}/NoneDest"), "destination": "none", "output": format!("{dir}/out")}));
    let v: Value = serde_json::from_slice(&std::fs::read(&none_dp).unwrap()).unwrap();
    assert_eq!(v["options"]["destination"], json!("none"));
    assert!(v["options"].get("output").is_none(), "a none droplet stores no output folder");

    let plain = droplet(&dir, json!({}));
    let v: Value = serde_json::from_slice(&std::fs::read(&plain).unwrap()).unwrap();
    assert!(v["options"].get("destination").is_none(), "an omitted destination stores no key, as before");
    assert!(v["options"].get("overrideSaveAs").is_none(), "an omitted box stores no key, as before");

    let e = crate::session()
        .execute(
            "file.automate.createDroplet",
            json!({"path": format!("{dir}/Bad"), "steps": [["image.adjustments.invert", {}]], "destination": "banana", "shim": false}),
        )
        .unwrap_err();
    assert!(e.to_string().contains("destination"), "{e}");
}

/// #13711 Done-when: droplets written before this change (no destination stored, an `output`
/// folder) still run as Folder. The JSON is the old on-disk shape kept alive by main's own
/// pre-`calledActions` pin (`old.pcdroplet` inside
/// droplets_carry_the_actions_their_play_steps_call, crates/engine/src/cmd/automate_cmds/tests.rs,
/// as it stands at the base c337d6e4e). Guard test: passes before and after.
#[test]
fn a_droplet_without_a_destination_key_still_runs_as_folder() {
    let (_tmp, dir) = tmp("legacy");
    std::fs::create_dir_all(format!("{dir}/in")).unwrap();
    let input = format!("{dir}/in/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let dp = format!("{dir}/old.pcdroplet");
    std::fs::write(&dp, json!({"photocraftDroplet": 1, "action": {"steps": [["image.imageRotation.90cw", {}]]}, "options": {"output": format!("{dir}/out-old"), "format": "png"}}).to_string()).unwrap();
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [format!("{dir}/in")]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(r["output"], json!(format!("{dir}/out-old")), "{r}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "the input keeps its bytes: the copy went to the output folder");
    let out = photocraft_codecs::decode(&std::fs::read(format!("{dir}/out-old/a.png")).unwrap()).unwrap();
    assert_eq!(out.dimensions(), (2, 4), "the rotation ran and wrote into the stored output folder");
}

/// #13711: Destination Folder with the key stored behaves exactly like the key-less droplet: the
/// copy is written to the stored output folder, the input untouched.
#[test]
fn a_droplet_with_destination_folder_writes_its_copy_as_before() {
    let (_tmp, dir) = tmp("folder");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let dp = droplet(&dir, json!({"destination": "folder", "output": format!("{dir}/out"), "format": "png"}));
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(r["output"], json!(format!("{dir}/out")), "{r}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "the input is not touched");
    let out = photocraft_codecs::decode(&std::fs::read(format!("{dir}/out/a.png")).unwrap()).unwrap();
    assert_eq!(out.dimensions(), (2, 4));
}

/// #13711: Destination Save and Close overwrites each input in its own format (as Batch's Save and
/// Close, #13659): each input file itself becomes the rotated picture, and no output folder appears.
#[test]
fn destination_save_and_close_overwrites_each_input_in_its_own_format() {
    let (_tmp, dir) = tmp("save-close");
    let (a, b) = (format!("{dir}/a.png"), format!("{dir}/b.jpg"));
    input_picture(&a);
    input_picture(&b);
    let dp = droplet(&dir, json!({"destination": "saveAndClose"}));
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&a, &b]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    for (path, name) in [(&a, "a.png"), (&b, "b.jpg")] {
        let out = photocraft_codecs::decode(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(out.dimensions(), (2, 4), "{name}: the input itself holds the rotated picture");
    }
    assert!(!std::path::Path::new(&format!("{dir}/out")).exists(), "Save and Close takes no output folder");
}

/// #13711: a saveAndClose droplet whose stored format is not the source's own fails on Batch's own
/// Save and Close rule, before any file is written (the rule measured for #13659, passed on).
#[test]
fn destination_save_and_close_refuses_a_different_stored_format_without_writing() {
    let (_tmp, dir) = tmp("save-close-format");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let dp = droplet(&dir, json!({"destination": "saveAndClose", "format": "jpg"}));
    let e = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap_err();
    assert!(e.to_string().contains("format"), "{e}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "refused before writing anything");
}

/// #13711: Destination None, run in the app: each input opens as a document that stays open and
/// changed, its last History state is the action's step, and nothing is written anywhere.
#[test]
fn destination_none_keeps_each_opened_document_changed_and_writes_nothing() {
    let (_tmp, dir) = tmp("none-app");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let dp = droplet(&dir, json!({"destination": "none"}));
    let mut s = app_session();
    let r = s.execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(r["files"], json!([]), "nothing is written: {r}");
    assert_eq!(r["output"], Value::Null, "the run names no output folder: {r}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "the input file keeps its bytes");
    assert_eq!(s.documents().len(), 1, "the document stays open");
    let st = s.active().unwrap();
    assert!(st.is_dirty(), "the tab shows the changed mark");
    assert_eq!(st.history.undo_label(), Some("Rotate Canvas"), "the last History state is the action's step");
    assert!(
        !std::path::Path::new(&format!("{dir}/out")).exists() && !std::path::Path::new(&format!("{dir}/droplet-output")).exists(),
        "None writes no folder at all"
    );
}

/// #13711: None with recorded Save steps still writes nothing: with no destination they mark
/// nothing, so they are skipped and the document stays changed (as Batch with no destination).
#[test]
fn destination_none_skips_the_recorded_save_and_still_writes_nothing() {
    let (_tmp, dir) = tmp("none-save");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let listing = |dir: &str| -> Vec<std::path::PathBuf> {
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
        files.sort();
        files
    };
    let dp = droplet(&dir, json!({"destination": "none", "steps": [["image.imageRotation.90cw", {}], ["file.save", {}], ["image.adjustments.invert", {}]]}));
    let files_before = listing(&dir);
    let mut s = app_session();
    let r = s.execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(r["files"], json!([]));
    // The step recorded after the Save ran too: a run that merely stopped at the save point would
    // end with the rotation as its last state.
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Invert"), "the steps after the recorded Save ran");
    assert_eq!(std::fs::read(&input).unwrap(), before, "the recorded Save wrote nothing over the input");
    // No new file of ANY kind appeared in the test folder (a written copy would be one).
    let fresh: Vec<_> = listing(&dir).into_iter().filter(|p| !files_before.contains(p)).collect();
    assert!(fresh.is_empty(), "the run created no new file anywhere in the folder, got {fresh:?}");
    assert!(s.active().unwrap().is_dirty(), "the document stays changed");
}

/// #13711: a run that names an output override still writes nothing when the droplet's Destination
/// is None: the stored destination decides, the override cannot reintroduce a write.
#[test]
fn destination_none_ignores_a_call_output_override_and_writes_nothing() {
    let (_tmp, dir) = tmp("none-override");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let dp = droplet(&dir, json!({"destination": "none"}));
    let mut s = app_session();
    let r = s.execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input], "output": format!("{dir}/forced")})).unwrap();
    assert_eq!(r["files"], json!([]), "{r}");
    assert!(!std::path::Path::new(&format!("{dir}/forced")).exists(), "the override folder was not even created");
}

/// #13711: headless (the `photocraft-cli droplet` kind: a bare session, no preset store attached)
/// the run returns an error saying None needs the app, instead of writing anything.
#[test]
fn destination_none_is_refused_when_no_app_is_involved() {
    let (_tmp, dir) = tmp("none-headless");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let dp = droplet(&dir, json!({"destination": "none"}));
    let e = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap_err();
    assert!(e.to_string().contains("app"), "the error names the app: {e}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "nothing was written");
    let droplets_and_images =
        std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "pcdroplet" || x == "png")).count();
    assert_eq!(droplets_and_images, 2, "only the droplet and its one input sit in the folder");
}

/// #13711: a droplet file carrying an unknown destination is refused instead of guessed (fail
/// closed), and nothing is written.
#[test]
fn an_unknown_stored_destination_is_refused_without_writing() {
    let (_tmp, dir) = tmp("bad-dest");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let dp = format!("{dir}/bad.pcdroplet");
    std::fs::write(&dp, json!({"photocraftDroplet": 1, "action": {"steps": [["image.imageRotation.90cw", {}]]}, "options": {"destination": "banana", "output": format!("{dir}/out"), "format": "png"}}).to_string()).unwrap();
    let e = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap_err();
    assert!(e.to_string().contains("destination"), "{e}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "refused before writing");
    assert!(!std::path::Path::new(&format!("{dir}/out")).exists());
}

/// #13711: an Override Action "Save As" Commands tick stored in the droplet does not change the
/// run yet (not measured for droplets; for Batch see #13659): the folder run writes its copy as
/// today, exactly like the same droplet without the tick.
#[test]
fn a_stored_override_tick_does_not_change_the_run() {
    let (_tmp, dir) = tmp("override-run");
    let (ticked, plain) = (format!("{dir}/a.png"), format!("{dir}/b.png"));
    input_picture(&ticked);
    input_picture(&plain);
    let with = droplet(
        &dir,
        json!({"path": format!("{dir}/With"), "destination": "folder", "output": format!("{dir}/out-with"), "format": "png", "overrideSaveAs": true}),
    );
    let without = droplet(&dir, json!({"path": format!("{dir}/Without"), "destination": "folder", "output": format!("{dir}/out-without"), "format": "png"}));
    let mut s = crate::session();
    let a = s.execute("file.automate.runDroplet", json!({"droplet": &with, "input": [&ticked]})).unwrap();
    assert_eq!(a["errors"], json!([]), "{a}");
    let b = s.execute("file.automate.runDroplet", json!({"droplet": &without, "input": [&plain]})).unwrap();
    assert_eq!(b["errors"], json!([]), "{b}");
    let x = photocraft_codecs::decode(&std::fs::read(format!("{dir}/out-with/a.png")).unwrap()).unwrap();
    let y = photocraft_codecs::decode(&std::fs::read(format!("{dir}/out-without/b.png")).unwrap()).unwrap();
    assert_eq!((x.dimensions(), y.dimensions()), ((2, 4), (2, 4)), "both write the folder copy as before");
}

/// #13711 review HIGH-1: the None run plays steps in the caller's session, so it must raise and
/// hand back `actions.batch_depth` like Batch raises it for its scratch run. A droplet whose steps
/// run the same droplet then stops at the nesting limit with the shared error text, and the stop
/// reaches the outermost answer marked like Batch marks a child's stop - instead of opening one
/// document per level until the stack or memory runs out. None twin of
/// `a_droplet_that_runs_itself_stops_at_the_nesting_limit` (file_cmds::tests, the folder path).
#[test]
fn a_none_droplet_that_runs_itself_stops_at_the_nesting_limit() {
    let (_tmp, dir) = tmp("none-recursion");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let dp = format!("{dir}/self.pcdroplet");
    let step = json!(["file.automate.runDroplet", {"droplet": dp, "input": [input]}]);
    std::fs::write(&dp, json!({"photocraftDroplet": 1, "name": "self", "action": {"steps": [step]}, "options": {"destination": "none"}}).to_string()).unwrap();
    let mut s = app_session();
    let r = s.execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert!(r["errors"][0]["error"].as_str().unwrap().contains("nested more than"), "{r}");
    assert_eq!(r["errors"][0]["limit"], json!(true), "the stop is marked, as Batch marks its children's stops");
    assert_eq!(r["files"], json!([]), "{r}");
    assert_eq!(s.recording.batch_depth, 0, "the None run hands the caller's nesting depth back");
    assert_eq!(std::fs::read(&input).unwrap(), before, "nothing was written at any level");
}

/// #13711 review HIGH-2: the None run plays from the actions the droplet captured (its
/// `calledActions`, #2794), installing them for its steps as the folder path forwards them to
/// Batch. The app's live list here holds an unrelated action of the same name - it must not play.
#[test]
fn a_none_droplet_plays_the_action_it_captured_not_the_live_list() {
    use crate::actions_cmds::{Action, ActionStep};

    let (_tmp, dir) = tmp("captured");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let mut maker = crate::session();
    maker.actions_mut().list.push(Action::new("Inner", vec![ActionStep::new("image.imageRotation.90cw", json!({}))])).unwrap();
    maker.actions_mut().list.push(Action::new("Top", vec![ActionStep::new("actions.play", json!({"action": "Inner"}))])).unwrap();
    let r = maker.execute("file.automate.createDroplet", json!({"path": format!("{dir}/Top"), "action": "Top", "destination": "none", "shim": false})).unwrap();
    let dp = r["path"].as_str().unwrap().to_string();
    let v: Value = serde_json::from_slice(&std::fs::read(&dp).unwrap()).unwrap();
    assert!(v["calledActions"].as_array().is_some_and(|a| a.iter().any(|ac| ac["name"] == "Inner")), "the droplet captured Inner: {v}");

    let mut s = app_session();
    s.actions_mut().list.push(Action::new("Inner", vec![ActionStep::new("edit.fill", json!({"color": "#000000"}))])).unwrap();
    let r = s.execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    let st = s.active().unwrap();
    assert_eq!((st.doc.size.width, st.doc.size.height), (2, 4), "the captured Inner rotated; the live same-named fill did not play");
}

/// #13711 review minor (automate_cmds.rs:573): a stored droplet whose steps do not parse is
/// refused BEFORE the run touches the caller's action state. The None run installs the droplet's
/// captured actions (`actions.called`) and raises `actions.batch_depth` for its own steps; a step
/// list that fails to parse must hand both back, or the next action the app plays resolves in the
/// droplet's private namespace and its first nested Batch starts one level too deep.
#[test]
fn a_none_droplet_with_unparsable_steps_leaves_the_caller_s_action_state_untouched() {
    use crate::actions_cmds::{Action, ActionStep};

    let (_tmp, dir) = tmp("none-unparsable-steps");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let dp = format!("{dir}/Broken.pcdroplet");
    // `[[]]` is the shape `parse_steps` refuses: an array step with no id at all. The droplet also
    // carries a captured action, which is what the run would install before parsing.
    std::fs::write(
        &dp,
        json!({"photocraftDroplet": 1, "name": "Broken", "action": {"steps": [[]]}, "options": {"destination": "none"}, "calledActions": [{"name": "Captured", "steps": []}]}).to_string(),
    )
    .unwrap();
    let mut s = app_session();
    s.actions_mut().list.push(Action::new("Live", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    let e = s.execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap_err();
    assert!(e.to_string().contains("step"), "the parse error names the steps: {e}");
    assert_eq!(s.documents().len(), 0, "a refused run opens nothing");
    assert!(s.actions().called.is_none(), "the refused run installs no captured action list");
    assert_eq!(s.recording.batch_depth, 0, "and leaves the caller's nesting depth alone");
    // The live list is still the one playback finds, and a nested run starts at depth 1.
    s.execute("file.new", json!({"width": 2, "height": 1, "background": "#ff0000"})).unwrap();
    let r = s.execute("actions.play", json!({"action": "Live"})).unwrap();
    assert!(r.get("failed").is_none(), "the caller's own action still plays: {r}");
    assert_eq!(s.actions().playable().actions().len(), 1, "playback still resolves in the caller's list");
    let st = s.active().unwrap();
    assert_eq!((st.doc.size.width, st.doc.size.height), (2, 1), "the caller's action ran on its own document");
}

/// #13711 review (automate_cmds.rs:593), the finding's own input. Guard test, passes before and
/// after: a captured action's recorded `file.save` step cannot write during a None run, because the
/// engine has no `file.save` to run - Save is the desktop shell's command
/// (crates/engine/src/shell_commands.rs:29, replayed by the shell's runner), and engine playback
/// refuses it. The input becomes an error entry, the source keeps its bytes, no file appears.
#[test]
fn a_none_droplet_refuses_a_nested_recorded_save_and_writes_no_file() {
    use crate::actions_cmds::{Action, ActionStep};

    let (_tmp, dir) = tmp("none-nested-shell-save");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let files_in = |dir: &str| -> Vec<std::path::PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).collect();
        v.sort();
        v
    };
    let mut maker = crate::session();
    maker
        .actions_mut()
        .list
        .push(Action::new("Inner", vec![ActionStep::new("image.imageRotation.90cw", json!({})), ActionStep::new("file.save", json!({}))]))
        .unwrap();
    maker.actions_mut().list.push(Action::new("Top", vec![ActionStep::new("actions.play", json!({"action": "Inner"}))])).unwrap();
    let dp = maker
        .execute("file.automate.createDroplet", json!({"path": format!("{dir}/Top"), "action": "Top", "destination": "none", "shim": false}))
        .unwrap()["path"]
        .as_str()
        .unwrap()
        .to_string();
    let listing = files_in(&dir);

    let mut s = app_session();
    let r = s.execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    let error = r["errors"][0]["error"].as_str().unwrap_or_default();
    assert!(error.contains("`file.save`") && error.contains("unknown command"), "the nested Save step is refused as the shell's command: {r}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "the source keeps its bytes");
    assert_eq!(files_in(&dir), listing, "and no file appears anywhere in the folder");
}

/// Guard test, passes before and after: a nested engine-level save step keeps its own behaviour in
/// a None run, exactly as it does in Batch's runs today. `file.saveACopy` names its own path, so it
/// writes that copy in all three runs - the droplet None run, Batch's folder run, and Batch's
/// Opened-Files run with no output folder (the closest existing "writes nothing" neighbour). None
/// of the three overwrites the source. Suppressing the nested step instead would be a new contract
/// for the whole family, not a fix to one path (the same question sits open on #13659 / PR #15440).
#[test]
fn a_none_droplet_treats_a_nested_engine_save_exactly_as_batch_does() {
    use crate::actions_cmds::{Action, ActionStep};

    let inner = |dir: &str| {
        Action::new(
            "Inner",
            vec![ActionStep::new("image.imageRotation.90cw", json!({})), ActionStep::new("file.saveACopy", json!({"path": format!("{dir}/copy.png")}))],
        )
    };

    // 1. The droplet's None run.
    let (_tmp, dir) = tmp("nested-copy-droplet");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let mut maker = crate::session();
    maker.actions_mut().list.push(inner(&dir)).unwrap();
    maker.actions_mut().list.push(Action::new("Top", vec![ActionStep::new("actions.play", json!({"action": "Inner"}))])).unwrap();
    let dp = maker
        .execute("file.automate.createDroplet", json!({"path": format!("{dir}/Top"), "action": "Top", "destination": "none", "shim": false}))
        .unwrap()["path"]
        .as_str()
        .unwrap()
        .to_string();
    let mut s = app_session();
    let r = s.execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    let droplet_copy = std::path::Path::new(&format!("{dir}/copy.png")).exists();

    // 2. Batch with an output folder, and 3. Batch over open documents with no output folder.
    let (_tmp2, dir2) = tmp("nested-copy-batch");
    std::fs::create_dir_all(format!("{dir2}/in")).unwrap();
    let input2 = format!("{dir2}/in/a.png");
    input_picture(&input2);
    let mut b = crate::session();
    b.actions_mut().list.push(inner(&dir2)).unwrap();
    let folder = b
        .execute(
            "file.automate.batch",
            json!({"steps": [["actions.play", {"action": "Inner"}]], "input": [&input2], "output": format!("{dir2}/out"), "format": "png"}),
        )
        .unwrap();
    assert_eq!(folder["errors"], json!([]), "{folder}");
    let batch_copy = std::path::Path::new(&format!("{dir2}/copy.png")).exists();

    let (_tmp3, dir3) = tmp("nested-copy-batch-open");
    let input3 = format!("{dir3}/a.png");
    input_picture(&input3);
    let before3 = std::fs::read(&input3).unwrap();
    let mut o = crate::session();
    crate::file_cmds::open_bytes_as(&mut o, "a.png", &std::fs::read(&input3).unwrap(), None, Some(input3.clone())).unwrap();
    o.actions_mut().list.push(inner(&dir3)).unwrap();
    let open = o.execute("file.automate.batch", json!({"source": "open", "steps": [["actions.play", {"action": "Inner"}]]})).unwrap();
    assert_eq!(open["errors"], json!([]), "{open}");
    assert_eq!(open["files"], json!([]), "the run itself writes nothing: {open}");
    let open_copy = std::path::Path::new(&format!("{dir3}/copy.png")).exists();

    assert_eq!(
        (droplet_copy, batch_copy, open_copy),
        (true, true, true),
        "a nested engine-level save writes its own copy in all three runs, so the None droplet adds no new write rule"
    );
    assert_eq!(std::fs::read(&input).unwrap(), before, "the droplet None run leaves the source alone");
    assert_eq!(std::fs::read(&input3).unwrap(), before3, "and so does the no-output Batch run");
}

/// #13711 review MEDIUM-3: the None run opens each input through the shared open core (as File >
/// Open and Batch's scratch run do), not a bare import: a developed raw takes Preferences >
/// Raw Defaults > Resolution. (Chosen cheap honest neighbour: the raw ppi; the profiled-JPEG
/// colour policy rides in the same call - `open_bytes_as` runs the Color Settings policy through
/// `Session::open_document` - but its pin would need an ICC fixture, so it is not re-pinned here.)
#[test]
fn a_none_droplet_opens_a_raw_at_the_raw_defaults_resolution() {
    use photocraft_raw::testgen::{DngSpec, mosaic, scene};

    let (_tmp, dir) = tmp("raw-ppi");
    let input = format!("{dir}/IMG.dng");
    std::fs::write(&input, DngSpec::cfa(24, 16, mosaic(&scene(24, 16), 24, [0, 1, 1, 2], 0, 65535)).build()).unwrap();
    let dp = droplet(&dir, json!({"path": format!("{dir}/Invert"), "destination": "none", "steps": [["image.adjustments.invert", {}]]}));
    let mut s = app_session();
    s.execute("prefs.set", json!({"path": "rawDefaults.resolution", "value": 240})).unwrap();
    let r = s.execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(r["files"], json!([]));
    let st = s.active().unwrap();
    assert_eq!(st.doc.resolution_dpi, 240.0, "the raw opened at the Raw Defaults ppi, as File > Open does");
    assert!(st.is_dirty(), "the opened raw stays open and changed");
}

/// #13711 review MEDIUM-4: a none droplet gets no Unix `.command` shim, even one asked for: the
/// shim runs `photocraft-cli droplet`, and a headless run of a none droplet is always refused, so
/// the launcher could only ever fail. A folder droplet still gets the shim as today.
#[test]
fn a_none_droplet_gets_no_shim_even_when_one_is_asked_for() {
    let (_tmp, dir) = tmp("shim-none");
    let r = crate::session()
        .execute(
            "file.automate.createDroplet",
            json!({"path": format!("{dir}/NoShim"), "steps": [["image.adjustments.invert", {}]], "destination": "none", "shim": true}),
        )
        .unwrap();
    assert_eq!(r["shim"], Value::Null, "no launcher for a run that can only be refused: {r}");
    assert!(!std::path::Path::new(&format!("{dir}/NoShim.command")).exists());
    assert!(!std::path::Path::new(&format!("{dir}/NoShim.desktop")).exists());

    // The Windows shortcut starts an installed photocraft-cli.exe and is refused without one (droplet_windows_shim_tests).
    #[cfg(not(windows))]
    {
        let r = crate::session()
            .execute(
                "file.automate.createDroplet",
                json!({"path": format!("{dir}/WithShim"), "steps": [["image.adjustments.invert", {}]], "destination": "folder", "output": format!("{dir}/out"), "shim": true}),
            )
            .unwrap();
        assert!(r["shim"].is_string(), "a folder droplet still gets the shim: {r}");
        assert!(std::path::Path::new(r["shim"].as_str().unwrap()).exists(), "the shim file is written");
    }
}

/// A chosen file keeps its spelling: `Photo.PCDROPLET` is the droplet, not `Photo.PCDROPLET.pcdroplet`.
#[test]
fn an_uppercase_droplet_extension_is_the_droplets_own() {
    let (_tmp, dir) = tmp("upper-ext");
    let path = format!("{dir}/Photo.PCDROPLET");
    let r =
        crate::session().execute("file.automate.createDroplet", json!({"path": &path, "steps": [["image.imageRotation.90cw", {}]], "shim": false})).unwrap();
    assert_eq!(r["path"].as_str(), Some(path.as_str()));
    assert!(std::fs::metadata(&path).is_ok(), "written where it was chosen");
    assert!(std::fs::metadata(format!("{path}.pcdroplet")).is_err(), "no suffixed sibling");
}

/// #35956: a Save and Close droplet with `format: "same"` and Override Save As off runs a recorded
/// `file.saveAs` step to its recorded folder and format (preserving TIFF layers and transparency),
/// leaves the source PNG untouched, and reports the written `.tif` in `files`.
#[test]
fn save_and_close_respects_recorded_save_as_folder_tif_with_layers_and_transparency() {
    for close_after in [false, true] {
        let (_tmp, dir) = tmp(if close_after { "save-as-folder-close" } else { "save-as-folder" });
        let input = format!("{dir}/a.png");
        let tif_dir = format!("{dir}/tifs");
        let rgba = vec![200, 50, 20, 128, 10, 200, 30, 0, 40, 60, 220, 255, 0, 0, 0, 0, 255, 255, 255, 200, 0, 128, 255, 64, 12, 34, 56, 255, 99, 88, 77, 0];
        let image = photocraft_codecs::Image::from_u8(4, 2, photocraft_codecs::ChannelLayout::Rgba, rgba).unwrap();
        let png_bytes = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
        std::fs::write(&input, &png_bytes).unwrap();

        let mut steps = vec![
            json!(["layer.new.layer", {"name": "Top"}]),
            json!(["file.saveAs", {"folder": tif_dir, "extension": "tif", "tiffLayers": true, "tiffTransparency": true}]),
        ];
        if close_after {
            steps.push(json!(["file.close", {}]));
        }
        let dp = droplet(&dir, json!({"destination": "saveAndClose", "format": "same", "steps": steps}));
        let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
        assert_eq!(r["errors"], json!([]), "close_after={close_after}: {r}");
        assert_eq!(std::fs::read(&input).unwrap(), png_bytes, "source PNG must remain untouched (close_after={close_after})");

        let expected_tif = format!("{tif_dir}/a.tif");
        assert!(std::path::Path::new(&expected_tif).exists(), "recorded .tif must be written at {expected_tif}");
        let files = r["files"].as_array().expect("files array");
        assert_eq!(files.len(), 1, "only the recorded .tif is reported: {files:?}");
        assert_eq!(files[0].as_str(), Some(expected_tif.as_str()), "files reports the recorded .tif with forward slash join");

        let tif_bytes = std::fs::read(&expected_tif).unwrap();
        assert_eq!(photocraft_formats::detect("", &tif_bytes), Some(photocraft_formats::Format::Tiff), "output bytes must be TIFF");
        let imported = photocraft_io::import("a.tif", &tif_bytes).unwrap().document;
        assert_eq!(imported.layers.len(), 2, "TIFF layers must be preserved");
        assert!(imported.layers.iter().any(|l| l.name == "Top"), "added layer must survive in TIFF");
        let decoded = photocraft_codecs::decode(&tif_bytes).unwrap();
        assert!(decoded.layout().has_alpha(), "TIFF composite alpha must be preserved");
        assert!(decoded.to_rgba8().as_chunks::<4>().0.iter().any(|px| px[3] < 255), "TIFF transparency must be preserved");
    }
}

/// #35956: a recorded `file.saveAs` with an explicit `path` (and omitted `tiffLayers`, which
/// defaults to preserving layers like GUI Save As) writes there without modifying the source PNG.
#[test]
fn save_and_close_respects_recorded_save_as_explicit_path() {
    let (_tmp, dir) = tmp("save-as-path");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let dest = format!("{dir}/out/custom.tif");
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [
                ["layer.new.layer", {"name": "Overlay"}],
                ["file.saveAs", {"path": &dest, "tiffTransparency": true}]
            ]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(r["files"], json!([&dest]), "{r}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "source PNG stays untouched");
    let tif_bytes = std::fs::read(&dest).unwrap();
    assert_eq!(photocraft_formats::detect("", &tif_bytes), Some(photocraft_formats::Format::Tiff));
    let imported = photocraft_io::import("custom.tif", &tif_bytes).unwrap().document;
    assert_eq!(imported.layers.len(), 2, "Save As to TIFF preserves layers by default");
}

/// #35956: the authorization gate still guards recorded `file.saveAs` steps with an explicit
/// destination before anything is written.
#[test]
fn save_and_close_recorded_save_as_checks_authorization_gate() {
    fn deny_save_as(id: &str, _params: &Value) -> crate::Result<()> {
        if id == "file.saveAs" { Err(crate::EngineError::Other("denied by gate".into())) } else { Ok(()) }
    }
    let (_tmp, dir) = tmp("save-as-gate");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let dest = format!("{dir}/blocked/out.tif");
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [["file.saveAs", {"path": &dest}]]
        }),
    );
    let mut s = crate::session();
    s.authorize = Some(deny_save_as);
    let r = s.execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["files"], json!([]), "{r}");
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(1), "{r}");
    assert!(!std::path::Path::new(&dest).exists(), "refused step must write nothing");
    assert_eq!(std::fs::read(&input).unwrap(), before, "source PNG stays untouched");
}

/// #35956: a param-less `file.saveAs({})` marker still uses Save and Close's in-place save over the source.
#[test]
fn save_and_close_paramless_save_as_still_writes_over_source() {
    let (_tmp, dir) = tmp("save-as-empty");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [["image.imageRotation.90cw", {}], ["file.saveAs", {}]]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(r["files"], json!([&input]), "{r}");
    let after = photocraft_codecs::decode(&std::fs::read(&input).unwrap()).unwrap();
    assert_eq!(after.dimensions(), (2, 4), "rotated image saved back to source");
}

/// #35956: multi-input Save and Close runs resolve folder+extension per input without touching any
/// source PNG, while a fixed `path` records a duplicate-output error on the second input.
#[test]
fn save_and_close_recorded_save_as_handles_multiple_inputs_and_fixed_path_collision() {
    let (_tmp, dir) = tmp("save-as-multi");
    let (a, b) = (format!("{dir}/a.png"), format!("{dir}/b.png"));
    input_picture(&a);
    input_picture(&b);
    let (before_a, before_b) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    let tif_dir = format!("{dir}/tifs");
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [["file.saveAs", {"folder": &tif_dir, "extension": "tif"}]]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&a, &b]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(r["files"], json!([format!("{tif_dir}/a.tif"), format!("{tif_dir}/b.tif")]), "{r}");
    assert_eq!(std::fs::read(&a).unwrap(), before_a);
    assert_eq!(std::fs::read(&b).unwrap(), before_b);

    let fixed = format!("{dir}/fixed.tif");
    let dp_fixed = droplet(
        &dir,
        json!({
            "path": format!("{dir}/Fixed"),
            "destination": "saveAndClose",
            "format": "same",
            "steps": [["file.saveAs", {"path": &fixed}]]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp_fixed, "input": [&a, &b]})).unwrap();
    assert_eq!(r["files"], json!([&fixed]), "{r}");
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(1), "second input reports duplicate claim: {r}");
}

/// #35956: if a step AFTER recorded `file.saveAs` fails, nothing is written to the destination and
/// later inputs targeting the same destination name are not blocked by a poisoned claim.
#[test]
fn save_and_close_recorded_save_as_writes_nothing_when_later_step_fails() {
    let (_tmp, dir) = tmp("save-as-fail-later");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let dest = format!("{dir}/out/a.tif");
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [
                ["image.adjustments.invert", {}],
                ["file.saveAs", {"path": &dest}],
                ["layer.select", {"layer": "no-such-layer"}]
            ]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["files"], json!([]), "{r}");
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(1), "{r}");
    assert!(!std::path::Path::new(&dest).exists(), "failed input must not leave partial .tif on disk");
    assert_eq!(std::fs::read(&input).unwrap(), before, "source PNG stays untouched");
}

/// #35956: edits after recorded `file.saveAs` followed by plain `file.save` and `file.close` reach
/// the recorded `.tif` destination instead of being silently dropped or written to the source PNG.
#[test]
fn save_and_close_recorded_save_as_then_edit_and_plain_save_keeps_post_edits() {
    let (_tmp, dir) = tmp("save-as-then-save");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let tif_dir = format!("{dir}/tifs");
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [
                ["file.saveAs", {"folder": &tif_dir, "extension": "tif"}],
                ["image.imageRotation.90cw", {}],
                ["file.save", {}],
                ["file.close", {}]
            ]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    let out = format!("{tif_dir}/a.tif");
    assert_eq!(r["files"], json!([&out]), "{r}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "source PNG stays untouched");
    let decoded = photocraft_codecs::decode(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(decoded.dimensions(), (2, 4), "post-saveAs rotation saved by plain file.save must reach a.tif");
}

/// #35956: a malformed recorded destination (e.g. `folder` without `extension`) fails closed
/// instead of silently overwriting the source PNG.
#[test]
fn save_and_close_malformed_recorded_save_as_fails_closed() {
    let (_tmp, dir) = tmp("save-as-malformed");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [["file.saveAs", {"folder": format!("{dir}/tifs")}]]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["files"], json!([]), "{r}");
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(1), "malformed destination must fail: {r}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "source PNG must not be overwritten on malformed destination");
}

/// #35956: a param-less `file.saveAs {}` after an explicit recorded `file.saveAs` updates the
/// staged recorded output with subsequent edits instead of dropping them.
#[test]
fn save_and_close_paramless_save_as_after_recorded_save_as_keeps_edits() {
    let (_tmp, dir) = tmp("save-as-then-paramless");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let before = std::fs::read(&input).unwrap();
    let tif_dir = format!("{dir}/tifs");
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [
                ["file.saveAs", {"folder": &tif_dir, "extension": "tif"}],
                ["image.imageRotation.90cw", {}],
                ["file.saveAs", {}]
            ]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    let out = format!("{tif_dir}/a.tif");
    assert_eq!(r["files"], json!([&out]), "{r}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "source PNG stays untouched");
    let decoded = photocraft_codecs::decode(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(decoded.dimensions(), (2, 4), "param-less file.saveAs must preserve the rotation in a.tif");
}

/// #35956: Save a Copy targeting the document's current Save As path without `overwrite: true`
/// is refused before replacing the staged layered Save As snapshot.
#[test]
fn save_and_close_copy_over_recorded_save_as_requires_overwrite() {
    let (_tmp, dir) = tmp("copy-over-save-as");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let dest = format!("{dir}/out/result.psd");
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [
                ["layer.new.layer", {"name": "Top"}],
                ["file.saveAs", {"path": &dest}],
                ["file.saveACopy", {"path": &dest, "layers": false}]
            ]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(1), "copy over current path without overwrite must fail: {r}");
    assert!(!std::path::Path::new(&dest).exists(), "failed run must not flush a flattened copy over result.psd");
}

/// #35956: `file.revert` after an explicit recorded `file.saveAs` reloads the staged Save As
/// snapshot (for both fresh and pre-existing destinations) and flushes the Save As output.
#[test]
fn save_and_close_revert_after_recorded_save_as_reloads_staged_snapshot() {
    for preexist in [false, true] {
        let (_tmp, dir) = tmp(if preexist { "revert-existing" } else { "revert-fresh" });
        let input = format!("{dir}/a.png");
        input_picture(&input);
        let dest = format!("{dir}/out/saved.tif");
        if preexist {
            std::fs::create_dir_all(format!("{dir}/out")).unwrap();
            let old = photocraft_codecs::Image::from_u8(6, 6, photocraft_codecs::ChannelLayout::Rgba, vec![255; 6 * 6 * 4]).unwrap();
            std::fs::write(&dest, photocraft_codecs::encode(&old, photocraft_codecs::Format::Tiff, &Default::default()).unwrap()).unwrap();
        }
        let dp = droplet(
            &dir,
            json!({
                "destination": "saveAndClose",
                "format": "same",
                "steps": [
                    ["file.saveAs", {"path": &dest}],
                    ["image.imageRotation.90cw", {}],
                    ["file.revert", {}]
                ]
            }),
        );
        let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
        assert_eq!(r["errors"], json!([]), "preexist={preexist}: {r}");
        assert_eq!(r["files"], json!([&dest]), "preexist={preexist}: {r}");
        let decoded = photocraft_codecs::decode(&std::fs::read(&dest).unwrap()).unwrap();
        assert_eq!(decoded.dimensions(), (4, 2), "reverted output keeps the staged 4x2 Save As snapshot (preexist={preexist})");
    }
}

/// #35956: recorded Save a Copy tracks the copied document's revision (not its clean flag):
/// - Rotate -> Save a Copy writes the rotated copy and leaves the source untouched.
/// - Save a Copy -> Rotate -> plain Save keeps the pre-rotation copy and writes the rotation to the source.
#[test]
fn save_and_close_save_a_copy_tracks_copied_revision_and_plain_save() {
    // 1. Rotate -> Save a Copy: copy holds the rotation; source stays untouched even though doc is dirty.
    {
        let (_tmp, dir) = tmp("copy-after-rotate");
        let input = format!("{dir}/a.png");
        input_picture(&input);
        let before = std::fs::read(&input).unwrap();
        let copy = format!("{dir}/copies/a.tif");
        let dp = droplet(
            &dir,
            json!({
                "destination": "saveAndClose",
                "format": "same",
                "steps": [
                    ["image.imageRotation.90cw", {}],
                    ["file.saveACopy", {"path": &copy}]
                ]
            }),
        );
        let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
        assert_eq!(r["errors"], json!([]), "{r}");
        assert_eq!(r["files"], json!([&copy]), "{r}");
        assert_eq!(std::fs::read(&input).unwrap(), before, "source stays untouched when copy holds the final revision");
        assert_eq!(photocraft_codecs::decode(&std::fs::read(&copy).unwrap()).unwrap().dimensions(), (2, 4));
    }

    // 2. Save a Copy -> Rotate -> plain Save: copy holds 4x2 and plain Save writes rotated 2x4 to source.
    {
        let (_tmp, dir) = tmp("copy-then-rotate-plain-save");
        let input = format!("{dir}/a.png");
        input_picture(&input);
        let copy = format!("{dir}/copies/a.tif");
        let dp = droplet(
            &dir,
            json!({
                "destination": "saveAndClose",
                "format": "same",
                "steps": [
                    ["file.saveACopy", {"path": &copy}],
                    ["image.imageRotation.90cw", {}],
                    ["file.save", {}]
                ]
            }),
        );
        let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
        assert_eq!(r["errors"], json!([]), "{r}");
        assert_eq!(photocraft_codecs::decode(&std::fs::read(&copy).unwrap()).unwrap().dimensions(), (4, 2));
        assert_eq!(photocraft_codecs::decode(&std::fs::read(&input).unwrap()).unwrap().dimensions(), (2, 4));
        let files = r["files"].as_array().unwrap();
        assert!(files.iter().any(|v| v.as_str() == Some(copy.as_str())) && files.iter().any(|v| v.as_str() == Some(input.as_str())), "{files:?}");
    }
}

/// #35956: when a second staged destination fails during flush, the first destination already
/// written to disk stays reported in `files` alongside the error.
#[test]
fn save_and_close_retains_flushed_explicit_path_when_second_write_fails() {
    let (_tmp, dir) = tmp("partial-flush");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let ok_dest = format!("{dir}/out/first.tif");
    // A directory at `bad_dest` makes writing `bad_dest` fail during flush while `ok_dest` succeeds first.
    let bad_dest = format!("{dir}/out/blocked.tif");
    std::fs::create_dir_all(&bad_dest).unwrap();
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [
                ["file.saveAs", {"path": &ok_dest}],
                ["file.saveACopy", {"path": &bad_dest}]
            ]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(1), "second write must report an error: {r}");
    assert_eq!(r["files"], json!([&ok_dest]), "already-flushed first path must be retained in files: {r}");
    assert!(std::path::Path::new(&ok_dest).exists());
}

/// #35956: a plain `file.save {}` recorded before an explicit `file.saveAs` still writes the
/// Save-time snapshot to the source alongside the later Save As output, even with edits in between.
#[test]
fn save_and_close_preserves_plain_save_before_recorded_save_as() {
    let (_tmp, dir) = tmp("plain-save-before-save-as");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let tif = format!("{dir}/out/a.tif");
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [
                ["image.imageRotation.90cw", {}],
                ["file.save", {}],
                ["image.canvasSize", {"width": 6, "height": 6}],
                ["file.saveAs", {"path": &tif}]
            ]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    let files = r["files"].as_array().unwrap();
    assert!(files.iter().any(|v| v.as_str() == Some(tif.as_str())), "files missing tif: {files:?}");
    assert!(files.iter().any(|v| v.as_str() == Some(input.as_str())), "files missing source: {files:?}");
    assert_eq!(photocraft_codecs::decode(&std::fs::read(&input).unwrap()).unwrap().dimensions(), (2, 4), "source keeps Save-time snapshot");
    assert_eq!(photocraft_codecs::decode(&std::fs::read(&tif).unwrap()).unwrap().dimensions(), (6, 6), "Save As keeps post-edit snapshot");
}

/// #35956: if another document's recorded `file.saveACopy` overwrites the pending destination of an
/// earlier source `file.saveACopy` or `file.saveAs`, the source output is no longer skipped.
#[test]
fn save_and_close_does_not_skip_source_when_later_doc_overwrites_copy_path() {
    for first_save in ["file.saveACopy", "file.saveAs"] {
        let (_tmp, dir) = tmp(&format!("overwritten-by-other-doc-{first_save}"));
        let input = format!("{dir}/a.png");
        input_picture(&input);
        let copy = format!("{dir}/copies/shared.tif");
        let dp = droplet(
            &dir,
            json!({
                "destination": "saveAndClose",
                "format": "same",
                "steps": [
                    ["image.imageRotation.90cw", {}],
                    [first_save, {"path": &copy}],
                    ["file.new", {"width": 6, "height": 6}],
                    ["file.saveACopy", {"path": &copy}],
                    ["file.close", {"save": "discard"}]
                ]
            }),
        );
        let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
        assert_eq!(r["errors"], json!([]), "{first_save}: {r}");
        let files = r["files"].as_array().unwrap();
        assert!(files.iter().any(|v| v.as_str() == Some(copy.as_str())), "{first_save} files missing copy: {files:?}");
        assert!(files.iter().any(|v| v.as_str() == Some(input.as_str())), "{first_save} files missing source: {files:?}");
        assert_eq!(photocraft_codecs::decode(&std::fs::read(&copy).unwrap()).unwrap().dimensions(), (6, 6), "{first_save} copy holds second document");
        assert_eq!(photocraft_codecs::decode(&std::fs::read(&input).unwrap()).unwrap().dimensions(), (2, 4), "{first_save} source output was not dropped");
    }
}

/// #35956: a recorded `file.saveAs` to the source flat transparent TIFF keeps Save and Close's
/// transparency guard enabled instead of silently matting transparency away.
#[test]
fn save_and_close_recorded_save_as_to_source_guards_flat_tiff_transparency() {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_doc::{AlphaChannel, Document, Layer, LayerContent};
    use photocraft_geom::{Rect, Size};
    use photocraft_raster::Surface;

    let (_tmp, dir) = tmp("replaces-self-tiff-alpha");
    let input = format!("{dir}/alpha.tif");
    let mut doc = Document::new("alpha", Size::new(2, 2), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Surface::new(doc.pixel_format());
    pixels.fill_rect(Rect::new(1, 1, 2, 2), &[1.0, 0.0, 0.0, 1.0]);
    doc.layers.push(Layer::new("Art", LayerContent::Raster(pixels)));
    let mut mask = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    mask.fill_rect(Rect::new(0, 0, 1, 2), &[1.0]);
    doc.channels.push(AlphaChannel::new("Mask", mask));
    let before = photocraft_io::export(&doc, "alpha.tif", &photocraft_io::ExportOptions { tiff_transparency: Some(true), ..Default::default() }).unwrap().bytes;
    std::fs::write(&input, &before).unwrap();

    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [
                ["layer.toggleLockTransparency", {}],
                ["file.saveAs", {"path": &input}]
            ]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["files"], json!([]), "{r}");
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(1), "{r}");
    assert!(r["errors"][0]["error"].as_str().unwrap_or_default().contains("TIFF composite transparency"), "{r}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "source TIFF must remain unchanged");
}

/// #35956: a recorded `file.saveAs` with `tgaBits: 24` to a 32-bit RGBA Targa source refuses to
/// drop alpha instead of overwriting the source.
#[test]
fn save_and_close_recorded_save_as_to_source_guards_tga_alpha() {
    use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image};

    let (_tmp, dir) = tmp("replaces-self-tga-alpha");
    let input = format!("{dir}/alpha.tga");
    let image = Image::from_u8(2, 1, ChannelLayout::Rgba, vec![11, 22, 33, 0, 77, 88, 99, 173]).unwrap();
    let before = photocraft_codecs::encode(&image, Format::Tga, &EncodeOptions::default()).unwrap();
    std::fs::write(&input, &before).unwrap();

    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [["file.saveAs", {"path": &input, "tgaBits": 24}]]
        }),
    );
    let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["files"], json!([]), "{r}");
    assert_eq!(r["errors"].as_array().map(Vec::len), Some(1), "{r}");
    assert!(r["errors"][0]["error"].as_str().unwrap_or_default().contains("24-bit"), "{r}");
    assert_eq!(std::fs::read(&input).unwrap(), before, "source TGA must remain unchanged");
}

/// #35956: recorded `file.saveAs` (`tiffLayers: false`) and `file.saveACopy` (`overwrite: true`,
/// omitted `tiffLayers`) targeting a layered TIFF source both refuse to flatten TIFF layers.
#[test]
fn save_and_close_recorded_save_as_and_copy_to_source_guard_tiff_layers() {
    let (_tmp, dir) = tmp("replaces-self-tiff-layers");
    let input = format!("{dir}/layered.tif");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "background": "#808080"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    let opts = crate::file_cmds::SaveOpts { tiff_layers: true, ..Default::default() };
    crate::file_cmds::save_doc(&s.active().unwrap().doc, &input, opts).unwrap();
    let before = std::fs::read(&input).unwrap();

    for (name, step) in [
        ("saveAs", json!(["file.saveAs", {"path": &input, "tiffLayers": false}])),
        ("saveACopy", json!(["file.saveACopy", {"path": &input, "overwrite": true}])),
    ] {
        let dp = droplet(
            &dir,
            json!({
                "path": format!("{dir}/{name}"),
                "destination": "saveAndClose",
                "format": "same",
                "steps": [step]
            }),
        );
        let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
        assert_eq!(r["files"], json!([]), "{name}: {r}");
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(1), "{name}: {r}");
        assert!(r["errors"][0]["error"].as_str().unwrap_or_default().contains("TIFF layer data"), "{name}: {r}");
        assert_eq!(std::fs::read(&input).unwrap(), before, "{name}: source TIFF must remain unchanged");
    }
}

/// #35956: a flat TIFF staged with `tiffLayers: false` that gains a layer before `file.save` or
/// dirty-close flush is rechecked before any pending destination is written.
#[test]
fn save_and_close_recorded_save_as_to_source_rechecks_post_save_as_layers() {
    for plain_save in [true, false] {
        let (_tmp, dir) = tmp(if plain_save { "recheck-tiff-save" } else { "recheck-tiff-close" });
        let input = format!("{dir}/flat.tif");
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 2, "background": "#808080"})).unwrap();
        crate::file_cmds::save_doc(&s.active().unwrap().doc, &input, None).unwrap();
        let before = std::fs::read(&input).unwrap();

        let mut steps = vec![json!(["file.saveAs", {"path": &input, "tiffLayers": false}]), json!(["layer.new.layer", {"name": "Extra"}])];
        if plain_save {
            steps.push(json!(["file.save", {}]));
        }
        let dp = droplet(
            &dir,
            json!({
                "destination": "saveAndClose",
                "format": "same",
                "steps": steps
            }),
        );
        let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
        assert_eq!(r["files"], json!([]), "plain_save={plain_save}: {r}");
        assert_eq!(r["errors"].as_array().map(Vec::len), Some(1), "plain_save={plain_save}: {r}");
        assert!(r["errors"][0]["error"].as_str().unwrap_or_default().contains("TIFF layer data"), "plain_save={plain_save}: {r}");
        assert_eq!(std::fs::read(&input).unwrap(), before, "plain_save={plain_save}: source TIFF must remain unchanged");
    }
}

/// #35956: a recorded `file.saveAs` to the source PSD preserves its existing merged-image choice
/// when `maximizeCompatibility` is omitted, and overrides it when explicitly provided.
#[test]
fn save_and_close_recorded_save_as_to_source_preserves_psd_merged_image() {
    let (_tmp, dir) = tmp("replaces-self-psd-merged");
    let input = format!("{dir}/no-merged.psd");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 2, "background": "#808080"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute("file.saveACopy", json!({"path": &input, "maximizeCompatibility": false})).unwrap();
    let real_merged = |path: &str| craft_psd::PsdFile::from_bytes(&std::fs::read(path).unwrap()).unwrap().has_real_merged_data();
    assert_eq!(real_merged(&input), Some(false), "fixture PSD starts without merged data");

    let mut runner = crate::session();
    runner.edit_prefs(|p| p.file_handling.maximize_psd_compatibility = crate::prefs::Ask::Always);

    let dp_keep = droplet(
        &dir,
        json!({
            "path": format!("{dir}/Keep"),
            "destination": "saveAndClose",
            "format": "same",
            "steps": [["file.saveAs", {"path": &input}]]
        }),
    );
    let r = runner.execute("file.automate.runDroplet", json!({"droplet": &dp_keep, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(real_merged(&input), Some(false), "omitted maximizeCompatibility preserves PSD's lack of merged data");

    let dp_set = droplet(
        &dir,
        json!({
            "path": format!("{dir}/Set"),
            "destination": "saveAndClose",
            "format": "same",
            "steps": [["file.saveAs", {"path": &input, "maximizeCompatibility": true}]]
        }),
    );
    let r = runner.execute("file.automate.runDroplet", json!({"droplet": &dp_set, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(real_merged(&input), Some(true), "explicit maximizeCompatibility: true writes merged data");
}

/// #35956: recorded `file.saveAs` under Save and Close honors the caller's File Handling and
/// working CMYK Color Settings without mutating the caller session.
#[test]
fn save_and_close_recorded_save_as_uses_caller_file_handling_and_color_settings() {
    use crate::prefs::Ask;

    let (_tmp, dir) = tmp("caller-prefs-and-color");
    let input = format!("{dir}/a.png");
    input_picture(&input);
    let mut v2 = craft_cms::Builtin::CoatedCmyk.profile().to_bytes().to_vec();
    v2[8] = 2;
    v2[9] = 0x10;
    let icc = format!("{dir}/v2.icc");
    std::fs::write(&icc, v2).unwrap();

    let psd_dest = format!("{dir}/out/prefs.psd");
    let psd_raw_dest = format!("{dir}/out/prefs-raw.psd");
    let pcraft_dest = format!("{dir}/out/prefs.pcraft");
    let pdf_dest = format!("{dir}/out/prefs.pdf");
    let dp = droplet(
        &dir,
        json!({
            "destination": "saveAndClose",
            "format": "same",
            "steps": [
                ["layer.new.layer", {"name": "Top"}],
                ["file.saveAs", {"path": &psd_dest}],
                ["file.saveAs", {"path": &psd_raw_dest, "maximizeCompatibility": true}],
                ["file.saveAs", {"path": &pcraft_dest}],
                ["file.saveAs", {"path": &pdf_dest, "pdfStandard": "x1a2001"}]
            ]
        }),
    );

    let mut s = crate::session();
    s.edit_prefs(|p| {
        p.file_handling.image_previews = Ask::Never;
        p.file_handling.maximize_psd_compatibility = Ask::Never;
        p.file_handling.disable_psd_compression = true;
        p.file_handling.pcraft_full_composite = true;
    });
    s.color_mut().settings.working_cmyk = icc.clone();
    let prefs_before = s.prefs().file_handling.clone();
    let color_before = s.color().settings.clone();

    let r = s.execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert_eq!(s.prefs().file_handling, prefs_before, "caller file_handling must remain unchanged");
    assert_eq!(s.color().settings, color_before, "caller color settings must remain unchanged");

    let psd = craft_psd::PsdFile::from_bytes(&std::fs::read(&psd_dest).unwrap()).unwrap();
    assert!(!psd.resources.iter().any(|res| res.id == craft_psd::resources::ids::THUMBNAIL), "image_previews=Never omits thumbnail");
    assert_eq!(psd.has_real_merged_data(), Some(false), "maximize_psd_compatibility=Never omits real merged data");

    // Placeholder merged images keep the default compression when maximizeCompatibility is off,
    // so verify disable_psd_compression on a PSD saved with maximizeCompatibility: true.
    let psd_raw = craft_psd::PsdFile::from_bytes(&std::fs::read(&psd_raw_dest).unwrap()).unwrap();
    assert_eq!(psd_raw.image_data.compression, craft_psd::Compression::Raw, "disable_psd_compression=true writes raw merged data");

    assert!(
        photocraft_format::read_full_composite(&std::fs::read(&pcraft_dest).unwrap()).unwrap().is_some(),
        "pcraft_full_composite=true writes full-size composite"
    );

    let pdf = std::fs::read(&pdf_dest).unwrap();
    assert!(pdf.starts_with(b"%PDF-1.3"), "PDF/X-1a:2001 must use caller's v2 working CMYK profile");
    assert!(pdf.windows(b"/GTS_PDFXConformance (PDF/X-1a:2001)".len()).any(|w| w == b"/GTS_PDFXConformance (PDF/X-1a:2001)"));
}

/// #35956: a `saveAndClose` droplet with stored `overrideSaveAs: true` ignores recorded Save
/// destinations and still overwrites the source even when the action contains no Save step.
#[test]
fn save_and_close_droplet_with_override_save_as_ignores_recorded_destination() {
    // (a) With a recorded file.saveAs to a separate folder/format: ignored, source overwritten.
    {
        let (_tmp, dir) = tmp("override-save-close-with-save");
        let input = format!("{dir}/a.png");
        let tif_dir = format!("{dir}/tifs");
        input_picture(&input);
        let dp = droplet(
            &dir,
            json!({
                "destination": "saveAndClose",
                "format": "same",
                "overrideSaveAs": true,
                "steps": [
                    ["image.imageRotation.90cw", {}],
                    ["file.saveAs", {"folder": &tif_dir, "extension": "tif"}]
                ]
            }),
        );
        let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
        assert_eq!(r["errors"], json!([]), "{r}");
        assert_eq!(r["files"], json!([&input]), "{r}");
        assert!(!std::path::Path::new(&format!("{tif_dir}/a.tif")).exists(), "recorded destination must be ignored");
        assert_eq!(photocraft_codecs::decode(&std::fs::read(&input).unwrap()).unwrap().dimensions(), (2, 4), "source PNG overwritten with rotated image");
    }

    // (b) Without any Save step: still overwrites the source PNG with the rotated image.
    {
        let (_tmp, dir) = tmp("override-save-close-no-save");
        let input = format!("{dir}/a.png");
        input_picture(&input);
        let dp = droplet(
            &dir,
            json!({
                "destination": "saveAndClose",
                "format": "same",
                "overrideSaveAs": true,
                "steps": [["image.imageRotation.90cw", {}]]
            }),
        );
        let r = crate::session().execute("file.automate.runDroplet", json!({"droplet": &dp, "input": [&input]})).unwrap();
        assert_eq!(r["errors"], json!([]), "{r}");
        assert_eq!(r["files"], json!([&input]), "{r}");
        assert_eq!(photocraft_codecs::decode(&std::fs::read(&input).unwrap()).unwrap().dimensions(), (2, 4), "source PNG overwritten with rotated image");
    }
}
