//! Byte-backed PDFs must make the same interruptible trip through opening as filesystem PDFs.

use std::sync::Arc;
use std::time::{Duration, Instant};

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Document;
use photocraft_engine::jobs::OpenSource;
use photocraft_geom::Size;
use serde_json::json;

use crate::{PhotocraftApp, Services, jobs_ui, pdf_import_ui};

/// Authored here: a red vector page or a 4 × 2 RGB scan.
fn pdf(vector: bool) -> Vec<u8> {
    pdf_with_filter(vector, "")
}

fn pdf_with_filter(vector: bool, filter: &str) -> Vec<u8> {
    let content = if vector { "1 0 0 rg 0 0 8 6 re f" } else { "q 8 0 0 4 0 0 cm /Im0 Do Q" };
    let pixels = [24, 80, 160].repeat(8);
    let mut image = format!(
        "<< /Type /XObject /Subtype /Image /Width 4 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 {filter} /Length {} >>\nstream\n",
        pixels.len()
    )
    .into_bytes();
    image.extend_from_slice(&pixels);
    image.extend_from_slice(b"\nendstream");
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 8 6] /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        image,
    ];
    let mut bytes = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        bytes.extend_from_slice(object);
        bytes.extend_from_slice(b"\nendobj\n");
    }
    let xref = bytes.len();
    bytes.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    bytes
}

fn app(background: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(
        photocraft_engine::Session::new(),
        Services {
            import: Some(Box::new(|name, bytes, options| {
                photocraft_io::import_with_options(name, bytes, options).map(|result| (result.document, result.warnings)).map_err(|error| error.to_string())
            })),
            ..Default::default()
        },
    );
    app.background_jobs = background;
    app
}

