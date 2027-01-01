//! A double-click on a Perspective Warp smart filter re-opens it in Warp mode with its planes; commit updates that
//! filter in one History step and cancel changes nothing (#31112). The cases the issue did not measure keep what a
//! double-click did before: nothing opens and the document stays as it was.

use photocraft_doc::{LayerContent, LayerId, SmartFilter, SmartObject, SmartSource};
use serde_json::{Value, json};

use super::*;

const LAYOUT: [[f64; 2]; 4] = [[10.0, 10.0], [110.0, 10.0], [110.0, 70.0], [10.0, 70.0]];
/// The right edge moves in and shrinks, so the warped content no longer reaches x = 90.
const WARPED: [[f64; 2]; 4] = [[10.0, 10.0], [70.0, 25.0], [70.0, 55.0], [10.0, 70.0]];

fn planes() -> Value {
    json!([{"src": LAYOUT, "dst": WARPED}])
}

/// A 120×80 document with a filled smart object, before any filter.
fn smart_app() -> (Box<PhotocraftApp>, LayerId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 120, "height": 80, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Smart Object"})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 100, "height": 60})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#305080"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    let mut app = PhotocraftApp::new(s, Default::default());
    app.background_jobs = false;
    app.sync_views();
    (app, layer)
}

/// The smart object with a Perspective Warp recorded as `command`.
fn warped_app(command: &str) -> (Box<PhotocraftApp>, LayerId) {
    let (mut app, layer) = smart_app();
    app.session.execute(command, json!({"planes": planes(), "layer": layer.0})).unwrap();
    (app, layer)
}

fn smart(app: &PhotocraftApp, layer: LayerId) -> SmartObject {
    let Some(LayerContent::Smart(sm)) = app.session.active().unwrap().doc.layer(layer).map(|l| l.content.clone()) else { panic!("not a smart object") };
    sm
}

fn filters(app: &PhotocraftApp, layer: LayerId) -> Vec<SmartFilter> {
    smart(app, layer).smart_filters
}

fn past_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The Layers panel's double-click on filter row `index`.
fn double_click(app: &mut PhotocraftApp, layer: LayerId, index: usize) {
    let ctx = app.ctx().clone();
    let sm = smart(app, layer);
    crate::smart_ui::open_editor(app, &ctx, layer.0, &sm, index);
}

/// Drags the warped top-right pin from (70, 25) up to (70, 8): the edit the canvas's pin drag reports.
fn drag_pin_up(app: &mut PhotocraftApp) {
    let s = app.distort.perspective.as_mut().unwrap();
    let before = s.warp.planes().to_vec();
    let mut after = before.clone();
    after[0].target[1] = Point::new(70.0, 8.0);
    s.warp.apply(PerspectiveEdit::replace(&before, after, "Move Corner"));
}

#[test]
fn double_click_reopens_in_warp_mode_with_the_stored_planes() {
    for command in ["edit.perspectiveWarp", "layer.smartObjects.perspectiveWarp"] {
        let (mut app, layer) = warped_app(command);
        assert_eq!(filters(&app, layer)[0].command, command);
        double_click(&mut app, layer, 0);
        let s = app.distort.perspective.as_ref().unwrap_or_else(|| panic!("{command}: no session opened ({})", app.ui.status));
        assert_eq!(s.layer, layer, "{command}");
        let d = s.describe();
        assert_eq!(d["mode"], "warp", "{command}: opens in Warp mode");
        assert_eq!(d["planes"], planes(), "{command}: the stored layout and pins");
        // Layout shows the planes as they were laid out.
        control(&mut app, &json!({"mode": "layout"})).unwrap();
        let d = app.distort.perspective.as_ref().unwrap().describe();
        assert_eq!(d["mode"], "layout");
        assert_eq!(d["planes"][0]["src"], json!(LAYOUT), "{command}");
    }
}

