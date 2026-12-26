//! A raw opened interactively shows previews in its tab while the full develop runs, then the
//! full document takes the tab over (tab position, zoom kept; fresh history, not dirty).

use std::sync::Arc;
use std::time::{Duration, Instant};

use photocraft_raw::testgen::{DngSpec, Val, baseline_jpeg, mosaic, scene};

use super::*;

fn dng(with_jpeg: bool) -> Vec<u8> {
    let (w, h) = (48, 32);
    let jpeg = baseline_jpeg(&vec![90u8; 40 * 30 * 3], 40, 30, 3);
    let spec = |at: u32| {
        let mut s = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 30000));
        if with_jpeg {
            s.ifd0_extra = vec![(513, Val::Long(vec![at])), (514, Val::Long(vec![jpeg.len() as u32]))];
        }
        s
    };
    let mut bytes = spec(spec(0).build().len() as u32).build();
    if with_jpeg {
        bytes.extend_from_slice(&jpeg);
    }
    bytes
}

fn app_with_a_document() -> Box<PhotocraftApp> {
    // These opens keep their decode in the store the Camera Raw tests share.
    crate::dialogs::camera_raw_ui::tests::hold_raw_open_turn();
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    // The preview stages exist only for an open that runs as a background job.
    app.background_jobs = true;
    app.sync_views();
    app
}

