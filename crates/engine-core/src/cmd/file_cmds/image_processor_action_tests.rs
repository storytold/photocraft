//! Run Action of the Image Processor (#13899): the chosen action plays on each image's working copy before the
//! copy is saved; the sources stay as they were.
use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};
use photocraft_doc::Document;
use photocraft_geom::Rect;
use serde_json::{Value, json};

const COMMAND: &str = "file.scripts.imageProcessor";

type Fallible<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// A red document with one layer above the background, which has a small green square away from the pixel
/// [`red`] reads; that layer is the active one.
fn layered_red(s: &mut Session, name: &str) -> Fallible {
    s.execute("file.new", json!({"name": name, "width": 40, "height": 20, "depth": 8, "background": "#ff0000"}))?;
    s.execute("layer.new.layer", json!({"name": "Artwork"}))?;
    crate::tests::fill_active(s, Some(Rect::new(30, 10, 34, 14)), "#00ff00");
    Ok(())
}

fn invert_action(s: &mut Session, name: &str, set: Option<&str>) -> Fallible {
    let action = Action { set: set.map(str::to_owned), ..Action::new(name, vec![ActionStep::new("image.adjustments.invert", json!({}))]) };
    s.actions_mut().list.push(action).map_err(|error| format!("{error:?}"))?;
    Ok(())
}

fn reopen(result: &Value, index: usize) -> Fallible<Document> {
    let path = result["files"][index].as_str().ok_or_else(|| format!("no file {index}: {result}"))?;
    Ok(photocraft_io::import(path, &std::fs::read(path)?)?.document)
}

fn red(doc: &Document) -> f32 {
    photocraft_compose::render(doc, Rect::new(1, 1, 2, 2)).px[0][0]
}

/// A JPEG result holds the flattened image, so the action reaches the whole picture; a layered PSD result is
/// played on its active layer alone. The same action therefore changes the JPEG and leaves the PSD background.
#[test]
fn the_action_plays_on_each_working_copy_and_a_jpeg_sees_the_flattened_image() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    layered_red(&mut s, "Source").unwrap();
    invert_action(&mut s, "Invert", None).unwrap();
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();

    let jpeg = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("a"), "format": "jpg", "action": "Invert"})).unwrap();
    assert_eq!(jpeg["errors"], json!([]), "{jpeg}");
    let psd = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("b"), "format": "psd", "action": "Invert"})).unwrap();
    assert_eq!(psd["errors"], json!([]), "{psd}");

    assert!(red(&reopen(&jpeg, 0).unwrap()) < 0.2, "the flattened red image was inverted as a whole");
    assert!(red(&reopen(&psd, 0).unwrap()) > 0.8, "a layered result plays the action on the active layer only");
    let after = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&after.doc, &before), "the source document is untouched");
    assert_eq!(after.history.past_len(), history);
}

/// Without the param nothing is played, and in per-format mode the action reaches every written format.
#[test]
fn no_action_changes_nothing_and_per_format_runs_play_it_for_each_format() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    layered_red(&mut s, "Source").unwrap();
    invert_action(&mut s, "Invert", None).unwrap();

    let plain = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("plain"), "jpeg": {}})).unwrap();
    assert!(red(&reopen(&plain, 0).unwrap()) > 0.8, "{plain}");
    let both = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("both"), "jpeg": {}, "tiff": {}, "action": "Invert"})).unwrap();
    assert_eq!(both["errors"], json!([]), "{both}");
    assert_eq!(both["files"].as_array().unwrap().len(), 2);
    assert!(red(&reopen(&both, 0).unwrap()) < 0.2, "the JPEG of a per-format run is processed: {both}");
}

