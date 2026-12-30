//! Summarize… saves the shortcut summary as `.htm` and opens the saved file in the default application.

use std::sync::{Arc, Mutex};

use craft::host::{Picked, ScriptedFiles};

use super::shortcuts::save_file;
use crate::PhotocraftApp;

type Opened = Arc<Mutex<Vec<String>>>;

/// An app whose save picker answers `path`, with an `open_url` service that answers `open_result`
/// (none: no service, as on the web).
fn app(path: &str, open_result: Option<Result<(), &'static str>>) -> (Box<PhotocraftApp>, Opened) {
    let opened: Opened = Arc::default();
    let opened_log = opened.clone();
    let files = Arc::new(ScriptedFiles::answering([Picked::Saved { path: path.into(), file_type: None }]));
    let services = crate::Services {
        files: Some(files),
        write: Some(Box::new(|_: &str, _| Ok(()))),
        open_url: open_result.map(|res| {
            let open_fn: crate::services::OpenUrlFn = Box::new(move |url: &str| {
                opened_log.lock().unwrap().push(url.to_string());
                res.map_err(str::to_owned)
            });
            open_fn
        }),
        ..Default::default()
    };
    (PhotocraftApp::new(photocraft_engine::Session::new(), services), opened)
}

fn save(app: &mut PhotocraftApp, open_after: bool) {
    let _ = save_file(app, "Defaults.htm", "<html></html>".into(), open_after);
    app.poll_file_dialog();
}

#[test]
fn saved_summary_opens_when_asked() {
    let (mut app, opened) = app("/tmp/Defaults.htm", Some(Ok(())));
    save(&mut app, true);
    assert_eq!(opened.lock().unwrap().as_slice(), ["/tmp/Defaults.htm"]);
}

#[test]
fn exports_are_not_opened() {
    let (mut app, opened) = app("/tmp/Defaults.kys", Some(Ok(())));
    save(&mut app, false);
    assert!(opened.lock().unwrap().is_empty());
}

#[test]
fn open_failure_goes_to_the_status_bar() {
    let (mut app, _) = app("/tmp/Defaults.htm", Some(Err("browser unavailable")));
    save(&mut app, true);
    assert_eq!(app.ui.status, "browser unavailable");
}

#[test]
fn without_an_open_service_the_save_still_succeeds() {
    let (mut app, opened) = app("/tmp/Defaults.htm", None);
    save(&mut app, true);
    assert!(opened.lock().unwrap().is_empty());
}
