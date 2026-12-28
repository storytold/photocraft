use super::*;
use craft::ui::dialog::DialogId;
use photocraft_engine::color_cmds::ColorExt;
use serde_json::{Map, Value, json};

/// The id of the dialog on top of the host's stack: the one a test just opened.
fn top_dialog(app: &PhotocraftApp) -> DialogId {
    app.framework.dialogs.stack().top().expect("a dialog is open")
}

/// The open parameter dialog.
fn hosted(app: &PhotocraftApp) -> &HostedParamDialog {
    app.framework.dialogs.get::<HostedParamDialog>().expect("a parameter dialog is open")
}

/// The open dialog's fields as the JSON map the filter helpers read.
fn fields(app: &PhotocraftApp) -> Map<String, Value> {
    let Value::Object(fields) = serde_json::to_value(hosted(app).fields()).expect("fields serialize") else { panic!("fields are an object") };
    fields
}

/// Opens the dialog of `command` and shows it once: a hosted form loads its values when it first shows.
fn open_filter(app: &mut PhotocraftApp, command: &str) {
    crate::filter_dialog::open(app, command).unwrap_or_else(|error| panic!("{command} has a dialog: {error:?}"));
    crate::dialogs::testing::show(app);
}

/// Sets `name` of the open dialog through the host, as a script or a click on its row does.
fn set_field(app: &mut PhotocraftApp, ctx: &egui::Context, name: &str, value: Value) {
    let id = top_dialog(app);
    app.framework.dialogs.set_json_field(ctx, id, name, value).unwrap_or_else(|error| panic!("the dialog takes {name}: {error}"));
}

/// Sets every field of `values` (an object) of the open dialog.
fn set_fields(app: &mut PhotocraftApp, ctx: &egui::Context, values: &Value) {
    for (name, value) in values.as_object().expect("an object of fields") {
        set_field(app, ctx, name, value.clone());
    }
}

/// A tile that fails to read and recovers changes the pixels without a new revision or new dialog values: the
/// preview is computed again, so it does not keep what it read during the error (`crate::scratch_reads`).
#[test]
fn the_preview_is_computed_again_after_a_scratch_read_error_transition() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    open_filter(&mut app, "filter.stylize.solarize");
    let ctx = app.ctx().clone();
    let result = |app: &PhotocraftApp| app.filter_preview.as_ref().and_then(|preview| preview.result.clone()).expect("a preview result");
    ensure_filter_preview(&mut app, 0, &ctx).expect("a preview");
    let before = result(&app);
    ensure_filter_preview(&mut app, 0, &ctx).expect("the same preview");
    assert!(std::sync::Arc::ptr_eq(&result(&app), &before), "nothing changed: the same result");
    let (revision, values) = (app.session.active().unwrap().revision, fields(&app));
    crate::scratch_reads::tests::simulate_read_error_transition();
    ensure_filter_preview(&mut app, 0, &ctx).expect("a preview");
    assert_eq!(app.session.active().unwrap().revision, revision);
    assert_eq!(fields(&app), values, "the dialog values did not change");
    assert!(!std::sync::Arc::ptr_eq(&result(&app), &before), "the preview is computed again");
}

/// #7490: the inline (web) preview path composites and uploads each changed preview once, as
/// the background worker does. It used to flatten and upload it twice and record it twice,
/// so the frame's refresh time counted the preview twice.
#[test]
fn inline_filter_preview_is_composited_and_recorded_once() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 320, "height": 240})).unwrap();
    open_filter(&mut app, "filter.stylize.solarize");
    app.perf.stage = Default::default();
    let ctx = app.ctx().clone();
    let (_, _, size) = ensure_filter_preview(&mut app, 0, &ctx).expect("a preview");
    assert_eq!(size, [320, 240]);
    assert_eq!(app.perf.last_refresh, "filter-preview");
    assert_eq!(app.perf.last_refresh_px, 320 * 240);
    assert_eq!(app.perf.stage.composite_ms + app.perf.stage.upload_ms, app.perf.composite_ms + app.perf.upload_ms, "one record per preview");
    // Unchanged request: nothing is recomputed or recorded again.
    ensure_filter_preview(&mut app, 0, &ctx).expect("the same preview");
    assert_eq!(app.perf.stage.composite_ms + app.perf.stage.upload_ms, app.perf.composite_ms + app.perf.upload_ms);
}