/// The action runs on folder sources too, picked by its set.
#[test]
fn a_folder_source_plays_the_action_of_the_named_set() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in");
    std::fs::create_dir_all(&input).unwrap();
    let mut maker = crate::session();
    maker.execute("file.new", json!({"name": "a", "width": 8, "height": 8, "depth": 8, "background": "#ff0000"})).unwrap();
    maker.execute("file.saveACopy", json!({"path": input.join("a.png")})).unwrap();

    let mut s = crate::session();
    invert_action(&mut s, "Invert", Some("Mine")).unwrap();
    let params = json!({"source": "folder", "input": input, "output": dir.path().join("out"), "format": "png", "action": "Invert", "set": "Mine"});
    let result = s.execute(COMMAND, params).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    assert!(red(&reopen(&result, 0).unwrap()) < 0.2, "the action of set Mine ran: {result}");
}

/// A missing action or set is a parameter error that stops the run before any file is written.
#[test]
fn a_missing_action_or_set_is_an_error_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out");
    let mut s = crate::session();
    layered_red(&mut s, "Source").unwrap();
    invert_action(&mut s, "Invert", Some("Mine")).unwrap();
    for extra in
        [json!({"action": "Nope"}), json!({"action": "Invert", "set": "Other"}), json!({"action": 9}), json!({"action": "Invert", "jpeg": {}, "set": "Other"})]
    {
        let mut p = json!({"source": "current", "output": output, "format": "jpg"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let error = s.execute(COMMAND, p).expect_err("the action does not exist");
        assert!(matches!(error, crate::EngineError::BadParams { .. }), "{error}");
    }
    assert!(!output.exists(), "nothing was created");
}

/// A step that fails turns that image into a per-file error; the run goes on and nothing is written for it.
#[test]
fn a_failing_step_is_reported_for_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("out");
    let mut s = crate::session();
    layered_red(&mut s, "Source").unwrap();
    s.actions_mut().list.push(Action::new("Broken", vec![ActionStep::new("actions.play", json!({"action": 7}))])).unwrap();
    let result = s.execute(COMMAND, json!({"source": "current", "output": output, "format": "jpg", "action": "Broken"})).unwrap();
    assert_eq!(result["files"], json!([]), "{result}");
    assert_eq!(result["errors"].as_array().map(Vec::len), Some(1), "{result}");
}

/// An action that starts with Deselect, as many do, plays on an image with nothing selected: that step is a silent
/// no-op, as in a played action, not a failure of the image.
#[test]
fn deselect_with_nothing_selected_is_skipped_not_failed() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    layered_red(&mut s, "Source").unwrap();
    assert!(s.active().unwrap().doc.selection.is_none());
    let steps = vec![ActionStep::new("select.deselect", json!({})), ActionStep::new("image.adjustments.invert", json!({}))];
    s.actions_mut().list.push(Action::new("Clear then invert", steps)).unwrap();
    let result = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("o"), "format": "jpg", "action": "Clear then invert"})).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    assert!(red(&reopen(&result, 0).unwrap()) < 0.2, "the step after Deselect ran: {result}");
}

/// One root layer is not a flattened image: a JPEG copy of a single transparent layer is flattened before the action,
/// so the action sees the picture the file shows.
#[test]
fn a_single_layer_jpeg_copy_is_flattened_before_the_action() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"name": "Source", "width": 40, "height": 20, "depth": 8, "background": "transparent"})).unwrap();
    assert_eq!(s.active().unwrap().doc.layers.len(), 1);
    invert_action(&mut s, "Invert", None).unwrap();
    let result = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("o"), "format": "jpg", "action": "Invert"})).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    assert!(red(&reopen(&result, 0).unwrap()) < 0.2, "the white page was inverted, not the transparent pixels: {result}");
}

/// The Image Processor writes the files itself: a Save step of an action called by the chosen one is left out too.
#[test]
fn a_save_step_of_a_called_action_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let leak = dir.path().join("leak.png");
    let mut s = crate::session();
    layered_red(&mut s, "Source").unwrap();
    let inner = vec![ActionStep::new("image.adjustments.invert", json!({})), ActionStep::new("file.saveACopy", json!({"path": leak}))];
    s.actions_mut().list.push(Action::new("Inner", inner)).unwrap();
    s.actions_mut().list.push(Action::new("Outer", vec![ActionStep::new("actions.play", json!({"action": "Inner"}))])).unwrap();
    let result = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("o"), "format": "jpg", "action": "Outer"})).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    assert!(red(&reopen(&result, 0).unwrap()) < 0.2, "the called action's editing step still ran: {result}");
    assert!(!leak.exists(), "the called action's Save wrote a file of its own");
}

