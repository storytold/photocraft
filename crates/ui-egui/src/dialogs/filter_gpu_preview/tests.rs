//! The filter dialog's GPU preview (#5772), through the app's own frames on a real GPU.

use serde_json::json;

use super::*;

type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// Whether this adapter runs the GPU path; a test skips when it doesn't, unless
/// `PHOTOCRAFT_REQUIRE_GPU_TESTS` asks for it. Software adapters (WARP, lavapipe on CI) run it too:
/// CI fails a GPU test that skips on lavapipe.
fn gpu_path(h: &Harness) -> bool {
    let Some(why) = ineligible(h.state(), 0, &json!({"radius": 4.0})) else { return true };
    // Only what the adapter can't do skips; anything else is a broken fixture.
    let capability = matches!(why, "no GPU canvas" | "the GPU compositor can't draw it");
    assert!(capability && std::env::var_os("PHOTOCRAFT_REQUIRE_GPU_TESTS").is_none(), "the GPU path is unavailable here: {why}");
    eprintln!("skipping filter GPU preview test: {why}");
    false
}

/// The app on a GPU canvas with a 2000×1500 document of hard-edged colour stripes (on a
/// transparent margin) at 100 %, and Gaussian Blur's dialog open at `radius`.
fn harness(radius: f64, background_jobs: bool) -> Option<(Harness, DialogId)> {
    harness_sized(radius, background_jobs, [2000, 1500])
}

/// [`harness`] with a `size` document (stripes over its first 2000×1500).
fn harness_sized(radius: f64, background_jobs: bool, size: [u32; 2]) -> Option<(Harness, DialogId)> {
    let built = std::panic::catch_unwind(move || {
        egui_kittest::Harness::builder()
            .with_size(egui::vec2(1600.0, 1000.0))
            .with_pixels_per_point(1.0)
            .with_max_steps(64)
            .wgpu_setup(crate::gpu_canvas::wgpu_setup())
            .build_eframe(move |cc| {
                PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
                let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
                app.background_jobs = background_jobs;
                if let Some(rs) = cc.wgpu_render_state.as_ref() {
                    app.set_wgpu(rs.clone());
                }
                app.run("file.new", json!({"width": size[0], "height": size[1], "background": "transparent"})).unwrap();
                app.session
                    .edit("Fixture", |doc, _| {
                        let s = doc.layers[0].surface_mut().unwrap();
                        for i in 0..30 {
                            let v = i as f32 / 29.0;
                            s.fill_rect(photocraft_geom::Rect::new(40 + i * 64, 40, 40 + i * 64 + 64, 1460), &[v, 1.0 - v, (i % 3) as f32 / 2.0, 1.0]);
                        }
                        Ok(())
                    })
                    .unwrap();
                app
            })
    });
    let mut h = match built {
        Ok(h) => h,
        Err(error) => {
            if std::env::var_os("PHOTOCRAFT_REQUIRE_GPU_TESTS").is_some() {
                std::panic::resume_unwind(error);
            }
            eprintln!("skipping filter GPU preview test: no GPU adapter");
            return None;
        }
    };
    h.run_steps(4);
    h.state_mut().run("view.actualPixels", json!({})).unwrap();
    crate::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    // A hosted form loads its values when it first shows.
    h.run_steps(2);
    let id = top_dialog(&h);
    set_radius(&mut h, id, radius);
    Some((h, id))
}

/// The id of the dialog on top of the host's stack: the one a test just opened.
fn top_dialog(h: &Harness) -> DialogId {
    h.state().framework.dialogs.stack().top().expect("a dialog is open")
}

/// Sets the open dialog's radius through the host, as a script or a click on its row does; its Preview box is on.
fn set_radius(h: &mut Harness, id: DialogId, radius: f64) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "radius", json!(radius)).expect("the dialog takes a radius");
}

