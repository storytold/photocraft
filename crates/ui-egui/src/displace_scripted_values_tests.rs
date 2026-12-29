//! #29517: after Displace runs from a script, an action or the control channel, also as a background job, its dialog
//! opens with the values that run used. A failed run stores nothing and the map is never carried over.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const DISPLACE: &str = "filter.distort.displace";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 32})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app
}

/// Opens Displace's dialog from the menu and returns the values it shows, then cancels it.
fn shown(app: &mut PhotocraftApp) -> Value {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, DISPLACE, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    let fields = serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields()).unwrap();
    crate::dialogs::cancel(app, &ctx, id).unwrap();
    fields
}

fn assert_shows_scripted_values(app: &mut PhotocraftApp) {
    let f = shown(app);
    assert_eq!((f["horizontal"].as_f64(), f["vertical"].as_f64()), (Some(33.0), Some(-7.0)), "{f}");
    assert_eq!((&f["fit"], &f["undefinedAreas"]), (&json!("tile"), &json!("wrap")), "{f}");
    assert_ne!(f["mapDocument"], json!("0"), "the map is not carried over: {f}");
}

fn scripted() -> Value {
    json!({"horizontal": 33, "vertical": -7, "fit": "tile", "undefinedAreas": "wrap", "mapDocument": 0})
}

#[test]
fn a_scripted_run_is_what_the_dialog_opens_with() {
    let mut app = app();
    app.run(DISPLACE, scripted()).unwrap();
    assert_shows_scripted_values(&mut app);
    // Without a map the run fails and stores nothing.
    assert!(app.run(DISPLACE, json!({"horizontal": 5, "vertical": 5})).is_err());
    assert_shows_scripted_values(&mut app);
}

#[test]
fn a_background_run_is_what_the_dialog_opens_with() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.background_jobs = true;
    let reply = app.run(DISPLACE, scripted()).unwrap();
    assert_eq!(reply["pending"], json!(true), "{reply}");
    let started = std::time::Instant::now();
    while app.session.has_jobs() {
        crate::jobs_ui::tick(&mut app, &ctx);
        assert!(started.elapsed() < std::time::Duration::from_secs(60), "Displace did not end");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_shows_scripted_values(&mut app);
}