#[test]
fn the_preview_starts_from_the_picture_below_the_filter() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    let warped = smart(&app, layer).cache.unwrap().content_bounds();
    assert!(warped.x1 <= 72, "the filter shrinks the content: {warped:?}");
    double_click(&mut app, layer, 0);
    let s = app.distort.perspective.as_ref().expect("a session");
    assert_eq!(s.bounds, Rect::new(10, 10, 110, 70), "the unwarped picture, not the filtered one");
}

#[test]
fn commit_updates_that_filter_in_one_step_and_keeps_its_blending() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    app.session.execute("layer.smartFilter.blendingOptions", json!({"layer": layer.0, "index": 0, "opacity": 0.5, "blend": "multiply"})).unwrap();
    let before = filters(&app, layer);
    let past = past_len(&app);
    double_click(&mut app, layer, 0);
    drag_pin_up(&mut app);
    commit(&mut app);
    assert!(app.distort.perspective.is_none());
    let after = filters(&app, layer);
    assert_eq!(after.len(), 1, "no second filter");
    assert_eq!(after[0].command, before[0].command);
    assert_eq!(after[0].params["planes"][0]["dst"][1], json!([70.0, 8.0]), "the moved pin");
    assert_eq!(after[0].params["planes"][0]["src"], json!(LAYOUT), "the layout stays");
    assert_eq!((after[0].blend, after[0].opacity, after[0].visible), (before[0].blend, before[0].opacity, before[0].visible));
    assert_eq!(past_len(&app), past + 1, "one History step");
    // The re-rendered content follows the pin: the top edge at x = 60 now starts higher.
    let cache = smart(&app, layer).cache.unwrap();
    assert!(cache.pixel(60, 20)[3] > 0.5, "the warp re-rendered with the new pin");
}

#[test]
fn commit_keeps_a_hidden_filter_hidden() {
    let (mut app, layer) = warped_app("edit.perspectiveWarp");
    app.session.execute("layer.smartFilter.setVisible", json!({"layer": layer.0, "index": 0, "visible": false})).unwrap();
    double_click(&mut app, layer, 0);
    drag_pin_up(&mut app);
    commit(&mut app);
    let after = filters(&app, layer);
    assert_eq!(after.len(), 1);
    assert!(!after[0].visible);
    assert_eq!(after[0].params["planes"][0]["dst"][1], json!([70.0, 8.0]));
}

#[test]
fn cancel_changes_nothing_and_adds_no_history_step() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    let before = filters(&app, layer);
    let past = past_len(&app);
    double_click(&mut app, layer, 0);
    assert!(app.distort.perspective.is_some(), "the filter re-opens");
    drag_pin_up(&mut app);
    control(&mut app, &json!({"cancel": true})).unwrap();
    assert!(app.distort.perspective.is_none());
    assert_eq!(filters(&app, layer), before);
    assert_eq!(past_len(&app), past);
}

