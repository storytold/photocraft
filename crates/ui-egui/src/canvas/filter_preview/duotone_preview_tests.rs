use super::*;
use crate::canvas::textures::{ProxyPreview, canvas_picture};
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

    // Flipped and aspect-corrected views use this same CPU picture even on a GPU host.
    let canvas = |app: &mut PhotocraftApp| canvas_picture(app, &ctx, 0, None, ProxyPreview::Document, None).expect("CPU canvas").doc;
    let inked = canvas(&mut app);
    // Looking up the committed greys between repaints must not displace the preview with the same document id.
    assert_eq!(document_pixels(&mut app), grey);
    assert!(std::sync::Arc::ptr_eq(&inked, &canvas(&mut app)), "repaints reuse the completed ink display");
    let cpu = photocraft_compose::flatten(&inked).into_px();
    let (channels, _) = filter_channel_preview(&mut app, 0, &ctx).expect("the channel preview");
    assert_eq!(photocraft_compose::flatten(&channels).into_px(), grey, "channels keep the grey samples");
    app.framework.dialogs.set_json_field(&ctx, id, "preview", json!(false)).unwrap();
    assert_eq!(photocraft_compose::flatten(&canvas(&mut app)).into_px(), grey, "Preview off shows the original document");
    app.framework.dialogs.set_json_field(&ctx, id, "preview", json!(true)).unwrap();
    assert_eq!(photocraft_compose::flatten(&canvas(&mut app)).into_px(), cpu, "Preview on restores the inks");

    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    let applied = document_pixels(&mut app);
    assert_ne!(applied, grey, "OK shows the inks");
    assert_eq!(cpu, applied);
    assert_eq!(worker.px, applied);
    assert_eq!(inline.px, applied);
}