/// Frames until `done` holds (at most a few seconds: the CPU preview computes on a worker).
fn settle(h: &mut Harness, done: impl Fn(&mut PhotocraftApp) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        h.step();
        if done(h.state_mut()) {
            break;
        }
        if std::time::Instant::now() >= deadline {
            let app = h.state();
            let session = app
                .filter_gpu_preview
                .as_ref()
                .map(|p| (p.failed, p.unfit, p.shown.is_some(), p.committing, p.proxy.as_ref().map(|g| (g.k, g.shown.is_some(), g.drawn.is_some()))));
            panic!(
                "the preview did not settle: (failed, unfit, shown, committing, proxy) = {session:?}; ineligible = {:?}; health = {:?}; dialog open = {}; cpu result = {}",
                ineligible(app, 0, &json!({"radius": 4.0})),
                app.gpu_health().map(|h| h.is_ok()),
                app.framework.dialogs.stack().top().is_some(),
                app.filter_preview.as_ref().is_some_and(|p| p.result.is_some()),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run_steps(2);
}

/// How far around a window its drop shadow darkens the canvas, which no probe may read.
const SHADOW: f32 = 48.0;

/// Document points along stripe edges (where a blur shows) that the view shows, away from the
/// dialog, and the canvas pixels there.
fn probes(h: &mut Harness) -> Vec<((i32, i32), [u8; 4])> {
    probes_named(h, None)
}

/// [`probes`], saving the frame as `name` under `PHOTOCRAFT_PREVIEW_FRAMES` when that is set.
fn probes_named(h: &mut Harness, name: Option<&str>) -> Vec<((i32, i32), [u8; 4])> {
    // Let the GPU finish the preview's queued work first: egui_kittest allows a render 10 s, which
    // a software adapter (lavapipe on CI) running several GPU tests at once can need for that work.
    if let Some(rs) = &h.state().gpu_render_state {
        let _ = rs.device.poll(eframe::wgpu::PollType::Wait { submission_index: None, timeout: None });
    }
    let image = h.render().unwrap();
    if let (Some(dir), Some(name)) = (std::env::var_os("PHOTOCRAFT_PREVIEW_FRAMES"), name) {
        let file: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        image.save(std::path::Path::new(&dir).join(format!("gpu-preview-{file}.png"))).unwrap();
    }
    let canvas = h.state().last_canvas_rect;
    // Floating windows (the dialog) cover part of the canvas; a layer as large as the canvas is the app's own, not one.
    let windows: Vec<egui::Rect> = h.ctx.memory(|m| {
        m.layer_ids().filter(|l| l.order != egui::Order::Background).filter_map(|l| m.area_rect(l.id)).filter(|r| r.area() < canvas.area() / 2.0).collect()
    });
    let mut out = Vec::new();
    for i in 0..30 {
        for dx in [-3, -1, 0, 2] {
            for y in (100..1400).step_by(170) {
                let (x, y) = (40 + i * 64 + dx, y);
                let p = crate::canvas::testing::to_screen(h.state(), [f64::from(x) + 0.5, f64::from(y) + 0.5]);
                if canvas.shrink(4.0).contains(p) && !windows.iter().any(|w| w.expand(SHADOW).contains(p)) {
                    out.push(((x, y), image.get_pixel(p.x as u32, p.y as u32).0));
                }
            }
        }
    }
    out
}

/// The CPU preview of `radius` (the oracle; `None`: the document itself) around document point
/// `p`, through the canvas's display transform: each channel's range over the 3×3 pixels there
/// (the canvas samples between document pixels), and the least alpha (compared only where it's
/// opaque: the checker shows through elsewhere).
fn expected(app: &PhotocraftApp, radius: Option<f64>, p: (i32, i32)) -> ([(u8, u8); 3], f32) {
    expected_in(app, &oracle(app, radius), p)
}

/// The CPU preview of `radius` (`None`: the document itself), the oracle [`expected`] reads.
fn oracle(app: &PhotocraftApp, radius: Option<f64>) -> std::sync::Arc<Document> {
    let st = app.session.active().unwrap();
    match radius {
        Some(r) => std::sync::Arc::new(crate::filter_dialog::preview_document(&st.doc, st.active_layer, COMMAND, &json!({"radius": r}), 1).unwrap()),
        None => st.doc.clone(),
    }
}

/// [`expected`] from an oracle document made once.
fn expected_in(app: &PhotocraftApp, doc: &Document, p: (i32, i32)) -> ([(u8, u8); 3], f32) {
    expected_around(app, doc, p, 1)
}

/// [`expected_in`] over the pixels within `reach` of `p` (a minified view blends more of them).
fn expected_around(app: &PhotocraftApp, doc: &Document, p: (i32, i32), reach: i32) -> ([(u8, u8); 3], f32) {
    let buf = photocraft_compose::render(doc, photocraft_geom::Rect::new(p.0 - reach, p.1 - reach, p.0 + reach + 1, p.1 + reach + 1));
    let (display, _) = crate::canvas::canvas_display(app, doc, None);
    let img = crate::canvas::display_image(display.as_deref(), &buf);
    let mut range = [(255u8, 0u8); 3];
    for c in &img.pixels {
        for (k, v) in [c.r(), c.g(), c.b()].into_iter().enumerate() {
            range[k] = (range[k].0.min(v), range[k].1.max(v));
        }
    }
    (range, buf.px.iter().map(|p| p[3]).fold(1.0, f32::min))
}

/// Whether `px` lies within `range` (± 3 levels of display rounding).
fn within(range: &[(u8, u8); 3], px: [u8; 4]) -> bool {
    (0..3).all(|c| px[c].saturating_add(3) >= range[c].0 && px[c] <= range[c].1.saturating_add(3))
}

/// Every probe the canvas shows matches the CPU preview of `radius` (within display rounding),
/// and enough probes were checked to mean something.
fn assert_shows(h: &mut Harness, radius: Option<f64>, what: &str) {
    let shown = probes_named(h, Some(what));
    let mut checked = 0;
    for (p, px) in &shown {
        let (want, alpha) = expected(h.state(), radius, *p);
        if alpha < 0.999 {
            continue;
        }
        assert!(within(&want, *px), "{what}: at {p:?} the canvas shows {px:?}, the CPU {want:?}");
        checked += 1;
    }
    assert!(checked >= 40, "{what}: only {checked} probes");
}

#[test]
fn the_gpu_preview_matches_the_cpu_preview_through_slider_changes_and_pans() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, _id)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    assert!(h.state().filter_preview.as_ref().is_none_or(|p| p.result.is_none()), "the CPU preview stands aside");
    assert_shows(&mut h, Some(4.0), "radius 4");

    // A slider change: the GPU runs the new radius, nothing on the CPU.
    let id = top_dialog(&h);
    set_radius(&mut h, id, 12.0);
    h.run_steps(3);
    assert!(on_gpu(h.state_mut(), 0));
    assert_shows(&mut h, Some(12.0), "radius 12");

    // A pan: the newly visible part catches up.
    h.state_mut().ui.views[0].center = [1700.0, 1200.0];
    h.run_steps(3);
    assert_shows(&mut h, Some(12.0), "panned");
}

