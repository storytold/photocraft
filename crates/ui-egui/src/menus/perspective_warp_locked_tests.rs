//! #31110: Edit › Perspective Warp is greyed on a pixel layer with Lock all or Lock position, and
//! invoking it anyway opens no session and adds no History step. Lock transparent pixels stays
//! enabled and commits; Lock image pixels stays enabled too, and its commit fails while keeping the
//! session (planes and mode) open and showing the error. A session already open can still be
//! committed or cancelled.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};

const ID: &str = "edit.perspectiveWarp";

fn app_with_lock(lock: Option<Value>) -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 80, "background": "transparent"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 60, "height": 50})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#3366cc"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    if let Some(lock) = lock {
        app.run("layer.lockLayers", lock).unwrap();
    }
    app.sync_views();
    let id = app.session.active().unwrap().active_layer.unwrap().0;
    (app, id)
}

fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled
}

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &request) {
        Reply::Done(reply) if reply["ok"] == true => Ok(reply),
        Reply::Done(reply) => Err(reply["error"].as_str().unwrap_or_default().to_owned()),
        _ => panic!("expected an immediate reply to {method}"),
    }
}

fn listed(app: &mut PhotocraftApp, id: &str) -> bool {
    let list = control(app, "ui.menu.list", json!({})).unwrap();
    let rows = list["result"].as_array().unwrap();
    rows.iter().find(|row| row["id"] == id).unwrap_or_else(|| panic!("{id} is listed"))["enabled"].as_bool().unwrap()
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

const PLANES: fn() -> Value = || {
    json!([{
        "src": [[10.0, 10.0], [70.0, 10.0], [70.0, 60.0], [10.0, 60.0]],
        "dst": [[15.0, 12.0], [70.0, 10.0], [70.0, 60.0], [10.0, 60.0]]
    }])
};

#[test]
fn lock_all_and_lock_position_grey_the_entry_with_a_reason_and_open_no_session() {
    for lock in [json!({"all": true}), json!({"position": true})] {
        let (mut app, _) = app_with_lock(Some(lock.clone()));
        assert!(!enabled(&app, ID), "{lock}: greyed in the menu rows");
        assert!(!listed(&mut app, ID), "{lock}: disabled in ui.menu.list");
        let steps = history_len(&app);
        let error = control(&mut app, "ui.menu.invoke", json!({"id": ID})).expect_err("invoking it is refused");
        assert!(error.contains("locked"), "{lock}: the refusal says why: {error}");
        assert!(app.distort.perspective.is_none(), "{lock}: no session opened");
        assert_eq!(history_len(&app), steps, "{lock}: no History step");
    }
}

#[test]
fn lock_transparent_pixels_stays_enabled_and_commits() {
    let (mut app, _) = app_with_lock(Some(json!({"transparency": true})));
    assert!(enabled(&app, ID), "Lock transparent pixels keeps the entry enabled");
    assert!(listed(&mut app, ID));
    control(&mut app, "ui.menu.invoke", json!({"id": ID})).unwrap_or_else(|e| panic!("the session opens: {e}"));
    assert!(app.distort.perspective.is_some(), "the session opened");
    control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"planes": PLANES(), "mode": "warp"}}})).unwrap();
    control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"commit": true}}})).unwrap();
    assert!(app.distort.perspective.is_none(), "the commit closed the session");
}

#[test]
fn lock_image_pixels_stays_enabled_and_a_failed_commit_keeps_the_session_with_the_error() {
    let (mut app, _) = app_with_lock(Some(json!({"pixels": true})));
    assert!(enabled(&app, ID), "Lock image pixels keeps the entry enabled");
    assert!(listed(&mut app, ID));
    control(&mut app, "ui.menu.invoke", json!({"id": ID})).unwrap();
    control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"planes": PLANES(), "mode": "warp"}}})).unwrap();
    let before = app.distort.perspective.as_ref().expect("the session is open").describe();
    let steps = history_len(&app);
    let error = control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"commit": true}}})).expect_err("the refused commit is an error");
    assert!(error.contains("is locked"), "the error says why: {error}");
    // The engine refuses the locked layer; the session stays with its planes and mode, and the
    // status bar shows the reason.
    assert!(app.distort.perspective.is_some(), "the failed commit keeps the session open");
    let after = app.distort.perspective.as_ref().unwrap().describe();
    assert_eq!(after["planes"], before["planes"], "the planes are kept");
    assert_eq!(after["mode"], before["mode"], "the mode is kept");
    assert!(app.ui.status_error, "the error is shown in the status bar");
    assert!(app.ui.status.contains("is locked"), "the status says the layer is locked: {}", app.ui.status);
    assert_eq!(history_len(&app), steps, "the failed commit adds no History step");
}