/// #6326: a filter's live preview is never coarser than the screen. On a document big enough
/// for a reduced proxy, the view at 100 % previews at full resolution, and only a view zoomed
/// out far enough uses the proxy. Through `ensure_filter_preview`, so the factor the canvas
/// actually requests is the one under test.
#[test]
fn filter_preview_at_100_percent_is_full_resolution() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 2400, "height": 2200})).unwrap();
    assert_eq!(crate::proxy::preview_factor(&app.session.active().unwrap().doc, true), 2, "big enough for a proxy");
    open_filter(&mut app, "filter.stylize.solarize");
    let ctx = app.ctx().clone();
    let preview_at = |app: &mut PhotocraftApp, zoom: f32| {
        app.ui.views.get_mut(0).expect("the new document's view").zoom = zoom;
        assert_eq!(app.current_zoom(), zoom);
        let (k, _, size) = ensure_filter_preview(app, 0, &ctx).expect("a preview");
        (k, size)
    };
    assert_eq!(preview_at(&mut app, 1.0), (1, [2400, 2200]), "100 %: every pixel");
    assert_eq!(preview_at(&mut app, 0.25), (2, [1200, 1100]), "zoomed out: the document's proxy");
    // Low Resolution Previews off: full resolution at any zoom, exactly as before #6326.
    app.run("prefs.set", json!({"path": "performance.lowResolutionPreviews", "value": false})).unwrap();
    assert_eq!(preview_at(&mut app, 0.25), (1, [2400, 2200]), "the preference still decides");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn every_filter_previews_off_the_ui_thread_and_a_newer_value_cancels_the_old() {
    // Dragging Gaussian Blur's radius to 1000 px froze the window: the preview ran inline in
    // the frame, and every slider step waited for the previous blur to finish.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.background_jobs = true;
    open_filter(&mut app, "filter.blur.gaussianBlur");
    let ctx = app.ctx().clone();
    let wait_for = |app: &mut PhotocraftApp, radius: f64| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.filter_preview.as_ref().is_none_or(|p| p.key.params["radius"].as_f64() != Some(radius)) {
            assert!(std::time::Instant::now() < deadline, "no preview for radius {radius}");
            ensure_filter_preview(app, 0, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    // The first frame hands the blur to the worker and returns.
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none());
    assert!(app.filter_preview_worker.busy(), "the preview computes on the worker");
    let first = fields(&app)["radius"].as_f64().unwrap();
    wait_for(&mut app, first);
    assert!(app.filter_preview.as_ref().unwrap().result.is_some());

    // A preview for old values occupies the worker until it is cancelled.
    let dialog = top_dialog(&app);
    let st = app.session.active().unwrap();
    let stale = crate::filter_dialog::FilterPreviewKey {
        doc: st.doc.id,
        revision: st.revision,
        sources: Vec::new(),
        dialog,
        open: app.framework.dialogs.open_serial(dialog).unwrap_or(0),
        active: st.active_layer,
        target: st.channel_view.target,
        command: "filter.blur.gaussianBlur".into(),
        params: json!({"radius": 999.0}),
        k: 1,
        tool_colors: (app.session.tools.foreground, app.session.tools.background),
        scratch: crate::scratch_reads::generation(),
    };
    let (told, cancelled) = std::sync::mpsc::channel();
    app.filter_preview_worker
        .start(stale, ctx.clone(), false, move |job| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !job.cancelled() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let _ = told.send(job.cancelled());
            crate::dialogs::filter_preview_worker::Computed { result: None, ms: 0.0, fast: false, pivot: None }
        })
        .unwrap();
    // The slider moves on and stops: once the value settles, the stale preview is cancelled
    // instead of being waited out.
    set_field(&mut app, &ctx, "radius", json!(12.0));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let was_cancelled = loop {
        ensure_filter_preview(&mut app, 0, &ctx);
        if let Ok(c) = cancelled.try_recv() {
            break c;
        }
        assert!(std::time::Instant::now() < deadline, "the stale preview was never cancelled");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert!(was_cancelled, "the stale preview stopped because it was cancelled, not by timing out");
    wait_for(&mut app, 12.0);
    assert!(app.filter_preview.as_ref().unwrap().result.is_some());
}

// Starts a worker job that computes a real preview for the dialog as it stands, but only
// finishes when the returned sender is signalled. Gating it here keeps these tests off the
// clock: `supersede` cancels a running job once the values have been still for SETTLE_MS, so a
// test that relies on a real blur beating a 150 ms timer is a test that fails on a loaded box.
#[cfg(not(target_arch = "wasm32"))]
fn gated_blur_preview(app: &mut PhotocraftApp, ctx: &egui::Context) -> (std::sync::mpsc::Sender<()>, f64) {
    let dialog = top_dialog(app);
    let st = app.session.active().expect("a document is active");
    let command = "filter.blur.gaussianBlur";
    let params = app.with_mask_target(command, crate::filter_dialog::params_of(&fields(app)));
    assert_eq!(
        crate::filter_dialog::preview_factor(command, &params, 1),
        1,
        "a 64x48 document previews at full resolution, and these tests rely on k staying 1"
    );
    let key = crate::filter_dialog::FilterPreviewKey {
        doc: st.doc.id,
        revision: st.revision,
        sources: Vec::new(),
        dialog,
        open: app.framework.dialogs.open_serial(dialog).unwrap_or(0),
        active: st.active_layer,
        target: st.channel_view.target,
        command: command.into(),
        params,
        k: 1,
        tool_colors: (app.session.tools.foreground, app.session.tools.background),
        scratch: crate::scratch_reads::generation(),
    };
    let doc = app.session.documents()[0].doc.clone();
    let documents: Vec<_> = app.session.documents().iter().map(|d| d.doc.clone()).collect();
    let radius = key.params["radius"].as_f64().expect("the dialog seeds a radius");
    let (release, wait) = std::sync::mpsc::channel::<()>();
    app.filter_preview_worker
        .start(key.clone(), ctx.clone(), false, move |_| {
            wait.recv_timeout(std::time::Duration::from_secs(60)).expect("the test releases the job");
            let result = crate::filter_dialog::preview_document_for_target(
                &doc,
                key.active,
                &key.command,
                &key.params,
                key.k,
                None,
                key.target,
                &documents,
                &Default::default(),
                Some(key.tool_colors),
            )
            .map(|d| {
                let buffer = photocraft_compose::flatten(&d);
                (std::sync::Arc::new(d), buffer)
            });
            crate::dialogs::filter_preview_worker::Computed { result, ms: 0.0, fast: false, pivot: None }
        })
        .expect("the worker starts");
    (release, radius)
}

// The worker hands its result to the channel only after `compute` returns, so a signal sent
// from inside `compute` would still race that send. These tests drive the canvas until the
// state they need appears instead of assuming a timing.
#[cfg(not(target_arch = "wasm32"))]
fn drive_until(app: &mut PhotocraftApp, ctx: &egui::Context, what: &str, done: impl Fn(&PhotocraftApp) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !done(app) {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
        ensure_filter_preview(app, 0, ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_held_preview_frame_stays_on_the_canvas_when_the_proxy_factor_changes() {
    // #10474: Minimum and Maximum take their proxy factor from the radius, so a radius drag across
    // a whole pixel changes `FilterPreviewKey::k`. The frame for the old factor stays on the
    // canvas, drawn at its own factor, until the one for the new factor lands.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 2400, "height": 2200})).unwrap();
    app.background_jobs = true;
    app.ui.views.get_mut(0).expect("the new document's view").zoom = 0.25;
    open_filter(&mut app, "filter.other.maximum");
    let ctx = app.ctx().clone();
    set_field(&mut app, &ctx, "radius", json!(6.0));
    drive_until(&mut app, &ctx, "the first frame", |a| a.filter_preview.as_ref().is_some_and(|p| p.result.is_some()));
    assert_eq!(app.filter_preview.as_ref().map(|p| p.key.k), Some(2), "6 px on a reduced document previews on the proxy");

    // 1.5 px previews at full resolution: a new request at a new factor, computed on the worker.
    set_field(&mut app, &ctx, "radius", json!(1.5));
    let (k, _, size) = ensure_filter_preview(&mut app, 0, &ctx).expect("the held frame stays on the canvas");
    assert_eq!((k, size), (2, [1200, 1100]), "drawn at its own factor");
    drive_until(&mut app, &ctx, "the full-resolution frame", |a| a.filter_preview.as_ref().is_some_and(|p| p.key.k == 1 && p.result.is_some()));
    let (k, _, size) = ensure_filter_preview(&mut app, 0, &ctx).expect("the new frame");
    assert_eq!((k, size), (1, [2400, 2200]));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn indexed_matte_preview_matches_commit_and_refreshes_tool_colors_inline_and_on_worker() {
    for background in [false, true] {
        for depth in [8, 16, 32] {
            for matte in ["foreground", "background"] {
                let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
                app.background_jobs = background;
                app.run("file.new", json!({"width": 64, "height": 48, "depth": depth, "background": "transparent"})).unwrap();
                app.run("edit.assignProfile", json!({"profile": "adobe-rgb-compat"})).unwrap();
                app.run("edit.colorSettings", json!({"workingRgb": "display-p3"})).unwrap();
                app.session
                    .edit("Translucent edge", |doc, active| {
                        let format = doc.pixel_format();
                        doc.layer_mut(active.unwrap())
                            .unwrap()
                            .surface_mut()
                            .unwrap()
                            .fill_rect(photocraft_geom::Rect::new(0, 0, 32, 48), &photocraft_raster::from_rgba(&format, [1.0, 0.0, 0.0, 0.5]));
                        Ok(())
                    })
                    .unwrap();
                let source = app.session.active().unwrap().doc.clone();
                let params = json!({"palette": "exact", "forced": "none", "dither": "none", "matte": matte});
                open_filter(&mut app, "image.mode.indexedColor");
                let ctx = app.ctx().clone();
                set_fields(&mut app, &ctx, &params);
                let mut previous = None;
                for (foreground, background_color) in [("#3366cc", "#cc6633"), ("#26bf59", "#bf26a6")] {
                    app.session.execute("tools.setColors", json!({"foreground": foreground, "background": background_color})).unwrap();
                    let colors = (app.session.tools.foreground, app.session.tools.background);
                    let shown = ensure_filter_preview(&mut app, 0, &ctx);
                    if background {
                        assert!(shown.is_none(), "old tool colors must not remain visible");
                    }
                    drive_until(&mut app, &ctx, "the current matte colors", |app| {
                        app.filter_preview.as_ref().is_some_and(|p| p.key.tool_colors == colors && p.result.is_some())
                    });
                    let preview = app.filter_preview.as_ref().unwrap().result.as_ref().unwrap();
                    let mut applied = photocraft_engine::Session::new();
                    applied.color_mut().settings = app.session.color().settings.clone();
                    applied.tools.foreground = colors.0;
                    applied.tools.background = colors.1;
                    applied.add_document((*source).clone(), None);
                    applied.execute("image.mode.indexedColor", params.clone()).unwrap();
                    let committed = &applied.active().unwrap().doc;
                    assert_eq!(preview.icc_profile, source.icc_profile);
                    assert_eq!(preview.color_table, committed.color_table);
                    let actual = preview.layers[0].surface().unwrap().read_region(preview.bounds());
                    let expected = committed.layers[0].surface().unwrap().read_region(committed.bounds());
                    assert_eq!(actual, expected, "{matte}, {depth}-bit, worker={background}");
                    if let Some(previous) = previous {
                        assert_ne!(actual, previous, "changing the selected tool color refreshes the pixels");
                    }
                    previous = Some(actual);
                    assert_eq!(app.session.active().unwrap().doc.mode, photocraft_doc::ColorMode::Rgb, "preview does not commit");
                }
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn cross_scale_indexed_matte_preview_rejects_old_tool_colors_from_cached_and_worker_results() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.background_jobs = true;
    app.run("file.new", json!({"width": 2400, "height": 2200, "depth": 8, "background": "transparent"})).unwrap();
    app.run("edit.assignProfile", json!({"profile": "adobe-rgb-compat"})).unwrap();
    app.run("edit.colorSettings", json!({"workingRgb": "display-p3"})).unwrap();
    app.session
        .edit("Translucent edge", |doc, active| {
            let format = doc.pixel_format();
            doc.layer_mut(active.unwrap())
                .unwrap()
                .surface_mut()
                .unwrap()
                .fill_rect(photocraft_geom::Rect::new(0, 0, 32, 48), &photocraft_raster::from_rgba(&format, [1.0, 0.0, 0.0, 0.5]));
            Ok(())
        })
        .unwrap();
    app.ui.views.get_mut(0).expect("the new document's view").zoom = 0.25;
    let params = json!({"palette": "exact", "forced": "none", "dither": "none", "matte": "foreground"});
    open_filter(&mut app, "image.mode.indexedColor");
    let ctx = app.ctx().clone();
    set_fields(&mut app, &ctx, &params);
    app.session.execute("tools.setColors", json!({"foreground": "#3366cc", "background": "#cc6633"})).unwrap();
    drive_until(&mut app, &ctx, "the first indexed preview", |a| a.filter_preview.as_ref().is_some_and(|p| p.result.is_some()));
    let old = app.filter_preview.as_ref().expect("the first preview").key.clone();
    assert_eq!(old.k, 2, "the zoomed-out large document uses the reduced preview");

    app.session.execute("tools.setColors", json!({"foreground": "#26bf59", "background": "#bf26a6"})).unwrap();
    app.ui.views.get_mut(0).expect("the new document's view").zoom = 1.0;
    let new_colors = (app.session.tools.foreground, app.session.tools.background);
    let new = crate::filter_dialog::FilterPreviewKey { k: 1, tool_colors: new_colors, ..old.clone() };
    assert_ne!(old.tool_colors, new.tool_colors);
    assert_ne!(old.k, new.k, "the cache and request use different preview factors");

    // Keep the current worker pending so the only possible frame is the cached old-color one.
    let (release_new, wait_new) = std::sync::mpsc::channel();
    app.filter_preview_worker
        .start(new.clone(), ctx.clone(), false, move |_| {
            wait_new.recv_timeout(std::time::Duration::from_secs(60)).expect("the test releases the job");
            crate::dialogs::filter_preview_worker::Computed { result: None, ms: 0.0, fast: false, pivot: None }
        })
        .expect("the worker starts");
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none(), "the cached old-color frame is not painted while the new worker runs");
    release_new.send(()).expect("released");
    drive_until(&mut app, &ctx, "the new worker to finish", |a| !a.filter_preview_worker.busy());
    assert_eq!(app.filter_preview.as_ref().expect("the current request").key, new);
    assert!(app.filter_preview.as_ref().unwrap().result.is_none());

    // Start an old-color worker while its request is current, then move the dialog to a new
    // cross-scale request before the old result lands. Its real preview must not replace the
    // current request through the loose worker-result gate.
    app.session.execute("tools.setColors", json!({"foreground": "#3366cc", "background": "#cc6633"})).unwrap();
    app.ui.views.get_mut(0).expect("the new document's view").zoom = 0.25;
    let old_worker = old.clone();
    let doc = app.session.documents()[0].doc.clone();
    let documents: Vec<_> = app.session.documents().iter().map(|d| d.doc.clone()).collect();
    let color = app.session.color().settings.clone();
    let (release_old, wait_old) = std::sync::mpsc::channel();
    app.filter_preview_worker
        .start(old_worker.clone(), ctx.clone(), false, move |_| {
            wait_old.recv_timeout(std::time::Duration::from_secs(60)).expect("the test releases the job");
            let result = crate::filter_dialog::preview_document_for_target(
                &doc,
                old_worker.active,
                &old_worker.command,
                &old_worker.params,
                old_worker.k,
                None,
                old_worker.target,
                &documents,
                &color,
                Some(old_worker.tool_colors),
            )
            .map(|doc| {
                let buffer = photocraft_compose::flatten(&doc);
                (std::sync::Arc::new(doc), buffer)
            });
            crate::dialogs::filter_preview_worker::Computed { result, ms: 0.0, fast: false, pivot: None }
        })
        .expect("the worker starts");
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none(), "the old cached request is not current");

    app.session.execute("tools.setColors", json!({"foreground": "#26bf59", "background": "#bf26a6"})).unwrap();
    app.ui.views.get_mut(0).expect("the new document's view").zoom = 1.0;
    set_field(&mut app, &ctx, "matte", json!("background"));
    let mut new_late = new.clone();
    new_late.params.as_object_mut().unwrap().insert("matte".into(), json!("background"));
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none(), "the current request has no result while the old worker runs");
    release_old.send(()).expect("released");
    drive_until(&mut app, &ctx, "the stale old-color worker to finish", |a| {
        if let Some(shown) = &a.filter_preview {
            assert_eq!(shown.key.tool_colors, new.tool_colors, "the stale old-color worker result was not painted");
            assert_ne!(shown.key.k, old.k, "the stale old-scale worker result was not painted");
        }
        a.filter_preview.as_ref().is_some_and(|p| p.key == new_late && p.result.is_some()) && !a.filter_preview_worker.busy()
    });
    assert_eq!(app.filter_preview.as_ref().expect("the current request").key, new_late);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn match_color_preview_rejects_cached_and_late_frames_from_an_old_source_layer_or_revision() {
    use crate::dialogs::filter_preview_worker::Computed;

    let command = "image.adjustments.matchColor";
    for change_layer in [true, false] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
        app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
        let red = app.session.active().unwrap().active_layer.unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#cc4422"})).unwrap();
        app.run("layer.new.layer", json!({"name": "Blue"})).unwrap();
        let blue = app.session.active().unwrap().active_layer.unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#2266cc"})).unwrap();
        assert!(app.session.set_active(0));
        open_filter(&mut app, command);
        let ctx = app.ctx().clone();
        set_fields(&mut app, &ctx, &json!({"source": "1", "sourceLayer": red}));
        assert!(ensure_filter_preview(&mut app, 0, &ctx).is_some(), "the first source preview reaches the canvas");
        let preview = app.filter_preview.as_ref().unwrap();
        let old = preview.key.clone();
        let doc = preview.result.as_ref().unwrap().clone();
        let mut slider = old.clone();
        slider.params["fade"] = json!(25.0);
        assert!(same_target(&app, &slider), "a slider on the same source layer keeps the last frame");

        app.background_jobs = true;
        let (release, wait) = std::sync::mpsc::channel();
        assert!(
            app.filter_preview_worker
                .start(old.clone(), ctx.clone(), false, move |_| {
                    wait.recv_timeout(std::time::Duration::from_secs(60)).expect("the test releases the job");
                    let buffer = photocraft_compose::flatten(&doc);
                    Computed { result: Some((doc, buffer)), ms: 0.0, fast: false, pivot: None }
                })
                .unwrap()
        );
        let current_layer = if change_layer {
            set_field(&mut app, &ctx, "sourceLayer", json!(blue));
            blue
        } else {
            assert!(app.session.set_active(1));
            app.session.select_layer(red).unwrap();
            app.session.execute("edit.fill", json!({"contents": "color", "color": "#448822"})).unwrap();
            assert!(app.session.set_active(0));
            red
        };
        let source = &app.session.documents()[1];
        let sources = vec![(source.doc.id, source.revision)];
        assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none(), "the cached old preview is not displayed");
        app.filter_preview = None;
        release.send(()).unwrap();
        drive_until(&mut app, &ctx, "a current Match Color preview", |app| {
            let Some(preview) = &app.filter_preview else { return false };
            assert_eq!(preview.key.params["sourceLayer"], json!(current_layer), "a late worker published the wrong layer");
            assert_eq!(preview.key.sources, sources, "a late worker published the wrong source revision");
            preview.result.is_some() && !app.filter_preview_worker.busy()
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_preview_computed_mid_drag_reaches_the_canvas_and_then_converges() {
    // A drag used to paint nothing at all: every completion was dropped for carrying stale
    // parameters, so the canvas only ever showed an effect once the pointer had come to rest.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.background_jobs = true;
    open_filter(&mut app, "filter.blur.gaussianBlur");
    let ctx = app.ctx().clone();
    let (release, first) = gated_blur_preview(&mut app, &ctx);

    // The pointer moves on before the frame lands.
    let moved = first + 4.0;
    set_field(&mut app, &ctx, "radius", json!(moved));
    // Publishing the first frame can start the next job in the same call. The
    // canvas check below polls again, so keep that job from replacing the frame.
    let (resume, wait) = std::sync::mpsc::channel();
    app.filter_preview_worker.wait_before_next_job = Some(wait);
    release.send(()).expect("released");
    app.filter_preview_worker.wait_for_result();
    ensure_filter_preview(&mut app, 0, &ctx);

    // The finished frame is painted even though the dialog has moved on.
    let shown = app.filter_preview.as_ref().expect("the mid-drag frame was published");
    assert_eq!(shown.key.params["radius"].as_f64(), Some(first), "the frame is the one the worker finished");
    assert!(shown.result.is_some());
    assert_eq!(fields(&app)["radius"].as_f64(), Some(moved), "the slider kept moving");
    // The display gate lets it through, so the canvas has something to draw: this is what
    // re-adding `params` to that gate would break.
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_some(), "the canvas draws the mid-drag frame");

    resume.send(()).expect("release the current preview");

    // And the preview still converges on the value the dialog holds. `fresh` has to stay an
    // exact match for that: relaxed, the canvas would believe it already had the current
    // request after the first frame of a drag and never compute again.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.filter_preview.as_ref().is_none_or(|p| p.key.params["radius"].as_f64() != Some(moved)) {
        assert!(std::time::Instant::now() < deadline, "the preview never converged on the current radius");
        ensure_filter_preview(&mut app, 0, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_mid_drag_frame_does_not_replace_a_frame_that_is_already_exact() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.background_jobs = true;
    open_filter(&mut app, "filter.blur.gaussianBlur");
    let ctx = app.ctx().clone();

    // A frame for the radius the dialog holds right now reaches the canvas. This also proves
    // the hand-built key is the one the canvas builds: it can only be published by the exact
    // arm, which requires `finished == request`.
    let (release, first) = gated_blur_preview(&mut app, &ctx);
    release.send(()).expect("released");
    drive_until(&mut app, &ctx, "the first frame", |a| a.filter_preview.is_some());
    assert_eq!(app.filter_preview.as_ref().expect("published").key.params["radius"].as_f64(), Some(first));

    // The slider moves away and a frame for the new radius is computed...
    let moved = first + 4.0;
    set_field(&mut app, &ctx, "radius", json!(moved));
    let (release_moved, _) = gated_blur_preview(&mut app, &ctx);
    // ...and back to `first` before that frame lands.
    set_field(&mut app, &ctx, "radius", json!(first));
    release_moved.send(()).expect("released");

    // The frame for `moved` arrives late. It belongs to this preview, but the frame on screen
    // is already exact for the dialog, so it must never be shown in place of it. Checked on
    // every pass: a wrong frame published and then overwritten before the loop ends would
    // otherwise never be seen.
    drive_until(&mut app, &ctx, "the late frame to arrive", |a| {
        if let Some(shown) = &a.filter_preview {
            assert_ne!(shown.key.params["radius"].as_f64(), Some(moved), "a late frame replaced an exact one");
        }
        !a.filter_preview_worker.busy()
    });
    let shown = app.filter_preview.as_ref().expect("a frame is on screen");
    assert_eq!(shown.key.params["radius"].as_f64(), Some(first), "a late frame replaced an exact one");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_mid_drag_empty_result_leaves_the_preview_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.background_jobs = true;
    open_filter(&mut app, "filter.blur.gaussianBlur");
    let ctx = app.ctx().clone();

    let (release, first) = gated_blur_preview(&mut app, &ctx);
    release.send(()).expect("released");
    drive_until(&mut app, &ctx, "the first frame", |a| a.filter_preview.is_some());
    assert!(app.filter_preview.as_ref().expect("published").result.is_some());

    // The slider moves and a job for the new radius is started, then the slider moves again
    // before that job lands: its result is stale by the time it arrives.
    let moved = first + 4.0;
    set_field(&mut app, &ctx, "radius", json!(moved));
    let dialog = top_dialog(&app);
    let st = app.session.active().expect("a document is active");
    let key = crate::filter_dialog::FilterPreviewKey {
        doc: st.doc.id,
        revision: st.revision,
        sources: Vec::new(),
        dialog,
        open: app.framework.dialogs.open_serial(dialog).unwrap_or(0),
        active: st.active_layer,
        target: st.channel_view.target,
        command: "filter.blur.gaussianBlur".into(),
        params: json!({"radius": moved}),
        k: 1,
        tool_colors: (app.session.tools.foreground, app.session.tools.background),
        scratch: crate::scratch_reads::generation(),
    };
    let (release_empty, wait) = std::sync::mpsc::channel::<()>();
    app.filter_preview_worker
        .start(key, ctx.clone(), false, move |_| {
            wait.recv_timeout(std::time::Duration::from_secs(60)).expect("released");
            crate::dialogs::filter_preview_worker::Computed { result: None, ms: 0.0, fast: false, pivot: None }
        })
        .expect("the worker starts");
    set_field(&mut app, &ctx, "radius", json!(moved + 4.0));
    release_empty.send(()).expect("released");

    // Storing an empty result here would drop the canvas back to the unfiltered layer for a
    // frame. The exact request may still store one; a stale one may not. Checked on every
    // pass, because the reopened preview that follows would otherwise repair the symptom.
    drive_until(&mut app, &ctx, "the empty frame to arrive", |a| {
        if let Some(shown) = &a.filter_preview {
            assert!(shown.result.is_some(), "an empty mid-drag result blanked the canvas");
        }
        !a.filter_preview_worker.busy()
    });
    assert!(app.filter_preview.as_ref().expect("a preview is still shown").result.is_some(), "an empty mid-drag result blanked the canvas");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_reopened_dialog_never_paints_the_previous_dialogs_preview() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.background_jobs = true;
    open_filter(&mut app, "filter.blur.gaussianBlur");
    let ctx = app.ctx().clone();
    let first_dialog = top_dialog(&app);
    let first_open = app.framework.dialogs.open_serial(first_dialog);
    let (release, _) = gated_blur_preview(&mut app, &ctx);

    // Close that dialog and open another one for the same layer and the same command. Only the
    // dialog id differs, which is exactly what the preview session has to notice.
    assert!(app.framework.dialogs.cancel_by_id(&ctx, first_dialog), "the first dialog closes");
    open_filter(&mut app, "filter.blur.gaussianBlur");
    let second_dialog = top_dialog(&app);
    let (first_open, second_open) =
        (first_open.expect("the first dialog was open"), app.framework.dialogs.open_serial(second_dialog).expect("the second dialog is open"));
    assert_ne!(second_open, first_open, "a reopened dialog is a new open, though its id repeats");
    release.send(()).expect("released");

    // The first dialog's frame arrives late and must not be painted under the second one.
    // `discard_closed` usually reclaims it a frame earlier, which is why this drives the gate
    // directly: the id check is the part that has to hold when that cleanup misses. The
    // invariant is checked on every pass, not only at the end, because a wrongly published
    // frame can still be replaced by the reopened dialog's own preview before we stop.
    drive_until(&mut app, &ctx, "the first dialog's frame to arrive", |a| {
        if let Some(preview) = &a.filter_preview {
            assert_ne!(preview.key.open, first_open, "a reopened dialog painted the previous dialog's preview");
        }
        !a.filter_preview_worker.busy()
    });
}

/// A preview belongs to what the command addresses: another document, layer or mask in the parameters is another
/// session, while a slider on the same target keeps the session's last frame.
#[test]
fn an_addressed_layer_or_mask_is_its_own_preview_session() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    open_filter(&mut app, "filter.blur.gaussianBlur");
    let ctx = app.ctx().clone();
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_some(), "the preview reaches the canvas");
    let key = app.filter_preview.as_ref().unwrap().key.clone();
    let mut slider = key.clone();
    slider.params["radius"] = json!(9.0);
    assert!(same_target(&app, &slider), "a slider keeps the session");
    for (name, value) in [("target", json!("mask")), ("layer", json!(7)), ("document", json!(1))] {
        let mut other = key.clone();
        other.params[name] = value;
        assert!(!same_target(&app, &other), "another {name} is another session");
    }
}

/// #14346: legacy Brightness/Contrast pivots at the mean luma of the pixels it adjusts, so its
/// preview, the worker's too, takes a pivot measured once at full size and draws on the proxy, but
/// only when the command edits the layer's pixels. An alpha channel (or the Quick Mask) keeps the
/// fixed pivot and needs no measurement; a vector-mask target, which the engine routes to the
/// pixels, gets the measured pivot.
#[test]
fn legacy_brightness_contrast_previews_at_full_size_only_where_it_pivots_at_the_mean() {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let case = |legacy: bool, target: Option<ChannelTarget>, more: &[usize], mean_pivot: bool| {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 2400, "height": 2200})).unwrap();
        if let Some(target) = target {
            if matches!(target, ChannelTarget::Alpha(_)) {
                app.session.execute("select.all", json!({})).unwrap();
                app.session.execute("select.saveSelection", json!({})).unwrap();
            }
            let view = &mut app.session.active_mut().expect("a document").channel_view;
            view.target = target;
            view.selected_colors = more.to_vec();
        }
        let id = crate::adjust_dialog::open(&mut app, "image.adjustments.brightnessContrast").unwrap();
        let mut params = crate::adjust_dialog::open_params(&app).unwrap();
        params.as_object_mut().unwrap().extend(json!({"legacy": legacy, "contrast": 40}).as_object().unwrap().clone());
        assert!(crate::adjust_dialog::apply_params(&mut app, id, &params));
        app.ui.views.get_mut(0).expect("the new document's view").zoom = 0.25;
        let ctx = app.ctx().clone();
        let st = app.session.active().unwrap();
        let direct = direct_filter_preview_factor(&app, &st.doc, "image.adjustments.brightnessContrast", &params);
        let (k, _, _) = ensure_filter_preview(&mut app, 0, &ctx).expect("a preview");
        assert_eq!(k, direct, "inline previews retain the document's proxy");
        assert_eq!(app.mean_pivot.is_some(), mean_pivot, "only eligible targets need a full-size measurement: {target:?}, {more:?}");
        assert!(direct > 1, "big enough for a proxy");
        #[cfg(not(target_arch = "wasm32"))]
        {
            app.filter_preview = None;
            app.background_jobs = true;
            drive_until(&mut app, &ctx, "the worker preview", |a| a.filter_preview.is_some());
            let (k, _, _) = ensure_filter_preview(&mut app, 0, &ctx).expect("a worker preview");
            assert_eq!(k, direct, "the worker keeps the proxy too: {target:?}, {more:?}, legacy={legacy}");
        }
    };
    case(true, None, &[], true);
    case(true, Some(ChannelTarget::VectorMask), &[], true);
    case(true, Some(ChannelTarget::Alpha(0)), &[], false);
    for more in [&[][..], &[1][..]] {
        case(true, Some(ChannelTarget::Color(0)), more, false);
    }
    case(false, None, &[], false);
}

#[test]
fn legacy_mean_preview_uses_the_recorded_layer_when_another_layer_is_active() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 2400, "height": 2200, "background": "white"})).unwrap();
    let raster = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.duplicate", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let st = app.session.active().unwrap();
    let active = st.active_layer.unwrap();
    assert_ne!(active, raster);
    assert!(matches!(&st.doc.layer(active).unwrap().content, LayerContent::Smart(smart) if smart.cache.is_some()));
    let command = "image.adjustments.brightnessContrast";
    let params = json!({"layer": raster.0, "legacy": true, "contrast": 40});
    crate::adjust_dialog::open_with_params(&mut app, command, &params).expect("the recorded raster layer can be adjusted");
    app.ui.views.get_mut(0).unwrap().zoom = 0.25;
    let ctx = app.ctx().clone();
    assert!(direct_filter_preview_factor(&app, &app.session.active().unwrap().doc, command, &params) > 1);
    let (k, _, _) = ensure_filter_preview(&mut app, 0, &ctx).expect("the named raster gets a preview");
    assert!(k > 1, "the inline preview uses the proxy");
    assert!(app.mean_pivot.as_ref().is_some_and(|(_, pivot)| pivot.is_some()), "the named raster supplies its exact mean");
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.filter_preview = None;
        app.background_jobs = true;
        drive_until(&mut app, &ctx, "the named raster preview", |a| a.filter_preview.is_some());
        let (k, _, _) = ensure_filter_preview(&mut app, 0, &ctx).expect("the named raster gets a worker preview");
        assert!(k > 1, "the worker previews the named raster on the proxy with the cached pivot");
    }
}

