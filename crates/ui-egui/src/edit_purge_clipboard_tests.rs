//! #29695: after Edit › Purge › Clipboard or All, Paste does not bring our own copy back from the OS clipboard.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use photocraft_engine::Session;
use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
use serde_json::json;

use crate::{PhotocraftApp, Services};

type Image = (u32, u32, Vec<u8>);
type OsClipboard = Arc<Mutex<Option<Image>>>;

const PASTES: [&str; 3] = ["edit.paste", "edit.pasteSpecial.pasteInPlace", "file.newFromClipboard"];

/// A 16 × 32 copy in a 32 × 32 document, on `os` too.
fn copied(os: &OsClipboard) -> Box<PhotocraftApp> {
    copied_recording(os, &Arc::default())
}

/// [`copied`], noting the width of every image written to `os`.
fn copied_recording(os: &OsClipboard, writes: &Arc<Mutex<Vec<u32>>>) -> Box<PhotocraftApp> {
    let (write, read, writes) = (os.clone(), os.clone(), writes.clone());
    let services = Services {
        clipboard_set_image: Some(Box::new(move |w, h, bytes| {
            writes.lock().unwrap().push(w);
            *write.lock().unwrap() = Some((w, h, bytes.to_vec()));
            Ok(())
        })),
        clipboard_get_image: Some(Box::new(move || Ok(read.lock().unwrap().clone()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 32})).unwrap();
    app.run("edit.copy", json!({})).unwrap();
    app
}

fn invoke(app: &mut PhotocraftApp, id: &str) -> Result<serde_json::Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({}))
}

/// Runs purge `id` as OK in its question does (#29699).
fn run_purge(app: &mut PhotocraftApp, id: &str) {
    app.run(id, json!({})).unwrap();
}

fn enabled(app: &PhotocraftApp) -> [bool; 3] {
    PASTES.map(|id| crate::menus::is_enabled(app, id))
}

/// What the window coming back to the front does.
fn window_was_away(app: &PhotocraftApp) {
    crate::menus::clipboard_text_may_be_newer(app);
}