#[test]
fn an_already_open_session_can_still_be_committed_or_cancelled_after_locking() {
    // Cancel an open session even when its layer is now Lock all (which greys new sessions).
    let (mut app, _) = app_with_lock(None);
    control(&mut app, "ui.menu.invoke", json!({"id": ID})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(enabled(&app, ID), "an open session keeps the entry enabled so it can still be committed or cancelled");
    control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"cancel": true}}})).unwrap_or_else(|e| panic!("the open session cancels: {e}"));
    assert!(app.distort.perspective.is_none(), "Cancel closed the session");

    // Commit an open session on a Lock position layer: the control call reaches the session (not
    // refused for a new one), the engine refuses the commit, and the session stays open.
    let (mut app, _) = app_with_lock(None);
    control(&mut app, "ui.menu.invoke", json!({"id": ID})).unwrap();
    control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"planes": PLANES(), "mode": "warp"}}})).unwrap();
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    let reply = control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"commit": true}}}));
    assert!(reply.is_err(), "the control call reaches the session and reports the refused commit: {reply:?}");
    assert!(app.distort.perspective.is_some(), "the failed commit keeps the open session");
    assert!(app.ui.status_error);
}

#[test]
fn lock_position_stays_enabled_with_one_colour_channel_targeted() {
    let (mut app, _) = app_with_lock(Some(json!({"position": true})));
    assert!(!enabled(&app, ID), "Lock position greys the entry on composite");
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    assert!(enabled(&app, ID), "the engine allows Lock position when one colour channel is targeted");
    assert!(listed(&mut app, ID));
    control(&mut app, "ui.menu.invoke", json!({"id": ID})).unwrap();
    control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"planes": PLANES(), "mode": "warp"}}})).unwrap();
    control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"commit": true}}})).expect("the commit succeeds");
    assert!(app.distort.perspective.is_none(), "the commit closed the session");
    assert!(!app.ui.status_error, "no error: {}", app.ui.status);

    let (mut app, _) = app_with_lock(Some(json!({"all": true})));
    app.run("channel.target", json!({"channel": "red"})).unwrap();
    assert!(!enabled(&app, ID), "Lock all still greys the entry with a colour channel targeted");
}

#[test]
fn the_background_layers_own_position_lock_adds_no_refusal() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    app.sync_views();
    let st = app.session.active().unwrap();
    let background = st.active_layer.and_then(|id| st.doc.layer(id)).expect("the Background is active");
    let layer = background.id.0;
    assert!(st.doc.is_background(background.id) && background.locks.position, "File › New leaves a Background with Lock position on");
    // The menu row stays greyed on the Background by its own rule (`background_blocks`), not by a lock.
    assert!(!enabled(&app, ID), "the Background greys the entry as before");
    // The lock rule adds no refusal of its own: the engine turns the Background into a normal layer first.
    assert!(super::refusal(&app, ID, &json!({})).is_none(), "the Background's own Lock position is not a reason to refuse");
    let steps = history_len(&app);
    control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"layer": layer, "planes": PLANES()}})).unwrap_or_else(|e| panic!("the warp commits: {e}"));
    assert!(history_len(&app) > steps, "the warp added a History step");
    assert!(!app.ui.status_error, "no error: {}", app.ui.status);

    // Lock all on the Background still refuses a new session. `layer.lockLayers` leaves the Background's locks
    // alone, so the lock is set on the layer directly.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    let background = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("lock", |doc, _| {
            doc.layer_mut(background).unwrap().locks.all = true;
            Ok(())
        })
        .unwrap();
    app.sync_views();
    assert!(super::refusal(&app, ID, &json!({})).is_some(), "Lock all on the Background still refuses a new session");
}

#[test]
fn an_explicit_colour_target_in_the_call_decides_the_position_lock_refusal() {
    let (app, _) = app_with_lock(Some(json!({"position": true})));
    assert!(super::refusal(&app, ID, &json!({})).is_some(), "composite: Lock position refuses a new session");
    assert!(super::refusal(&app, ID, &json!({"target": {"color": 0}})).is_none(), "the engine allows Lock position for a colour target in the call");

    let (app, _) = app_with_lock(Some(json!({"all": true})));
    assert!(super::refusal(&app, ID, &json!({"target": {"color": 0}})).is_some(), "Lock all refuses with a colour target in the call");
}