/// A Perspective Warp read from a PSD file (`perspectiveWarpTransform`) re-opens with its planes, and commit keeps the
/// filter's PSD data so it is written back.
#[test]
fn a_filter_read_from_a_psd_reopens_and_keeps_its_psd_data() {
    use craft_psd::descriptor::{Descriptor, UnicodeString, Value as D};
    let pnts = |p: &[[f64; 2]; 4]| {
        let px = |v: f64| D::UnitFloat { unit: *b"#Pxl", value: v };
        D::List(p.iter().map(|q| D::Descriptor(Descriptor::new("Pnt ").with("Hrzn", px(q[0])).with("Vrtc", px(q[1])))).collect())
    };
    let quad = Descriptor::new("perspectiveWarpQuad").with("indices", D::List((0..4).map(D::Integer).collect()));
    let fltr = Descriptor::new("perspectiveWarpTransform")
        .with("vertices", pnts(&LAYOUT))
        .with("warpedVertices", pnts(&WARPED))
        .with("quads", D::List(vec![D::Descriptor(quad)]));
    let item = Descriptor::new("filterFX")
        .with("Nm  ", D::Text(UnicodeString::new_nul("Perspective Warp...")))
        .with("enab", D::Boolean(true))
        .with("hasoptions", D::Boolean(true))
        .with("Fltr", D::Descriptor(fltr))
        .with("filterID", D::Integer(708));
    let filter = photocraft_io::smart_map::filter_from_item(&item);
    assert_eq!(filter.command, "layer.smartObjects.perspectiveWarp");
    let psd_keys: Vec<String> = filter.params.as_object().unwrap().keys().filter(|k| *k != "planes").cloned().collect();
    assert!(!psd_keys.is_empty(), "the PSD filter keeps its own data: {}", filter.params);
    let (mut app, layer) = smart_app();
    app.session
        .edit("psd filter", |doc, _| {
            let mut l = doc.layer(layer).unwrap().clone();
            let LayerContent::Smart(sm) = &mut l.content else { panic!("smart") };
            sm.smart_filters.push(filter.clone());
            assert!(photocraft_engine::smart_cmds::refresh_layer(doc, &mut l).unwrap());
            *doc.layer_mut(layer).unwrap() = l;
            Ok(())
        })
        .unwrap();
    let past = past_len(&app);
    double_click(&mut app, layer, 0);
    let d = app.distort.perspective.as_ref().unwrap_or_else(|| panic!("no session opened ({})", app.ui.status)).describe();
    assert_eq!(d["mode"], "warp");
    assert_eq!(d["planes"], planes());
    drag_pin_up(&mut app);
    commit(&mut app);
    let after = filters(&app, layer);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].params["planes"][0]["dst"][1], json!([70.0, 8.0]));
    for k in &psd_keys {
        assert_eq!(after[0].params[k], filter.params[k], "{k} stays");
    }
    assert_eq!(past_len(&app), past + 1);
}

/// A filter whose smart object has lost its contents (a missing linked file) says why instead of doing nothing.
#[test]
fn a_filter_that_cannot_be_opened_says_why() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    app.session
        .edit("unlink", |doc, _| {
            let LayerContent::Smart(sm) = &mut doc.layer_mut(layer).unwrap().content else { panic!("smart") };
            sm.source = SmartSource::Linked { path: "/nonexistent/photocraft-31112/missing.png".into() };
            Ok(())
        })
        .unwrap();
    let before = filters(&app, layer);
    let past = past_len(&app);
    app.ui.status.clear();
    app.ui.status_error = false;
    double_click(&mut app, layer, 0);
    assert!(app.distort.perspective.is_none());
    assert!(app.ui.status_error, "the reason is shown as an error");
    assert!(app.ui.status.contains("Perspective Warp"), "{}", app.ui.status);
    assert_eq!(filters(&app, layer), before);
    assert_eq!(past_len(&app), past);
}

// ---- Not measured: each keeps what a double-click did before the reopen existed. These pass with and without it. ----

/// Not measured: other filters below and above. Opening and cancelling leaves the stack and History as they were.
#[test]
fn not_measured_other_filters_around_it_stay_as_they_were() {
    let (mut app, layer) = smart_app();
    app.session.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    app.session.execute("layer.smartObjects.perspectiveWarp", json!({"planes": planes(), "layer": layer.0})).unwrap();
    app.session.execute("filter.blur.boxBlur", json!({"radius": 3})).unwrap();
    let before = filters(&app, layer);
    assert_eq!(before.len(), 3);
    let past = past_len(&app);
    double_click(&mut app, layer, 1);
    let _ = control(&mut app, &json!({"cancel": true}));
    assert!(app.distort.perspective.is_none());
    assert_eq!(filters(&app, layer), before);
    assert_eq!(past_len(&app), past);
}

/// Not measured: a selection. Nothing opens and nothing changes, as before.
#[test]
fn not_measured_with_a_selection_nothing_opens() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap();
    let before = filters(&app, layer);
    let past = past_len(&app);
    double_click(&mut app, layer, 0);
    assert!(app.distort.perspective.is_none());
    assert_eq!(filters(&app, layer), before);
    assert_eq!(past_len(&app), past);
}