/// A 2400 x 2200 white document with legacy Brightness/Contrast open at 25 % zoom, where its preview runs on the
/// proxy and needs the pivot of the full-size pixels, on the desktop background worker.
#[cfg(not(target_arch = "wasm32"))]
fn desktop_legacy_bc_dialog() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 2400, "height": 2200, "background": "white"})).unwrap();
    crate::adjust_dialog::open_with_params(&mut app, "image.adjustments.brightnessContrast", &legacy_bc(0, 40)).unwrap();
    app.ui.views.get_mut(0).expect("the new document's view").zoom = 0.25;
    app.background_jobs = true;
    let ctx = app.ctx().clone();
    (Box::new(app), ctx)
}

/// #21590: the desktop preview of legacy Brightness/Contrast does not measure the full-size pivot on the UI thread.
/// The first frame only hands the preview to the worker, which measures the pivot from its copy of the document and
/// caches it with the frame; the next request finds it cached and starts nothing.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_desktop_worker_measures_the_legacy_pivot_and_caches_it() {
    let (mut app, ctx) = desktop_legacy_bc_dialog();
    let expected = photocraft_engine::adjust_cmds::legacy_contrast_pivot_at_full_size(&app.session, &legacy_bc(0, 40));
    assert_eq!(expected, Some(1.0), "the white page has no darker pixels: its mean is white");
    assert!(app.mean_pivot.is_none());

    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none(), "the first frame hands the preview to the worker");
    assert!(app.filter_preview_worker.busy(), "the worker runs the preview");
    assert!(app.mean_pivot.is_none(), "the UI thread did not measure the full-size pivot");

    drive_until(&mut app, &ctx, "the worker preview", |a| a.filter_preview.as_ref().is_some_and(|p| p.result.is_some()));
    let (cached, pivot) = app.mean_pivot.clone().expect("the worker's measurement is cached");
    assert_eq!(pivot, expected, "the worker measures what the command measures");
    let shown = app.filter_preview.as_ref().expect("a preview").key.params.get(crate::filter_dialog::LEGACY_PIVOT_PARAM).and_then(Value::as_f64);
    assert_eq!(shown.map(|p| p as f32), expected, "the frame is keyed by the pivot it was drawn with");

    let (k, _, _) = ensure_filter_preview(&mut app, 0, &ctx).expect("the same request shows its preview");
    assert!(k > 1, "the preview stays on the proxy");
    assert!(!app.filter_preview_worker.busy(), "the cached pivot starts no second preview");
    assert_eq!(app.mean_pivot, Some((cached, pivot)), "nothing measured again");
}