#[test]
fn a_failed_background_commit_restores_the_session() {
    let (mut app, _) = app_with_lock(Some(json!({"pixels": true})));
    app.background_jobs = true;
    control(&mut app, "ui.menu.invoke", json!({"id": ID})).unwrap();
    control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"planes": PLANES(), "mode": "warp"}}})).unwrap();
    let before = app.distort.perspective.as_ref().expect("the session is open").describe();
    let steps = history_len(&app);
    let started = control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"commit": true}}, "wait": false})).expect("the commit job starts");
    assert_eq!(started["result"]["pending"], json!(true), "the commit runs as a background job: {started}");
    assert!(app.distort.perspective.is_none(), "the open session ends while the commit job runs");
    let ctx = app.ctx().clone();
    let began = std::time::Instant::now();
    while app.distort.perspective.is_none() && began.elapsed() < std::time::Duration::from_secs(10) {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    crate::jobs_ui::tick(&mut app, &ctx);
    let after = app.distort.perspective.as_ref().expect("the failed background commit restores the session").describe();
    assert_eq!(after["planes"], before["planes"], "the planes are kept");
    assert_eq!(after["mode"], before["mode"], "the mode is kept");
    assert!(app.ui.status_error, "the error is shown in the status bar");
    assert!(app.ui.status.contains("is locked"), "the status says the layer is locked: {}", app.ui.status);
    assert_eq!(history_len(&app), steps, "the failed commit adds no History step");
}

#[test]
fn a_named_unlocked_layer_is_not_refused_when_the_active_layer_is_locked() {
    let (mut app, locked) = app_with_lock(Some(json!({"position": true})));
    app.run("layer.new.layer", json!({"name": "Target"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 60, "height": 50})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#cc6633"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.select", json!({"layer": locked})).unwrap();
    let st = app.session.active().unwrap();
    assert_eq!(st.active_layer, Some(photocraft_doc::LayerId(locked)));
    let target = st.doc.walk().into_iter().find(|(_, _, l)| l.name == "Target").map(|(_, _, l)| l.id).expect("Target exists");
    app.sync_views();
    let reply = control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"layer": target.0, "planes": PLANES()}}));
    assert!(reply.is_ok(), "the engine acts on the named unlocked layer: {reply:?}");
}

#[test]
fn a_failed_background_commit_does_not_reopen_beside_free_transform() {
    let (mut app, locked) = app_with_lock(Some(json!({"pixels": true})));
    app.run("layer.new.layer", json!({"name": "Other"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#339966"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.select", json!({"layer": locked})).unwrap();
    app.background_jobs = true;
    control(&mut app, "ui.menu.invoke", json!({"id": ID})).unwrap();
    control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"planes": PLANES(), "mode": "warp"}}})).unwrap();
    let started = control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"commit": true}}, "wait": false})).expect("the commit job starts");
    assert_eq!(started["result"]["pending"], json!(true));
    let job = app.distort.perspective_committing[0].job;
    assert!(app.session.cancel_job(job), "the commit is cancelled before its event is read");
    app.session.join_cancelled_jobs();
    let st = app.session.active().unwrap();
    let other = st.doc.walk().into_iter().find(|(_, _, l)| l.name == "Other").map(|(_, _, l)| l.id).expect("Other exists");
    app.run("layer.select", json!({"layer": other.0})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({})).expect("Free Transform opens after the job ends");
    assert!(app.ui.transform.is_some(), "Free Transform is open");
    crate::jobs_ui::tick(&mut app, &ctx);
    assert!(app.distort.perspective_committing.is_empty(), "the cancelled job's event was read");
    assert!(app.ui.transform.is_some(), "Free Transform is still open");
    assert!(app.distort.perspective.is_none(), "the cancelled commit does not reopen Perspective Warp over Free Transform");
}

#[test]
fn a_failed_background_commit_does_not_reopen_beside_puppet_warp() {
    let (mut app, locked) = app_with_lock(Some(json!({"pixels": true})));
    app.run("layer.new.layer", json!({"name": "Other"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#339966"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.select", json!({"layer": locked})).unwrap();
    app.background_jobs = true;
    control(&mut app, "ui.menu.invoke", json!({"id": ID})).unwrap();
    control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"planes": PLANES(), "mode": "warp"}}})).unwrap();
    let started = control(&mut app, "ui.menu.invoke", json!({"id": ID, "params": {"ui": {"commit": true}}, "wait": false})).expect("the commit job starts");
    assert_eq!(started["result"]["pending"], json!(true));
    let job = app.distort.perspective_committing[0].job;
    assert!(app.session.cancel_job(job), "the commit is cancelled before its event is read");
    app.session.join_cancelled_jobs();
    let st = app.session.active().unwrap();
    let other = st.doc.walk().into_iter().find(|(_, _, l)| l.name == "Other").map(|(_, _, l)| l.id).expect("Other exists");
    app.run("layer.select", json!({"layer": other.0})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.puppetWarp", json!({})).expect("Puppet Warp opens after the job ends");
    assert!(app.distort.puppet.is_some(), "Puppet Warp is open");
    crate::jobs_ui::tick(&mut app, &ctx);
    assert!(app.distort.perspective_committing.is_empty(), "the cancelled job's event was read");
    assert!(app.distort.puppet.is_some(), "Puppet Warp is still open");
    assert!(app.distort.perspective.is_none(), "the cancelled commit does not reopen Perspective Warp beside Puppet Warp");
}