/// Not measured: a smart object moved after the warp. Opening and cancelling leaves it as it was.
#[test]
fn not_measured_a_moved_smart_object_stays_as_it_was() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    app.session.execute("layer.translate", json!({"dx": 6, "dy": 4})).unwrap();
    let before = smart(&app, layer);
    let past = past_len(&app);
    double_click(&mut app, layer, 0);
    let _ = control(&mut app, &json!({"cancel": true}));
    assert!(app.distort.perspective.is_none());
    let after = smart(&app, layer);
    assert_eq!((after.smart_filters, after.transform), (before.smart_filters, before.transform));
    assert_eq!(past_len(&app), past);
}

/// Not measured: removing all planes in the reopened session. Commit then runs nothing, as a commit with no planes
/// always has: the filter stays and History gains no step.
#[test]
fn not_measured_removing_all_planes_keeps_the_filter() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    let before = filters(&app, layer);
    let past = past_len(&app);
    double_click(&mut app, layer, 0);
    let _ = control(&mut app, &json!({"planes": []}));
    commit(&mut app);
    assert!(app.distort.perspective.is_none());
    assert_eq!(filters(&app, layer), before);
    assert_eq!(past_len(&app), past);
}

// ---- Review follow-ups (PR #33897) ----

/// Another warp: the right edge moves out and down, so it differs from `planes()`.
fn other_planes() -> Value {
    json!([{"src": LAYOUT, "dst": [[10.0, 10.0], [100.0, 20.0], [100.0, 60.0], [10.0, 70.0]]}])
}

/// Filters moved while the session is open: commit refuses instead of writing the edited planes over the other
/// Perspective Warp filter that now sits at the opened index.
#[test]
fn commit_refuses_when_the_filter_stack_changed_meanwhile() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    app.session.execute("layer.smartObjects.perspectiveWarp", json!({"planes": other_planes(), "layer": layer.0})).unwrap();
    assert_eq!(filters(&app, layer).len(), 2);
    double_click(&mut app, layer, 1);
    assert!(app.distort.perspective.is_some(), "the second filter re-opens ({})", app.ui.status);
    drag_pin_up(&mut app);
    app.session.execute("layer.smartFilter.move", json!({"layer": layer.0, "index": 1, "to": 0})).unwrap();
    let before = filters(&app, layer);
    let past = past_len(&app);
    app.ui.status_error = false;
    commit(&mut app);
    assert!(app.distort.perspective.is_none());
    assert_eq!(filters(&app, layer), before, "no filter is overwritten");
    assert_eq!(past_len(&app), past, "no History step");
    assert!(app.ui.status_error, "the refusal is shown as an error: {}", app.ui.status);
}

/// The same refusal through the control channel: the caller gets the error, not `{"committed": true}` (review on
/// #33897).
#[test]
fn a_refused_commit_through_the_control_channel_returns_the_error() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    app.session.execute("layer.smartObjects.perspectiveWarp", json!({"planes": other_planes(), "layer": layer.0})).unwrap();
    double_click(&mut app, layer, 1);
    assert!(app.distort.perspective.is_some(), "the second filter re-opens ({})", app.ui.status);
    drag_pin_up(&mut app);
    app.session.execute("layer.smartFilter.move", json!({"layer": layer.0, "index": 1, "to": 0})).unwrap();
    let before = filters(&app, layer);
    let past = past_len(&app);
    let r = control(&mut app, &json!({"commit": true}));
    assert!(r.is_err(), "the refusal reaches the caller: {r:?}");
    assert!(app.distort.perspective.is_none());
    assert_eq!(filters(&app, layer), before, "no filter is overwritten");
    assert_eq!(past_len(&app), past, "no History step");
}

/// With no planes left a commit through the control channel still runs nothing and succeeds, as before.
#[test]
fn an_empty_commit_through_the_control_channel_still_succeeds() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    let before = filters(&app, layer);
    let past = past_len(&app);
    double_click(&mut app, layer, 0);
    let _ = control(&mut app, &json!({"planes": []}));
    assert_eq!(control(&mut app, &json!({"commit": true})).unwrap(), json!({"committed": true}));
    assert_eq!(filters(&app, layer), before);
    assert_eq!(past_len(&app), past);
}