/// #21590: a worker preview whose pivot measurement is cancelled drops its result, so nothing is cached under it and
/// the next request measures again.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_cancelled_desktop_pivot_measurement_is_not_cached() {
    let (mut app, ctx) = desktop_legacy_bc_dialog();
    let (release, wait) = std::sync::mpsc::channel::<()>();
    app.filter_preview_worker.wait_before_next_job = Some(wait);
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none());
    assert!(app.filter_preview_worker.busy());
    app.filter_preview_worker.cancel_and_poll();
    release.send(()).unwrap();
    app.filter_preview_worker.wait_for_result();
    assert!(app.filter_preview_worker.poll().is_none(), "a cancelled preview's result is dropped");
    assert!(!app.filter_preview_worker.busy());
    assert!(app.mean_pivot.is_none(), "a cancelled measurement is not cached");
}

/// #21590: a Brightness/Contrast change while the first full-size measurement runs (a cold slider) does not measure
/// again. The measurement is keyed by everything but Brightness and Contrast, so it serves the newer values: the
/// newer request is previewed on the cached pivot and starts nothing further.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_cold_slider_change_measures_the_legacy_pivot_once() {
    let (mut app, ctx) = desktop_legacy_bc_dialog();
    let (release, wait) = std::sync::mpsc::channel::<()>();
    app.filter_preview_worker.wait_before_next_job = Some(wait);
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none(), "the first request starts its measurement");
    assert!(app.filter_preview_worker.busy());

    let id = top_dialog(&app);
    assert!(crate::adjust_dialog::apply_params(&mut app, id, &legacy_bc(0, 60)), "the dialog takes the new contrast");
    // No request is asked for until the first job has finished: the settle window cannot cancel that measurement.
    release.send(()).unwrap();
    app.filter_preview_worker.wait_for_result();
    drive_until(&mut app, &ctx, "the preview of the new contrast", |a| {
        a.filter_preview.as_ref().is_some_and(|p| p.result.is_some() && p.key.params.get("contrast").and_then(Value::as_f64) == Some(60.0))
    });

    assert_eq!(app.filter_preview_worker.reduction_count(), 1, "one full-size measurement serves both values");
    let expected = photocraft_engine::adjust_cmds::legacy_contrast_pivot_at_full_size(&app.session, &legacy_bc(0, 60));
    assert_eq!(app.mean_pivot.as_ref().map(|(_, pivot)| *pivot), Some(expected), "the pivot is cached");
    let shown = app.filter_preview.as_ref().expect("a preview").key.params.get(crate::filter_dialog::LEGACY_PIVOT_PARAM).and_then(Value::as_f64);
    assert_eq!(shown.map(|p| p as f32), expected, "the frame is keyed by the pivot it was drawn with");

    let (k, _, _) = ensure_filter_preview(&mut app, 0, &ctx).expect("the same request shows its preview");
    assert!(k > 1, "the preview stays on the proxy");
    assert!(!app.filter_preview_worker.busy(), "the cached pivot starts no further preview");
    assert_eq!(app.filter_preview_worker.reduction_count(), 1, "nothing measured again");
}

