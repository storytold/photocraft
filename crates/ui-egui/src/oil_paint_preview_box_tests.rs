//! #31310: Oil Paint opens with Preview off, and after an OK with the box as it was then.

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

const OIL_PAINT: &str = "filter.stylize.oilPaint";
const DIFFUSE: &str = "filter.stylize.diffuse";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    app.sync_views();
    app
}

fn open(app: &mut PhotocraftApp, command: &str) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, command, json!({})).unwrap();
    crate::dialogs::testing::show(app);
    app.framework.dialogs.get::<HostedParamDialog>().expect("the filter's dialog").id()
}

fn previewing(app: &PhotocraftApp, id: DialogId) -> bool {
    app.framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").is_previewing()
}

/// Sets the box of the open dialog `id` and closes it, by OK or Cancel.
fn close(app: &mut PhotocraftApp, id: DialogId, preview: bool, ok: bool) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "preview", Value::Bool(preview)).expect("the Preview box");
    if ok {
        crate::dialogs::confirm(app, &ctx, id).unwrap()
    } else {
        crate::dialogs::cancel(app, &ctx, id).unwrap()
    };
    crate::dialogs::testing::show(app);
}

/// The box the next opening of `command` shows.
fn next(app: &mut PhotocraftApp, command: &str) -> bool {
    let id = open(app, command);
    let on = previewing(app, id);
    close(app, id, on, false);
    on
}

#[test]
fn the_box_starts_off_and_follows_the_last_ok() {
    let mut app = app();
    assert!(!next(&mut app, OIL_PAINT), "off the first time");

    let id = open(&mut app, OIL_PAINT);
    close(&mut app, id, true, false);
    assert!(!next(&mut app, OIL_PAINT), "Cancel stores nothing");

    for on in [true, false, true] {
        let id = open(&mut app, OIL_PAINT);
        close(&mut app, id, on, true);
        assert_eq!(next(&mut app, OIL_PAINT), on, "after OK with it {on}");
        app.run(OIL_PAINT, json!({})).unwrap();
        assert_eq!(next(&mut app, OIL_PAINT), on, "a run without the dialog leaves it alone");
    }
}

#[test]
fn oil_paint_and_diffuse_keep_a_box_each() {
    let mut app = app();
    assert!(next(&mut app, DIFFUSE), "Diffuse starts with it on");
    let id = open(&mut app, OIL_PAINT);
    close(&mut app, id, false, true);
    assert!(next(&mut app, DIFFUSE));
    let id = open(&mut app, OIL_PAINT);
    close(&mut app, id, true, true);
    let id = open(&mut app, DIFFUSE);
    close(&mut app, id, false, true);
    assert_eq!((next(&mut app, OIL_PAINT), next(&mut app, DIFFUSE)), (true, false));
}

/// The form of a smart filter's edit was not measured: it opens with Preview on, whatever the box, and stores nothing.
#[test]
fn a_smart_filter_edit_neither_shows_nor_changes_the_box() {
    let mut app = app();
    let id = open(&mut app, OIL_PAINT);
    close(&mut app, id, true, false);
    let id = crate::filter_dialog::open_smart_edit(&mut app, OIL_PAINT, &Map::new(), Value::Null).unwrap();
    crate::dialogs::testing::show(&mut app);
    assert!(previewing(&app, id));
    close(&mut app, id, true, true);
    assert!(!next(&mut app, OIL_PAINT));
}

/// A background run stores the box once it is applied, and a cancelled one never.
#[test]
fn a_background_run_stores_the_box_only_when_it_is_applied() {
    use photocraft_engine::jobs::{JobEvent, JobOutcome};
    for (outcome, stored) in [(JobOutcome::Cancelled, false), (JobOutcome::Done(json!({})), true)] {
        let mut app = app();
        app.background_jobs = true;
        let id = open(&mut app, OIL_PAINT);
        close(&mut app, id, true, true);
        let (job, ..) = *app.jobs.oil_paint_previews.first().expect("the box waits for the job");
        let event = JobEvent { id: job, command: OIL_PAINT.into(), label: String::new(), document: None, outcome, error: None };
        let ctx = app.ctx().clone();
        crate::jobs_ui::on_events(&mut app, &ctx, vec![event]);
        assert!(app.jobs.oil_paint_previews.is_empty());
        assert_eq!(next(&mut app, OIL_PAINT), stored);
    }
}
