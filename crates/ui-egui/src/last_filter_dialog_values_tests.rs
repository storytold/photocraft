//! #30820: OK in the dialog of Median tells the session the values Last Filter repeats; Preview, Cancel and a run that does not
//! finish tell nothing.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::filter_dialog;

const MEDIAN: &str = "filter.noise.median";

fn app(background_jobs: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = background_jobs;
    app.run("file.new", json!({"width": 24, "height": 24, "background": "white"})).unwrap();
    app
}

fn passes(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(app, ui));
    }
}

/// Opens the dialog, types `radius` and answers with OK or Cancel.
fn answer(app: &mut PhotocraftApp, radius: f64, ok: bool) {
    let ctx = app.ctx().clone();
    let id = filter_dialog::open(app, MEDIAN).unwrap();
    passes(app);
    app.framework.dialogs.set_json_field(&ctx, id, "radius", json!(radius)).unwrap();
    passes(app);
    if ok {
        crate::dialogs::confirm(app, &ctx, id).unwrap();
    } else {
        app.framework.dialogs.cancel_by_id(&ctx, id);
    }
    passes(app);
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none());
}

/// The radius Last Filter would run with.
fn repeats(app: &PhotocraftApp) -> Option<f64> {
    let (id, params) = photocraft_engine::filters::last_filter(&app.session)?;
    assert_eq!(id, MEDIAN);
    params["radius"].as_f64()
}

#[test]
fn ok_counts_and_cancel_does_not() {
    let mut app = app(false);
    answer(&mut app, 3.0, true);
    app.run(MEDIAN, json!({"radius": 5})).unwrap();
    assert_eq!(repeats(&app), Some(3.0));
    answer(&mut app, 9.0, false);
    assert_eq!(repeats(&app), Some(3.0));
    answer(&mut app, 4.0, true);
    assert_eq!(repeats(&app), Some(4.0));
}

/// Runs the app's job work until no job is left.
fn finish_jobs(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while app.session.has_jobs() {
        assert!(std::time::Instant::now() < deadline, "the job ends");
        std::thread::sleep(std::time::Duration::from_millis(2));
        crate::jobs_ui::tick(app, &ctx);
    }
    crate::jobs_ui::tick(app, &ctx);
}

#[test]
fn a_background_run_counts_once_it_is_done_and_not_when_it_is_cancelled() {
    let mut app = app(true);
    answer(&mut app, 3.0, true);
    assert!(app.session.has_jobs(), "the filter runs in the background");
    finish_jobs(&mut app);
    app.run(MEDIAN, json!({"radius": 5})).unwrap();
    finish_jobs(&mut app);
    assert_eq!(repeats(&app), Some(3.0));

    answer(&mut app, 9.0, true);
    let document = app.session.active().unwrap().doc.id;
    let job = app.session.job_on(document).expect("the second run is a job too").id;
    assert!(crate::jobs_ui::cancel(&mut app, job));
    finish_jobs(&mut app);
    assert_eq!(repeats(&app), Some(3.0), "the cancelled run does not count");
}