/// #21590: a selection change while the first measurement runs makes that measurement obsolete. It finishes, but is
/// neither cached nor shown; the current selection is measured under its own key instead.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_obsolete_desktop_pivot_is_neither_cached_nor_shown() {
    let (mut app, ctx) = desktop_legacy_bc_dialog();
    let (release, wait) = std::sync::mpsc::channel::<()>();
    app.filter_preview_worker.wait_before_next_job = Some(wait);
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none(), "the first request starts its measurement");

    app.session.execute("select.rect", json!({"x": 100, "y": 0, "width": 1200, "height": 1100})).unwrap();
    release.send(()).unwrap();
    app.filter_preview_worker.wait_for_result();
    // The first ensure after the change is the first to see the new request, so the settle window cannot cancel the
    // obsolete job: what follows is the disposition of its result, not its cancellation.
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none());
    assert!(app.mean_pivot.is_none(), "the obsolete measurement is not cached");
    assert!(app.filter_preview.as_ref().and_then(|p| p.result.as_ref()).is_none(), "nor shown");
    assert!(app.filter_preview_worker.busy(), "the current selection is measured under its own key");

    drive_until(&mut app, &ctx, "the preview of the current selection", |a| a.filter_preview.as_ref().is_some_and(|p| p.result.is_some()));
    let expected = photocraft_engine::adjust_cmds::legacy_contrast_pivot_at_full_size(&app.session, &legacy_bc(0, 40));
    assert_eq!(app.mean_pivot.as_ref().map(|(_, pivot)| *pivot), Some(expected), "the current selection's pivot is cached");
    assert_eq!(app.filter_preview_worker.reduction_count(), 2, "one measurement per selection, none repeated");
}

