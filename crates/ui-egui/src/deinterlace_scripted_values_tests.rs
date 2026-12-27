//! #28012: after De-Interlace runs from a script, an action or the control channel, its dialog opens with the values
//! that run used.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "filter.video.deInterlace";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    app
}

/// Opens the dialog from the menu and returns the values it shows, then cancels it.
fn shown(app: &mut PhotocraftApp) -> Value {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, COMMAND, json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap().to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).unwrap();
    let fields = serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields()).unwrap();
    crate::dialogs::cancel(app, &ctx, id).unwrap();
    fields
}

#[test]
fn a_scripted_run_is_what_the_dialog_opens_with() {
    let mut app = app();
    let f = shown(&mut app);
    assert_eq!((&f["eliminate"], &f["createBy"]), (&json!("oddFields"), &json!("interpolation")), "defaults: {f}");
    app.run(COMMAND, json!({"eliminate": "evenFields", "createBy": "duplication"})).unwrap();
    let f = shown(&mut app);
    assert_eq!((&f["eliminate"], &f["createBy"]), (&json!("evenFields"), &json!("duplication")), "{f}");
    // A run that names one choice keeps the other remembered one.
    app.run(COMMAND, json!({"eliminate": "oddFields"})).unwrap();
    let f = shown(&mut app);
    assert_eq!((&f["eliminate"], &f["createBy"]), (&json!("oddFields"), &json!("duplication")), "{f}");
    // A failed run stores nothing.
    assert!(app.run(COMMAND, json!({"eliminate": "nonsense"})).is_err());
    let f = shown(&mut app);
    assert_eq!((&f["eliminate"], &f["createBy"]), (&json!("oddFields"), &json!("duplication")), "{f}");
}

#[test]
fn a_background_run_is_what_the_dialog_opens_with() {
    let mut app = app();
    let ctx = app.ctx().clone();
    app.background_jobs = true;
    let reply = app.run(COMMAND, json!({"eliminate": "evenFields", "createBy": "duplication"})).unwrap();
    if reply["pending"] == json!(true) {
        let started = std::time::Instant::now();
        while app.session.has_jobs() {
            crate::jobs_ui::tick(&mut app, &ctx);
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "De-Interlace did not end");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    let f = shown(&mut app);
    assert_eq!((&f["eliminate"], &f["createBy"]), (&json!("evenFields"), &json!("duplication")), "{f}");
}