#[test]
fn a_purged_copy_is_not_pasted_back_from_the_os_clipboard() {
    for purge in ["edit.purge.clipboard", "edit.purge.all"] {
        let os = OsClipboard::default();
        let mut app = copied(&os);
        assert_eq!(enabled(&app), [true; 3]);
        run_purge(&mut app, purge);
        assert_eq!(enabled(&app), [false; 3], "{purge}");

        // Back from another application that copied nothing: the image there is still our purged one.
        window_was_away(&app);
        let before = app.session.active().unwrap().doc.clone();
        for id in PASTES {
            let refusal = app.run(id, json!({})).unwrap_err();
            assert!(refusal.contains("the clipboard is empty"), "{purge}, then {id}: {refusal}");
        }
        assert_eq!(app.new_document_clipboard(), None, "{purge}: New offers no clipboard size");
        assert_eq!(app.session.documents().len(), 1);
        assert_eq!(app.session.active().unwrap().doc, before);
        assert_eq!(enabled(&app), [false; 3], "{purge}: grey again once the paste found nothing newer");

        // Path components copied since paste in place.
        let square = json!({"closed": true, "knots": [[2, 2], [9, 2], [9, 9], [2, 9]]});
        app.run("path.set", json!({"name": "Saved", "path": {"subpaths": [square]}})).unwrap();
        app.run("path.copyComponents", json!({"name": "Saved", "subpaths": [0]})).unwrap();
        assert_eq!(enabled(&app), [true, true, false], "{purge}, then path components copied");

        // A script's purge runs on the session alone.
        app.run("edit.copy", json!({})).unwrap();
        app.session.execute(purge, json!({})).unwrap();
        assert!(app.run("edit.paste", json!({})).is_err(), "{purge} in a script");

        // The same pixels copied again are a new copy.
        app.run("edit.copy", json!({})).unwrap();
        assert_eq!(enabled(&app), [true; 3]);
        invoke(&mut app, "edit.paste").unwrap();
        assert!(app.session.active().unwrap().doc.layers.len() > before.layers.len());

        // A copy still being converted when the purge runs, here as an action's step, does not reach the OS clipboard.
        *os.lock().unwrap() = None;
        app.background_jobs = true;
        app.export_os_clipboard();
        assert!(app.os_clip_export.is_some());
        app.session.actions_mut().list.push(Action::new("Purge", vec![ActionStep::new(purge, json!({}))])).unwrap();
        let played = app.run("actions.play", json!({"action": "Purge"})).unwrap();
        assert!(played.get("failed").is_none(), "{played}");
        let ctx = egui::Context::default();
        for _ in 0..20 {
            app.poll_os_clipboard_export(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(os.lock().unwrap().is_none(), "{purge}");
        assert_eq!(enabled(&app), [false; 3], "{purge} while converting");
    }
}

#[test]
fn a_purge_does_not_read_back_the_copy_it_exported() {
    let reads = Arc::new(Mutex::new(0_usize));
    let counting_app = |os: &OsClipboard| {
        let (write, read, counted) = (os.clone(), os.clone(), reads.clone());
        let services = Services {
            clipboard_set_image: Some(Box::new(move |w, h, bytes| {
                *write.lock().unwrap() = Some((w, h, bytes.to_vec()));
                Ok(())
            })),
            clipboard_get_image: Some(Box::new(move || {
                *counted.lock().unwrap() += 1;
                Ok(read.lock().unwrap().clone())
            })),
            ..Default::default()
        };
        let mut app = PhotocraftApp::new(Session::new(), services);
        app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 32})).unwrap();
        app
    };

    let os = OsClipboard::default();
    let mut app = counting_app(&os);
    app.run("edit.copy", json!({})).unwrap();
    assert!(os.lock().unwrap().is_some(), "the copy is on the OS clipboard");
    run_purge(&mut app, "edit.purge.clipboard");
    assert_eq!(*reads.lock().unwrap(), 0, "the exported image stays where it is");
    assert_eq!(enabled(&app), [false; 3]);

    // Nothing of ours was exported: the OS clipboard is read to see whether another application's image is there.
    let os = OsClipboard::default();
    let mut app = counting_app(&os);
    app.session.edit_prefs(|prefs| prefs.general.export_clipboard = false);
    app.run("edit.copy", json!({})).unwrap();
    assert!(os.lock().unwrap().is_none());
    run_purge(&mut app, "edit.purge.clipboard");
    assert!(*reads.lock().unwrap() > 0);
    assert_eq!(enabled(&app), [false; 3]);
}

