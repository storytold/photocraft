//! #26701: the Variables dialog is one history state. Cancel and Escape take back what its Apply button did, and
//! every Apply with the OK that follows is one "Edit Variables" state. Image › Apply Data Set… keeps its own state.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_ui_egui::PhotocraftApp;
use photocraft_ui_egui::control::{ControlRequest, Reply};
use serde_json::{Value, json};

type H = Harness<'static, Box<PhotocraftApp>>;

const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const BLUE: [f64; 4] = [0.0, 0.0, 1.0, 1.0];
const RED: [f64; 4] = [1.0, 0.0, 0.0, 1.0];

fn control(h: &mut H, method: &str, params: Value) -> Value {
    let (request, _) = ControlRequest::new(method, params);
    let ctx = h.ctx.clone();
    let reply = match photocraft_ui_egui::control::handle(h.state_mut(), &ctx, &request) {
        Reply::Done(value) => value,
        _ => panic!("{method} did not answer at once"),
    };
    h.run_steps(3);
    assert!(reply.get("error").is_none() && reply["ok"] != json!(false), "{method}: {reply}");
    reply
}

fn set(h: &mut H, id: &str, field: &str, value: Value) {
    control(h, "ui.dialog.set", json!({"dialog": id, "field": field, "value": value}));
}

/// Image › Variables › Data Sets…, as the menu opens it; the dialog's id.
fn open(h: &mut H) -> String {
    let ctx = h.ctx.clone();
    let reply = photocraft_ui_egui::menus::invoke(h.state_mut(), &ctx, "image.variables.dataSets", json!({})).unwrap();
    h.run_steps(3);
    reply["dialog"].as_str().expect("the menu opens a dialog").to_string()
}

/// Clicks the page's Apply for the data set at `row`.
fn apply(h: &mut H, id: &str, row: usize) {
    set(h, id, "cur", json!(row));
    h.get_by_label("Apply").click();
    h.run_steps(3);
}

fn history(h: &H) -> Vec<String> {
    h.state().session.active().unwrap().history.entries()
}

fn pixel(h: &mut H) -> Value {
    h.state_mut().run("document.pixel", json!({"x": 4, "y": 4})).unwrap()
}

fn document(h: &H) -> std::sync::Arc<photocraft_doc::Document> {
    h.state().session.active().unwrap().doc.clone()
}

fn badge_visible(h: &H) -> bool {
    let doc = document(h);
    let badge = doc.walk().into_iter().find(|(_, _, l)| l.name == "Badge").expect("the Badge layer");
    badge.2.visible
}

struct Fixture {
    _dir: tempfile::TempDir,
    h: H,
    /// The document's variable definitions, as `image.variables.define` takes them.
    defs: Value,
    /// The dialog's edit: the document's sets renamed, with a blue and a red replacement image and Badge hidden.
    edited: Value,
}

/// A white document with a Photo layer (Pixel Replacement) and a visible Badge layer (Visibility), and one stored
/// data set "Stored" that changes nothing.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    for (name, color) in [("blue.png", "#0000ff"), ("red.png", "#ff0000")] {
        let mut source = photocraft_engine::Session::new();
        source.execute("file.new", json!({"width": 8, "height": 8, "background": color})).unwrap();
        let png = photocraft_io::export(&source.active().unwrap().doc, "png", &photocraft_io::ExportOptions::default()).unwrap().bytes;
        std::fs::write(dir.path().join(name), png).unwrap();
    }
    #[cfg(not(target_arch = "wasm32"))]
    photocraft_raster::spill::use_test_volume_space();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), photocraft_ui_egui::Services::default());
    app.session.prefs.edit(|p| p.interface.language = "en".into());
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    // The Background takes no variable: the Photo layer is what it becomes.
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    let photo = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.renameLayer", json!({"name": "Badge"})).unwrap();
    let badge = app.session.active().unwrap().active_layer.unwrap().0;
    let defs = json!([
        {"name": "photo", "layer": photo, "type": "pixelReplacement", "method": "conform"},
        {"name": "badge", "layer": badge, "type": "visibility"},
    ]);
    let stored = json!([{"name": "Stored", "values": [{"variable": "badge", "kind": "visibility", "value": true}]}]);
    app.run("image.variables.define", json!({"defs": defs.clone(), "dataSets": stored})).unwrap();
    let row = |name: &str, file: &str| {
        json!({"name": name, "values": [
            {"variable": "photo", "kind": "pixels", "value": dir.path().join(file)},
            {"variable": "badge", "kind": "visibility", "value": false},
        ]})
    };
    let edited = json!([row("Blue", "blue.png"), row("Red", "red.png")]);
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 700.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            photocraft_ui_egui::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(3);
    Fixture { _dir: dir, h, defs, edited }
}

