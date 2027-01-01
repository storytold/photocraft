use std::time::{Duration, Instant};

use craft::color_ui::ui::ProfileMismatchDialog;
use craft::ui::dialog::DialogId;
use photocraft_engine::Session;
use serde_json::json;

use super::{OpenOrder, begin_batch_at};
use crate::{PhotocraftApp, Services, dialogs};

/// An original, hand-written two-page vector PDF; no external fixture or fonts are needed.
fn two_pages() -> Vec<u8> {
    let content = "0 0 8 6 re f";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 >>".to_owned(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 8 6] /Contents 3 0 R >>".to_owned(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 8 6] /Contents 5 0 R >>".to_owned(),
    ];
    let mut bytes = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
    }
    let xref = bytes.len();
    bytes.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    bytes
}

/// The PDF dialogs survive cancelling a real profile prompt in their shared set. An already-open
/// member anchors placement, but neither its focus nor a failure from before cancellation returns.
fn cancelled_set(svg_seq: usize) -> (Box<PhotocraftApp>, [DialogId; 2], u64) {
    let mut app = PhotocraftApp::new(
        Session::new(),
        Services {
            import: Some(Box::new(|name, bytes, options| {
                photocraft_io::import_with_options(name, bytes, options).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
            })),
            ..Default::default()
        },
    );
    let batch = begin_batch_at(&mut app, Some(0));
    let pdf = two_pages();
    let mut open_pdf = |name, seq| dialogs::pdf_import_ui::open_placed(&mut app, name, None, &pdf, Some(0), Some(OpenOrder::file(batch, seq))).unwrap();
    let pdfs = [open_pdf("A.pdf", 0), open_pdf("B.pdf", 2)];
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4"/></svg>"#;
    app.open_bytes_placed("middle.svg", svg, None, None, Some(OpenOrder::file(batch, svg_seq))).unwrap();
    app.open_failed_in_batch("cancelled.svg", "old failure", Some(OpenOrder::file(batch, 5)));
    app.run("edit.colorSettings", json!({"askOnMismatch": true, "policyRgb": "preserve"})).unwrap();
    app.open_bytes_placed("profile.png", &crate::profile_open_tests::adobe_png(), None, None, Some(OpenOrder::file(batch, 4))).unwrap();
    assert!(app.framework.dialogs.is_open::<ProfileMismatchDialog>());
    let profile = app.framework.dialogs.open_dialogs().into_iter().find(|d| !pdfs.contains(&d.id)).unwrap().id;
    let active = app.session.active().unwrap().doc.id;
    dialogs::testing::cancel(&mut app, profile).unwrap();
    assert_eq!(app.session.active().unwrap().doc.id, active, "cancelling the queue does not move focus");
    assert!(app.held_opens.is_empty());
    assert!(!app.ui.status_error);
    (app, pdfs, batch)
}

fn finish_opens(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let start = Instant::now();
    while app.session.has_jobs() || !app.jobs.pending_opens.is_empty() || !app.jobs.opens.is_empty() {
        super::tick(app, &ctx);
        assert!(start.elapsed() < Duration::from_secs(10), "PDF pages did not finish opening");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn two_pdfs_confirmed_after_profile_cancellation_keep_file_and_page_order() {
    for background in [false, true] {
        for confirmation_order in [[0, 1], [1, 0]] {
            for svg_seq in [1, 3] {
                let (mut app, pdfs, batch) = cancelled_set(svg_seq);
                app.background_jobs = background;
                let ctx = app.ctx().clone();
                for (confirmed, index) in confirmation_order.into_iter().enumerate() {
                    let id = pdfs[index];
                    app.framework.dialogs.set_json_field(&ctx, id, "pages", json!([1, 2])).unwrap();
                    app.framework.dialogs.set_json_field(&ctx, id, "resolution", json!(72.0)).unwrap();
                    dialogs::testing::confirm(&mut app, id).unwrap();
                    finish_opens(&mut app);
                    assert_ne!(app.session.active().unwrap().doc.name, "middle.svg", "a member from before cancellation must not take focus back");
                    if confirmed == 0 {
                        let pdf_active = app.session.active_index().unwrap();
                        super::restore_last_pick(&mut app, batch);
                        assert_eq!(app.session.active_index(), Some(pdf_active), "restoring the last pick ignores old focus targets");
                        let anchor = app.session.documents().iter().position(|d| d.doc.name == "middle.svg").unwrap();
                        app.session.set_active(anchor);
                        super::keep_last_active(&mut app, Some(OpenOrder::file(batch, svg_seq)));
                        assert_eq!(app.session.active_index(), Some(anchor), "an old member cannot revive the set's focus");
                        super::restore_last_pick(&mut app, batch);
                        assert_eq!(app.session.active_index(), Some(anchor), "an anchor is not a focus-restoration source");
                        app.session.set_active(pdf_active);
                    }
                }
                let docs = app.session.documents();
                let names: Vec<_> = docs.iter().map(|d| d.doc.name.as_str()).collect();
                let expected = if svg_seq == 1 {
                    ["A-2.pdf", "A-1.pdf", "middle.svg", "B-2.pdf", "B-1.pdf"]
                } else {
                    ["A-2.pdf", "A-1.pdf", "B-2.pdf", "B-1.pdf", "middle.svg"]
                };
                assert_eq!(names, expected);
                let tab_order: Vec<_> = docs.iter().map(|d| d.doc.id).collect();
                assert_eq!(app.session.document_opening_order(), tab_order, "tab cycling also keeps the SVG between its neighboring files");
                assert_eq!(app.session.active().unwrap().doc.name, "B-1.pdf");
                assert!(app.framework.dialogs.is_empty(), "the cancelled set's old failures must not return");
                assert!(app.jobs.batches.is_empty());
            }
        }
    }
}

#[test]
fn cancelling_remaining_pdf_dialogs_reports_only_failures_after_profile_cancellation() {
    let (mut app, pdfs, batch) = cancelled_set(1);
    app.open_failed_in_batch("new.pdf", "new failure", Some(OpenOrder::file(batch, 1)));
    let active = app.session.active().unwrap().doc.id;
    for id in pdfs {
        dialogs::testing::cancel(&mut app, id).unwrap();
    }
    let messages: Vec<_> = app
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter(|d| d.key.as_deref() == Some("alert"))
        .filter_map(|d| d.fields.and_then(|f| f["message"].as_str().map(str::to_owned)))
        .collect();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains("new failure"));
    assert!(!messages[0].contains("old failure"));
    assert_eq!(app.session.active().unwrap().doc.id, active);
    assert!(app.jobs.batches.is_empty());
}