fn finish_opens(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let started = Instant::now();
    while !app.jobs.opens.is_empty() || !app.jobs.pending_opens.is_empty() {
        assert!(started.elapsed() < Duration::from_secs(10), "byte opens did not finish");
        jobs_ui::tick(app, &ctx);
        std::thread::yield_now();
    }
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

fn choose_page(app: &mut PhotocraftApp) -> Result<(), String> {
    let id = app
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .find(|dialog| dialog.key.as_deref().is_some_and(pdf_import_ui::owns_import))
        .ok_or("Import PDF did not open")?
        .id;
    let ctx = app.ctx().clone();
    for (field, value) in [("resolution", json!(72.0)), ("crop", json!("mediaBox"))] {
        app.framework.dialogs.set_json_field(&ctx, id, field, value).map_err(|e| format!("{field}: {e:?}"))?;
    }
    crate::dialogs::testing::confirm(app, id)?;
    finish_opens(app);
    Ok(())
}

#[test]
fn a_full_pool_keeps_a_byte_drop_in_its_batch_until_a_slot_opens() {
    use craft::ui::runtime::drag::OsFile;
    use photocraft_engine::jobs::Started;

    let mut app = app(true);
    let ctx = app.ctx().clone();
    app.session.add_document(Document::new("original", Size::new(2, 2), ColorMode::Rgb, SampleType::U8), None);
    // Completed jobs still occupy slots until the session collects their results.
    let mut jobs = Vec::new();
    for _ in 0..16 {
        let Started::Job(job) = app.session.start_job("test.busy", json!({}), "Busy", false, |_| Ok(()), |_, ()| Ok(json!(null))).unwrap() else {
            panic!("expected a background job");
        };
        jobs.push(job);
    }
    let dropped = |name: &str, bytes: Vec<u8>| {
        let mut file = OsFile::default();
        file.name = name.to_owned();
        file.bytes = Some(bytes.into());
        file
    };
    let files = vec![dropped("b.pdf", pdf(false)), dropped("a.pdf", pdf(true))];
    app.open_dropped(&ctx, files, super::DropTo::Slot(0));
    assert!(app.pdf_import.is_empty() && app.jobs.opens.is_empty());
    app.session.wait_job(jobs[0]).unwrap();
    finish_opens(&mut app);
    assert_eq!(app.session.documents()[0].doc.name, "b.pdf");
    choose_page(&mut app).unwrap();
    let docs = app.session.documents();
    assert_eq!(docs.iter().map(|d| d.doc.name.as_str()).collect::<Vec<_>>(), ["a", "b.pdf", "original"]);
    assert_eq!(docs[0].doc.layers[0].surface().unwrap().pixel(3, 2), [1.0, 0.0, 0.0, 1.0]);
    assert!(app.jobs.batches.is_empty());
}

#[test]
fn extracted_scans_and_rendered_fallbacks_protect_the_pdf_on_inline_and_control_opens() {
    use crate::control::{ControlRequest, Reply, handle};

    // The page draws one image, but its raw samples are not a JPEG stream.
    for (bytes, rendered) in [(pdf(false), false), (pdf_with_filter(false, "/Filter /DCTDecode"), true)] {
        assert!(!pdf_import_ui::wants_dialog("scan.pdf", &bytes));
        for typed in [false, true] {
            for control in [false, true] {
                let mut app = app(false);
                if typed {
                    app.services.import_typed = Some(|name, bytes, opts| {
                        photocraft_io::import_with_options(name, bytes, opts).map_err(|e| photocraft_engine::error::io_open_error(name, e))
                    });
                }
                if control {
                    let input = bytes.clone();
                    app.services.automation_read = Some(Box::new(move |path| {
                        Ok(crate::AutomationReadResult { name: "scan.pdf".into(), bytes: input.clone(), save_path: Some(path.into()) })
                    }));
                    let ctx = app.ctx().clone();
                    let (req, _rx) = ControlRequest::new("app.open", json!({"path": "scan.pdf"}));
                    let Reply::Done(reply) = handle(&mut app, &ctx, &req) else { panic!("expected an immediate open") };
                    assert!(reply.get("result").is_some(), "{reply}");
                } else {
                    app.open_file("scan.pdf", &bytes).unwrap();
                }
                let opened = app.session.active().expect("the scan or its rendered page");
                assert_eq!(opened.doc.layers[0].name, if rendered { "Layer 1" } else { "Background" });
                assert!(opened.source_read_only && opened.path.is_none(), "Save must not overwrite the PDF (rendered: {rendered})");
            }
        }
    }
}

#[test]
fn byte_pdf_dialog_choices_keep_the_admitted_content_and_tab_slot() {
    for background in [false, true] {
        for with_path in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("art.pdf");
            // This file deliberately is not the supplied bytes: opening them must never re-read it.
            std::fs::write(&path, b"the path has been replaced").unwrap();
            let path = path.to_str().unwrap();
            let mut app = app(background);
            app.session.add_document(Document::new("original", Size::new(2, 2), ColorMode::Rgb, SampleType::U8), None);
            let mut bytes = pdf(true);
            let admitted = bytes.clone();
            if with_path {
                app.open_file_placed(path, &bytes, Some(0), None).unwrap();
            } else {
                app.open_bytes_placed("art.pdf", &bytes, None, Some(0), None).unwrap();
            }
            bytes.fill(b'!');
            if background {
                assert!(app.pdf_import.is_empty(), "the UI must not probe or open the dialog before the job finishes");
                assert_eq!(app.jobs.opens.len(), 1);
                assert!(app.jobs.pdf_reads.contains_key(&app.jobs.opens[0].job));
            }
            finish_opens(&mut app);
            assert_eq!(app.session.documents().len(), 1, "the PDF waits for its choices");
            let held = app.pdf_import[0].held.lock().unwrap();
            assert_eq!(held.bytes.as_slice(), admitted.as_slice());
            assert_eq!(held.path.as_deref(), with_path.then_some(path));
            assert_eq!(held.info.as_ref().unwrap().pages.len(), 1);
            drop(held);
            choose_page(&mut app).unwrap();
            let docs = app.session.documents();
            assert_eq!(docs.iter().map(|state| state.doc.name.as_str()).collect::<Vec<_>>(), ["art", "original"]);
            let opened = &docs[0];
            assert_eq!((opened.doc.size.width, opened.doc.size.height), (8, 6));
            assert_eq!(opened.doc.layers[0].surface().unwrap().pixel(3, 2), [1.0, 0.0, 0.0, 1.0]);
            assert!(opened.source_read_only && opened.path.is_none(), "a chosen page must not overwrite its PDF");
            assert!(app.pdf_import.is_empty() && app.jobs.pdf_reads.is_empty());
            assert_eq!(app.ui.recent_files.iter().any(|recent| recent == path), with_path);
        }
    }
}