/// The GPU fails to draw the preview (memory, a fault): the CPU preview takes over, and no frame
/// shows the layer unfiltered where the blur changes it.
#[test]
fn a_failing_gpu_preview_falls_back_to_the_cpu_preview() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, id)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    h.state().gpu.as_ref().unwrap().fail_operators(true);
    set_radius(&mut h, id, 12.0);
    let unfiltered = {
        let st = h.state().session.active().unwrap();
        st.doc.clone()
    };
    let (raw_doc, r4_doc, r12_doc) = (oracle(h.state(), None), oracle(h.state(), Some(4.0)), oracle(h.state(), Some(12.0)));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        h.step();
        // Never the unfiltered layer where the blur changes it (a stripe edge).
        let doc_now = h.state().session.active().unwrap().doc.clone();
        assert!(std::sync::Arc::ptr_eq(&doc_now, &unfiltered), "nothing applied yet");
        for (p, px) in probes(&mut h) {
            let (raw, alpha) = expected_in(h.state(), &raw_doc, p);
            let (r4, _) = expected_in(h.state(), &r4_doc, p);
            let (r12, _) = expected_in(h.state(), &r12_doc, p);
            // Where the unfiltered layer can't be mistaken for either blur, the frame shows a blur.
            let apart = |b: &[(u8, u8); 3]| (0..3).any(|c| b[c].0 > raw[c].1.saturating_add(12) || raw[c].0 > b[c].1.saturating_add(12));
            if alpha > 0.999 && apart(&r4) && apart(&r12) {
                assert!(!within(&raw, px), "a frame shows the unfiltered layer at {p:?}: {px:?}");
            }
        }
        if h.state().filter_preview.as_ref().is_some_and(|p| p.result.is_some()) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the CPU preview never took over");
    }
    assert!(!on_gpu(h.state_mut(), 0), "the session stays on the CPU");
    h.run_steps(3);
    assert_shows(&mut h, Some(12.0), "CPU fallback");
}