/// #21590: a cold desktop measurement of partly transparent, nonuniform pixels under a partial selection pivots where
/// OK does: at the full-size mean of the selected pixels, not at the proxy's.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_cold_desktop_pivot_matches_ok_for_partial_alpha_under_a_partial_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 2400, "height": 2200, "background": "white"})).unwrap();
    app.session
        .edit("varied", |doc, active| {
            let surf = doc.layer_mut(active.expect("a layer")).expect("the layer").surface_mut().expect("pixels");
            for (rect, rgba) in [
                (photocraft_geom::Rect::new(0, 0, 1200, 1100), [0.1_f32, 0.2, 0.3, 1.0]),
                (photocraft_geom::Rect::new(1200, 0, 2400, 1100), [0.9, 0.8, 0.7, 0.5]),
                (photocraft_geom::Rect::new(0, 1100, 2400, 2200), [0.4, 0.4, 0.4, 0.25]),
            ] {
                surf.fill_rect(rect, &rgba);
            }
            Ok(())
        })
        .unwrap();
    app.session.execute("select.rect", json!({"x": 300, "y": 200, "width": 1800, "height": 1700})).unwrap();
    crate::adjust_dialog::open_with_params(&mut app, "image.adjustments.brightnessContrast", &legacy_bc(0, 40)).unwrap();
    app.ui.views.get_mut(0).expect("the new document's view").zoom = 0.25;
    app.background_jobs = true;
    let ctx = app.ctx().clone();

    let expected = photocraft_engine::adjust_cmds::legacy_contrast_pivot_at_full_size(&app.session, &legacy_bc(0, 40)).expect("a mean, not the fixed pivot");
    assert!(expected > 0.0 && expected < 1.0, "a distinct mean, not an end of the range: {expected}");
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none(), "the first frame hands the preview to the worker");
    drive_until(&mut app, &ctx, "the worker preview", |a| a.filter_preview.as_ref().is_some_and(|p| p.result.is_some()));

    assert_eq!(app.mean_pivot.as_ref().and_then(|(_, pivot)| *pivot), Some(expected), "the cold worker pivot is OK's pivot");
    assert_eq!(app.filter_preview_worker.reduction_count(), 1, "one cold measurement");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn switching_to_the_layer_preview_releases_obsolete_worker_output() {
    use crate::dialogs::filter_preview_worker::Computed;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    let command = "image.adjustments.brightnessContrast";
    let params = json!({"legacy": true, "contrast": 40});
    let id = crate::adjust_dialog::open_with_params(&mut app, command, &params).unwrap();
    let ctx = app.ctx().clone();
    ensure_filter_preview(&mut app, 0, &ctx).expect("legacy uses the proxy preview");
    let key = app.filter_preview.as_ref().unwrap().key.clone();
    let (started, job) = mpsc::channel();
    let (release, wait) = mpsc::channel::<()>();
    assert!(
        app.filter_preview_worker
            .start(key, ctx.clone(), false, move |control| {
                started.send(control.clone()).unwrap();
                let _ = wait.recv_timeout(Duration::from_secs(5));
                Computed { result: None, ms: 0.0, fast: false, pivot: None }
            })
            .unwrap()
    );
    let job = job.recv_timeout(Duration::from_secs(5)).unwrap();

    assert!(crate::adjust_dialog::apply_params(&mut app, id, &json!({"legacy": false, "contrast": 40})));
    assert!(ensure_filter_preview(&mut app, 0, &ctx).is_none(), "the layer preview takes over");
    assert!(job.cancelled());
    release.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.filter_preview_worker.busy() {
        assert!(Instant::now() < deadline, "the obsolete result was not released");
        ensure_filter_preview(&mut app, 0, &ctx);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Round Corners' preview, like OK, rounds every selected path shape or, with one of them locked, none (#9820).
#[test]
fn round_corners_preview_refuses_a_selection_that_ok_refuses() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    let square = |s: &mut photocraft_engine::Session, x: i32| {
        let knots = json!([[x, 10], [x + 30, 10], [x + 30, 40], [x, 40]]);
        s.execute("shape.create", json!({"kind": "path", "path": {"subpaths": [{"closed": true, "knots": knots}]}, "fill": "#ff0000"})).unwrap()["layer"]
            .as_u64()
            .unwrap()
    };
    let (a, b) = (square(&mut s, 10), square(&mut s, 60));
    let path = |doc: &photocraft_doc::Document, id: u64| match &doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Shape(sh) => sh.path.subpaths[0].knots.len(),
        _ => panic!("a shape layer"),
    };
    let color = s.color().settings.clone();
    let preview = |doc: &photocraft_doc::Document| {
        crate::filter_dialog::preview_document_for_target(
            doc,
            Some(photocraft_doc::LayerId(b)),
            "shape.roundCorners",
            &json!({"radius": 5, "layers": [a, b]}),
            1,
            None,
            photocraft_engine::channel_cmds::ChannelTarget::Composite,
            &[],
            &color,
            None,
        )
    };
    let doc = s.active().unwrap().doc.clone();
    let rounded = preview(&doc).expect("both shapes preview rounded");
    assert!(path(&rounded, a) > path(&doc, a) && path(&rounded, b) > path(&doc, b), "every selected path shape is rounded");
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let locked = s.active().unwrap().doc.clone();
    assert!(preview(&locked).is_none(), "OK refuses the whole selection with a locked layer in it, so the preview shows no rounding");
}