/// Opens the dialog, edits the sets and applies the first one: the document shows it while the dialog is open.
fn applied(f: &mut Fixture) -> String {
    let id = open(&mut f.h);
    set(&mut f.h, &id, "dataSets", f.edited.clone());
    apply(&mut f.h, &id, 0);
    assert!(f.h.state().dialog_open(), "Apply keeps the dialog open");
    assert_eq!(pixel(&mut f.h), json!(BLUE), "Apply shows the set");
    assert!(!badge_visible(&f.h), "Apply hides Badge");
    id
}

#[test]
fn cancel_and_escape_take_back_what_apply_did() {
    for escape in [false, true] {
        let mut f = fixture();
        let (before, states) = (document(&f.h), history(&f.h));
        let id = applied(&mut f);
        if escape {
            f.h.key_press(egui::Key::Escape);
            f.h.run_steps(3);
        } else {
            control(&mut f.h, "ui.dialog.cancel", json!({"dialog": id}));
        }
        assert!(!f.h.state().dialog_open(), "escape {escape}");
        assert_eq!(pixel(&mut f.h), json!(WHITE), "escape {escape}: the pixels are back");
        assert!(badge_visible(&f.h), "escape {escape}: Badge shows again");
        assert_eq!(document(&f.h).variables, before.variables, "escape {escape}: the variables and data sets are back");
        assert_eq!(history(&f.h), states, "escape {escape}: the dialog leaves no state");
        assert!(!f.h.state().session.active().unwrap().history.can_redo(), "escape {escape}: nothing of the dialog is left to redo");
    }
}