/// Zoomed out the preview runs on the GPU on a reduced proxy: the CPU preview's factor, and the same pixels as the
/// CPU's proxy preview, through slider changes.
#[test]
fn zoomed_out_previews_run_on_a_gpu_proxy() {
    let _guard = photocraft_testkit::gpu_lock();
    // Big enough for a reduced proxy when zoomed out.
    let Some((mut h, id)) = harness_sized(4.0, true, [3000, 2400]) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    h.state_mut().ui.views[0].zoom = 0.25;
    settle(&mut h, |app| app.filter_gpu_preview.as_ref().is_some_and(|p| p.proxy.as_ref().is_some_and(|g| g.drawn.is_some())));
    assert!(on_gpu(h.state_mut(), 0), "the GPU previews zoomed out");
    assert!(h.state().filter_preview.as_ref().is_none_or(|p| p.result.is_none()), "no CPU preview");
    let (k, _, _) = gpu_proxy(h.state_mut(), 0).expect("the proxy");
    assert_eq!(k, 2, "the CPU preview's factor");
    for radius in [4.0, 12.0] {
        set_radius(&mut h, id, radius);
        h.run_steps(4);
        let oracle = {
            let st = h.state().session.active().unwrap();
            std::sync::Arc::new(crate::filter_dialog::preview_document(&st.doc, st.active_layer, COMMAND, &json!({"radius": radius}), 2).unwrap())
        };
        // The proxy texture itself against the CPU's proxy preview (the exact check).
        {
            let (_, key, size) = gpu_proxy(h.state_mut(), 0).expect("the proxy");
            let (_, tsize, texels) = h.state().gpu.as_ref().unwrap().read_texels(key).expect("the proxy texture");
            assert_eq!(tsize, size);
            let cpu = photocraft_compose::flatten(&oracle);
            let worst = cpu.px.iter().zip(&texels).enumerate().fold((0.0f32, 0usize), |w, (i, (c, g))| {
                let d = (0..3).map(|k| (c[k] * c[3] - g[k]).abs()).fold(0.0, f32::max);
                if d > w.0 { (d, i) } else { w }
            });
            let (x, y) = (worst.1 % size[0] as usize, worst.1 / size[0] as usize);
            // Texels are premultiplied, the composite straight; within a level and a half.
            assert!(
                worst.0 <= 1.5 / 255.0,
                "radius {radius}: the proxy texture is {:.2}/255 off the CPU's proxy preview at ({x},{y}): cpu {:?} gpu {:?}",
                worst.0 * 255.0,
                cpu.px[worst.1],
                texels[worst.1]
            );
        }
        let shown = probes_named(&mut h, Some(&format!("proxy radius {radius}")));
        let mut checked = 0;
        for (p, px) in &shown {
            // The probes are document points; the oracle is the k = 2 proxy, minified on screen.
            let (want, alpha) = expected_around(h.state(), &oracle, (p.0 / 2, p.1 / 2), 2);
            if alpha < 0.999 {
                continue;
            }
            assert!(within(&want, *px), "radius {radius}: at {p:?} the canvas shows {px:?}, the CPU proxy {want:?}");
            checked += 1;
        }
        assert!(checked >= 40, "radius {radius}: only {checked} probes");
    }
}

/// OK keeps the GPU preview until the background job lands; Cancel restores the document.
#[test]
fn ok_keeps_the_preview_until_the_job_lands_and_cancel_restores() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, id)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    let revision = h.state().session.active().unwrap().revision;
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    let doc = h.state().session.active().unwrap().doc.id;
    if let Some(job) = h.state().session.job_on(doc).map(|j| j.id) {
        assert!(on_gpu(h.state_mut(), 0), "kept while the job runs");
        assert!(h.state().gpu.as_ref().unwrap().has_operators(doc));
        h.state_mut().session.wait_job(job).unwrap();
    }
    h.run_steps(3);
    assert_ne!(h.state().session.active().unwrap().revision, revision, "the filter applied");
    assert!(!on_gpu(h.state_mut(), 0));
    assert!(!h.state().gpu.as_ref().unwrap().has_operators(doc), "the operator went with the dialog");
    assert_shows(&mut h, None, "after OK (the applied blur is the document now)");

    // Cancel: the document shows unfiltered again.
    crate::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(2);
    let id = top_dialog(&h);
    set_radius(&mut h, id, 30.0);
    settle(&mut h, |app| on_gpu(app, 0));
    crate::dialogs::testing::cancel(h.state_mut(), id).unwrap();
    h.run_steps(4);
    assert!(!h.state().gpu.as_ref().unwrap().has_operators(doc));
    assert_shows(&mut h, None, "after Cancel");
}

