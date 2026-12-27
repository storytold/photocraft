//! #29475: Diffuse's Preview box is kept after OK and not after Cancel.

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "filter.stylize.diffuse";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 8, "height": 8})).expect("a document");
    app.sync_views();
    app
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({})).expect("the command opens its dialog");
    crate::dialogs::testing::show(app);
    let dialog = app.framework.dialogs.get::<HostedParamDialog>().expect("a parameter dialog is open");
    assert_eq!(dialog.key(), Some(COMMAND), "the open form is Diffuse");
    dialog.id()
}

fn previewing(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").is_previewing()
}

fn set_preview(app: &mut PhotocraftApp, id: DialogId, on: bool) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "preview", Value::Bool(on)).expect("the Preview box");
}

fn close(app: &mut PhotocraftApp, id: DialogId, confirm: bool) {
    let ctx = app.ctx().clone();
    if confirm {
        crate::dialogs::confirm(app, &ctx, id).expect("OK");
    } else {
        crate::dialogs::cancel(app, &ctx, id).expect("Cancel");
    }
    crate::dialogs::testing::show(app);
    assert!(app.framework.dialogs.get_dyn(id).is_none(), "the dialog closed");
}

#[test]
fn diffuse_preview_box_is_kept_after_ok_and_not_after_cancel() {
    let mut app = app();

    let id = open(&mut app);
    assert!(previewing(&app, id), "on with nothing remembered");
    set_preview(&mut app, id, false);
    close(&mut app, id, true);

    let id = open(&mut app);
    assert!(!previewing(&app, id), "off after OK with it off");
    set_preview(&mut app, id, true);
    close(&mut app, id, false);

    // A run without the dialog leaves the box alone.
    app.run(COMMAND, json!({"seed": 3})).expect("Diffuse runs");

    let id = open(&mut app);
    assert!(!previewing(&app, id), "Cancel stores nothing");
    set_preview(&mut app, id, true);
    close(&mut app, id, true);

    let id = open(&mut app);
    assert!(previewing(&app, id), "on after OK with it on");
}

#[test]
fn editing_a_diffuse_smart_filter_leaves_the_remembered_box_alone() {
    let mut app = app();
    let id = open(&mut app);
    set_preview(&mut app, id, false);
    close(&mut app, id, true);

    let id = crate::filter_dialog::open_smart_edit(&mut app, COMMAND, &Map::new(), Value::Null).expect("the smart filter's form");
    crate::dialogs::testing::show(&mut app);
    assert!(previewing(&app, id), "the smart filter's form does not use the box");
    close(&mut app, id, false);

    let id = open(&mut app);
    assert!(!previewing(&app, id), "the smart filter's form does not change the box");
}

/// A smart filter on the active layer, as the Smart Filters panel edits it.
fn smart_target(app: &mut PhotocraftApp) -> Value {
    app.run("layer.new.layer", json!({})).expect("a layer");
    app.run("edit.fill", json!({"contents": "black"})).expect("pixels");
    app.run("layer.smartObjects.convertToSmartObject", json!({})).expect("a smart object");
    app.run(COMMAND, json!({"seed": 3})).expect("Diffuse as a smart filter");
    let layer = app.session.active().and_then(|st| st.active_layer).expect("the smart layer");
    crate::smart_filter_dialog::target(app, layer, 0).expect("the smart filter")
}

#[test]
fn confirming_a_diffuse_smart_filter_edit_leaves_the_remembered_box_alone() {
    for remembered_off in [false, true] {
        let mut app = app();
        let target = smart_target(&mut app);
        if remembered_off {
            let id = open(&mut app);
            set_preview(&mut app, id, false);
            close(&mut app, id, true);
        }
        // A cancelled Diffuse dialog noted the opposite box; the edit's OK must not store it.
        let id = open(&mut app);
        set_preview(&mut app, id, remembered_off);
        close(&mut app, id, false);

        let id = crate::filter_dialog::open_smart_edit(&mut app, COMMAND, &Map::new(), target).expect("the smart filter's form");
        crate::dialogs::testing::show(&mut app);
        set_preview(&mut app, id, remembered_off);
        close(&mut app, id, true);

        let id = open(&mut app);
        assert_eq!(previewing(&app, id), !remembered_off, "the confirmed edit does not change the box (remembered off: {remembered_off})");
    }
}

#[test]
fn a_background_run_stores_the_box_only_when_it_is_applied() {
    use photocraft_engine::jobs::{JobEvent, JobOutcome};
    let mut app = app();
    app.background_jobs = true;
    let id = open(&mut app);
    set_preview(&mut app, id, false);
    close(&mut app, id, true);
    assert_eq!(app.jobs.diffuse_previews.len(), 1, "the run is a background job and the box waits for it");
    let id = open(&mut app);
    assert!(previewing(&app, id), "nothing is stored while the job runs");
    close(&mut app, id, false);

    for outcome in [JobOutcome::Failed("refused".into()), JobOutcome::Cancelled] {
        let job = photocraft_engine::jobs::JobId(u64::MAX);
        app.jobs.diffuse_previews.push((job, false, app.jobs.diffuse_confirmed + 1));
        let event = JobEvent { id: job, command: COMMAND.into(), label: String::new(), document: None, outcome: outcome.clone(), error: None };
        crate::filter_dialog::on_diffuse_job_event(&mut app, &event);
        assert_eq!(app.jobs.diffuse_previews.len(), 1, "{outcome:?} ends its own wait and not the running job's");
        let id = open(&mut app);
        assert!(previewing(&app, id), "{outcome:?} stores nothing");
        close(&mut app, id, false);
    }

    let ctx = app.ctx().clone();
    // No deadline of its own: the test runner's timeout catches a job that never ends.
    while app.session.has_jobs() {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(app.jobs.diffuse_previews.is_empty(), "the finished job ended the wait");
    let id = open(&mut app);
    assert!(!previewing(&app, id), "stored once the job was applied");
}

/// Two confirmed runs whose jobs end in the other order: the box of the later OK is the one that stays, and an earlier
/// success still supplies it when the later run fails.
#[test]
fn the_box_of_the_last_successful_ok_stays_whatever_order_the_jobs_end_in() {
    use photocraft_engine::jobs::{JobEvent, JobId, JobOutcome};
    let event = |id: JobId, outcome: JobOutcome| JobEvent { id, command: COMMAND.into(), label: String::new(), document: None, outcome, error: None };
    let done = || JobOutcome::Done(json!({}));
    for (first, second, kept_on) in [(done(), done(), true), (done(), JobOutcome::Cancelled, false)] {
        let mut app = app();
        // The first OK had Preview off, the second one on; the second job ends first.
        app.jobs.diffuse_confirmed = 2;
        app.jobs.diffuse_previews.push((JobId(u64::MAX - 1), false, 1));
        app.jobs.diffuse_previews.push((JobId(u64::MAX), true, 2));
        crate::filter_dialog::on_diffuse_job_event(&mut app, &event(JobId(u64::MAX), second));
        crate::filter_dialog::on_diffuse_job_event(&mut app, &event(JobId(u64::MAX - 1), first));
        assert!(app.jobs.diffuse_previews.is_empty());
        let id = open(&mut app);
        assert_eq!(previewing(&app, id), kept_on, "the last successful OK decides");
    }
}
