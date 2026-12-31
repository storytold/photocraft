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

/// The PDF dialogs survive cancelling a real profile prompt in their shared set. A member
/// already opened and a failure from before cancellation must not affect the remaining PDFs.
fn cancelled_set() -> (Box<PhotocraftApp>, [DialogId; 2], u64) {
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
    let pdfs = [open_pdf("a.pdf", 0), open_pdf("b.pdf", 1)];
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4"/></svg>"#;
    app.open_bytes_placed("original.svg", svg, None, None, Some(OpenOrder::file(batch, 3))).unwrap();
    app.open_failed_in_batch("cancelled.svg", "old failure", Some(OpenOrder::file(batch, 4)));
    app.run("edit.colorSettings", json!({"askOnMismatch": true, "policyRgb": "preserve"})).unwrap();
    app.open_bytes_placed("profile.png", &crate::profile_open_tests::adobe_png(), None, None, Some(OpenOrder::file(batch, 2))).unwrap();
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
            let (mut app, pdfs, _) = cancelled_set();
            app.background_jobs = background;
            let ctx = app.ctx().clone();
            for index in confirmation_order {
                let id = pdfs[index];
                app.framework.dialogs.set_json_field(&ctx, id, "pages", json!([1, 2])).unwrap();
                app.framework.dialogs.set_json_field(&ctx, id, "resolution", json!(72.0)).unwrap();
                dialogs::testing::confirm(&mut app, id).unwrap();
                finish_opens(&mut app);
                assert_ne!(app.session.active().unwrap().doc.name, "original.svg", "a member from before cancellation must not take focus back");
            }
            let docs = app.session.documents();
            let names: Vec<_> = docs.iter().map(|d| d.doc.name.as_str()).collect();
            assert_eq!(names, ["a-2.pdf", "a-1.pdf", "b-2.pdf", "b-1.pdf", "original.svg"]);
            let pdf_ids: Vec<_> = docs[..4].iter().map(|d| d.doc.id).collect();
            let opening_order: Vec<_> = app.session.document_opening_order().iter().copied().filter(|id| pdf_ids.contains(id)).collect();
            assert_eq!(opening_order, pdf_ids, "tab cycling also keeps file and page order");
            assert_eq!(app.session.active().unwrap().doc.name, "b-1.pdf");
            assert!(app.framework.dialogs.is_empty(), "the cancelled set's old failures must not return");
            assert!(app.jobs.batches.is_empty());
        }
    }
}

#[test]
fn cancelling_remaining_pdf_dialogs_reports_only_failures_after_profile_cancellation() {
    let (mut app, pdfs, batch) = cancelled_set();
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
