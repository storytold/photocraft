use super::*;
use photocraft_engine::actions_cmds::ActionsExt;
use std::sync::{Arc, Mutex};

#[test]
fn os_clipboard_bridge() {
    let os: OsClip = Arc::default();
    let (a, b) = (os.clone(), os.clone());
    let services = Services {
        clipboard_set_image: Some(Box::new(move |w: u32, h: u32, px: &[u8]| {
            *a.lock().unwrap() = Some((w, h, px.to_vec()));
            Ok(())
        })),
        clipboard_get_image: Some(Box::new(move || Ok(b.lock().unwrap().clone()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.session.execute("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    app.run("select.rect", serde_json::json!({"x": 0, "y": 0, "width": 8, "height": 4})).unwrap();
    app.run("edit.copy", serde_json::json!({})).unwrap();
    let (w, h, px) = os.lock().unwrap().clone().unwrap();
    assert_eq!((w, h, px.len()), (8, 4, 8 * 4 * 4));
    // Our own image comes back unchanged (no re-import, keeps the original position).
    assert!(!app.import_os_clipboard().unwrap());
    // Text copied elsewhere replaces our image: nothing to paste, not the stale image.
    let ours = os.lock().unwrap().take();
    assert!(!app.import_os_clipboard().unwrap());
    assert!(app.session.clipboard.is_none());
    *os.lock().unwrap() = ours;
    app.run("edit.copy", serde_json::json!({})).unwrap();
    // Another app puts a 3×2 red image on the clipboard: ⌘V pastes it.
    *os.lock().unwrap() = Some((3, 2, [255u8, 0, 0, 255].repeat(6)));
    app.run("edit.paste", serde_json::json!({})).unwrap();
    let st = app.session.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    assert_eq!(surf.content_bounds().width(), 3);
}

#[test]
fn os_clipboard_honours_export_clipboard_preference() {
    let os: OsClip = Arc::default();
    let a = os.clone();
    let services = Services {
        clipboard_set_image: Some(Box::new(move |w: u32, h: u32, px: &[u8]| {
            *a.lock().unwrap() = Some((w, h, px.to_vec()));
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.session.execute("prefs.set", serde_json::json!({"values": {"general.exportClipboard": false}})).unwrap();
    app.session.execute("file.new", serde_json::json!({"width": 32, "height": 32})).unwrap();
    app.sync_views();
    app.run("select.rect", serde_json::json!({"x": 0, "y": 0, "width": 8, "height": 4})).unwrap();
    app.run("edit.copy", serde_json::json!({})).unwrap();
    assert!(os.lock().unwrap().is_none(), "copy does not mirror to OS clipboard when export_clipboard is off");
}

type OsClip = Arc<Mutex<Option<(u32, u32, Vec<u8>)>>>;

const CLIP_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="6"><path d="M1 1 C2 0 6 0 7 1 L7 5 L1 5 Z" fill="#e03020"/></svg>"##;

#[test]
fn svg_clipboard_paste_as_keeps_source_and_creates_the_requested_content() {
    for mode in ["pixels", "path", "shape"] {
        let services = Services { clipboard_get_svg: Some(Box::new(|| Ok(Some(CLIP_SVG.as_bytes().to_vec())))), ..Default::default() };
        let mut app = PhotocraftApp::new(Session::new(), services);
        app.run("file.new", json!({"width": 24, "height": 20})).unwrap();
        let (layers, paths) = {
            let doc = &app.session.active().unwrap().doc;
            (doc.layers.len(), doc.paths.len())
        };
        app.run("edit.paste", json!({"as": mode})).unwrap();
        let state = app.session.active().unwrap();
        if mode == "path" {
            assert_eq!(state.doc.paths.len(), paths + 1);
            assert_eq!(state.doc.layers.len(), layers);
        } else {
            let content = &state.doc.layer(state.active_layer.unwrap()).unwrap().content;
            assert!(match mode {
                "pixels" => matches!(content, photocraft_doc::LayerContent::Raster(_)),
                _ => matches!(content, photocraft_doc::LayerContent::Shape(_)),
            });
        }
        let source = app.session.clipboard.as_ref().unwrap().svg.clone().unwrap();
        assert_eq!(source.as_slice(), CLIP_SVG.as_bytes());
        app.run("edit.undo", json!({})).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert_eq!((doc.layers.len(), doc.paths.len()), (layers, paths));
        app.run("edit.redo", json!({})).unwrap();
        assert!(Arc::ptr_eq(&source, app.session.clipboard.as_ref().unwrap().svg.as_ref().unwrap()));
    }
}

#[test]
fn svg_clipboard_errors_preserve_the_copy_and_empty_reads_invalidate_external_source() {
    let response = Arc::new(Mutex::new(Ok(Some(CLIP_SVG.as_bytes().to_vec()))));
    let read = response.clone();
    let services = Services { clipboard_get_svg: Some(Box::new(move || read.lock().unwrap().clone())), ..Default::default() };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.run("file.new", json!({"width": 24, "height": 20})).unwrap();
    app.run("edit.paste", json!({"as": "path"})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let source = app.session.clipboard.as_ref().unwrap().svg.clone().unwrap();
    for failure in [Err("clipboard is busy".into()), Ok(Some(b"<svg invalid".to_vec()))] {
        *response.lock().unwrap() = failure;
        assert!(app.run("edit.paste", json!({"as": "path"})).is_err());
        assert!(app.ui.status_error);
        assert_eq!(app.session.active().unwrap().doc, before);
        assert!(Arc::ptr_eq(&source, app.session.clipboard.as_ref().unwrap().svg.as_ref().unwrap()));
    }
    let changed = CLIP_SVG.replace("<path", "<!-- new copy --><path");
    *response.lock().unwrap() = Ok(Some(changed.as_bytes().to_vec()));
    app.run("edit.paste", json!({"as": "path"})).unwrap();
    assert_eq!(app.session.clipboard.as_ref().unwrap().svg.as_ref().unwrap().as_slice(), changed.as_bytes());
    let before = app.session.active().unwrap().doc.clone();
    *response.lock().unwrap() = Ok(None);
    assert!(app.run("edit.paste", json!({"as": "path"})).is_err(), "missing vectors must not become a successful no-op");
    assert_eq!(app.session.active().unwrap().doc, before);
    assert!(app.session.clipboard.is_none());
}

#[test]
fn explicit_pixel_paste_still_reads_raster_clipboards() {
    let services = Services {
        clipboard_get_svg: Some(Box::new(|| Ok(None))),
        clipboard_get_image: Some(Box::new(|| Ok(Some((2, 1, vec![255; 8]))))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.run("file.new", json!({"width": 24, "height": 20})).unwrap();
    app.run("edit.paste", json!({"as": "pixels"})).unwrap();
    let state = app.session.active().unwrap();
    assert!(matches!(state.doc.layer(state.active_layer.unwrap()).unwrap().content, photocraft_doc::LayerContent::Raster(_)));
    assert!(app.session.clipboard.as_ref().unwrap().svg.is_none());
}

#[test]
fn newer_internal_copies_survive_an_unchanged_external_svg() {
    const SOURCE: &str =
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#335577" opacity="0.5"/></svg>"##;
    for params in [json!({}), json!({"as":"pixels"})] {
        let image = OsClip::default();
        let read = image.clone();
        let services = Services {
            clipboard_get_svg: Some(Box::new(|| Ok(Some(SOURCE.as_bytes().to_vec())))),
            clipboard_get_image: Some(Box::new(move || Ok(read.lock().unwrap().clone()))),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(Session::new(), services);
        app.run("file.new", json!({"width":64,"height":64})).unwrap();
        app.import_os_svg_clipboard().unwrap();
        let clip = app.session.clipboard.as_ref().unwrap();
        let b = clip.bounds;
        let mut pixels = vec![[0; 4]; b.size().area() as usize];
        clip.surface.read_rgba8_into(b, &mut pixels);
        let bytes: Vec<_> = pixels.into_iter().flatten().collect();
        let signature = bytes.iter().step_by(997).fold((u64::from(b.width()) << 32) | u64::from(b.height()), |sig, byte| sig.rotate_left(5) ^ u64::from(*byte));
        assert_eq!(app.os_clip_sig, Some(signature), "match the image signature across all four RGBA components");
        *image.lock().unwrap() = Some((b.width(), b.height(), bytes));
        app.session.edit_prefs(|prefs| prefs.general.export_clipboard = false);
        app.run("file.new", json!({"width":8,"height":6})).unwrap();
        app.run("edit.fill", json!({"color":"#0000ff"})).unwrap();
        app.run("edit.copy", json!({})).unwrap();
        app.run("edit.paste", params).unwrap();
        assert_eq!(app.session.clipboard.as_ref().unwrap().surface.rgba(0, 0), [0.0, 0.0, 1.0, 1.0]);
        assert!(!app.clip_external, "the unchanged older SVG must not replace the newer internal copy");
    }
}

#[test]
fn action_vector_paste_reads_the_current_svg_source() {
    let services = Services { clipboard_get_svg: Some(Box::new(|| Ok(Some(CLIP_SVG.as_bytes().to_vec())))), ..Default::default() };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.run("file.new", json!({"width": 24, "height": 20})).unwrap();
    app.session
        .actions_mut()
        .list
        .push(photocraft_engine::actions_cmds::Action::new("SVG", vec![photocraft_engine::actions_cmds::ActionStep::new("edit.paste", json!({"as": "shape"}))]))
        .unwrap();
    let result = app.run("actions.play", json!({"action": "SVG"})).unwrap();
    assert!(result.get("failed").is_none(), "{result}");
    let state = app.session.active().unwrap();
    assert!(matches!(state.doc.layer(state.active_layer.unwrap()).unwrap().content, photocraft_doc::LayerContent::Shape(_)));
}

/// A recorded Smart paste is a background job when jobs are on; as a step it runs inline, so it has landed when
/// the action ends and no job is left for the next step to meet.
#[test]
fn action_smart_paste_lands_before_the_next_step() {
    let services = Services { clipboard_get_svg: Some(Box::new(|| Ok(Some(CLIP_SVG.as_bytes().to_vec())))), ..Default::default() };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.run("file.new", json!({"width": 24, "height": 20})).unwrap();
    app.background_jobs = true;
    app.session
        .actions_mut()
        .list
        .push(photocraft_engine::actions_cmds::Action::new("SVG", vec![photocraft_engine::actions_cmds::ActionStep::new("edit.paste", json!({"as": "smart"}))]))
        .unwrap();
    let result = app.run("actions.play", json!({"action": "SVG"})).unwrap();
    assert!(result.get("failed").is_none(), "{result}");
    assert!(!app.session.has_jobs(), "no paste job is left running");
    assert!(app.background_jobs, "the setting is restored");
    let state = app.session.active().unwrap();
    assert!(matches!(state.doc.layer(state.active_layer.unwrap()).unwrap().content, photocraft_doc::LayerContent::Smart(_)));
}

#[test]
fn failed_clipboard_reads_preserve_editable_contents_until_retry() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for id in ["edit.paste", "edit.pasteSpecial.pasteInPlace", "file.newFromClipboard"] {
        let os = OsClip::default();
        let busy = Arc::new(AtomicBool::new(false));
        let (write, read, unavailable) = (os.clone(), os.clone(), busy.clone());
        let services = Services {
            clipboard_set_image: Some(Box::new(move |w, h, bytes| {
                *write.lock().unwrap() = Some((w, h, bytes.to_vec()));
                Ok(())
            })),
            clipboard_get_image: Some(Box::new(move || {
                if unavailable.load(Ordering::SeqCst) { Err("clipboard is busy".into()) } else { Ok(read.lock().unwrap().clone()) }
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(Session::new(), services);
        app.run("file.new", serde_json::json!({"width": 80, "height": 60})).unwrap();
        app.run("shape.create", serde_json::json!({"kind": "rect", "rect": [10, 10, 40, 20], "fill": "#ff0000"})).unwrap();
        app.run("edit.copy", serde_json::json!({})).unwrap();
        app.run("file.new", serde_json::json!({"width": 80, "height": 60})).unwrap();
        let signature = app.os_clip_sig;
        assert!(signature.is_some());
        let before = app.session.active().unwrap().doc.walk().len();
        busy.store(true, Ordering::SeqCst);
        let app_ctx = app.ctx().clone();
        let result = crate::menus::invoke(&mut app, &app_ctx, id, serde_json::json!({}));
        assert_eq!(result.unwrap_err(), "clipboard is busy", "{id}");
        assert!(app.ui.status_error);
        assert_eq!(app.session.documents().len(), 2);
        assert_eq!(app.session.active().unwrap().doc.walk().len(), before);
        assert_eq!(app.os_clip_sig, signature);
        assert!(app.session.clipboard.as_ref().unwrap().layers.is_some());
        // The New dialog also reads the clipboard; a failed preset probe must preserve it.
        // PLAN: `new_doc_ui::open` is the hosted New dialog's opener (sheet, panels-w30); the dialog's owner set writes it.
        crate::new_doc_ui::open(&mut app);
        assert_eq!(app.os_clip_sig, signature);
        assert!(app.session.clipboard.as_ref().unwrap().layers.is_some());
        // An automation error must not leave script events disabled by the dispatch guard.
        app.automation_input = true;
        app.session.edit_prefs(|prefs| prefs.script_events.enabled = true);
        assert!(app.run(id, serde_json::json!({})).is_err());
        assert!(app.session.prefs().script_events.enabled);
        app.automation_input = false;
        busy.store(false, Ordering::SeqCst);
        app.run("edit.pasteSpecial.pasteInPlace", serde_json::json!({})).unwrap();
        let state = app.session.active().unwrap();
        assert!(matches!(state.doc.layer(state.active_layer.unwrap()).unwrap().content, photocraft_doc::LayerContent::Shape(_)));
        assert!(!app.ui.status_error);
    }
}

#[test]
fn internal_only_clipboard_remains_usable_when_native_access_fails() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for export in [true, false] {
        for id in ["edit.paste", "edit.pasteSpecial.pasteInPlace", "file.newFromClipboard"] {
            let os = OsClip::default();
            let unavailable = Arc::new(AtomicBool::new(true));
            let (read, failed) = (os.clone(), unavailable.clone());
            let services = Services {
                clipboard_set_image: Some(Box::new(|_, _, _| Err("clipboard unavailable".into()))),
                clipboard_get_image: Some(Box::new(move || {
                    if failed.load(Ordering::SeqCst) { Err("clipboard unavailable".into()) } else { Ok(read.lock().unwrap().clone()) }
                })),
                ..Default::default()
            };
            let mut app = PhotocraftApp::new(Session::new(), services);
            app.session.edit_prefs(|prefs| prefs.general.export_clipboard = export);
            app.run("file.new", serde_json::json!({"width": 80, "height": 60})).unwrap();
            app.run("shape.create", serde_json::json!({"kind": "rect", "rect": [10, 10, 40, 20], "fill": "#ff0000"})).unwrap();
            app.run("edit.copy", serde_json::json!({})).unwrap();
            app.run("file.new", serde_json::json!({"width": 80, "height": 60})).unwrap();
            assert!(app.os_clip_sig.is_none() && !app.clip_external);
            let bounds = app.session.clipboard.as_ref().unwrap().bounds;
            let dialog = crate::new_doc_ui::open(&mut app);
            let hosted = app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedNewDocument>(dialog).unwrap();
            assert_eq!((hosted.options().size.width, hosted.options().size.height), (bounds.width(), bounds.height()), "the dialog offers the clipboard size");
            let app_ctx = app.ctx().clone();
            crate::menus::invoke(&mut app, &app_ctx, id, serde_json::json!({})).unwrap();
            assert!(app.session.clipboard.as_ref().unwrap().layers.is_some());
            assert!(!app.ui.status_error);
            if id == "file.newFromClipboard" {
                assert_eq!(app.session.documents().len(), 3);
                let doc = &app.session.active().unwrap().doc;
                assert_eq!((doc.size.width, doc.size.height), (bounds.width(), bounds.height()));
            } else {
                assert_eq!(app.session.documents().len(), 2);
                let state = app.session.active().unwrap();
                assert!(matches!(state.doc.layer(state.active_layer.unwrap()).unwrap().content, photocraft_doc::LayerContent::Shape(_)));
            }
            app.run("edit.purge.clipboard", serde_json::json!({})).unwrap();
            assert!(app.session.clipboard.is_none());
            assert!(app.run("edit.paste", serde_json::json!({})).is_err(), "purged content must not be a fallback");
            // The fallback is only for failed reads: a later successful external image wins.
            *os.lock().unwrap() = Some((3, 2, [0u8, 0, 255, 255].repeat(6)));
            unavailable.store(false, Ordering::SeqCst);
            app.run("edit.paste", serde_json::json!({})).unwrap();
            assert!(app.clip_external && app.os_clip_sig.is_some());
            let clip = app.session.clipboard.as_ref().unwrap();
            assert!(clip.layers.is_none());
            assert_eq!((clip.bounds.width(), clip.bounds.height()), (3, 2));
        }
    }
}

#[test]
fn newer_unexported_copies_do_not_track_an_older_os_signature() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for imported in [true, false] {
        for disable_export in [true, false] {
            for copy_id in ["edit.copy", "edit.cut", "edit.copyMerged"] {
                let os = OsClip::default();
                let write_fails = Arc::new(AtomicBool::new(false));
                let read_fails = Arc::new(AtomicBool::new(false));
                let (write, read, failed_write, failed_read) = (os.clone(), os.clone(), write_fails.clone(), read_fails.clone());
                let services = Services {
                    clipboard_set_image: Some(Box::new(move |w, h, bytes| {
                        if failed_write.load(Ordering::SeqCst) {
                            return Err("clipboard unavailable".into());
                        }
                        *write.lock().unwrap() = Some((w, h, bytes.to_vec()));
                        Ok(())
                    })),
                    clipboard_get_image: Some(Box::new(move || {
                        if failed_read.load(Ordering::SeqCst) { Err("clipboard unavailable".into()) } else { Ok(read.lock().unwrap().clone()) }
                    })),
                    ..Default::default()
                };
                let mut app = PhotocraftApp::new(Session::new(), services);
                app.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
                if imported {
                    *os.lock().unwrap() = Some((2, 2, [255u8, 0, 0, 255].repeat(4)));
                    assert!(app.import_os_clipboard().unwrap());
                } else {
                    app.run("edit.fill", serde_json::json!({"color": "#ff0000"})).unwrap();
                    app.run("edit.copy", serde_json::json!({})).unwrap();
                }
                let old_signature = app.os_clip_sig;
                assert!(old_signature.is_some() && !app.clip_unmirrored);
                app.run("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
                app.run("edit.fill", serde_json::json!({"color": "#0000ff"})).unwrap();
                app.run("select.all", serde_json::json!({})).unwrap();
                write_fails.store(true, Ordering::SeqCst);
                app.session.edit_prefs(|prefs| prefs.general.export_clipboard = !disable_export);
                app.run(copy_id, serde_json::json!({})).unwrap();
                let copied = app.session.clipboard.as_ref().cloned().unwrap();
                assert!(app.clip_unmirrored && !app.clip_external);
                assert_eq!(app.os_clip_sig, old_signature);
                assert_eq!(copied.surface.rgba(0, 0), [0.0, 0.0, 1.0, 1.0]);
                // An old successful export/import must not block the newer internal copy.
                read_fails.store(true, Ordering::SeqCst);
                app.run("edit.pasteSpecial.pasteInPlace", serde_json::json!({})).unwrap();
                assert_eq!(app.os_clip_sig, old_signature);
                assert!(app.clip_unmirrored && !app.clip_external);
                read_fails.store(false, Ordering::SeqCst);
                assert!(!app.import_os_clipboard().unwrap(), "unchanged old OS image must not overwrite the newer copy");
                assert_eq!(app.session.clipboard.as_ref().unwrap().surface.rgba(0, 0), copied.surface.rgba(0, 0));
                *os.lock().unwrap() = None;
                assert!(!app.import_os_clipboard().unwrap(), "empty OS clipboard must not discard an unexported copy");
                assert!(app.os_clip_sig.is_none() && app.clip_unmirrored);
                assert_eq!(app.session.clipboard.as_ref().unwrap().surface.rgba(0, 0), copied.surface.rgba(0, 0));
                // A different external image supersedes the internal copy and disables fallback.
                *os.lock().unwrap() = Some((3, 2, [0u8, 255, 0, 255].repeat(6)));
                assert!(app.import_os_clipboard().unwrap());
                assert!(app.clip_external && !app.clip_unmirrored);
                let clip = app.session.clipboard.as_ref().unwrap();
                assert_eq!((clip.bounds.width(), clip.bounds.height()), (3, 2));
                read_fails.store(true, Ordering::SeqCst);
                assert!(app.run("edit.paste", serde_json::json!({})).is_err());
            }
        }
    }
}

#[test]
fn failed_clipboard_reads_do_not_paste_an_external_or_missing_copy() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for external in [true, false] {
        let unavailable = Arc::new(AtomicBool::new(false));
        let failed = unavailable.clone();
        let services = Services {
            clipboard_get_image: Some(Box::new(move || {
                if failed.load(Ordering::SeqCst) { Err("clipboard unavailable".into()) } else { Ok(Some((3, 2, [255u8, 0, 0, 255].repeat(6)))) }
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(Session::new(), services);
        app.run("file.new", serde_json::json!({"width": 80, "height": 60})).unwrap();
        if external {
            assert!(app.import_os_clipboard().unwrap());
        }
        let signature = app.os_clip_sig;
        let before = app.session.active().unwrap().doc.walk().len();
        unavailable.store(true, Ordering::SeqCst);
        for id in ["edit.paste", "edit.pasteSpecial.pasteInPlace", "file.newFromClipboard"] {
            let app_ctx = app.ctx().clone();
            let result = crate::menus::invoke(&mut app, &app_ctx, id, serde_json::json!({}));
            assert_eq!(result.unwrap_err(), "clipboard unavailable", "{id}");
            assert!(app.ui.status_error);
            assert_eq!(app.session.documents().len(), 1);
            assert_eq!(app.session.active().unwrap().doc.walk().len(), before);
            assert_eq!(app.os_clip_sig, signature);
            assert_eq!(app.session.clipboard.is_some(), external);
            assert_eq!(app.clip_external, external);
        }
    }
}

/// An app whose OS clipboard is `os`, counting every read in `reads`.
fn app_with_os_clipboard(os: &OsClip, reads: &Arc<std::sync::atomic::AtomicUsize>) -> Box<PhotocraftApp> {
    let (b, n) = (os.clone(), reads.clone());
    let get = move || {
        n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(b.lock().unwrap().clone())
    };
    let mut app = PhotocraftApp::new(Session::new(), Services { clipboard_get_image: Some(Box::new(get)), ..Default::default() });
    app.session.execute("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    app
}

/// Paste is enabled from the clipboard service alone (no read); the explicit paste imports
/// the OS image, once, and centres it in the view like Photoshop does for foreign clipboard
/// content.
#[test]
fn external_clipboard_enables_and_centres_paste() {
    let (os, reads) = (OsClip::default(), Arc::default());
    let mut app = app_with_os_clipboard(&os, &reads);
    *os.lock().unwrap() = Some((4, 4, [255u8, 0, 0, 255].repeat(16)));
    assert!(app.session.clipboard.is_none());
    assert!(crate::menus::is_enabled(&app, "edit.paste"));
    assert!(crate::menus::is_enabled(&app, "edit.pasteSpecial.pasteInPlace"));
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0, "enablement never reads the clipboard");
    app.ui.views[0].center = [40.0, 20.0];
    let app_ctx = app.ctx().clone();
    let r = crate::menus::invoke(&mut app, &app_ctx, "edit.paste", serde_json::json!({})).unwrap();
    assert_eq!(r["offset"], serde_json::json!([38, 18]), "external image is centred in the view: {r}");
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1, "one read per explicit paste");
    // Without a clipboard service Paste greys until something is copied in the app.
    let mut plain = PhotocraftApp::new(Session::new(), Services::default());
    plain.session.execute("file.new", serde_json::json!({"width": 8, "height": 8})).unwrap();
    assert!(!crate::menus::is_enabled(&plain, "edit.paste"));
}

#[test]
fn external_clipboard_paste_prefers_the_selection_to_the_view_center() {
    let (os, reads) = (OsClip::default(), Arc::default());
    let mut app = app_with_os_clipboard(&os, &reads);
    *os.lock().unwrap() = Some((6, 4, [255u8, 0, 0, 255].repeat(24)));
    app.ui.views[0].center = [40.0, 20.0];
    app.run("select.rect", serde_json::json!({"x": 9, "y": 43, "width": 6, "height": 4})).unwrap();
    let ctx = app.ctx().clone();
    let result = crate::menus::invoke(&mut app, &ctx, "edit.paste", serde_json::json!({})).unwrap();
    assert_eq!(result["offset"], serde_json::json!([9, 43]));
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert!(layer.mask.is_none());
    assert_eq!(layer.surface().unwrap().rgba(14, 46), [1.0, 0.0, 0.0, 1.0]);
}

/// An image copied in another app opens as its own document through File › New from Clipboard.
#[test]
fn os_clipboard_image_becomes_a_new_document() {
    let (os, reads) = (OsClip::default(), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
    let (b, n) = (os.clone(), Arc::clone(&reads));
    let get = move || {
        n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(b.lock().unwrap().clone())
    };
    let mut app = PhotocraftApp::new(Session::new(), Services { clipboard_get_image: Some(Box::new(get)), ..Default::default() });
    let ctx = app.ctx().clone();
    // Listed right after File › New…, enabled without reading the clipboard.
    let items = crate::menus::menu_rows(&app);
    let at = items.iter().position(|i| i.command.id == "file.new").unwrap();
    assert_eq!(items[at + 1].command.id, "file.newFromClipboard");
    assert!(items[at + 1].enabled);
    assert!(!crate::menus::is_enabled(&app, "edit.paste"));
    assert!(!crate::menus::is_enabled(&app, "edit.pasteSpecial.pasteInPlace"), "Paste in Place needs a document");
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0);
    // An empty clipboard is a quiet no-op.
    let r = crate::menus::invoke(&mut app, &ctx, "file.newFromClipboard", serde_json::json!({})).unwrap();
    assert_eq!(r["pasted"], serde_json::json!(false));
    assert!(app.session.documents().is_empty() && !app.ui.status_error);
    // New from Clipboard still opens a document with no other document present.
    *os.lock().unwrap() = Some((5, 3, [0u8, 0, 255, 255].repeat(15)));
    crate::menus::invoke(&mut app, &ctx, "file.newFromClipboard", serde_json::json!({})).unwrap();
    let d = &app.session.active().unwrap().doc;
    assert_eq!((d.size.width, d.size.height, d.layers.len()), (5, 3, 1));
    assert_eq!(app.ui.views.len(), 1, "the new document has a view");
    assert!(app.has_unsaved_work(), "closing a clipboard document must ask to save");
    // New from Clipboard with a document open adds another.
    crate::menus::invoke(&mut app, &ctx, "file.newFromClipboard", serde_json::json!({})).unwrap();
    assert_eq!(app.session.documents().len(), 2);
    assert!(app.session.documents().iter().all(|d| d.is_dirty()));
    assert!(crate::discard_ui::intercept(&mut app, "file.close", &serde_json::json!({})), "Close must ask before discarding clipboard pixels");
}

#[test]
fn pasting_an_empty_or_non_image_os_clipboard_is_a_quiet_no_op() {
    let (os, reads) = (OsClip::default(), Arc::default());
    let mut app = app_with_os_clipboard(&os, &reads);
    let layers = app.session.active().unwrap().doc.layers.len();
    let app_ctx = app.ctx().clone();
    let r = crate::menus::invoke(&mut app, &app_ctx, "edit.paste", serde_json::json!({})).unwrap();
    assert_eq!(r["pasted"], serde_json::json!(false));
    assert_eq!(app.run("edit.pasteSpecial.pasteInPlace", serde_json::json!({})).unwrap()["pasted"], serde_json::json!(false));
    assert_eq!(app.session.active().unwrap().doc.layers.len(), layers);
    assert!(!app.ui.status_error && !app.ui.status.is_empty());
}

#[test]
fn idle_frames_never_read_the_os_clipboard() {
    let (os, reads) = (OsClip::default(), Arc::<std::sync::atomic::AtomicUsize>::default());
    *os.lock().unwrap() = Some((4, 4, [255u8, 0, 0, 255].repeat(16)));
    let (b, n) = (os.clone(), reads.clone());
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let get = move || {
            n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(b.lock().unwrap().clone())
        };
        let mut app =
            PhotocraftApp::with_context(cc.egui_ctx.clone(), Session::new(), Services { clipboard_get_image: Some(Box::new(get)), ..Default::default() });
        app.session.execute("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
        app
    });
    for _ in 0..20 {
        h.step();
    }
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0, "the OS clipboard is read only on an explicit paste");
    assert!(h.state().session.clipboard.is_none());
}

/// #2928: with the layer mask targeted, ⌘C of a selection copies the mask's values as grayscale, not the
/// layer's pixels — so ⌘V (targeting another layer's mask, #1035) moves the mask itself. Without a selection
/// ⌘C takes the whole layer (#22344).
#[test]
fn copy_with_the_mask_targeted_copies_the_mask_not_the_pixels() {
    let (os, reads) = (OsClip::default(), Arc::default());
    let mut app = app_with_os_clipboard(&os, &reads);
    app.run("layer.new.layer", serde_json::json!({})).unwrap();
    app.run("layer.layerMask.hideAll", serde_json::json!({})).unwrap();
    // Black pixels, a white square in the mask: the copy must carry the mask.
    app.run("select.all", serde_json::json!({})).unwrap();
    app.run("edit.fill", serde_json::json!({"color": "#000000"})).unwrap();
    app.run("select.rect", serde_json::json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    app.run("edit.fill", serde_json::json!({"color": "#ffffff", "target": "mask"})).unwrap();
    app.run("select.all", serde_json::json!({})).unwrap();
    app.ui.mask_target = true;
    let app_ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &app_ctx, "edit.copy", serde_json::json!({})).unwrap();
    let clip = app.session.clipboard.as_ref().cloned().expect("the mask was copied");
    let st = app.session.active().unwrap();
    let (w, h) = (st.doc.size.width as i32, st.doc.size.height as i32);
    assert_eq!(
        [clip.bounds.x0, clip.bounds.y0, clip.bounds.width() as i32, clip.bounds.height() as i32],
        [0, 0, w, h],
        "the mask, whole — not the black pixels"
    );
    let px = clip.surface.rgba(6, 6);
    assert!(px[0] > 0.99 && px[3] > 0.99, "white mask values: {px:?}");
    assert!(clip.surface.rgba(20, 20)[0] < 0.01, "the hidden area copies as black");
}

/// #22344: a mask that is the picture only because every colour channel is off is shown, not targeted: without a
/// selection Copy still takes its values, while the same layer with a colour on is copied whole.
#[test]
fn copy_with_every_color_off_still_copies_the_shown_mask() {
    let mut app = app_with_os_clipboard(&OsClip::default(), &Arc::default());
    app.run("layer.new.layer", serde_json::json!({})).unwrap();
    app.run("edit.fill", serde_json::json!({"color": "#808080"})).unwrap();
    app.run("layer.layerMask.revealAll", serde_json::json!({})).unwrap();
    app.run("select.rect", serde_json::json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    app.run("edit.fill", serde_json::json!({"color": "#000000", "target": "mask"})).unwrap();
    app.run("select.deselect", serde_json::json!({})).unwrap();
    app.ui.mask_target = false;
    let ctx = app.ctx().clone();
    for colors_off in [true, false] {
        let st = app.session.active_mut().unwrap();
        for k in 0..photocraft_engine::channel_cmds::color_count(&st.doc) {
            st.channel_view.set_color_visible(k, !colors_off);
        }
        *app.session.clipboard = None;
        crate::menus::invoke(&mut app, &ctx, "edit.copy", serde_json::json!({})).unwrap();
        let clip = app.session.clipboard.as_ref().cloned().expect("something was copied");
        assert_eq!(clip.layers.is_some(), !colors_off, "colours off {colors_off}: the layer is copied whole only with a colour on");
        if colors_off {
            assert!(clip.surface.rgba(6, 6)[0] < 0.01 && clip.surface.rgba(20, 20)[0] > 0.99, "the mask's values");
        }
    }
}

/// #22344: without a selection, Copy takes the whole layer although its mask is targeted, as it is on a new
/// adjustment layer, and Paste adds that layer with its mask: no white pixel layer, nothing written into a mask.
#[test]
fn copy_and_paste_with_the_mask_targeted_keep_the_layer() {
    use photocraft_doc::LayerContent;
    for adjustment in [true, false] {
        for in_channels_panel in [false, true] {
            let mut app = app_with_os_clipboard(&OsClip::default(), &Arc::default());
            if adjustment {
                app.run("layer.newAdjustmentLayer.brightnessContrast", serde_json::json!({"brightness": 40})).unwrap();
                assert!(app.ui.mask_target, "a new adjustment layer targets its mask");
            } else {
                app.run("layer.new.layer", serde_json::json!({})).unwrap();
                app.run("edit.fill", serde_json::json!({"color": "#808080"})).unwrap();
                app.run("layer.layerMask.revealAll", serde_json::json!({})).unwrap();
            }
            app.run("select.rect", serde_json::json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
            app.run("edit.fill", serde_json::json!({"color": "#000000", "target": "mask"})).unwrap();
            app.run("select.deselect", serde_json::json!({})).unwrap();
            let target_mask = |app: &mut PhotocraftApp| {
                app.ui.mask_target = true;
                if in_channels_panel {
                    app.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
                }
            };
            target_mask(&mut app);
            let source = app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).unwrap().clone();
            let ctx = app.ctx().clone();
            crate::menus::invoke(&mut app, &ctx, "edit.copy", serde_json::json!({})).unwrap();
            // Over the copied layer, whose mask is still targeted, and over a masked layer of another document.
            for (paste, other_document) in [("edit.paste", false), ("edit.pasteSpecial.pasteInPlace", true)] {
                if other_document {
                    app.run("file.new", serde_json::json!({"width": 64, "height": 64})).unwrap();
                    app.run("layer.new.layer", serde_json::json!({})).unwrap();
                    app.run("layer.layerMask.revealAll", serde_json::json!({})).unwrap();
                    target_mask(&mut app);
                }
                let case = format!("adjustment {adjustment}, Channels panel {in_channels_panel}, {paste}");
                let below = app.session.active().and_then(|st| st.doc.layer(st.active_layer?)).unwrap().clone();
                let layers = app.session.active().unwrap().doc.layer_count();
                crate::menus::invoke(&mut app, &ctx, paste, serde_json::json!({})).unwrap();
                let st = app.session.active().unwrap();
                assert_eq!(st.doc.layer_count(), layers + 1, "{case}: the paste made a layer");
                let pasted = st.doc.layer(st.active_layer.unwrap()).unwrap();
                match (&pasted.content, &source.content) {
                    (LayerContent::Adjustment(pasted), LayerContent::Adjustment(copied)) => assert!(pasted == copied, "{case}: its settings"),
                    (pasted, _) => assert!(!adjustment && matches!(pasted, LayerContent::Raster(_)), "{case}: a layer of the copied kind"),
                }
                let mask = pasted.mask.as_ref().unwrap_or_else(|| panic!("{case}: the mask came along"));
                assert!(mask.value(6, 6) < 0.01 && mask.value(20, 20) > 0.99, "{case}: the mask keeps its values");
                assert!(st.doc.layer(below.id).unwrap().mask == below.mask, "{case}: nothing is written into the targeted mask");
                assert_eq!(st.channel_view.target, photocraft_engine::channel_cmds::ChannelTarget::Composite, "{case}: the mask target is left");
                if !adjustment {
                    let (id, mask, gray) = (pasted.id, pasted.mask.clone(), pasted.surface().unwrap().rgba(20, 20));
                    app.run("edit.fill", serde_json::json!({"color": "#ff0000"})).unwrap();
                    let filled = app.session.active().unwrap().doc.layer(id).unwrap();
                    assert!(filled.surface().unwrap().rgba(20, 20) != gray, "{case}: the next edit changes the pasted pixels");
                    assert!(filled.mask == mask, "{case}: the next edit leaves the pasted mask alone");
                }
            }
        }
    }
}

/// #1035: with the layer mask targeted (its thumbnail clicked), ⌘V pastes the clipboard's
/// luminosity into the mask instead of making a layer.
#[test]
fn paste_with_the_mask_targeted_goes_into_the_mask() {
    let (os, reads) = (OsClip::default(), Arc::default());
    let mut app = app_with_os_clipboard(&os, &reads);
    app.run("layer.new.layer", serde_json::json!({})).unwrap();
    app.run("layer.layerMask.hideAll", serde_json::json!({})).unwrap();
    app.ui.mask_target = true;
    app.ui.views[0].center = [32.0, 32.0];
    *os.lock().unwrap() = Some((4, 4, [128u8, 128, 128, 255].repeat(16)));
    let layers = app.session.active().unwrap().doc.layer_count();
    let app_ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &app_ctx, "edit.paste", serde_json::json!({})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer_count(), layers, "no new layer");
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
    assert!((mask.value(32, 32) - 128.0 / 255.0).abs() < 2.0 / 255.0, "the grey, centred in the view: {}", mask.value(32, 32));
    assert_eq!(mask.value(0, 0), 0.0, "the rest of the mask is unchanged");
}

/// A new adjustment layer with its grey-clipboard paste: `(layer count before, adjustment layer, its mask at the
/// view centre before)`, the paste done through the Edit menu with the view centred on (32, 32).
fn paste_grey_on_new_adjustment_layer(app: &mut PhotocraftApp, os: &OsClip, show_mask: bool) -> (usize, photocraft_doc::LayerId, f32) {
    app.run("layer.newAdjustmentLayer.blackWhite", serde_json::json!({})).unwrap();
    let st = app.session.active().unwrap();
    let adjustment = st.active_layer.unwrap();
    let before = st.doc.layer(adjustment).unwrap().mask.as_ref().expect("a new adjustment layer has a mask").value(32, 32);
    assert!(app.ui.mask_target, "a new adjustment layer targets its mask");
    if show_mask {
        app.run(photocraft_engine::mask_view_cmds::ID, serde_json::json!({"layer": adjustment.0, "mode": "gray"})).unwrap();
    }
    app.ui.views[0].center = [32.0, 32.0];
    *os.lock().unwrap() = Some((4, 4, [128u8, 128, 128, 255].repeat(16)));
    let layers = app.session.active().unwrap().doc.layer_count();
    let app_ctx = app.ctx().clone();
    crate::menus::invoke(app, &app_ctx, "edit.paste", serde_json::json!({})).unwrap();
    (layers, adjustment, before)
}

/// #9863: ⌘V on a new adjustment layer, its mask targeted as creation leaves it, pastes the picture as a new layer;
/// the adjustment layer's mask keeps its values.
#[test]
fn paste_on_an_adjustment_layer_makes_a_new_layer() {
    let (os, reads) = (OsClip::default(), Arc::default());
    let mut app = app_with_os_clipboard(&os, &reads);
    let (layers, adjustment, before) = paste_grey_on_new_adjustment_layer(&mut app, &os, false);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer_count(), layers + 1, "the paste made a layer");
    let pasted = st.active_layer.unwrap();
    assert_ne!(pasted, adjustment, "the pasted layer is active");
    let px = st.doc.layer(pasted).unwrap().surface().expect("the pasted layer has pixels").rgba(32, 32);
    assert!(px[3] > 0.99 && (px[0] - 128.0 / 255.0).abs() < 2.0 / 255.0, "the grey, on the new layer: {px:?}");
    let mask = st.doc.layer(adjustment).unwrap().mask.as_ref().unwrap();
    assert_eq!(mask.value(32, 32), before, "the adjustment layer's mask is unchanged");
}

/// #1035 on an adjustment layer: with its mask shown (⌥-click on the thumbnail), ⌘V still pastes into the mask.
#[test]
fn paste_on_an_adjustment_layer_with_its_mask_shown_goes_into_the_mask() {
    let (os, reads) = (OsClip::default(), Arc::default());
    let mut app = app_with_os_clipboard(&os, &reads);
    let (layers, adjustment, before) = paste_grey_on_new_adjustment_layer(&mut app, &os, true);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer_count(), layers, "no new layer");
    assert_eq!(st.active_layer, Some(adjustment));
    let mask = st.doc.layer(adjustment).unwrap().mask.as_ref().unwrap();
    assert_ne!(mask.value(32, 32), before, "the paste changed the mask");
    assert!((mask.value(32, 32) - 128.0 / 255.0).abs() < 2.0 / 255.0, "the grey, in the mask: {}", mask.value(32, 32));
}

/// The layer Paste Into makes has a mask of its own; the mask target of the adjustment layer it was made from
/// doesn't carry over to it, so strokes and the next paste don't write that mask.
#[test]
fn paste_into_from_an_adjustment_layer_targets_the_new_layers_pixels() {
    let (os, reads) = (OsClip::default(), Arc::default());
    let mut app = app_with_os_clipboard(&os, &reads);
    app.run("layer.newAdjustmentLayer.blackWhite", serde_json::json!({})).unwrap();
    assert!(app.ui.mask_target, "a new adjustment layer targets its mask");
    let adjustment = app.session.active().unwrap().active_layer.unwrap();
    app.run("select.rect", serde_json::json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    *os.lock().unwrap() = Some((4, 4, [128u8, 128, 128, 255].repeat(16)));
    app.import_os_clipboard().unwrap();
    let app_ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &app_ctx, "edit.pasteSpecial.pasteInto", serde_json::json!({})).unwrap();
    let st = app.session.active().unwrap();
    let pasted = st.active_layer.unwrap();
    assert_ne!(pasted, adjustment, "the paste made a layer");
    assert!(st.doc.layer(pasted).unwrap().mask.is_some(), "Paste Into masks the new layer");
    assert!(!app.ui.mask_target && !app.layer_mask_targeted(), "the new layer's pixels are targeted");
}

/// #2166, measured in Photoshop 25.1: adding a layer mask targets it with white/black, and
/// the pixels and the mask each keep their own foreground/background pair.
#[test]
fn targeting_a_mask_swaps_to_its_own_colour_pair() {
    use serde_json::json;
    const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
    const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
    const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let masked = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).unwrap();
    let pair = |app: &PhotocraftApp| (app.session.tools.foreground, app.session.tools.background);
    let target = |app: &mut PhotocraftApp, mask: bool| {
        app.ui.mask_target = mask;
        app.sync_views();
    };
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    assert!(app.ui.mask_target, "the new mask is targeted");
    assert_eq!(pair(&app), (WHITE, BLACK));
    target(&mut app, false);
    assert_eq!(pair(&app), (RED, BLUE), "the pixels get their colours back");
    target(&mut app, true);
    assert_eq!(pair(&app), (WHITE, BLACK));
    target(&mut app, false);
    app.run("tools.setColors", json!({"foreground": "#00ff00"})).unwrap();
    target(&mut app, true);
    assert_eq!(pair(&app), (WHITE, BLACK));
    target(&mut app, false);
    assert_eq!(pair(&app), (GREEN, BLUE));
    // A layer without a mask edits its pixels: their pair.
    target(&mut app, true);
    app.run("layer.new.layer", json!({})).unwrap();
    assert_eq!(pair(&app), (GREEN, BLUE));
    app.run("layer.select", json!({"layer": masked})).unwrap();
    target(&mut app, true);
    assert_eq!(pair(&app), (WHITE, BLACK));
    app.run("layer.layerMask.delete", json!({})).unwrap();
    assert_eq!(pair(&app), (GREEN, BLUE), "deleting the targeted mask goes back to the pixels");
}

type SvgClip = Arc<Mutex<Result<Option<Vec<u8>>, String>>>;

/// An app whose OS clipboard holds the SVG `svg` and the bitmap `image`, exporting nothing
/// (so an internal copy stays newer than what the OS clipboard holds).
fn app_with_svg_and_image(svg: &SvgClip, image: &OsClip) -> Box<PhotocraftApp> {
    let (s, i) = (svg.clone(), image.clone());
    let services = Services {
        clipboard_get_svg: Some(Box::new(move || s.lock().unwrap().clone())),
        clipboard_get_image: Some(Box::new(move || Ok(i.lock().unwrap().clone()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.session.edit_prefs(|prefs| prefs.general.export_clipboard = false);
    app
}

fn copy_blue(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width":8,"height":6})).unwrap();
    app.run("edit.fill", json!({"color":"#0000ff"})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
}

/// An ordinary paste takes the bitmap a vector app put next to its SVG; a later internal copy
/// is newer than that SVG, so Paste As Pixels keeps it while the SVG is unchanged
/// (CodeRabbit on #10776).
#[test]
fn an_internal_copy_after_an_ordinary_paste_survives_an_unchanged_svg() {
    let svg: SvgClip = Arc::new(Mutex::new(Ok(Some(CLIP_SVG.as_bytes().to_vec()))));
    let image: OsClip = Arc::new(Mutex::new(Some((2, 1, vec![200; 8]))));
    let mut app = app_with_svg_and_image(&svg, &image);
    app.run("file.new", json!({"width":24,"height":20})).unwrap();
    app.run("edit.paste", json!({})).unwrap();
    assert!(app.clip_external);
    copy_blue(&mut app);
    app.run("edit.paste", json!({"as":"pixels"})).unwrap();
    assert_eq!(app.session.clipboard.as_ref().unwrap().surface.rgba(0, 0), [0.0, 0.0, 1.0, 1.0]);
    assert!(!app.clip_external);
    // Right after the ordinary paste (no internal copy), Paste As still reaches the vectors.
    let mut app = app_with_svg_and_image(&svg, &image);
    app.run("file.new", json!({"width":24,"height":20})).unwrap();
    app.run("edit.paste", json!({})).unwrap();
    app.run("edit.paste", json!({"as":"path"})).unwrap();
    assert!(app.session.clipboard.as_ref().unwrap().svg.is_some());
}

/// Once the OS clipboard no longer holds the SVG, the same SVG copied again in another app is
/// new; while an SVG-only clipboard still holds it, the newer internal copy stays
/// (CodeRabbit on #10776).
#[test]
fn a_remembered_svg_is_forgotten_once_the_clipboard_no_longer_holds_it() {
    let svg: SvgClip = Arc::new(Mutex::new(Ok(Some(CLIP_SVG.as_bytes().to_vec()))));
    let image: OsClip = Arc::new(Mutex::new(None));
    let mut app = app_with_svg_and_image(&svg, &image);
    app.run("file.new", json!({"width":24,"height":20})).unwrap();
    app.run("edit.paste", json!({"as":"pixels"})).unwrap();
    copy_blue(&mut app);
    // SVG only, unchanged: the internal copy stays.
    app.run("edit.paste", json!({})).unwrap();
    app.run("edit.paste", json!({"as":"pixels"})).unwrap();
    assert_eq!(app.session.clipboard.as_ref().unwrap().surface.rgba(0, 0), [0.0, 0.0, 1.0, 1.0]);
    // Text copied elsewhere, then the same SVG again: it is imported.
    *svg.lock().unwrap() = Ok(None);
    app.run("edit.paste", json!({})).unwrap();
    assert_eq!(app.session.clipboard.as_ref().unwrap().surface.rgba(0, 0), [0.0, 0.0, 1.0, 1.0]);
    *svg.lock().unwrap() = Ok(Some(CLIP_SVG.as_bytes().to_vec()));
    app.run("edit.paste", json!({"as":"pixels"})).unwrap();
    assert!(app.session.clipboard.as_ref().unwrap().svg.is_some(), "the SVG copied again must be imported");
}

/// Paste As Pixels falls back to the bitmap when the SVG can't be read, and only fails when
/// neither can be (CodeRabbit on #10776).
#[test]
fn pixel_paste_reads_the_bitmap_when_the_svg_read_fails() {
    let svg: SvgClip = Arc::new(Mutex::new(Err("clipboard is busy".into())));
    let image: OsClip = Arc::new(Mutex::new(Some((2, 1, vec![255; 8]))));
    let mut app = app_with_svg_and_image(&svg, &image);
    app.run("file.new", json!({"width":24,"height":20})).unwrap();
    app.run("edit.paste", json!({"as":"pixels"})).unwrap();
    let state = app.session.active().unwrap();
    assert!(matches!(state.doc.layer(state.active_layer.unwrap()).unwrap().content, photocraft_doc::LayerContent::Raster(_)));
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let mut app = app_with_svg_and_image(&svg, &Arc::new(Mutex::new(None)));
    app.run("file.new", json!({"width":24,"height":20})).unwrap();
    assert!(app.run("edit.paste", json!({"as":"pixels"})).is_err());
}

/// An app whose OS clipboard setter stores the image in `os`.
fn app_mirroring_to(os: &OsClip) -> Box<PhotocraftApp> {
    let a = os.clone();
    let services = Services {
        clipboard_set_image: Some(Box::new(move |w: u32, h: u32, px: &[u8]| {
            *a.lock().unwrap() = Some((w, h, px.to_vec()));
            Ok(())
        })),
        ..Default::default()
    };
    PhotocraftApp::new(Session::new(), services)
}

/// A document too large to copy inline with everything selected, but quick to copy: a
/// transparent layer painted only at 0,0 – 8,4. Background jobs on, as in the desktop app.
fn large_copy_document(app: &mut PhotocraftApp) {
    // Comfortably past the engine's inline limit (a 4K UHD frame).
    app.session.execute("file.new", serde_json::json!({"width": 4000, "height": 3000})).unwrap();
    app.sync_views();
    app.session.execute("layer.new.layer", serde_json::json!({})).unwrap();
    app.session
        .edit("patch", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surf.write_region(photocraft_geom::Rect::new(0, 0, 8, 4), &[0.8, 0.2, 0.1, 1.0].repeat(8 * 4));
            Ok(())
        })
        .unwrap();
    app.run("select.all", serde_json::json!({})).unwrap();
    app.background_jobs = true;
}

/// Runs the app's per-frame polling until `done` or 10 s pass.
fn tick_until(app: &mut PhotocraftApp, mut done: impl FnMut(&PhotocraftApp) -> bool) {
    let ctx = egui::Context::default();
    let start = std::time::Instant::now();
    while !done(app) && start.elapsed() < std::time::Duration::from_secs(10) {
        crate::jobs_ui::tick(app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn nothing_reads_the_older_clip_while_a_copy_job_runs() {
    let os: OsClip = Arc::default();
    let mut app = app_mirroring_to(&os);
    large_copy_document(&mut app);
    // A small copy is done at once, as before copies could run as jobs.
    app.run("select.rect", serde_json::json!({"x": 0, "y": 0, "width": 2, "height": 2})).unwrap();
    let small = app.run("edit.copy", serde_json::json!({})).unwrap();
    assert_ne!(small.get("pending"), Some(&serde_json::Value::Bool(true)), "a small copy runs inline: {small}");
    assert_eq!(app.new_document_clipboard(), Some(craft::behavior::PixelSize::new(2, 2)));
    app.run("select.all", serde_json::json!({})).unwrap();
    let started = app.run("edit.copy", serde_json::json!({})).unwrap();
    assert_eq!(started.get("pending"), Some(&serde_json::Value::Bool(true)), "the large copy runs as a job: {started}");
    // File › New's Clipboard preset and Paste don't take the 2 × 2 clip it replaces.
    assert_eq!(app.new_document_clipboard(), None);
    assert!(app.ui.status.contains("still running"), "{}", app.ui.status);
    let e = app.run("edit.paste", serde_json::json!({})).unwrap_err();
    assert!(e.contains("still running"), "{e}");
    tick_until(&mut app, |app| !app.session.has_jobs());
    assert_eq!(app.new_document_clipboard(), Some(craft::behavior::PixelSize::new(8, 4)), "the landed clip");
}

#[test]
fn paste_during_a_background_export_takes_a_newer_external_image_and_keeps_it() {
    let os: OsClip = Arc::default();
    let (a, b) = (os.clone(), os.clone());
    let services = Services {
        clipboard_set_image: Some(Box::new(move |w: u32, h: u32, px: &[u8]| {
            *a.lock().unwrap() = Some((w, h, px.to_vec()));
            Ok(())
        })),
        clipboard_get_image: Some(Box::new(move || Ok(b.lock().unwrap().clone()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.session.execute("file.new", serde_json::json!({"width": 32, "height": 32})).unwrap();
    app.sync_views();
    app.run("select.rect", serde_json::json!({"x": 0, "y": 0, "width": 8, "height": 4})).unwrap();
    app.run("edit.copy", serde_json::json!({})).unwrap();
    // The next copy's conversion is still running when another app copies a 3 × 2 image.
    app.background_jobs = true;
    app.export_os_clipboard();
    assert!(app.os_clip_export.is_some());
    *os.lock().unwrap() = Some((3, 2, [255u8, 0, 0, 255].repeat(6)));
    app.run("edit.paste", serde_json::json!({})).unwrap();
    let st = app.session.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    assert_eq!(surf.content_bounds().width(), 3, "the newer external image was pasted");
    // The conversion that lands afterwards doesn't overwrite it.
    let ctx = egui::Context::default();
    for _ in 0..20 {
        app.poll_os_clipboard_export(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(os.lock().unwrap().as_ref().map(|(w, h, _)| (*w, *h)), Some((3, 2)), "the external image stays on the OS clipboard");
    // Text copied in another app while the next copy converts is newer too.
    app.run("select.all", serde_json::json!({})).unwrap();
    app.run("edit.copy", serde_json::json!({})).unwrap();
    assert!(app.os_clip_export.is_some());
    *os.lock().unwrap() = None;
    let _ = app.run("edit.paste", serde_json::json!({}));
    for _ in 0..20 {
        app.poll_os_clipboard_export(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(os.lock().unwrap().is_none(), "the text copied since stays on the OS clipboard");
}

#[test]
fn a_copy_run_as_a_job_reaches_the_os_clipboard_when_it_lands() {
    let os: OsClip = Arc::default();
    let mut app = app_mirroring_to(&os);
    large_copy_document(&mut app);
    let started = app.run("edit.copy", serde_json::json!({})).unwrap();
    assert_eq!(started.get("pending"), Some(&serde_json::Value::Bool(true)), "the copy runs as a job: {started}");
    assert!(os.lock().unwrap().is_none(), "nothing is mirrored before the copy lands");
    tick_until(&mut app, |_| os.lock().unwrap().is_some());
    let (w, h, px) = os.lock().unwrap().clone().expect("the landed copy reached the OS clipboard");
    assert_eq!((w, h, px.len()), (8, 4, 8 * 4 * 4));
}

#[test]
fn a_background_export_reaches_the_os_clipboard_and_one_runs_at_a_time() {
    let os: OsClip = Arc::default();
    let mut app = app_mirroring_to(&os);
    app.session.execute("file.new", serde_json::json!({"width": 32, "height": 32})).unwrap();
    app.sync_views();
    app.run("select.rect", serde_json::json!({"x": 0, "y": 0, "width": 8, "height": 4})).unwrap();
    app.run("edit.copy", serde_json::json!({})).unwrap();
    *os.lock().unwrap() = None;
    app.background_jobs = true;
    app.export_os_clipboard();
    assert!(app.os_clip_export.is_some(), "the conversion runs on a worker");
    // A second request while it runs waits for it instead of starting another worker.
    app.export_os_clipboard();
    assert!(app.os_clip_export_again);
    let ctx = egui::Context::default();
    let start = std::time::Instant::now();
    while (app.os_clip_export.is_some() || os.lock().unwrap().is_none()) && start.elapsed() < std::time::Duration::from_secs(10) {
        app.poll_os_clipboard_export(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(app.os_clip_export.is_none() && !app.os_clip_export_again, "nothing left pending");
    let (w, h, px) = os.lock().unwrap().clone().expect("the export reached the OS clipboard");
    assert_eq!((w, h, px.len()), (8, 4, 8 * 4 * 4));
}

/// A conversion restarted for a copy queued behind another keeps the copy's SVG baseline: Copy
/// never reads the OS clipboard (it is read only on an explicit paste), whether its mirror waits on
/// a worker, restarts behind another copy or Export Clipboard is off, and the copy leaves the
/// order unknown (review on #24323). The first Paste after such a copy remembers the SVG it finds as
/// older than the copy and asks nothing; SVG that differs from it, copied after that, asks.
#[test]
fn a_restarted_export_keeps_the_copy_time_svg_baseline() {
    let os: OsClip = Arc::default();
    let svg: SvgClip = Arc::new(Mutex::new(Ok(Some(CLIP_SVG.as_bytes().to_vec()))));
    let reads = Arc::<std::sync::atomic::AtomicUsize>::default();
    let (a, s, n) = (os.clone(), svg.clone(), reads.clone());
    let services = Services {
        clipboard_set_image: Some(Box::new(move |w: u32, h: u32, px: &[u8]| {
            *a.lock().unwrap() = Some((w, h, px.to_vec()));
            Ok(())
        })),
        clipboard_get_svg: Some(Box::new(move || {
            n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            s.lock().unwrap().clone()
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.session.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.sync_views();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 4})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
    app.background_jobs = true;
    // Copy A converts on a worker and copy B waits behind it.
    app.export_os_clipboard();
    app.export_os_clipboard();
    assert!(app.os_clip_export_again, "copy B waits for copy A's conversion");
    let ctx = egui::Context::default();
    let start = std::time::Instant::now();
    while app.os_clip_export_again && start.elapsed() < std::time::Duration::from_secs(10) {
        app.poll_os_clipboard_export(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!app.os_clip_export_again, "A landed and B's conversion restarted");
    app.session.edit_prefs(|prefs| prefs.general.export_clipboard = false);
    app.export_os_clipboard();
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0, "Copy doesn't read the OS clipboard");
    // The SVG there when Paste first looks is taken as older than the copy.
    assert!(!app.external_svg_on_clipboard(), "SVG of unknown age is not offered over the copy");
    assert!(!app.external_svg_on_clipboard(), "and it stays older");
    *svg.lock().unwrap() = Ok(Some(CLIP_SVG.replace("#e03020", "#2030e0").into_bytes()));
    assert!(app.external_svg_on_clipboard(), "SVG copied after that read is offered");
}

/// Copy doesn't read the OS clipboard, so a failing SVG read there changes nothing at copy time. The SVG
/// found at the first Paste after the copy may be older than it, so Paste keeps the copy, as it did before
/// it asked (CodeRabbit on #24323).
#[test]
fn an_svg_read_failure_at_copy_time_keeps_the_copy() {
    let svg: SvgClip = Arc::new(Mutex::new(Err("clipboard is busy".into())));
    let mut app = app_with_svg_and_image(&svg, &Arc::new(Mutex::new(None)));
    copy_blue(&mut app);
    *svg.lock().unwrap() = Ok(Some(CLIP_SVG.as_bytes().to_vec()));
    assert!(!app.external_svg_on_clipboard(), "SVG of unknown age is not offered over the copy");
    // After the next copy the first read again takes the SVG as older, and SVG another app copies after that is offered.
    copy_blue(&mut app);
    assert!(!app.external_svg_on_clipboard(), "the SVG there at the first Paste is older than the copy");
    *svg.lock().unwrap() = Ok(Some(CLIP_SVG.replace("#e03020", "#2030e0").into_bytes()));
    assert!(app.external_svg_on_clipboard(), "SVG copied after that read is offered");
}

/// A read that finds no SVG after an unmirrored copy shows that any SVG copied later is newer
/// than the copy: Paste offers it again (CodeRabbit on #24323).
#[test]
fn an_empty_svg_read_after_a_failed_one_offers_later_svg() {
    let svg: SvgClip = Arc::new(Mutex::new(Err("clipboard is busy".into())));
    let mut app = app_with_svg_and_image(&svg, &Arc::new(Mutex::new(None)));
    copy_blue(&mut app);
    *svg.lock().unwrap() = Ok(None);
    assert!(!app.external_svg_on_clipboard(), "no SVG is there to offer");
    *svg.lock().unwrap() = Ok(Some(CLIP_SVG.as_bytes().to_vec()));
    assert!(app.external_svg_on_clipboard(), "SVG copied after the empty read is offered");
}

/// A copy whose inline mirror to the OS clipboard fails leaves the SVG there older than the copy:
/// Paste keeps the copy rather than offering that SVG (CodeRabbit on #24323).
#[test]
fn a_failed_inline_mirror_keeps_the_copy_over_older_svg() {
    let ok = Arc::new(Mutex::new(true));
    let svg: SvgClip = Arc::new(Mutex::new(Ok(None)));
    let (o, s) = (ok.clone(), svg.clone());
    let services = Services {
        clipboard_set_image: Some(Box::new(move |_: u32, _: u32, _: &[u8]| if *o.lock().unwrap() { Ok(()) } else { Err("busy".into()) })),
        clipboard_get_svg: Some(Box::new(move || s.lock().unwrap().clone())),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.background_jobs = false;
    copy_blue(&mut app);
    assert!(!app.clip_unmirrored, "the first copy reached the OS clipboard");
    // Another app copies vector art X; then a copy in PhotoCraft fails to reach the OS clipboard.
    *svg.lock().unwrap() = Ok(Some(CLIP_SVG.as_bytes().to_vec()));
    *ok.lock().unwrap() = false;
    app.run("edit.copy", json!({})).unwrap();
    assert!(app.clip_unmirrored, "the second copy stayed off the OS clipboard");
    assert!(!app.external_svg_on_clipboard(), "X is older than the copy and is not offered");
}