/// With a live shape active among the selected layers, Round Corners' preview still rounds the selected path
/// shapes, as OK does (#9820).
#[test]
fn round_corners_preview_rounds_the_paths_when_a_live_shape_is_active() {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    let knots = json!([[10, 10], [40, 10], [40, 40], [10, 40]]);
    let a = s.execute("shape.create", json!({"kind": "path", "path": {"subpaths": [{"closed": true, "knots": knots}]}, "fill": "#ff0000"})).unwrap()["layer"]
        .as_u64()
        .unwrap();
    let live = s.execute("shape.create", json!({"kind": "rect", "rect": [60, 60, 90, 90]})).unwrap()["layer"].as_u64().unwrap();
    let doc = s.active().unwrap().doc.clone();
    let corners = |doc: &photocraft_doc::Document| match &doc.layer(photocraft_doc::LayerId(a)).unwrap().content {
        photocraft_doc::LayerContent::Shape(sh) => sh.path.subpaths[0].knots.len(),
        _ => panic!("a shape layer"),
    };
    let color = s.color().settings.clone();
    for layers in [json!([a, live]), json!([a])] {
        let rounded = crate::filter_dialog::preview_document_for_target(
            &doc,
            Some(photocraft_doc::LayerId(live)),
            "shape.roundCorners",
            &json!({"radius": 5, "layers": layers}),
            1,
            None,
            photocraft_engine::channel_cmds::ChannelTarget::Composite,
            &[],
            &color,
            None,
        )
        .unwrap_or_else(|| panic!("layers {layers}: the selected path shape previews rounded"));
        assert!(corners(&rounded) > corners(&doc), "layers {layers}: the path shape is rounded");
    }
}

