//! Summarize… saves the shortcut summary as `.htm` and opens the saved file in the default application.

use std::sync::{Arc, Mutex};

use egui_kittest::Harness;

use super::shortcuts::save_file;
use crate::PhotocraftApp;
use crate::file_dialog::FileDialogAnswer;

type Opened = Arc<Mutex<Vec<String>>>;

fn harness(answer: &str, open_result: Option<Result<(), &'static str>>) -> (Harness<'static, Box<PhotocraftApp>>, Opened) {
    let opened: Opened = Arc::default();
    let opened_log = opened.clone();
    let (picker, _requests) = crate::file_dialog::fake(vec![Some(FileDialogAnswer::SaveTo(answer.into()))]);
    let h = Harness::builder().with_size(egui::vec2(1100.0, 760.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let services = crate::Services {
            file_dialog: Some(picker),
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
        PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), services)
    });
    (h, opened)
}

fn save(h: &mut Harness<'_, Box<PhotocraftApp>>, open_after: bool) {
    let ctx = h.ctx.clone();
    let _ = save_file(h.state_mut(), "Defaults.htm", "<html></html>".into(), open_after);
    h.state_mut().poll_file_dialog(&ctx, None);
}

#[test]
fn saved_summary_opens_when_asked() {
    let (mut h, opened) = harness("/tmp/Defaults.htm", Some(Ok(())));
    save(&mut h, true);
    assert_eq!(opened.lock().unwrap().as_slice(), ["/tmp/Defaults.htm"]);
}

#[test]
fn exports_are_not_opened() {
    let (mut h, opened) = harness("/tmp/Defaults.kys", Some(Ok(())));
    save(&mut h, false);
    assert!(opened.lock().unwrap().is_empty());
}

#[test]
fn open_failure_goes_to_the_status_bar() {
    let (mut h, _) = harness("/tmp/Defaults.htm", Some(Err("browser unavailable")));
    save(&mut h, true);
    assert_eq!(h.state().ui.status, "browser unavailable");
}

#[test]
fn without_an_open_service_the_save_still_succeeds() {
    let (mut h, opened) = harness("/tmp/Defaults.htm", None);
    save(&mut h, true);
    assert!(opened.lock().unwrap().is_empty());
}