/// An action that runs the Image Processor with itself, directly or through another action, is refused for the image
/// instead of starting another level of working copies without end.
#[test]
fn an_action_that_runs_the_image_processor_with_itself_fails_the_image() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    layered_red(&mut s, "Source").unwrap();
    let again = |name: &str| ActionStep::new(COMMAND, json!({"source": "current", "output": "unused", "format": "jpg", "action": name}));
    s.actions_mut().list.push(Action::new("Loop", vec![again("Loop")])).unwrap();
    s.actions_mut().list.push(Action::new("Ping", vec![again("Pong")])).unwrap();
    s.actions_mut().list.push(Action::new("Pong", vec![again("Ping")])).unwrap();
    let result = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("Loop"), "format": "jpg", "action": "Loop"})).unwrap();
    assert_eq!(result["files"], json!([]), "{result}");
    assert_eq!(result["errors"].as_array().map(Vec::len), Some(1), "{result}");
    // Two actions that call each other end too: the run returns, with the inner level's refusal in its own report.
    s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("Ping"), "format": "jpg", "action": "Ping"})).unwrap();
}

fn deny_invert(id: &str, _: &Value) -> crate::Result<()> {
    if id == "image.adjustments.invert" { Err(crate::EngineError::Other(format!("automation command `{id}` is disabled"))) } else { Ok(()) }
}

/// An action automation wrote keeps automation's gate when a local user plays it, here through the Image Processor.
#[test]
fn an_action_automation_wrote_keeps_its_gate() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    layered_red(&mut s, "Source").unwrap();
    s.automation_gate = Some(deny_invert);
    let steps = vec![ActionStep::new("image.adjustments.invert", json!({}))];
    s.actions_mut().list.push(Action { automation: true, ..Action::new("Planted", steps.clone()) }).unwrap();
    s.actions_mut().list.push(Action::new("Mine", steps)).unwrap();
    for (name, refused) in [("Planted", true), ("Mine", false)] {
        let output = dir.path().join(name);
        let result = s.execute(COMMAND, json!({"source": "current", "output": output, "format": "jpg", "action": name})).unwrap();
        assert_eq!(result["files"].as_array().map(Vec::len), Some(usize::from(!refused)), "{name}: {result}");
        assert_eq!(result["errors"].as_array().map(Vec::len), Some(usize::from(refused)), "{name}: {result}");
    }
    assert!(s.authorize.is_none(), "the caller's session keeps no gate");
}

/// An action automation wrote, called by the chosen action through `actions.play`, keeps automation's gate too.
#[test]
fn a_called_action_automation_wrote_keeps_its_gate() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    layered_red(&mut s, "Source").unwrap();
    s.automation_gate = Some(deny_invert);
    let steps = vec![ActionStep::new("image.adjustments.invert", json!({}))];
    s.actions_mut().list.push(Action { automation: true, ..Action::new("Planted", steps) }).unwrap();
    s.actions_mut().list.push(Action::new("Mine", vec![ActionStep::new("actions.play", json!({"action": "Planted"}))])).unwrap();
    let result = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("o"), "format": "jpg", "action": "Mine"})).unwrap();
    assert_eq!(result["files"], json!([]), "{result}");
    assert_eq!(result["errors"].as_array().map(Vec::len), Some(1), "{result}");
}

/// The steps the working copies play are charged back to the playback tree and script the run is inside.
#[test]
fn the_steps_of_every_image_are_charged_back_to_the_enclosing_budget() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    layered_red(&mut s, "Source").unwrap();
    invert_action(&mut s, "Invert", None).unwrap();
    s.actions_mut().list.push(Action::new("Wrap", vec![ActionStep::new("actions.play", json!({"action": "Invert"}))])).unwrap();
    s.recording.playing = 1;
    s.recording.playback_stack = vec!["Outer".into()];
    s.recording.playback_steps = 10;
    s.recording.script_depth = 1;
    s.recording.script_steps = 5;
    let result = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("o"), "format": "jpg", "action": "Wrap"})).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    assert!(s.recording.playback_steps > 10, "{}", s.recording.playback_steps);
    assert!(s.recording.script_steps > 5, "{}", s.recording.script_steps);
}

