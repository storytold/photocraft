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
    let (write, read) = (os.clone(), os.clone());
    let services = Services {
        clipboard_set_image: Some(Box::new(move |w, h, bytes| {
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
        invoke(&mut app, purge).unwrap();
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
fn a_purge_leaves_another_applications_image_to_paste() {
    let theirs = Some((3, 2, [255u8, 0, 0, 255].repeat(6)));
    let paste_width = |app: &mut PhotocraftApp| {
        invoke(app, "edit.paste").unwrap();
        app.session.clipboard.as_ref().unwrap().bounds.width()
    };

    // Copied there after the purge: Paste is enabled once the window is back.
    let os = OsClipboard::default();
    let mut app = copied(&os);
    invoke(&mut app, "edit.purge.clipboard").unwrap();
    *os.lock().unwrap() = theirs.clone();
    window_was_away(&app);
    assert_eq!(paste_width(&mut app), 3);

    // Our own copy came back from there with one pixel changed.
    let mut app = copied(&os);
    invoke(&mut app, "edit.purge.clipboard").unwrap();
    os.lock().unwrap().as_mut().unwrap().2[4] ^= 0xff;
    window_was_away(&app);
    assert_eq!(paste_width(&mut app), 16);
    *os.lock().unwrap() = theirs.clone();
    assert_eq!(paste_width(&mut app), 3);

    // Already pasted from there, then purged: it stays on the OS clipboard and can be pasted again.
    invoke(&mut app, "edit.purge.clipboard").unwrap();
    assert_eq!(*os.lock().unwrap(), theirs);
    assert_eq!(enabled(&app), [true; 3]);
    assert_eq!(paste_width(&mut app), 3);

    // Older than a copy of ours that was not exported: only that one is purged.
    app.session.edit_prefs(|prefs| prefs.general.export_clipboard = false);
    app.run("select.all", json!({})).unwrap();
    app.run("edit.copyMerged", json!({})).unwrap();
    invoke(&mut app, "edit.purge.clipboard").unwrap();
    assert_eq!(paste_width(&mut app), 3);
}