#[test]
fn ineligible_documents_and_layers_keep_the_cpu_preview() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    assert_eq!(ineligible(&app, 0, &json!({"radius": 4.0})), Some("no GPU canvas"));
}

/// Closing the document while its filter previews on the GPU releases the operator.
#[test]
fn closing_the_document_releases_its_operator() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, _)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    let doc = h.state().session.active().unwrap().doc.id;
    assert!(h.state().gpu.as_ref().unwrap().has_operators(doc));
    h.state_mut().run("file.close", json!({})).unwrap();
    h.run_steps(4);
    assert!(!h.state().gpu.as_ref().unwrap().has_operators(doc), "the closed document's operator is gone");
    assert!(h.state().filter_gpu_preview.is_none());
}

/// A mirrored view draws through the CPU canvas, which can't show operators: the GPU preview
/// steps aside (and leaves no operator behind), as for any view the GPU canvas doesn't draw.
#[test]
fn a_mirrored_view_leaves_the_gpu_preview() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, _)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    h.state_mut().ui.view.flip_horizontal = true;
    h.run_steps(4);
    assert!(!on_gpu(h.state_mut(), 0));
    let doc = h.state().session.active().unwrap().doc.id;
    assert!(!h.state().gpu.as_ref().unwrap().has_operators(doc), "no operator left behind");
}

/// While OK's job runs, views of another document don't end the committing preview.
#[test]
fn another_documents_view_keeps_the_committing_preview() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, id)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    h.state_mut().run("file.new", json!({"width": 64, "height": 64})).unwrap();
    // The blurred document stays active; the new one is only asked about by a view.
    h.state_mut().session.set_active(0);
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    let doc = h.state().session.active().unwrap().doc.id;
    if h.state().session.job_on(doc).is_some() {
        assert!(display_doc(h.state_mut(), 1).is_none(), "nothing for the other document");
        assert!(on_gpu(h.state_mut(), 0), "the committing preview stays");
        assert!(h.state().gpu.as_ref().unwrap().has_operators(doc));
    }
}

/// While one document's OK is applying, another document becoming active (and opening the same
/// dialog) leaves the committing session alone.
#[test]
fn another_active_document_leaves_the_committing_session() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, id)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    let doc = h.state().session.active().unwrap().doc.id;
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    if h.state().session.job_on(doc).is_none() {
        return; // The job already landed: nothing to keep.
    }
    h.state_mut().run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let other = h.state().session.active_index().unwrap();
    crate::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    assert!(display_doc(h.state_mut(), other).is_none());
    assert!(h.state().filter_gpu_preview.as_ref().is_some_and(|p| p.committing && p.doc == doc), "the committing session is kept");
    assert!(h.state().gpu.as_ref().unwrap().has_operators(doc));
    // The job lands while the other document stays active: the session retires there, and the
    // other document's dialog previews on the GPU.
    let job = h.state().session.job_on(doc).map(|j| j.id);
    if let Some(job) = job {
        h.state_mut().session.wait_job(job).unwrap();
    }
    settle(&mut h, |app| on_gpu(app, other));
    assert!(!h.state().gpu.as_ref().unwrap().has_operators(doc), "the applied document's operator is gone");
}

/// A session started at 100 % on a document whose reduced proxy isn't faithful (a vector mask on another layer) leaves
/// the GPU when the view zooms out, rather than preview on that proxy.
#[test]
fn zooming_out_on_an_unfaithful_proxy_leaves_the_gpu_preview() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, _)) = harness_sized(4.0, true, [3000, 2400]) else { return };
    h.state_mut()
        .session
        .edit("Masked", |doc, _| {
            use photocraft_doc::vector::{Path, Subpath, VectorMask};
            let mut l = photocraft_doc::Layer::raster("masked", doc.pixel_format());
            l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(2100, 1600, 2900, 2300), &[1.0, 1.0, 0.0, 1.0]);
            l.vector_mask = Some(VectorMask::new(Path::new(vec![Subpath::polygon(&[(2200.0, 1700.0), (2800.0, 1700.0), (2800.0, 2200.0)])])));
            // Below the target, so the target stays active.
            doc.layers.insert(0, l);
            Ok(())
        })
        .unwrap();
    if !gpu_path(&h) {
        return;
    }
    assert!(!photocraft_compose::proxy::proxy_faithful(&h.state().session.active().unwrap().doc));
    settle(&mut h, |app| on_gpu(app, 0));
    h.state_mut().ui.views[0].zoom = 0.25;
    settle(&mut h, |app| !on_gpu(app, 0) && app.filter_preview.as_ref().is_some_and(|p| p.result.is_some()));
    let g = h.state().filter_gpu_preview.as_ref().and_then(|p| p.proxy.as_ref());
    assert!(g.is_none_or(|g| g.shown.is_none()), "no GPU proxy preview");
}