/// A double-click while a warp session is open keeps that session and its edits.
#[test]
fn reopen_is_refused_while_another_warp_is_open() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    double_click(&mut app, layer, 0);
    drag_pin_up(&mut app);
    let held = app.distort.perspective.as_ref().unwrap().describe();
    app.ui.status_error = false;
    double_click(&mut app, layer, 0);
    assert_eq!(app.distort.perspective.as_ref().map(PerspSession::describe), Some(held), "the open session and its edits stay");
    assert!(app.ui.status_error, "the refusal is shown as an error: {}", app.ui.status);
}

/// A double-click while a background job holds the document opens nothing, as the menu's Perspective Warp refuses.
#[test]
fn reopen_is_refused_while_a_job_runs_on_the_document() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    let gate = Arc::new(AtomicBool::new(false));
    let open = gate.clone();
    let started = app
        .session
        .start_job(
            "test.slow",
            json!({}),
            "Slow",
            true,
            move |job| {
                while !open.load(Ordering::Relaxed) {
                    job.check()?;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Ok(())
            },
            |_, ()| Ok(json!({})),
        )
        .unwrap();
    let photocraft_engine::jobs::Started::Job(job) = started else { panic!("ran inline") };
    app.ui.status_error = false;
    double_click(&mut app, layer, 0);
    let opened = app.distort.perspective.is_some();
    gate.store(true, Ordering::Relaxed);
    app.session.wait_job(job).unwrap();
    assert!(!opened, "nothing opens while the job runs");
    assert!(app.ui.status_error, "the refusal is shown as an error: {}", app.ui.status);
}

/// Planes reset onto their layout in a reopened session update the filter: the warp is removed, in one step.
#[test]
fn identity_planes_commit_to_a_reopened_filter() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    let past = past_len(&app);
    double_click(&mut app, layer, 0);
    control(&mut app, &json!({"planes": [{"src": LAYOUT, "dst": LAYOUT}]})).unwrap();
    commit(&mut app);
    assert!(app.distort.perspective.is_none());
    let after = filters(&app, layer);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].params["planes"][0]["dst"], json!(LAYOUT), "the filter's warp is reset");
    assert_eq!(past_len(&app), past + 1, "one History step");
}

/// A reopen after a failed one shows its hint as a normal message, not in the error tone.
#[test]
fn a_successful_reopen_clears_an_earlier_error() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap();
    double_click(&mut app, layer, 0);
    assert!(app.distort.perspective.is_none() && app.ui.status_error, "the selection refuses the first try");
    app.session.execute("select.deselect", json!({})).unwrap();
    double_click(&mut app, layer, 0);
    assert!(app.distort.perspective.is_some(), "{}", app.ui.status);
    assert!(!app.ui.status_error, "the hint is not an error: {}", app.ui.status);
}

/// With background jobs on, the control channel's commit of a reopened filter says the update is still running (the job
/// it started), so a client can wait for it; the filter takes the new pin once the job lands.
#[test]
fn a_commit_running_as_a_job_reports_the_job_on_the_control_channel() {
    let (mut app, layer) = warped_app("layer.smartObjects.perspectiveWarp");
    let ctx = app.ctx().clone();
    app.background_jobs = true;
    double_click(&mut app, layer, 0);
    drag_pin_up(&mut app);
    let reply = control(&mut app, &json!({"commit": true})).unwrap();
    assert_eq!(reply["committed"], json!(true), "{reply}");
    assert_eq!(reply["pending"], json!(true), "the update runs as a job: {reply}");
    assert!(reply["job"].as_u64().is_some(), "the job is named: {reply}");
    let started = std::time::Instant::now();
    while app.session.has_jobs() {
        crate::jobs_ui::tick(&mut app, &ctx);
        assert!(started.elapsed() < std::time::Duration::from_secs(60), "the update did not end");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(filters(&app, layer)[0].params["planes"][0]["dst"][1], json!([70.0, 8.0]), "the moved pin landed");
}