#[test]
fn byte_scans_open_without_a_dialog_and_keep_image_pixels_and_protect_the_source() {
    for background in [false, true] {
        for with_path in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("scan.pdf");
            let path = path.to_str().unwrap();
            let mut app = app(background);
            let bytes = pdf(false);
            if with_path {
                app.open_file(path, &bytes).unwrap();
            } else {
                app.open_bytes("scan.pdf", &bytes).unwrap();
            }
            finish_opens(&mut app);
            assert!(app.pdf_import.is_empty() && app.jobs.pdf_reads.is_empty());
            let opened = app.session.active().expect("the scan");
            assert_eq!((opened.doc.size.width, opened.doc.size.height, opened.doc.resolution_dpi), (4, 2, 36.0));
            assert_eq!(opened.doc.name, "scan.pdf");
            assert_eq!(opened.doc.layers[0].name, "Background");
            let pixel = opened.doc.layers[0].surface().unwrap().pixel(1, 1);
            for (actual, expected) in pixel.iter().zip([24.0 / 255.0, 80.0 / 255.0, 160.0 / 255.0, 1.0]) {
                assert!((actual - expected).abs() < 0.01, "the source image, not a rasterized page: {pixel:?}");
            }
            assert!(opened.source_read_only && opened.path.is_none(), "Save must not overwrite a scanned PDF");
            assert_eq!(app.ui.recent_files.iter().any(|recent| recent == path), with_path);
        }
    }
}

#[test]
fn cancelled_byte_pdf_jobs_publish_neither_dialogs_nor_documents() {
    for vector in [false, true] {
        for with_path in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("cancelled.pdf");
            let path = path.to_str().unwrap();
            let mut app = app(true);
            app.session.add_document(Document::new("original", Size::new(2, 2), ColorMode::Rgb, SampleType::U8), None);
            let original = app.session.active().unwrap().doc.clone();
            let bytes = pdf(vector);
            if with_path {
                app.open_file(path, &bytes).unwrap();
            } else {
                app.open_bytes("cancelled.pdf", &bytes).unwrap();
            }
            let job = app.jobs.opens.first().expect("PDF detection runs in a cancellable job").job;
            assert!(jobs_ui::cancel(&mut app, job));
            finish_opens(&mut app);
            assert!(app.pdf_import.is_empty());
            assert!(app.framework.dialogs.open_dialogs().is_empty());
            assert!(app.jobs.pdf_reads.is_empty() && app.jobs.open_bytes.is_empty());
            assert_eq!(app.session.documents().len(), 1);
            assert!(Arc::ptr_eq(&original, &app.session.active().unwrap().doc));
            assert!(app.ui.recent_files.is_empty());
        }
    }
}

#[test]
fn dialog_jobs_share_byte_snapshots_on_threaded_and_cooperative_hosts() {
    for cooperative in [false, true] {
        let mut app = app(true);
        app.session.set_cooperative_jobs(cooperative);
        let bytes = Arc::new(pdf(true));
        jobs_ui::start_open(&mut app, "shared.pdf", None, OpenSource::Bytes(bytes.clone()), None, None).unwrap();
        finish_opens(&mut app);
        let held = app.pdf_import[0].held.lock().unwrap();
        assert!(Arc::ptr_eq(&bytes, &held.bytes), "the dialog must share the admitted allocation");
        drop(held);
        choose_page(&mut app).unwrap();
        assert_eq!(app.session.active().unwrap().doc.layers[0].surface().unwrap().pixel(3, 2), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(Arc::strong_count(&bytes), 1, "finished choices release their snapshot");
    }
}

#[test]
fn byte_pdf_jobs_respect_stronger_content_signatures() {
    let mut app = app(true);
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="6"><!-- %PDF-1.7 --><rect width="9" height="6"/></svg>"#;
    app.open_bytes("drawing.pdf", svg).unwrap();
    finish_opens(&mut app);
    assert!(app.pdf_import.is_empty());
    assert_eq!((app.session.active().unwrap().doc.size.width, app.session.active().unwrap().doc.size.height), (9, 6));
    let png = photocraft_io::export(&app.session.active().unwrap().doc, "drawing.png", &Default::default()).unwrap().bytes;
    app.open_bytes("raster.pdf", &png).unwrap();
    finish_opens(&mut app);
    assert!(app.pdf_import.is_empty());
    assert_eq!(app.session.documents().len(), 2);
    assert_eq!(app.session.active().unwrap().doc.size, Size::new(9, 6));
}