/// A 200 x 100 layer, gray `left` (in levels) on its left half and `right` on the right, active in a
/// new document: the app and the layer. Legacy Brightness/Contrast pivots at the mean luma of the
/// halves, (left + right) / 2 without a selection.
fn legacy_halves(left: f32, right: f32) -> (Box<PhotocraftApp>, photocraft_doc::LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.session
        .edit("halves", |doc, active| {
            let surf = doc.layer_mut(active.expect("a layer")).expect("the layer").surface_mut().expect("pixels");
            for (x0, x1, v) in [(0, 100, left), (100, 200, right)] {
                let v = v / 255.0;
                surf.fill_rect(photocraft_geom::Rect::new(x0, 0, x1, 100), &[v, v, v, 1.0]);
            }
            Ok(())
        })
        .unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    (app, layer)
}

fn legacy_bc(brightness: i32, contrast: i32) -> Value {
    json!({"brightness": brightness, "contrast": contrast, "legacy": true})
}

/// #14346: the web build previews legacy Brightness/Contrast on the proxy with the pivot measured on
/// the full-size pixels. That measurement depends on the pixels, layer and selection, not on the
/// values: it is reused while only Brightness and Contrast change, and taken again after a
/// selection, pixel, layer or document change.
#[test]
fn the_full_size_legacy_pivot_is_reused_until_its_source_changes() {
    use crate::dialogs::adjust_preview::mean_pivot_at_full_size;
    let level = |pivot: Option<f32>| pivot.map(|p| (p * 255.0).round());
    let (mut app, layer) = legacy_halves(40.0, 200.0);
    assert_eq!(level(mean_pivot_at_full_size(&mut app, 0, layer, &legacy_bc(0, 40))), Some(120.0));
    // A stand-in for the cached measurement shows whether the next call reused it.
    let stand_in = Some(7.0 / 255.0);
    let mark = |app: &mut PhotocraftApp| app.mean_pivot.as_mut().expect("a cached measurement").1 = stand_in;
    mark(&mut app);
    for (brightness, contrast) in [(30, -50), (-20, 100), (0, -100)] {
        assert_eq!(mean_pivot_at_full_size(&mut app, 0, layer, &legacy_bc(brightness, contrast)), stand_in, "{brightness}/{contrast} reuses it");
    }

    app.run("select.rect", json!({"x": 100, "y": 0, "width": 100, "height": 100})).unwrap();
    assert_eq!(level(mean_pivot_at_full_size(&mut app, 0, layer, &legacy_bc(0, 40))), Some(200.0), "a new selection is measured again");

    mark(&mut app);
    app.session
        .edit("darker", |doc, _| {
            let v = 100.0 / 255.0;
            doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(100, 0, 200, 100), &[v, v, v, 1.0]);
            Ok(())
        })
        .unwrap();
    assert_eq!(level(mean_pivot_at_full_size(&mut app, 0, layer, &legacy_bc(0, 40))), Some(100.0), "edited pixels are measured again");

    app.run("layer.new.layer", json!({})).unwrap();
    let empty = app.session.active().unwrap().active_layer.unwrap();
    assert_eq!(mean_pivot_at_full_size(&mut app, 0, empty, &legacy_bc(0, 40)), None, "an empty layer has no mean");
    mark(&mut app);
    app.session.select_layer(layer).unwrap();
    assert_eq!(level(mean_pivot_at_full_size(&mut app, 0, layer, &legacy_bc(0, 40))), Some(100.0), "another layer is measured again");

    mark(&mut app);
    app.run("file.new", json!({"width": 20, "height": 10, "background": "white"})).unwrap();
    let white = app.session.active().unwrap().active_layer.unwrap();
    assert_eq!(level(mean_pivot_at_full_size(&mut app, 1, white, &legacy_bc(0, 40))), Some(255.0), "another document is measured again");
}

#[test]
fn a_reopened_copy_with_the_same_ids_and_revision_gets_its_own_legacy_pivot() {
    use crate::dialogs::adjust_preview::mean_pivot_at_full_size;
    let (mut app, layer) = legacy_halves(40.0, 200.0);
    let mut copy = (*app.session.active().unwrap().doc).clone();
    // Admit both copies as newly opened documents so neither carries the fixture edit's revision.
    drop(app.session.close(0));
    app.session.add_document(copy.clone(), None);
    let revision = app.session.active().unwrap().revision;
    let params = legacy_bc(0, 40);
    let level = |app: &mut PhotocraftApp| mean_pivot_at_full_size(app, 0, layer, &params).map(|p| (p * 255.0).round());
    assert_eq!(level(&mut app), Some(120.0));

    drop(app.session.close(0));
    copy.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 100, 100), &[0.0, 0.0, 0.0, 1.0]);
    let id = copy.id;
    app.session.add_document(copy, None);
    let reopened = app.session.active().unwrap();
    assert_eq!((reopened.doc.id, reopened.active_layer, reopened.revision), (id, Some(layer), revision));
    assert_eq!(level(&mut app), Some(100.0), "the black and gray halves replace the previous pair");
}

/// #14346: legacy Brightness/Contrast previewed on a reduced proxy with the pivot measured at full size
/// gives OK's levels, brightness meeting negative and positive contrast in the same order.
#[test]
fn a_legacy_preview_on_the_proxy_with_the_full_size_pivot_matches_ok() {
    use crate::dialogs::adjust_preview::mean_pivot_at_full_size;
    let command = "image.adjustments.brightnessContrast";
    let (mut app, layer) = legacy_halves(40.0, 200.0);
    let doc = app.session.active().unwrap().doc.clone();
    let k = 4;
    let preview = |params: &Value| {
        crate::filter_dialog::preview_document_for_target(
            &doc,
            Some(layer),
            command,
            params,
            k,
            None,
            photocraft_engine::channel_cmds::ChannelTarget::Composite,
            &[],
            &Default::default(),
            None,
        )
        .expect("a preview")
    };
    let level = |d: &Document, x: i32, y: i32| (d.layer(layer).unwrap().surface().unwrap().rgba(x, y)[0] * 255.0).round();
    for (brightness, contrast) in [(0, -100), (30, -50), (-20, 40), (10, 100)] {
        let params = legacy_bc(brightness, contrast);
        let pivot = mean_pivot_at_full_size(&mut app, 0, layer, &params);
        let shown = preview(&with_legacy_pivot(params.clone(), pivot));
        let mut ok = photocraft_engine::Session::new();
        ok.add_document((*doc).clone(), None);
        ok.select_layer(layer).unwrap();
        ok.execute(command, params).unwrap();
        for x in [50, 150] {
            let (shown, applied) = (level(&shown, x / k as i32, 50 / k as i32), level(&ok.active().unwrap().doc, x, 50));
            assert!((shown - applied).abs() <= 1.0, "{brightness}/{contrast} at x {x}: preview {shown}, OK {applied}");
        }
    }
    // The proxy pivots where it is told, not at its own measurement of the reduced pixels.
    let told = preview(&with_legacy_pivot(legacy_bc(0, -100), Some(60.0 / 255.0)));
    for x in [50, 150] {
        assert_eq!(level(&told, x / k as i32, 50 / k as i32), 60.0);
    }
}