/// Draws frames until the open's first preview is a tab.
fn until_previewed(app: &mut PhotocraftApp) {
    let end = Instant::now() + Duration::from_secs(20);
    while app.jobs.previews.is_empty() {
        assert!(Instant::now() < end, "no preview within 20 s");
        show_previews(app);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn until_opened(app: &mut PhotocraftApp) {
    let ctx = egui::Context::default();
    let end = Instant::now() + Duration::from_secs(20);
    while !app.jobs.opens.is_empty() || app.session.has_jobs() {
        assert!(Instant::now() < end, "the open did not finish within 20 s");
        tick(app, &ctx);
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn the_full_document_takes_over_the_preview_tab_with_its_view_and_a_clean_state() {
    for with_jpeg in [false, true] {
        let mut app = app_with_a_document();
        start_open(&mut app, "s.dng", None, OpenSource::Bytes(Arc::new(dng(with_jpeg))), None, None).unwrap();
        until_previewed(&mut app);
        // The preview is a normal tab after the first document, locked by the open job.
        assert_eq!(app.session.documents().len(), 2);
        let preview = app.session.documents()[1].doc.id;
        assert_eq!(app.jobs.previews[0].1, preview);
        assert!(app.session.job_on(preview).is_some(), "locked while the full develop runs");
        assert!(app.jobs.focus.is_none() && open_tabs(&app).is_empty(), "the preview replaces the progress tab");
        app.ui.views[1].zoom = 3.0;
        until_opened(&mut app);
        assert_eq!(app.session.documents().len(), 2, "preview closed, not kept beside the full document");
        let st = &app.session.documents()[1];
        assert_ne!(st.doc.id, preview);
        assert_eq!((st.doc.size.width, st.doc.size.height), (48, 32), "the full develop");
        assert!(!st.is_dirty());
        assert_eq!(st.history.past_len(), 0);
        assert_eq!(app.ui.views[1].zoom, 3.0, "zoom kept");
        assert!(app.session.job_on(st.doc.id).is_none());
        assert!(app.jobs.previews.is_empty() && app.jobs.opens.is_empty());
        assert_eq!(app.session.active_index(), Some(1));
    }
}

/// File > Open submits a path, not bytes (#9433): its raw shows the previews too, and the full
/// develop still comes from the file that was opened.
#[test]
fn a_raw_opened_by_path_shows_its_previews_before_the_full_develop() {
    let dir = std::env::temp_dir().join(format!("pc-9433-path-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.dng");
    std::fs::write(&path, dng(true)).unwrap();
    let mut app = app_with_a_document();
    start_open(&mut app, "p.dng", None, OpenSource::Path(path.to_string_lossy().into_owned()), None, None).unwrap();
    until_previewed(&mut app);
    let preview = app.session.documents()[1].doc.id;
    assert!(app.session.job_on(preview).is_some(), "locked while the full develop runs");
    until_opened(&mut app);
    let st = &app.session.documents()[1];
    assert_ne!(st.doc.id, preview);
    assert_eq!((st.doc.size.width, st.doc.size.height), (48, 32), "the full develop");
    assert!(app.jobs.previews.is_empty() && app.session.jobs().is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn export_as_refuses_to_save_a_progressive_raw_preview() {
    let mut app = app_with_a_document();
    start_open(&mut app, "s.dng", None, OpenSource::Bytes(Arc::new(dng(true))), None, None).unwrap();
    until_previewed(&mut app);
    let preview = app.jobs.previews[0].1;
    assert_eq!(app.session.active().unwrap().doc.id, preview);

    let dialog_error = crate::export_dialog::open(&mut app).expect_err("the preview cannot open Export As");
    let replay_error = crate::export_dialog::replay(&mut app, &json!({"path": "preview.png", "format": "png"})).unwrap_err();
    assert!(dialog_error.contains("still running on this document"), "{dialog_error}");
    assert_eq!(replay_error, dialog_error, "replay applies the same document lock");

    until_opened(&mut app);
    assert!(crate::export_dialog::open(&mut app).is_ok(), "the full RAW can be exported");
}

/// A raw dropped before a tab shows there from its first preview on, and with Open Documents as Tabs off the full
/// document takes over the preview's own window.
#[test]
fn the_preview_takes_the_drop_slot_and_the_full_document_keeps_its_window() {
    let mut app = app_with_a_document();
    app.session.edit_prefs(|p| p.workspace.open_documents_as_tabs = false);
    let first = app.session.documents()[0].doc.id;
    start_open(&mut app, "s.dng", None, OpenSource::Bytes(Arc::new(dng(true))), Some(0), None).unwrap();
    until_previewed(&mut app);
    assert_eq!(app.session.documents()[1].doc.id, first, "the preview stands before the tab it was dropped on");
    let window = |app: &PhotocraftApp| {
        let id = app.session.documents()[0].doc.id;
        app.ui.document_windows.floating.iter().find(|(group, _)| group.documents.iter().any(|key| key.doc == id)).map(|(group, _)| group.id)
    };
    let floated = window(&app);
    assert!(floated.is_some(), "the preview floats");
    until_opened(&mut app);
    assert_eq!(app.session.documents()[1].doc.id, first);
    assert_eq!(window(&app), floated, "the full document keeps the preview's window");
}

/// Closing a tab before a dropped raw's preview moves the preview: the full document stays where it stands then.
#[test]
fn the_full_document_stays_where_the_preview_moved_after_a_tab_closed() {
    let mut app = app_with_a_document();
    app.session.execute("file.new", json!({"width": 8, "height": 6})).unwrap();
    app.sync_views();
    let last = app.session.documents()[1].doc.id;
    start_open(&mut app, "s.dng", None, OpenSource::Bytes(Arc::new(dng(true))), Some(1), None).unwrap();
    until_previewed(&mut app);
    assert_eq!(app.session.documents()[2].doc.id, last, "the preview stands between the two tabs");
    app.session.close(0);
    app.sync_views();
    until_opened(&mut app);
    assert_eq!(app.session.documents().len(), 2);
    assert_eq!(app.session.documents()[1].doc.id, last);
}

/// Two files dropped before a tab, the second one's preview first: they still end in drop order.
#[test]
fn a_preview_shown_before_an_earlier_dropped_file_still_ends_in_drop_order() {
    let mut app = app_with_a_document();
    let old = app.session.documents()[0].doc.id;
    // The first file of the drop has no tab yet. It has no job either, so it lands when the test says.
    let first = OpenTab { job: JobId(100), name: "x.psd".into(), path: None, error_source: None, slot: Some(0), order: None };
    app.jobs.opens.push(first.clone());
    start_open(&mut app, "y.dng", None, OpenSource::Bytes(Arc::new(dng(true))), Some(1), None).unwrap();
    until_previewed(&mut app);
    app.jobs.opens.retain(|o| o.job != first.job);
    app.session.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    let x = app.session.documents().last().unwrap().doc.id;
    finish_open_tab(&mut app, &first, &json!({"docId": x.0})).unwrap();
    until_opened(&mut app);
    let ids: Vec<_> = app.session.documents().iter().map(|st| st.doc.id).collect();
    assert_eq!(ids.len(), 3);
    assert_eq!((ids[0], ids[2]), (x, old), "the second file stands between the first and the old tab");
}

/// Automation tells a preview from the finished document: the inspect commands mark it.
#[test]
fn inspect_marks_a_preview_until_the_full_document_takes_over() {
    let mut app = app_with_a_document();
    start_open(&mut app, "s.dng", None, OpenSource::Bytes(Arc::new(dng(true))), None, None).unwrap();
    until_previewed(&mut app);
    let marks = |app: &mut PhotocraftApp| {
        let one = app.session.execute("document.inspect", json!({"document": 1})).unwrap();
        let all = app.session.execute("session.inspect", json!({})).unwrap();
        [one.get("preview").cloned(), all["documents"][1].get("preview").cloned(), all["documents"][0].get("preview").cloned()]
    };
    assert_eq!(marks(&mut app), [Some(json!(true)), Some(json!(true)), None]);
    until_opened(&mut app);
    assert_eq!(marks(&mut app), [None, None, None]);
}

#[test]
fn closing_the_preview_cancels_the_open_without_leaking_a_lock_or_a_tab() {
    let mut app = app_with_a_document();
    start_open(&mut app, "s.dng", None, OpenSource::Bytes(Arc::new(dng(true))), None, None).unwrap();
    until_previewed(&mut app);
    app.session.close(1);
    app.sync_views();
    until_opened(&mut app);
    assert_eq!(app.session.documents().len(), 1);
    assert!(app.jobs.previews.is_empty() && app.session.jobs().is_empty());
}

#[test]
fn cancelling_the_open_closes_its_preview() {
    let mut app = app_with_a_document();
    start_open(&mut app, "s.dng", None, OpenSource::Bytes(Arc::new(dng(false))), None, None).unwrap();
    until_previewed(&mut app);
    let job = app.jobs.previews[0].0;
    assert!(cancel(&mut app, job));
    // The preview stays a tab until the next frame takes the job's end, and still says what it is.
    assert_eq!(app.session.execute("document.inspect", json!({"document": 1})).unwrap()["preview"], json!(true));
    // Its worker already left `jobs.running`, so the export guard must refuse on the preview
    // flag itself, before the next tick closes the preview.
    assert!(app.session.jobs().is_empty());
    let dialog_error = crate::export_dialog::open(&mut app).expect_err("a cancelled preview cannot open Export As");
    assert!(dialog_error.contains("still a preview"), "{dialog_error}");
    let replay_error = crate::export_dialog::replay(&mut app, &json!({"path": "preview.png", "format": "png"})).unwrap_err();
    assert_eq!(replay_error, dialog_error, "replay applies the same document state");
    until_opened(&mut app);
    assert_eq!(app.session.documents().len(), 1);
    assert!(app.jobs.previews.is_empty() && app.session.jobs().is_empty());
}

#[test]
fn a_failing_open_closes_its_preview_and_reports_the_error() {
    // A raw whose sensor data is cut off: the previews may show, the full develop fails.
    let mut bytes = dng(true);
    let cut = bytes.len() - 4000;
    bytes.truncate(cut.max(200));
    let mut app = app_with_a_document();
    start_open(&mut app, "bad.dng", None, OpenSource::Bytes(Arc::new(bytes)), None, None).unwrap();
    until_opened(&mut app);
    assert_eq!(app.session.documents().len(), 1);
    assert!(app.jobs.previews.is_empty() && app.session.jobs().is_empty());
}

#[test]
fn a_later_preview_does_not_take_the_focus_from_the_tab_the_user_switched_to() {
    let mut app = app_with_a_document();
    start_open(&mut app, "s.dng", None, OpenSource::Bytes(Arc::new(dng(true))), None, None).unwrap();
    until_previewed(&mut app);
    let first = app.jobs.previews[0].1;
    // The user goes back to the first document while the raw keeps developing.
    app.session.set_active(0);
    let ctx = egui::Context::default();
    let end = Instant::now() + Duration::from_secs(20);
    // Each later preview replaces the first one in place; the focus stays where it is. On a busy
    // machine the half-size preview can be ready before the first one is drawn, so the first may
    // be the last: the loop also ends when the full document lands (`tick` collects it).
    while app.jobs.previews.first().is_some_and(|(_, id)| *id == first) && app.session.has_jobs() {
        assert!(Instant::now() < end, "no second preview and no end of the open within 20 s");
        tick(&mut app, &ctx);
        // Once the full document has landed it may take the focus, as any finished open does.
        if !app.jobs.previews.is_empty() {
            assert_eq!(app.session.active_index(), Some(0));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    if !app.jobs.previews.is_empty() {
        assert_eq!(app.session.active_index(), Some(0));
    }
    until_opened(&mut app);
}