/// The chosen action's own steps count against the script's step limit: a spent budget fails the image.
#[test]
fn the_chosen_actions_own_steps_are_charged_to_the_script_budget() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    layered_red(&mut s, "Source").unwrap();
    invert_action(&mut s, "Invert", None).unwrap();
    s.recording.script_depth = 1;
    s.recording.script_steps = 5;
    let result = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("a"), "format": "jpg", "action": "Invert"})).unwrap();
    assert_eq!(result["errors"], json!([]), "{result}");
    assert_eq!(s.recording.script_steps, 6);

    s.recording.script_steps = crate::automate_cmds::MAX_SCRIPT_STEPS;
    let result = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("b"), "format": "jpg", "action": "Invert"})).unwrap();
    assert_eq!(result["files"], json!([]), "{result}");
    assert_eq!(result["errors"].as_array().map(Vec::len), Some(1), "{result}");
}

/// A called action that edits a smart object's contents and saves them commits those edits into the working copy: the
/// Save inside the contents document is the contents commit, not a file save the processor makes itself.
#[test]
fn a_smart_object_contents_save_in_the_action_commits_the_edit() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    red_smart_object(&mut s).unwrap();
    // A called action plays through `run_recorded`, where the Save steps the processor leaves out are skipped.
    s.actions_mut().list.push(Action::new("Outer", vec![ActionStep::new("actions.play", json!({"action": "Edit contents"}))])).unwrap();
    let before = s.active().unwrap().doc.clone();

    let r = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("o"), "format": "psd", "action": "Outer"})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert!(red(&reopen(&r, 0).unwrap()) < 0.2, "the inverted contents reach the saved copy: {r}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before), "the source document is untouched");
}

/// The same action chosen directly commits the contents edit too, instead of dropping its Save.
#[test]
fn a_smart_object_contents_save_in_the_chosen_action_commits_the_edit() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    red_smart_object(&mut s).unwrap();
    let r = s.execute(COMMAND, json!({"source": "current", "output": dir.path().join("o"), "format": "psd", "action": "Edit contents"})).unwrap();
    assert_eq!(r["errors"], json!([]), "{r}");
    assert!(red(&reopen(&r, 0).unwrap()) < 0.2, "the inverted contents reach the saved copy: {r}");
}

/// A red smart object on a white page, and the action "Edit contents" (edit, invert, save, close) in the list.
fn red_smart_object(s: &mut Session) -> Fallible {
    s.execute("file.new", json!({"name": "Source", "width": 40, "height": 20, "depth": 8, "background": "#ffffff"}))?;
    s.execute("layer.new.layer", json!({"name": "Artwork"}))?;
    // engine-core has no `edit.fill`: paint the layer red directly.
    s.edit("Red", |doc, active| {
        let rect = doc.bounds();
        let layer = active.and_then(|id| doc.layer_mut(id)).ok_or(crate::EngineError::NoDocument)?;
        let surface = layer.surface_mut().ok_or(crate::EngineError::NoDocument)?;
        let format = surface.format();
        let pixels: Vec<_> = (0..rect.width() * rect.height()).flat_map(|_| photocraft_raster::from_rgba(&format, [1.0, 0.0, 0.0, 1.0])).collect();
        surface.write_region(rect, &pixels);
        Ok(())
    })?;
    s.execute("layer.smartObjects.convertToSmartObject", json!({}))?;
    let steps = vec![
        ActionStep::new("layer.smartObjects.editContents", json!({})),
        ActionStep::new("image.adjustments.invert", json!({})),
        ActionStep::new("file.save", json!({})),
        ActionStep::new("file.close", json!({})),
    ];
    s.actions_mut().list.push(Action::new("Edit contents", steps)).map_err(|error| format!("{error:?}"))?;
    Ok(())
}