#[test]
fn apply_then_ok_is_one_edit_variables_state() {
    let mut f = fixture();
    let (before, states) = (document(&f.h), history(&f.h));
    let id = applied(&mut f);
    control(&mut f.h, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(history(&f.h)[states.len()..], ["Edit Variables"]);
    assert_eq!(pixel(&mut f.h), json!(BLUE), "OK keeps what Apply showed");
    assert_eq!(document(&f.h).variables.data_sets.len(), 2, "OK stores the edited sets");
    f.h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(pixel(&mut f.h), json!(WHITE), "one Undo takes back the applied values");
    assert!(badge_visible(&f.h));
    assert_eq!(document(&f.h).variables, before.variables, "and the set edits");
}

#[test]
fn several_applies_then_ok_are_one_state_showing_the_last_set() {
    let mut f = fixture();
    let states = history(&f.h).len();
    let id = applied(&mut f);
    apply(&mut f.h, &id, 1);
    assert_eq!(pixel(&mut f.h), json!(RED));
    control(&mut f.h, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(history(&f.h)[states..], ["Edit Variables"]);
    assert_eq!(pixel(&mut f.h), json!(RED), "the last applied set shows");
    f.h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(pixel(&mut f.h), json!(WHITE), "one Undo takes back every Apply");
}

/// What a finished dialog left is not the next one's to take back, and a data set applied outside the dialog keeps
/// its own state.
#[test]
fn a_finished_dialog_and_the_standalone_apply_keep_their_states() {
    let mut f = fixture();
    let states = history(&f.h).len();
    let id = applied(&mut f);
    control(&mut f.h, "ui.dialog.confirm", json!({"dialog": id}));
    f.h.state_mut().run("image.applyDataSet", json!({"index": 1})).unwrap();
    assert_eq!(history(&f.h)[states..], ["Edit Variables", "Apply Data Set"]);

    let kept = history(&f.h);
    let again = open(&mut f.h);
    apply(&mut f.h, &again, 0);
    assert_eq!(pixel(&mut f.h), json!(BLUE));
    control(&mut f.h, "ui.dialog.cancel", json!({"dialog": again}));
    assert_eq!(history(&f.h), kept, "Cancel takes back only its own dialog's Apply");
    assert_eq!(pixel(&mut f.h), json!(RED), "the standalone apply still shows");
}

/// Cancel puts back a document that had no unsaved change as one: closing it does not ask to save. A save that wrote
/// the applied set in between keeps the difference to its file.
#[test]
fn cancel_leaves_a_saved_document_saved() {
    for saved_between in [false, true] {
        let mut f = fixture();
        let mark_saved = |h: &mut H| {
            let st = h.state_mut().session.active_mut().unwrap();
            st.saved_revision = st.revision;
        };
        mark_saved(&mut f.h);
        let id = applied(&mut f);
        assert!(f.h.state().session.active().unwrap().is_dirty(), "Apply is an unsaved change");
        if saved_between {
            mark_saved(&mut f.h);
        }
        control(&mut f.h, "ui.dialog.cancel", json!({"dialog": id}));
        assert_eq!(pixel(&mut f.h), json!(WHITE), "saved between {saved_between}: the pixels are back");
        assert_eq!(f.h.state().session.active().unwrap().is_dirty(), saved_between, "saved between {saved_between}");
    }
}

/// The same for a stored set applied as it is: saving unchanged definitions is no edit and moves the document's saved
/// mark along, which Cancel must not take for a save.
#[test]
fn cancel_after_applying_a_stored_set_unedited_leaves_a_saved_document_saved() {
    let mut f = fixture();
    f.h.state_mut().run("image.variables.define", json!({"defs": f.defs.clone(), "dataSets": f.edited.clone()})).unwrap();
    let st = f.h.state_mut().session.active_mut().unwrap();
    st.saved_revision = st.revision;
    let id = open(&mut f.h);
    apply(&mut f.h, &id, 0);
    assert_eq!(pixel(&mut f.h), json!(BLUE), "Apply shows the set");
    assert!(f.h.state().session.active().unwrap().is_dirty(), "Apply is an unsaved change");
    control(&mut f.h, "ui.dialog.cancel", json!({"dialog": id}));
    assert_eq!(pixel(&mut f.h), json!(WHITE), "the pixels are back");
    assert!(!f.h.state().session.active().unwrap().is_dirty(), "the document is saved again");
}

/// And for a stored set that already matches the document: its apply is a state that changes nothing, which moves the
/// saved mark along before the applied set is noted.
#[test]
fn cancel_after_applying_a_set_that_matches_the_document_leaves_a_saved_document_saved() {
    let mut f = fixture();
    // Only the Visibility variable, so "Stored" (Badge visible, as it is) is a complete set.
    let stored = json!([{"name": "Stored", "values": [{"variable": "badge", "kind": "visibility", "value": true}]}]);
    f.h.state_mut().run("image.variables.define", json!({"defs": [f.defs[1].clone()], "dataSets": stored})).unwrap();
    let before = document(&f.h);
    let st = f.h.state_mut().session.active_mut().unwrap();
    st.saved_revision = st.revision;
    let id = open(&mut f.h);
    apply(&mut f.h, &id, 0);
    assert_ne!(document(&f.h).variables, before.variables, "Apply notes the applied set");
    assert_eq!(document(&f.h).variables.data_sets, before.variables.data_sets, "and changes nothing else");
    control(&mut f.h, "ui.dialog.cancel", json!({"dialog": id}));
    assert_eq!(document(&f.h).variables, before.variables, "the variables are back");
    assert!(!f.h.state().session.active().unwrap().is_dirty(), "the document is saved again");
}

/// And for an Apply that failed first: its attempt is a state that changes nothing, which moves the saved mark along
/// too, error or not.
#[test]
fn cancel_after_a_failed_then_corrected_apply_leaves_a_saved_document_saved() {
    let mut f = fixture();
    let missing = json!([{"name": "Blue", "values": [
        {"variable": "photo", "kind": "pixels", "value": f._dir.path().join("missing.png")},
        {"variable": "badge", "kind": "visibility", "value": false},
    ]}]);
    f.h.state_mut().run("image.variables.define", json!({"defs": f.defs.clone(), "dataSets": missing})).unwrap();
    let st = f.h.state_mut().session.active_mut().unwrap();
    st.saved_revision = st.revision;
    let id = open(&mut f.h);
    apply(&mut f.h, &id, 0);
    assert_eq!(pixel(&mut f.h), json!(WHITE), "the missing file applies nothing");
    // The missing file's alert opens on top (#14500); OK dismisses it.
    let listed = control(&mut f.h, "ui.inspect", json!({}));
    let dialogs = listed["result"]["dialogs"].as_array().expect("the open dialogs");
    let alert = dialogs.iter().find(|d| d["id"] != json!(id)).expect("the missing-file alert")["id"].clone();
    control(&mut f.h, "ui.dialog.confirm", json!({"dialog": alert}));
    set(&mut f.h, &id, "dataSets", f.edited.clone());
    apply(&mut f.h, &id, 0);
    assert_eq!(pixel(&mut f.h), json!(BLUE), "the corrected Apply shows the set");
    control(&mut f.h, "ui.dialog.cancel", json!({"dialog": id}));
    assert_eq!(pixel(&mut f.h), json!(WHITE), "the pixels are back");
    assert!(!f.h.state().session.active().unwrap().is_dirty(), "the document is saved again");
}

/// An edit between two Apply clicks splits the dialog's changes over two states. Cancel then takes back neither (the
/// last one alone would leave the first Apply and the edit) and says so.
#[test]
fn cancel_after_an_edit_between_two_applies_keeps_them_and_says_so() {
    let mut f = fixture();
    let id = applied(&mut f);
    f.h.state_mut().run("layer.new.layer", json!({})).unwrap();
    f.h.run_steps(3);
    apply(&mut f.h, &id, 1);
    assert_eq!(pixel(&mut f.h), json!(RED));
    let kept = history(&f.h);
    f.h.state_mut().ui.status.clear();
    cancel_is_refused(&mut f.h, &id);
    assert_eq!(history(&f.h), kept, "no part of the dialog is taken back");
    assert_eq!(pixel(&mut f.h), json!(RED));
}

/// `ui.dialog.cancel` of a Cancel that takes nothing back: the dialog closes, and the reply and the status bar both
/// report an error.
fn cancel_is_refused(h: &mut H, id: &str) {
    let (request, _) = ControlRequest::new("ui.dialog.cancel", json!({"dialog": id}));
    let ctx = h.ctx.clone();
    let Reply::Done(reply) = photocraft_ui_egui::control::handle(h.state_mut(), &ctx, &request) else {
        panic!("ui.dialog.cancel did not answer at once");
    };
    h.run_steps(3);
    assert_eq!(reply["ok"], json!(false), "the reply reports the refusal: {reply}");
    assert!(!h.state().dialog_open(), "the dialog closes");
    assert!(h.state().ui.status_error && !h.state().ui.status.is_empty(), "the status bar reports it as an error");
}

fn mark_saved(h: &mut H) {
    let st = h.state_mut().session.active_mut().unwrap();
    st.saved_revision = st.revision;
}

fn dirty(h: &H) -> bool {
    h.state().session.active().unwrap().is_dirty()
}

/// A change that makes no history state still is one Cancel must not throw away, nor mark as saved.
#[test]
fn cancel_after_a_change_without_a_history_state_keeps_it_unsaved() {
    for (command, params) in [("timeline.create", json!({})), ("file.setContentCredentials", json!({"enabled": true}))] {
        let mut f = fixture();
        mark_saved(&mut f.h);
        let id = applied(&mut f);
        f.h.state_mut().run(command, params).unwrap();
        let kept = document(&f.h);
        cancel_is_refused(&mut f.h, &id);
        assert_eq!(document(&f.h), kept, "{command}: the document is as it was");
        assert!(dirty(&f.h), "{command}: the change is unsaved");
    }
}

/// A change of the layer selection between Apply and the dialog's result moves the document's revision, but is no
/// change of the document: Cancel still takes the Apply back, and a second Apply with OK is still one state.
#[test]
fn a_layer_selection_after_apply_does_not_stop_cancel_or_split_the_state() {
    let select_another = |f: &mut Fixture| {
        let session = &mut f.h.state_mut().session;
        let active = session.active().unwrap().active_layer;
        let other = session.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.id).find(|id| Some(*id) != active).expect("another layer");
        let revision = session.active().unwrap().revision;
        session.select_layer(other).unwrap();
        assert_ne!(session.active().unwrap().revision, revision, "the selection moves the revision");
    };
    let mut f = fixture();
    let before = history(&f.h);
    let id = applied(&mut f);
    select_another(&mut f);
    control(&mut f.h, "ui.dialog.cancel", json!({"dialog": id}));
    assert_eq!(pixel(&mut f.h), json!(WHITE), "the pixels are back");
    assert!(badge_visible(&f.h), "Badge is shown again");
    assert_eq!(history(&f.h), before, "the history is as before the dialog");

    let mut f = fixture();
    let before = history(&f.h);
    let id = applied(&mut f);
    select_another(&mut f);
    apply(&mut f.h, &id, 1);
    select_another(&mut f);
    control(&mut f.h, "ui.dialog.confirm", json!({"dialog": id}));
    let mut expected = before;
    expected.push("Edit Variables".to_string());
    assert_eq!(history(&f.h), expected, "one state for both Apply clicks and OK");
}

/// OK after such a change adds a state of its own: undoing it keeps the change.
#[test]
fn ok_after_a_change_without_a_history_state_does_not_undo_it() {
    let mut f = fixture();
    let id = applied(&mut f);
    f.h.state_mut().run("timeline.create", json!({})).unwrap();
    control(&mut f.h, "ui.dialog.confirm", json!({"dialog": id}));
    f.h.state_mut().run("edit.undo", json!({})).unwrap();
    assert!(document(&f.h).timeline.is_some(), "the new timeline stays");
    assert_eq!(pixel(&mut f.h), json!(BLUE), "OK's own state is the one undone");
}

/// Save a Copy over the document's own file leaves the saved revision alone, but the file then holds the applied set.
#[test]
fn cancel_after_a_copy_over_the_own_file_leaves_the_document_unsaved() {
    let mut f = fixture();
    let own = f._dir.path().join("own.pcraft").to_string_lossy().into_owned();
    f.h.state_mut().session.execute("file.saveACopy", json!({"path": own})).unwrap();
    f.h.state_mut().session.saved_to(own.clone());
    let id = applied(&mut f);
    f.h.state_mut().session.execute("file.saveACopy", json!({"path": own, "overwrite": true})).unwrap();
    control(&mut f.h, "ui.dialog.cancel", json!({"dialog": id}));
    assert_eq!(pixel(&mut f.h), json!(WHITE), "the pixels are back");
    assert!(dirty(&f.h), "the file holds the applied set");
}

/// A write of the own file that no save or copy command counts (an export over it, another program) shows in how the
/// file looks.
#[test]
fn cancel_after_the_own_file_changed_on_disk_leaves_the_document_unsaved() {
    let mut f = fixture();
    f.h.state_mut().services.file_stamp = Some(Box::new(|path| {
        let meta = std::fs::metadata(path).ok()?;
        Some(photocraft_ui_egui::FileStamp { len: meta.len(), modified: meta.modified().ok() })
    }));
    let own = f._dir.path().join("own.pcraft");
    std::fs::write(&own, b"as saved").unwrap();
    f.h.state_mut().session.saved_to(own.to_string_lossy().into_owned());
    let id = applied(&mut f);
    std::fs::write(&own, b"written over since").unwrap();
    control(&mut f.h, "ui.dialog.cancel", json!({"dialog": id}));
    assert_eq!(pixel(&mut f.h), json!(WHITE), "the pixels are back");
    assert!(dirty(&f.h), "the file changed");
}

/// A rollback refused because a job runs on the document is reported as well.
#[test]
fn cancel_while_a_job_runs_reports_the_refusal() {
    let mut f = fixture();
    let id = applied(&mut f);
    let kept = history(&f.h);
    f.h.state_mut().session.start("image.imageSize", json!({"width": 16, "height": 16})).unwrap();
    assert!(f.h.state().session.active_job().is_some(), "the job runs");
    cancel_is_refused(&mut f.h, &id);
    assert_eq!(history(&f.h), kept, "nothing is taken back");
}

/// Records Apply of the first set, then OK, as the action "Recorded". `edit` changes the sets in the dialog first.
fn record_apply_and_ok(f: &mut Fixture, edit: bool) {
    f.h.state_mut().run("actions.record", json!({"name": "Recorded"})).unwrap();
    let id = open(&mut f.h);
    if edit {
        set(&mut f.h, &id, "dataSets", f.edited.clone());
    }
    apply(&mut f.h, &id, 0);
    control(&mut f.h, "ui.dialog.confirm", json!({"dialog": id}));
    f.h.state_mut().run("actions.stop", json!({})).unwrap();
}

/// An Apply of a stored set the user did not edit records no definitions before it, so playback applies what the
/// document holds then, not what it held when recorded.
#[test]
fn a_recorded_unedited_apply_plays_the_documents_current_set() {
    let mut f = fixture();
    let shown = |visible: bool| json!([{"name": "Stored", "values": [{"variable": "badge", "kind": "visibility", "value": visible}]}]);
    let define = |h: &mut H, visible: bool, defs: &Value| {
        h.state_mut().run("image.variables.define", json!({"defs": [defs[1].clone()], "dataSets": shown(visible)})).unwrap();
    };
    define(&mut f.h, true, &f.defs);
    record_apply_and_ok(&mut f, false);
    define(&mut f.h, false, &f.defs);
    assert!(badge_visible(&f.h));
    // OK's own recorded step stores the recorded sets afterwards; the Apply before it reads the current one.
    f.h.state_mut().run("actions.play", json!({"action": "Recorded"})).unwrap();
    assert!(!badge_visible(&f.h), "playback applies the stored value");
}

/// The dialog's grouping key is not recorded: two playbacks in a row stay apart, so Undo reaches the first one's
/// result, also without Create Single History State.
#[test]
fn two_playbacks_of_a_recorded_dialog_stay_separate() {
    let mut f = fixture();
    f.h.state_mut().session.prefs.edit(|p| p.actions.create_single_history_state = false);
    record_apply_and_ok(&mut f, true);
    f.h.state_mut().run("actions.play", json!({"action": "Recorded"})).unwrap();
    let states = history(&f.h).len();
    std::fs::copy(f._dir.path().join("red.png"), f._dir.path().join("blue.png")).unwrap();
    f.h.state_mut().run("actions.play", json!({"action": "Recorded"})).unwrap();
    assert_eq!(pixel(&mut f.h), json!(RED), "the second playback reads the new image");
    while history(&f.h).len() > states {
        f.h.state_mut().run("edit.undo", json!({})).unwrap();
    }
    assert_eq!(pixel(&mut f.h), json!(BLUE), "Undo restores the first playback's result");
}