#[test]
fn a_script_files_purge_and_copy_replace_the_copy_being_converted() {
    for purge in ["edit.purge.clipboard", "edit.purge.all"] {
        let os = OsClipboard::default();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let mut app = copied_recording(&os, &writes);
        *os.lock().unwrap() = None;
        writes.lock().unwrap().clear();
        app.background_jobs = true;
        app.export_os_clipboard();
        assert!(app.os_clip_export.is_some());

        // The steps of a script file run on the session alone: the app is not told.
        app.session.execute(purge, json!({})).unwrap();
        app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        app.session.execute("edit.copy", json!({})).unwrap();

        let ctx = egui::Context::default();
        let start = std::time::Instant::now();
        while (app.os_clip_export.is_some() || os.lock().unwrap().is_none()) && start.elapsed() < Duration::from_secs(10) {
            app.poll_os_clipboard_export(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        let width = os.lock().unwrap().as_ref().map(|image| image.0);
        assert_eq!(width, Some(4), "{purge}: the script's copy, not the purged one, reaches the OS clipboard");
        assert_eq!(*writes.lock().unwrap(), [4], "{purge}: the purged copy was never written, not even before the script's");
    }
}

#[test]
fn a_paste_before_the_purge_keeps_the_copy_known_on_a_clipboard_that_premultiplies() {
    // The OS clipboard stores colours premultiplied, so semi-transparent straight bytes change.
    let os = OsClipboard::default();
    let (write, read) = (os.clone(), os.clone());
    let services = Services {
        clipboard_set_image: Some(Box::new(move |w, h, bytes| {
            let altered = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|px| {
                    let a = u32::from(px[3]);
                    let back = |c: u8| ((u32::from(c) * a + 127) / 255 * 255 + a / 2).checked_div(a).unwrap_or(0) as u8;
                    [back(px[0]), back(px[1]), back(px[2]), px[3]]
                })
                .collect();
            *write.lock().unwrap() = Some((w, h, altered));
            Ok(())
        })),
        clipboard_get_image: Some(Box::new(move || Ok(read.lock().unwrap().clone()))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let bytes = [200u8, 100, 50, 128].repeat(64);
    let bounds = photocraft_geom::Rect::new(0, 0, 8, 8);
    *app.session.clipboard = Some(photocraft_engine::edit_cmds::Clip {
        components: None,
        surface: photocraft_raster::Surface::from_interleaved(photocraft_color::PixelFormat::RGBA8, bounds, &bytes),
        bounds,
        layers: None,
        resolution: None,
        source: None,
        svg: None,
        board: None,
        canvas: None,
    });
    app.export_os_clipboard();
    assert_ne!(os.lock().unwrap().as_ref().unwrap().2[0], bytes[0], "the fake clipboard changes the sampled byte");

    invoke(&mut app, "edit.paste").unwrap();
    let (w, h, seen) = os.lock().unwrap().clone().unwrap();
    assert_eq!(app.os_clip_sig, Some(super::clip_signature(w, h, &seen)), "the next read stops at the signature");
    run_purge(&mut app, "edit.purge.clipboard");
    assert_eq!(enabled(&app), [false; 3]);
}

#[test]
fn a_purge_leaves_another_applications_image_to_paste() {
    let theirs = Some((3, 2, [255u8, 0, 0, 255].repeat(6)));
    let paste_width = |app: &mut PhotocraftApp| {
        invoke(app, "edit.paste").unwrap();
        app.session.clipboard.as_ref().unwrap().bounds.width()
    };

    // Copied there after the purge: Paste is enabled once the window is back.
    let os = OsClipboard::default();
    let mut app = copied(&os);
    run_purge(&mut app, "edit.purge.clipboard");
    let purged = os.lock().unwrap().clone();
    *os.lock().unwrap() = theirs.clone();
    window_was_away(&app);
    assert_eq!(paste_width(&mut app), 3);

    // The purged pixels put back from outside after that: they are on the OS clipboard now, so they paste.
    *os.lock().unwrap() = purged;
    window_was_away(&app);
    assert_eq!(paste_width(&mut app), 16);

    // Copied there after our copy and before the purge: it can be pasted at once, without leaving the window again.
    for purge in ["edit.purge.clipboard", "edit.purge.all"] {
        let mut app = copied(&os);
        *os.lock().unwrap() = theirs.clone();
        window_was_away(&app);
        run_purge(&mut app, purge);
        assert_eq!(enabled(&app), [true; 3], "{purge}");
        assert_eq!(paste_width(&mut app), 3, "{purge}");

        // The window was away, but nothing was copied there: our purged copy stays unpasteable.
        let mut app = copied(&os);
        window_was_away(&app);
        run_purge(&mut app, purge);
        assert_eq!(enabled(&app), [false; 3], "{purge}");
    }

    // Our own copy came back from there with one pixel changed.
    let mut app = copied(&os);
    run_purge(&mut app, "edit.purge.clipboard");
    os.lock().unwrap().as_mut().unwrap().2[4] ^= 0xff;
    window_was_away(&app);
    assert_eq!(paste_width(&mut app), 16);
    *os.lock().unwrap() = theirs.clone();
    assert_eq!(paste_width(&mut app), 3);

    // Already pasted from there, then purged: it stays on the OS clipboard and can be pasted again.
    run_purge(&mut app, "edit.purge.clipboard");
    assert_eq!(*os.lock().unwrap(), theirs);
    assert_eq!(enabled(&app), [true; 3]);
    assert_eq!(paste_width(&mut app), 3);

    // Older than a copy of ours that was not exported: only that one is purged.
    app.session.edit_prefs(|prefs| prefs.general.export_clipboard = false);
    app.run("select.all", json!({})).unwrap();
    app.run("edit.copyMerged", json!({})).unwrap();
    run_purge(&mut app, "edit.purge.clipboard");
    assert_eq!(paste_width(&mut app), 3);
}