/// A canvas past the GPU texture budget draws on the CPU canvas, which can't show operators: the CPU preview runs.
#[test]
fn a_canvas_past_the_texture_budget_keeps_the_cpu_preview() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((h, _)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    h.state().gpu.as_ref().unwrap().set_canvas_budget(1);
    assert_eq!(ineligible(h.state(), 0, &json!({"radius": 4.0})), Some("the GPU compositor can't draw it"));
}

/// With View › Pattern Preview on, a 100 % CPU filter preview on the GPU canvas uploads the whole result: the pattern's
/// copies sample the texture beyond the view.
#[test]
fn pattern_preview_uploads_the_whole_cpu_filter_preview() {
    let _guard = photocraft_testkit::gpu_lock();
    // A reach past the GPU's limit: the CPU previews.
    let Some((mut h, _)) = harness(1000.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    let done = |app: &mut PhotocraftApp| app.filter_preview.as_ref().is_some_and(|p| p.result.is_some() && !p.uploaded.is_empty());
    settle(&mut h, done);
    let p = h.state().filter_preview.as_ref().unwrap();
    let whole = p.result.as_ref().unwrap().bounds();
    assert!(!p.uploaded.contains_rect(&whole), "the view alone is uploaded at first");
    h.state_mut().ui.view.pattern_preview = true;
    h.run_steps(3);
    let p = h.state().filter_preview.as_ref().unwrap();
    assert!(p.uploaded.contains_rect(&whole), "uploaded {:?} of {:?}", p.uploaded, whole);
}

/// The canvas budget shrinking mid-session (the canvas then draws on the CPU, which can't show the
/// operator): the session fails over to the CPU preview instead of hiding it, with its operator
/// cleared (nothing stale for the canvas to draw once it fits again), and is back on the GPU when
/// the budget grows.
#[test]
fn a_canvas_that_stops_fitting_mid_session_falls_back_to_the_cpu() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, _)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    let doc = h.state().session.active().unwrap().doc.id;
    h.state().gpu.as_ref().unwrap().set_canvas_budget(1);
    assert!(!on_gpu(h.state_mut(), 0), "the CPU preview takes over");
    assert!(h.state().filter_gpu_preview.as_ref().is_some_and(|p| p.failed));
    assert!(!h.state().gpu.as_ref().unwrap().has_operators(doc), "its operator is cleared");
    h.state().gpu.as_ref().unwrap().set_canvas_budget(u64::MAX);
    assert!(on_gpu(h.state_mut(), 0), "back on the GPU once the canvas fits");
    assert!(h.state().gpu.as_ref().unwrap().has_operators(doc));
}

