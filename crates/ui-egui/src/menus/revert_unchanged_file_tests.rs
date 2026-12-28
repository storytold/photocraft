//! #29981: File > Revert is greyed, and F12 quiet, while the document has no change to take back.

use serde_json::json;

use crate::PhotocraftApp;

/// A document that was just opened from a file.
fn app(folder: &tempfile::TempDir) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let path = folder.path().join("saved.png");
    std::fs::write(&path, photocraft_io::export(&app.session.active().unwrap().doc, "saved.png", &Default::default()).unwrap().bytes).unwrap();
    app.session.active_mut().unwrap().path = Some(path.to_string_lossy().into_owned());
    app
}

fn enabled(app: &PhotocraftApp) -> bool {
    super::is_enabled(app, "file.revert")
}

/// Presses the shortcut's command and returns the steps it added and what the status bar says.
fn press(app: &mut PhotocraftApp) -> (usize, String) {
    let ctx = app.ctx().clone();
    app.ui.status.clear();
    app.ui.status_error = false;
    let before = app.session.active().unwrap().history.past_len();
    crate::shortcut_dispatch::dispatch(app, &ctx, "file.revert");
    (app.session.active().unwrap().history.past_len() - before, app.ui.status.clone())
}

#[test]
fn revert_is_greyed_until_there_is_a_change_and_again_after_it() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = app(&folder);
    assert!(!enabled(&app), "unchanged");
    assert_eq!(press(&mut app), (0, String::new()), "the key is quiet");
    assert!(!app.ui.status_error);
    assert!(crate::shortcut_dispatch::disabled_reason(&app, "file.revert").contains("no changes"), "a script is told why");

    app.run("layer.new.layer", json!({})).unwrap();
    assert!(enabled(&app), "changed");
    app.run("edit.undo", json!({})).unwrap();
    assert!(enabled(&app), "undone back to the state of the file");
    app.run("edit.redo", json!({})).unwrap();
    // A recorded or scripted step still runs without a change.
    app.run("file.revert", json!({})).unwrap();
    assert!(!enabled(&app), "reverted");
    assert_eq!(press(&mut app), (0, String::new()), "the key is quiet after a Revert");
    let steps = |app: &PhotocraftApp| app.session.active().unwrap().history.past_len();
    let before = steps(&app);
    app.run("file.revert", json!({})).expect("a scripted Revert of an unchanged document");
    assert_eq!(steps(&app), before + 1);
    app.run("layer.new.layer", json!({})).unwrap();
    assert!(enabled(&app), "changed again");
}

#[test]
fn a_control_client_that_clicks_the_greyed_entry_is_told_why() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = app(&folder);
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"id": "file.revert"}));
    let crate::control::Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &request) else { panic!("expected an immediate reply") };
    assert_eq!(reply["errorCode"], "command_disabled", "{reply}");
    assert!(reply["reason"].as_str().unwrap().contains("no changes"), "{reply}");

    // The command itself, not the menu entry, still runs.
    let before = app.session.active().unwrap().history.past_len();
    let (request, _reply) = crate::control::ControlRequest::new("engine.execute", json!({"id": "file.revert"}));
    crate::control::handle(&mut app, &ctx, &request);
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
}

#[test]
fn a_changed_transform_box_can_be_reverted() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = app(&folder);
    let ctx = app.ctx().clone();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, layer| {
            doc.layer_mut(layer.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(2, 2, 6, 6), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let st = app.session.active_mut().unwrap();
    st.saved_revision = st.revision;
    super::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).unwrap();
    assert!(!enabled(&app), "an untouched box is no change");
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved((1.0, 0.0).into()));
    assert!(enabled(&app), "a moved box is one");
}

#[test]
fn a_file_that_is_gone_is_named() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = app(&folder);
    std::fs::remove_file(folder.path().join("saved.png")).unwrap();
    assert!(!enabled(&app));
    let status = press(&mut app).1;
    assert!(status.contains("saved.png") && !status.contains("no changes"), "{status}");
}

/// The path of a file that is gone is for the person at the desktop and for a client the policy lets revert.
#[test]
fn automation_that_may_not_revert_is_not_told_the_path() {
    let folder = tempfile::tempdir().unwrap();
    let mut app = app(&folder);
    std::fs::remove_file(folder.path().join("saved.png")).unwrap();
    let ctx = app.ctx().clone();
    for allowed in [true, false] {
        app.services.automation_command =
            Some(Box::new(move |id, _| if allowed || id != "file.revert" { Ok(()) } else { Err(photocraft_engine::EngineError::Other("denied".into())) }));
        for injected in [true, false] {
            app.automation_input = injected;
            let status = press(&mut app).1;
            assert_eq!(status.contains("saved.png"), allowed || !injected, "allowed {allowed}, injected {injected}: {status}");
        }
        app.automation_input = false;
        let (request, _reply) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"id": "file.revert"}));
        let crate::control::Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &request) else { panic!("expected an immediate reply") };
        assert_eq!(reply["reason"].as_str().unwrap().contains("saved.png"), allowed, "allowed {allowed}: {reply}");
    }
}

#[test]
fn a_document_that_was_never_saved_stays_greyed_and_says_why() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    for _ in 0..2 {
        assert!(!enabled(&app));
        assert!(press(&mut app).1.contains("never been saved"), "{}", app.ui.status);
        app.run("layer.new.layer", json!({})).unwrap();
    }
}
