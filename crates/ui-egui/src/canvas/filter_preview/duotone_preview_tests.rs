use super::*;
use serde_json::json;

/// The pixels of the document as the canvas shows it without a preview.
fn document_pixels(app: &mut PhotocraftApp) -> Vec<[f32; 4]> {
    let (doc, _) = crate::canvas::display::display_doc(app, 0);
    photocraft_compose::flatten(&doc).into_px()
}

/// #29006: the live preview of Image › Mode › Duotone showed the unchanged greys, not the inks OK shows.
#[test]
fn duotone_preview_shows_the_inks_ok_shows() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 16, "height": 16, "mode": "gray"})).unwrap();
    app.run("edit.fill", json!({"color": "#404040"})).unwrap();
    let grey = document_pixels(&mut app);

    let id = crate::filter_dialog::open(&mut app, "image.mode.duotone").unwrap();
    crate::dialogs::testing::show(&mut app);
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "type", json!("quadtone")).unwrap();
    // The rows Quadtone adds start empty (#29009): give them their inks.
    for (i, color) in [(3, "#c0a030"), (4, "#405880")] {
        app.framework.dialogs.set_json_field(&ctx, id, &format!("ink{i}Color"), json!(color)).unwrap();
        app.framework.dialogs.set_json_field(&ctx, id, &format!("ink{i}Name"), json!(format!("Ink {i}"))).unwrap();
    }

    // The background worker: the buffer it hands to the canvas.
    app.background_jobs = true;
    ensure_filter_preview(&mut app, 0, &ctx);
    let started = std::time::Instant::now();
    let computed = loop {
        if let Some((_, computed)) = app.filter_preview_worker.poll() {
            break computed.unwrap();
        }
        assert!(started.elapsed().as_secs() < 60, "the worker computes the preview");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    let (_, worker) = computed.result.expect("a preview");

    // The inline path: the same pixels, from a stored result without the ink layer.
    app.background_jobs = false;
    ensure_filter_preview(&mut app, 0, &ctx).expect("a preview");
    let preview = app.filter_preview.as_ref().unwrap();
    let result = preview.result.clone().unwrap();
    let request = preview.key.clone();
    // Publication drops the inline buffer without a GPU: take it from the function the inline path computes with.
    let doc = app.session.documents()[0].doc.clone();
    let (_, inline) = inline_preview(&app, &doc, &request).expect("a preview");
    assert_eq!(result.layers.len(), app.session.documents()[0].doc.layers.len(), "the channel views read it without the inks");
    assert_eq!(document_pixels(&mut app), grey, "the document is unchanged while the dialog is open");

    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let applied = document_pixels(&mut app);
    assert_ne!(applied, grey, "OK shows the inks");
    assert_eq!(worker.px, applied);
    assert_eq!(inline.px, applied);
}