/// The dialog's preview pane shows the GPU preview too: it draws the canvas's own texture over a clear picture of the
/// document (no CPU proxy of it), for the part of the document the pane shows, and that part joins the damage.
#[test]
fn the_dialogs_pane_draws_the_gpu_preview() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, id)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    h.run_steps(3);
    assert!(pane_overlay(h.state(), id).is_some(), "the pane draws from the canvas's texture while the GPU previews");
    assert!(h.state().filter_preview.as_ref().is_none_or(|p| p.result.is_none()), "and no CPU preview is computed for it");

    // The pane's overlay ran: the part of the document it shows is a part of the picture around the pane's centre.
    let window = pane_window(h.state().filter_gpu_preview.as_ref().expect("the session")).expect("the overlay drew in the pane");
    let doc = h.state().session.active().unwrap().doc.bounds();
    assert!(!window.is_empty() && doc.intersect(&window) == window, "the pane shows a part of the document: {window:?}");
    let centre = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(HostedParamDialog::preview_centre).expect("the pane has a centre");
    assert!(
        (window.x0 as f32..=window.x1 as f32).contains(&centre.x) && (window.y0 as f32..=window.y1 as f32).contains(&centre.y),
        "around the pane's centre: {window:?}, {centre:?}"
    );

    // The pane's pixels are the stripes: the pane is the dialog's largest "Preview" node, and the part of the document it
    // shows is `window`, so a document point sits at the well's centre plus its offset from the pane's centre, scaled.
    // Inside a stripe the blur leaves the colour as it is.
    use egui_kittest::kittest::Queryable as _;
    let well = h.get_all_by_label("Preview").map(|node| node.rect()).max_by(|a, b| a.area().total_cmp(&b.area())).expect("the pane");
    assert!(well.width() > 100.0 && well.height() > 100.0, "the pane is a well, not the check box: {well:?}");
    let image = h.render().unwrap();
    let scale = well.width() / window.width() as f32;
    let (mut seen, mut wrong) = (0, Vec::new());
    for i in 0..30 {
        let at = (72 + i * 64, 750);
        if !(window.x0 + 8..window.x1 - 8).contains(&at.0) {
            continue;
        }
        let screen = well.center() + (egui::vec2(at.0 as f32, at.1 as f32) - egui::vec2(centre.x, centre.y)) * scale;
        let px = image.get_pixel(screen.x as u32, screen.y as u32).0;
        let (want, alpha) = expected(h.state(), Some(4.0), at);
        seen += 1;
        if alpha < 0.999 || !within(&want, px) {
            wrong.push((at, px, want));
        }
    }
    assert!(seen >= 2 && wrong.is_empty(), "the pane shows the {seen} stripes in view: {wrong:?} in {well:?}");

    // Holding to compare shows the original from the CPU: the GPU's drawing steps aside.
    let compare = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some_and(HostedParamDialog::is_comparing);
    assert!(!compare, "nothing is held");
    // A session that failed is not drawn.
    let doc_id = h.state().session.active().unwrap().doc.id;
    failed(h.state_mut(), doc_id, None);
    assert!(pane_overlay(h.state(), id).is_none(), "a failed session leaves the pane to the CPU picture");
}

/// Zoomed out the dialog's pane draws the proxy's texture, scaled by its factor: the colours at the pane's centre are
/// the CPU proxy preview's there, not the placeholder's.
#[test]
fn the_dialogs_pane_draws_the_zoomed_out_gpu_preview() {
    use egui_kittest::kittest::Queryable as _;
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, id)) = harness_sized(4.0, true, [3000, 2400]) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    h.state_mut().ui.views[0].zoom = 0.25;
    settle(&mut h, |app| app.filter_gpu_preview.as_ref().is_some_and(|p| p.proxy.as_ref().is_some_and(|g| g.drawn.is_some())));
    h.run_steps(3);
    assert!(pane_overlay(h.state(), id).is_some(), "the pane draws from the proxy's texture while the GPU previews zoomed out");
    let k = h.state().filter_gpu_preview.as_ref().and_then(|p| p.proxy.as_ref()).map(|g| g.k).expect("the proxy");
    assert_eq!(k, 2);
    let centre = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(HostedParamDialog::preview_centre).expect("the pane has a centre");
    let well = h.get_all_by_label("Preview").map(|node| node.rect()).max_by(|a, b| a.area().total_cmp(&b.area())).expect("the pane");
    let oracle = {
        let st = h.state().session.active().unwrap();
        std::sync::Arc::new(crate::filter_dialog::preview_document(&st.doc, st.active_layer, COMMAND, &json!({"radius": 4.0}), 2).unwrap())
    };
    let image = h.render().unwrap();
    // A few points along the well's middle row: each is a document point at its offset from the pane's centre.
    let mut checked = 0;
    for dx in [-60.0f32, -20.0, 20.0, 60.0] {
        let px = image.get_pixel((well.center().x + dx) as u32, well.center().y as u32).0;
        // The pane opens at 100 %: a point `dx` across is `dx` document pixels from the pane's centre, and the proxy's
        // texture has `k` of them to a texel.
        let at = (centre.x + dx, centre.y);
        let (want, alpha) = expected_around(h.state(), &oracle, ((at.0 / k as f32) as i32, (at.1 / k as f32) as i32), 3);
        if alpha < 0.999 {
            continue;
        }
        assert!(within(&want, px), "at the pane's {dx:+} the pane shows {px:?}, the CPU proxy {want:?}");
        checked += 1;
    }
    assert!(checked >= 2, "only {checked} points checked");
}
