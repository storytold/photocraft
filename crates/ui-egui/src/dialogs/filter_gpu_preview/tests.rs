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

/// An opaque cover layer over the stripes, masked by 30 px bands (the blurred mask shows the
/// stripes through soft band edges), made active with its mask targeted.
fn masked_cover(h: &mut Harness) -> photocraft_doc::LayerId {
    let size = h.state().session.active().unwrap().doc.size;
    let (w, ht) = (size.width as i32, size.height as i32);
    let cover = h
        .state_mut()
        .session
        .edit("Cover", |doc, _| {
            let mut l = photocraft_doc::Layer::raster("cover", doc.pixel_format());
            let s = l.surface_mut().unwrap();
            s.fill_rect(doc.bounds(), &[0.15, 0.2, 0.85, 1.0]);
            let mut mask = photocraft_doc::LayerMask::reveal_all();
            for y in (0..ht).step_by(60) {
                mask.surface.write_region(photocraft_geom::Rect::new(0, y, w, y + 30), &vec![0.0; w as usize * 30]);
            }
            l.mask = Some(mask);
            let id = l.id;
            doc.layers.push(l);
            Ok(id)
        })
        .unwrap();
    h.state_mut().run("layer.select", json!({"layer": cover.0})).unwrap();
    h.state_mut().ui.mask_target = true;
    cover
}

/// Zoomed out with the mask targeted, the proxy's mask runs the operator: its texture matches
/// the CPU's proxy preview of the mask filter.
#[test]
fn a_targeted_layer_mask_previews_on_the_gpu_proxy() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, id)) = harness_sized(4.0, true, [3000, 2400]) else { return };
    masked_cover(&mut h);
    h.run_steps(2);
    if !gpu_path(&h) {
        return;
    }
    h.state_mut().ui.views[0].zoom = 0.25;
    settle(&mut h, |app| app.filter_gpu_preview.as_ref().is_some_and(|p| p.proxy.as_ref().is_some_and(|g| g.drawn.is_some())));
    assert!(on_gpu(h.state_mut(), 0), "the GPU previews zoomed out");
    assert!(h.state().filter_preview.as_ref().is_none_or(|p| p.result.is_none()), "no CPU preview");
    let op = h.state().filter_gpu_preview.as_ref().and_then(|p| p.proxy.as_ref()?.shown.as_ref()).map(|(_, op)| op.target);
    assert_eq!(op, Some(OperatorTarget::Mask));
    for radius in [4.0, 12.0] {
        set_radius(&mut h, id, radius);
        h.run_steps(4);
        let oracle = {
            let st = h.state().session.active().unwrap();
            crate::filter_dialog::preview_document(&st.doc, st.active_layer, COMMAND, &json!({"radius": radius, "target": "mask"}), 2).unwrap()
        };
        let (_, key, size) = gpu_proxy(h.state_mut(), 0).expect("the proxy");
        let (_, tsize, texels) = h.state().gpu.as_ref().unwrap().read_texels(key).expect("the proxy texture");
        assert_eq!(tsize, size);
        let cpu = photocraft_compose::flatten(&oracle);
        let worst = cpu.px.iter().zip(&texels).enumerate().fold((0.0f32, 0usize), |w, (i, (c, g))| {
            let d = (0..3).map(|k| (c[k] * c[3] - g[k]).abs()).fold(0.0, f32::max);
            if d > w.0 { (d, i) } else { w }
        });
        let (x, y) = (worst.1 % size[0] as usize, worst.1 / size[0] as usize);
        assert!(
            worst.0 <= 1.5 / 255.0,
            "mask radius {radius}: the proxy texture is {:.2}/255 off the CPU's proxy preview at ({x},{y}): cpu {:?} gpu {:?}",
            worst.0 * 255.0,
            cpu.px[worst.1],
            texels[worst.1]
        );
        // And the unfiltered proxy is not within that: the check sees the mask filter.
        let plain = photocraft_compose::flatten(&crate::adjust_preview::proxy_base(&h.state().session.active().unwrap().doc, 2));
        let off = plain.px.iter().zip(&texels).map(|(c, g)| (0..3).map(|k| (c[k] * c[3] - g[k]).abs()).fold(0.0, f32::max)).fold(0.0, f32::max);
        assert!(off > 10.0 / 255.0, "mask radius {radius}: the unfiltered proxy is only {:.2}/255 off", off * 255.0);
    }
}

/// Phase 3: with the Layers panel targeting a layer's mask, Gaussian Blur previews on the GPU as
/// an operator on the mask, and the canvas matches the CPU preview of the mask filter.
#[test]
fn a_targeted_layer_mask_previews_on_the_gpu() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, id)) = harness(4.0, true) else { return };
    let cover = masked_cover(&mut h);
    h.run_steps(2);
    if !gpu_path(&h) {
        return;
    }
    assert_eq!(targets(h.state()), OperatorTarget::Mask);
    settle(&mut h, |app| on_gpu(app, 0));
    assert!(h.state().filter_preview.as_ref().is_none_or(|p| p.result.is_none()), "the CPU preview stands aside");
    let op = h.state().filter_gpu_preview.as_ref().and_then(|p| p.shown.as_ref()).map(|(_, op, _)| op.target);
    assert_eq!(op, Some(OperatorTarget::Mask));
    for radius in [4.0, 12.0] {
        set_radius(&mut h, id, radius);
        h.run_steps(3);
        assert!(on_gpu(h.state_mut(), 0));
        let what = format!("mask radius {radius}");
        let oracle = {
            let st = h.state().session.active().unwrap();
            std::sync::Arc::new(
                crate::filter_dialog::preview_document(&st.doc, st.active_layer, COMMAND, &json!({"radius": radius, "target": "mask"}), 1).unwrap(),
            )
        };
        let shown = probes_named(&mut h, Some(&what));
        let mut checked = 0;
        for (p, px) in &shown {
            let (want, alpha) = expected_in(h.state(), &oracle, *p);
            if alpha < 0.999 {
                continue;
            }
            assert!(within(&want, *px), "{what}: at {p:?} the canvas shows {px:?}, the CPU {want:?}");
            checked += 1;
        }
        assert!(checked >= 40, "{what}: only {checked} probes");
        // The unfiltered mask differs at the probes: the comparison means something.
        let plain = h.state().session.active().unwrap().doc.clone();
        let differs = shown.iter().filter(|(p, px)| !within(&expected_around(h.state(), &plain, *p, 0).0, *px)).count();
        assert!(differs >= 10, "{what}: only {differs} probes differ from the unfiltered mask");
    }
    // The layer's pixels are untouched: OK applies the filter to the mask.
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    let doc = h.state().session.active().unwrap().doc.id;
    if let Some(job) = h.state().session.job_on(doc).map(|j| j.id) {
        h.state_mut().session.wait_job(job).unwrap();
    }
    h.run_steps(3);
    let st = h.state().session.active().unwrap();
    let l = st.doc.layer(cover).unwrap();
    let px = l.surface().unwrap().pixel(1000, 15);
    assert!(px.iter().zip([0.15, 0.2, 0.85, 1.0]).all(|(a, b)| (a - b).abs() < 1.0 / 255.0), "the layer's pixels: {px:?}");
    let m = l.mask.as_ref().unwrap().surface.pixel(1000, 30)[0];
    assert!(m > 0.2 && m < 0.8, "the mask edge is blurred: {m}");
}

/// A targeted mask the GPU can't stand in for keeps the CPU preview: disabled, feathered (the
/// compositor combines it first), or shown on its own (⌥-click).
#[test]
fn masks_the_gpu_cant_take_keep_the_cpu_preview() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, _)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    let p = json!({"radius": 4.0});
    let set_mask = |h: &mut Harness, f: &dyn Fn(&mut photocraft_doc::LayerMask)| {
        h.state_mut()
            .session
            .edit("Mask", |doc, active| {
                let l = doc.layer_mut(active.unwrap()).unwrap();
                let mut m = photocraft_doc::LayerMask::reveal_all();
                f(&mut m);
                l.mask = Some(m);
                Ok(())
            })
            .unwrap();
    };
    h.state_mut().ui.mask_target = true;
    set_mask(&mut h, &|_| {});
    assert_eq!(ineligible(h.state(), 0, &p), None, "a plain mask");
    set_mask(&mut h, &|m| m.enabled = false);
    assert!(ineligible(h.state(), 0, &p).is_some_and(|w| w.contains("disabled")));
    set_mask(&mut h, &|m| m.feather = 3.0);
    assert!(ineligible(h.state(), 0, &p).is_some_and(|w| w.contains("feathered")));
    set_mask(&mut h, &|_| {});
    for id in [photocraft_engine::mask_view_cmds::ID, photocraft_engine::mask_view_cmds::OVERLAY_ID] {
        h.state_mut().run(id, json!({})).unwrap();
        assert!(h.state().session.active().unwrap().channel_view.layer_mask.is_some(), "{id}");
        assert_eq!(ineligible(h.state(), 0, &p), Some("the layer mask is viewed on its own"), "{id}");
        h.state_mut().run(id, json!({})).unwrap();
        assert_eq!(ineligible(h.state(), 0, &p), None, "{id} off");
    }
}

/// Phase 3: while the GPU previews, the Navigator shows the filtered picture (the operator only
/// filters the canvas), close to the CPU's full-size preview reduced to the Navigator's size.
#[test]
fn the_navigator_shows_the_gpu_preview() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, _)) = harness(30.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    let (nav, key) = navigator_doc(h.state_mut(), 0).expect("the Navigator's picture");
    // The Navigator's texture is built from it.
    let ctx = h.ctx.clone();
    crate::canvas::navigator_texture(h.state_mut(), &ctx, 0).expect("the Navigator texture");
    let (_, display_key) = crate::canvas::canvas_display(h.state(), &nav, None);
    let id = h.state().session.active().unwrap().doc.id;
    assert_eq!(h.state().navigator_textures.get(&id).map(|c| c.1), Some(crate::scratch_reads::with(key ^ display_key)));
    let side = crate::canvas::NAVIGATOR_SIDE;
    let shown = photocraft_compose::thumbnail_buffer(&nav, side);
    let st = h.state().session.active().unwrap();
    let full = crate::filter_dialog::preview_document(&st.doc, st.active_layer, COMMAND, &json!({"radius": 30.0}), 1).unwrap();
    let want = photocraft_compose::thumbnail_buffer(&full, side);
    let plain = photocraft_compose::thumbnail_buffer(&st.doc, side);
    assert_eq!((shown.rect.width(), shown.rect.height()), (want.rect.width(), want.rect.height()));
    // Per pixel, the largest premultiplied difference; then (worst, mean).
    let diff = |a: &photocraft_compose::Buffer, b: &photocraft_compose::Buffer| {
        let d: Vec<f32> = a.px.iter().zip(&b.px).map(|(x, y)| (0..4).map(|k| (x[k] * x[3] - y[k] * y[3]).abs()).fold(0.0f32, f32::max)).collect();
        (d.iter().copied().fold(0.0, f32::max), d.iter().sum::<f32>() / d.len().max(1) as f32)
    };
    // The proxy filters a reduced copy, as the CPU's zoomed-out preview does: at radius 30 the
    // full size runs box passes and the proxy (radius 10) an exact kernel, a few levels apart.
    let ((worst, mean), (_, plain_mean)) = (diff(&shown, &want), diff(&plain, &want));
    assert!(
        mean < 6.0 / 255.0 && worst < 24.0 / 255.0,
        "the Navigator is off the full-size preview: mean {:.1}/255, worst {:.1}/255",
        mean * 255.0,
        worst * 255.0
    );
    assert!(plain_mean > 4.0 * mean, "the unfiltered thumbnail is only {:.1}/255 off on average (Navigator {:.1})", plain_mean * 255.0, mean * 255.0);
    // A slider change updates it.
    let dialog = top_dialog(&h);
    set_radius(&mut h, dialog, 4.0);
    h.run_steps(3);
    let (_, key4) = navigator_doc(h.state_mut(), 0).unwrap();
    assert_ne!(key4, key);
}

/// Hardening: the GPU fails while previewing a targeted mask; no frame shows the mask unfiltered
/// where the blur changes it, and the CPU preview takes over.
#[test]
fn a_failing_mask_preview_falls_back_to_the_cpu_preview() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, id)) = harness(4.0, true) else { return };
    masked_cover(&mut h);
    h.run_steps(2);
    if !gpu_path(&h) {
        return;
    }
    settle(&mut h, |app| on_gpu(app, 0));
    h.state().gpu.as_ref().unwrap().fail_operators(true);
    set_radius(&mut h, id, 12.0);
    let mask_oracle = |app: &PhotocraftApp, r: f64| {
        let st = app.session.active().unwrap();
        std::sync::Arc::new(crate::filter_dialog::preview_document(&st.doc, st.active_layer, COMMAND, &json!({"radius": r, "target": "mask"}), 1).unwrap())
    };
    let (raw_doc, r4_doc, r12_doc) = (oracle(h.state(), None), mask_oracle(h.state(), 4.0), mask_oracle(h.state(), 12.0));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        h.step();
        for (p, px) in probes(&mut h) {
            let (raw, alpha) = expected_around(h.state(), &raw_doc, p, 0);
            let (r4, _) = expected_in(h.state(), &r4_doc, p);
            let (r12, _) = expected_in(h.state(), &r12_doc, p);
            let apart = |b: &[(u8, u8); 3]| (0..3).any(|c| b[c].0 > raw[c].1.saturating_add(12) || raw[c].0 > b[c].1.saturating_add(12));
            if alpha > 0.999 && apart(&r4) && apart(&r12) {
                assert!(!within(&raw, px), "a frame shows the mask unfiltered at {p:?}: {px:?}");
            }
        }
        if h.state().filter_preview.as_ref().is_some_and(|p| p.result.is_some()) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the CPU preview never took over");
    }
    assert!(!on_gpu(h.state_mut(), 0), "the session stays on the CPU");
}

/// Hardening: the GPU fails zoomed out. Until the CPU's proxy preview is ready the canvas holds
/// the GPU proxy's last picture (never the document unfiltered), and so does the Navigator; then
/// the CPU preview shows.
#[test]
fn a_failing_zoomed_out_preview_holds_its_last_picture() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, id)) = harness_sized(4.0, true, [3000, 2400]) else { return };
    if !gpu_path(&h) {
        return;
    }
    h.state_mut().ui.views[0].zoom = 0.25;
    settle(&mut h, |app| app.filter_gpu_preview.as_ref().is_some_and(|p| p.proxy.as_ref().is_some_and(|g| g.drawn.is_some())));
    let (nav_before, _) = navigator_doc(h.state_mut(), 0).expect("the Navigator's picture");
    h.state().gpu.as_ref().unwrap().fail_operators(true);
    set_radius(&mut h, id, 12.0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut held_frames = 0;
    loop {
        h.step();
        let ready = h.state().filter_preview.as_ref().is_some_and(|p| p.result.is_some());
        if ready {
            break;
        }
        let failed = h.state().filter_gpu_preview.as_ref().is_some_and(|p| p.failed);
        if failed {
            // Held: the canvas draws the GPU proxy's texture, the Navigator its last picture.
            assert!(held_proxy(h.state_mut(), 0).is_some(), "an unfiltered frame between the failure and the CPU preview");
            let (nav, _) = navigator_doc(h.state_mut(), 0).expect("the Navigator holds its picture");
            assert!(std::sync::Arc::ptr_eq(&nav, &nav_before));
            held_frames += 1;
        }
        assert!(std::time::Instant::now() < deadline, "the CPU preview never took over");
    }
    assert!(h.state().filter_gpu_preview.as_ref().is_some_and(|p| p.failed), "the GPU failed");
    h.run_steps(3);
    assert!(!on_gpu(h.state_mut(), 0));
    assert!(gpu_proxy(h.state_mut(), 0).is_none() && held_proxy(h.state_mut(), 0).is_none(), "the CPU preview shows now");
    assert!(navigator_doc(h.state_mut(), 0).is_none(), "the Navigator shows the CPU preview");
    assert!(held_frames >= 1, "no frame came between the failure and the CPU preview: nothing was checked");
}

/// Only the document's main canvas gives the dialog's preview pane its GPU view: another canvas of the same document (a
/// floating window, perhaps on another display) must not replace it.
#[test]
fn only_the_main_canvas_gives_the_preview_window_its_view() {
    let _guard = photocraft_testkit::gpu_lock();
    let Ok(rs) = std::panic::catch_unwind(|| egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())) else {
        assert!(std::env::var_os("PHOTOCRAFT_REQUIRE_GPU_TESTS").is_none(), "no GPU adapter");
        return;
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.set_wgpu(rs);
    app.run("file.new", json!({"width": 640, "height": 480})).unwrap();
    let doc = app.session.active().unwrap().doc.id;
    // The app's own context: the canvas needs its runtime (commands, theme).
    let ctx = app.ctx().clone();
    app.sync_views();
    let view = app.ui.views[0].clone();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let main = crate::canvas::CanvasHost::main(0);
    let window = crate::canvas::CanvasHost { idx: 0, window: Some(7) };
    for (host, is_main) in [(window, false), (main, true)] {
        crate::testing::run_ui(&ctx, Default::default(), |ui| {
            crate::canvas::canvas_view(&mut app, ui, host, rect, view.clone(), true);
        });
        assert!(app.perf.gpu, "drawn on the GPU canvas");
        assert_eq!(app.canvas_gpu.contains_key(&doc), is_main, "main canvas: {is_main}");
    }
}

/// Sets every field of `params` (an object) of dialog `id`; its Preview box is on.
fn set_params(h: &mut Harness, id: DialogId, params: &serde_json::Value) {
    let ctx = h.ctx.clone();
    for (name, value) in params.as_object().expect("an object of fields") {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, name, value.clone()).unwrap_or_else(|error| panic!("the dialog takes {name}: {error}"));
    }
}

/// Opens the dialog of `command` in place of dialog `open`, with `params`.
fn reopen(h: &mut Harness, open: DialogId, command: &str, params: &serde_json::Value) -> DialogId {
    crate::dialogs::testing::cancel(h.state_mut(), open).unwrap();
    crate::filter_dialog::open(h.state_mut(), command).unwrap();
    // A hosted form loads its values when it first shows.
    h.run_steps(2);
    let id = top_dialog(h);
    set_params(h, id, params);
    id
}

/// Phase 4: Unsharp Mask previews on the GPU at 100 %, matching the CPU preview, and it isn't
/// the unsharpened image.
#[test]
fn unsharp_mask_previews_on_the_gpu() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, blur)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    let id = reopen(&mut h, blur, UNSHARP, &json!({"amount": 200.0, "radius": 3.0, "threshold": 0.0}));
    settle(&mut h, |app| on_gpu(app, 0));
    assert!(h.state().filter_preview.as_ref().is_none_or(|p| p.result.is_none()), "the CPU preview stands aside");
    for params in [json!({"amount": 200.0, "radius": 3.0, "threshold": 0.0}), json!({"amount": 120.0, "radius": 8.0, "threshold": 4.0})] {
        set_params(&mut h, id, &params);
        h.run_steps(3);
        assert!(on_gpu(h.state_mut(), 0));
        let what = format!("unsharp {params}");
        let oracle = {
            let st = h.state().session.active().unwrap();
            std::sync::Arc::new(crate::filter_dialog::preview_document(&st.doc, st.active_layer, UNSHARP, &params, 1).unwrap())
        };
        let plain = h.state().session.active().unwrap().doc.clone();
        let shown = probes_named(&mut h, Some(&what));
        let (mut checked, mut differs) = (0, 0);
        for (p, px) in &shown {
            let (want, alpha) = expected_in(h.state(), &oracle, *p);
            if alpha < 0.999 {
                continue;
            }
            assert!(within(&want, *px), "{what}: at {p:?} the canvas shows {px:?}, the CPU {want:?}");
            checked += 1;
            differs += usize::from(!within(&expected_around(h.state(), &plain, *p, 0).0, *px));
        }
        assert!(checked >= 40 && differs >= 10, "{what}: {checked} probes checked, {differs} differ from the unsharpened image");
    }
}

/// Zoomed out, Unsharp Mask's proxy texture matches the CPU's proxy preview exactly (as for the
/// blur), its radius scaled by the factor and its amount and threshold as they are.
#[test]
fn unsharp_mask_previews_on_the_gpu_proxy() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, blur)) = harness_sized(4.0, true, [3000, 2400]) else { return };
    if !gpu_path(&h) {
        return;
    }
    let params = json!({"amount": 250.0, "radius": 6.0, "threshold": 0.0});
    reopen(&mut h, blur, UNSHARP, &params);
    h.state_mut().ui.views[0].zoom = 0.25;
    settle(&mut h, |app| app.filter_gpu_preview.as_ref().is_some_and(|p| p.proxy.as_ref().is_some_and(|g| g.drawn.is_some())));
    assert!(on_gpu(h.state_mut(), 0), "the GPU previews zoomed out");
    let (k, key, size) = gpu_proxy(h.state_mut(), 0).expect("the proxy");
    assert_eq!(k, 2);
    let oracle = {
        let st = h.state().session.active().unwrap();
        crate::filter_dialog::preview_document(&st.doc, st.active_layer, UNSHARP, &params, 2).unwrap()
    };
    let (_, tsize, texels) = h.state().gpu.as_ref().unwrap().read_texels(key).expect("the proxy texture");
    assert_eq!(tsize, size);
    let premul = |c: &[f32; 4]| [c[0] * c[3], c[1] * c[3], c[2] * c[3]];
    let off = |cpu: &photocraft_compose::Buffer| {
        cpu.px.iter().zip(&texels).map(|(c, g)| premul(c).iter().zip(g).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max)).fold(0.0, f32::max)
    };
    let worst = off(&photocraft_compose::flatten(&oracle));
    assert!(worst <= 1.5 / 255.0, "the proxy texture is {:.2}/255 off the CPU's proxy preview", worst * 255.0);
    let plain = off(&photocraft_compose::flatten(&crate::adjust_preview::proxy_base(&h.state().session.active().unwrap().doc, 2)));
    assert!(plain > 10.0 / 255.0, "the unsharpened proxy is only {:.2}/255 off", plain * 255.0);
}

/// Phase 4: High Pass and Box Blur preview on the GPU at 100 %, matching the CPU preview.
#[test]
fn high_pass_and_box_blur_preview_on_the_gpu() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, mut open)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    for (command, params) in [(HIGH_PASS, json!({"radius": 6.0})), (BOX_BLUR, json!({"radius": 3.0})), (BOX_BLUR, json!({"radius": 12.0}))] {
        open = reopen(&mut h, open, command, &params);
        settle(&mut h, |app| on_gpu(app, 0));
        assert!(h.state().filter_preview.as_ref().is_none_or(|p| p.result.is_none()), "{command}: the CPU preview stands aside");
        let what = format!("{command} {params}");
        let oracle = {
            let st = h.state().session.active().unwrap();
            std::sync::Arc::new(crate::filter_dialog::preview_document(&st.doc, st.active_layer, command, &params, 1).unwrap())
        };
        let plain = h.state().session.active().unwrap().doc.clone();
        let shown = probes_named(&mut h, Some(&what));
        let (mut checked, mut differs) = (0, 0);
        for (p, px) in &shown {
            let (want, alpha) = expected_in(h.state(), &oracle, *p);
            if alpha < 0.999 {
                continue;
            }
            assert!(within(&want, *px), "{what}: at {p:?} the canvas shows {px:?}, the CPU {want:?}");
            checked += 1;
            differs += usize::from(!within(&expected_around(h.state(), &plain, *p, 0).0, *px));
        }
        assert!(checked >= 40 && differs >= 10, "{what}: {checked} probes checked, {differs} differ from the unfiltered image");
    }
}

/// Phase 4: Minimum (Preserve Squareness), Maximum (Preserve Roundness) and Custom preview on
/// the GPU at 100 %, matching the CPU preview; a disc past the GPU's limit keeps the CPU's.
#[test]
fn minimum_maximum_and_custom_preview_on_the_gpu() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, mut open)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    let blur_more = json!([0, 0, 0, 0, 0, 0, 1, 2, 1, 0, 0, 2, 2, 2, 0, 0, 1, 2, 1, 0, 0, 0, 0, 0, 0]);
    let cases = [
        (MINIMUM, json!({"radius": 5.0, "preserve": "squareness"}), true),
        (MAXIMUM, json!({"radius": 9.0, "preserve": "roundness"}), true),
        (CUSTOM, json!({"kernel": blur_more, "scale": 14, "offset": 0}), true),
        (MAXIMUM, json!({"radius": 40.0, "preserve": "roundness"}), true),
        (MAXIMUM, json!({"radius": 150.0, "preserve": "roundness"}), false),
    ];
    for (command, params, gpu) in cases {
        open = reopen(&mut h, open, command, &params);
        let what = format!("{command} {params}");
        if !gpu {
            // The CPU worker taking this request is the decision under test. Waiting for its
            // result as well took over a minute on CI's runners (a radius-150 disc over 6 MP).
            settle(&mut h, |app| app.filter_preview_worker.running().is_some_and(|k| k.dialog == open && k.command == command));
            assert!(!on_gpu(h.state_mut(), 0), "{what}: a disc past the GPU's limit previews on the CPU");
            continue;
        }
        settle(&mut h, |app| on_gpu(app, 0));
        assert!(h.state().filter_preview.as_ref().is_none_or(|p| p.result.is_none()), "{what}: the CPU preview stands aside");
        let oracle = {
            let st = h.state().session.active().unwrap();
            std::sync::Arc::new(crate::filter_dialog::preview_document(&st.doc, st.active_layer, command, &params, 1).unwrap())
        };
        let plain = h.state().session.active().unwrap().doc.clone();
        let shown = probes_named(&mut h, Some(&what));
        let (mut checked, mut differs) = (0, 0);
        for (p, px) in &shown {
            let (want, alpha) = expected_in(h.state(), &oracle, *p);
            if alpha < 0.999 {
                continue;
            }
            assert!(within(&want, *px), "{what}: at {p:?} the canvas shows {px:?}, the CPU {want:?}");
            checked += 1;
            differs += usize::from(!within(&expected_around(h.state(), &plain, *p, 0).0, *px));
        }
        assert!(checked >= 40 && differs >= 10, "{what}: {checked} probes checked, {differs} differ from the unfiltered image");
    }
    // Closing the dialog asks the CPU preview still computing to stop.
    crate::dialogs::testing::cancel(h.state_mut(), open).unwrap();
    h.run_steps(2);
}

/// Adds a 300×200 map document (red and green ramps with steps) after the harness's document,
/// keeping the harness's document active; returns its index.
fn add_map_document(h: &mut Harness) -> usize {
    let mut map =
        photocraft_doc::Document::new("map", photocraft_geom::Size::new(300, 200), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let mut l = photocraft_doc::Layer::raster("map", map.pixel_format());
    let s = l.surface_mut().unwrap();
    let data: Vec<f32> = (0..300 * 200)
        .flat_map(|i| {
            let (x, y) = ((i % 300) as f32, (i / 300) as f32);
            [(x / 299.0 * 0.9 + 0.05 + if (i % 300) % 40 < 6 { 0.3 } else { 0.0 }).min(1.0), 1.0 - y / 199.0 * 0.8 - 0.1, 0.5, 1.0]
        })
        .collect();
    s.write_region(photocraft_geom::Rect::new(0, 0, 300, 200), &data);
    map.layers.push(l);
    let at = h.state_mut().session.add_document(map, None);
    h.state_mut().session.set_active(0);
    h.run_steps(2);
    at
}

/// Phase 4, multi-input: Displace with an open document as its map previews on the GPU at 100 %
/// and zoomed out, matching the CPU preview; with no map (or a map file) it keeps the CPU's.
#[test]
fn displace_with_an_open_map_document_previews_on_the_gpu() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, blur)) = harness_sized(4.0, true, [3000, 2400]) else { return };
    if !gpu_path(&h) {
        return;
    }
    let map = add_map_document(&mut h);
    let id = reopen(&mut h, blur, DISPLACE, &json!({}));
    // The dialog's document choice is text (`command_params` makes it the index the command takes).
    let set = |h: &mut Harness, params: &Value| {
        let mut fields = params.clone();
        if let Some(index) = fields.get("mapDocument").and_then(Value::as_i64) {
            fields["mapDocument"] = json!(index.to_string());
        }
        set_params(h, id, &fields);
    };
    for params in [
        json!({"horizontal": 10.0, "vertical": 10.0, "fit": "stretch", "undefinedAreas": "wrap", "mapDocument": map}),
        json!({"horizontal": -30.0, "vertical": 20.0, "fit": "tile", "undefinedAreas": "repeat", "mapDocument": map}),
    ] {
        set(&mut h, &params);
        settle(&mut h, |app| on_gpu(app, 0));
        assert!(h.state().filter_preview.as_ref().is_none_or(|p| p.result.is_none()), "{params}: the CPU preview stands aside");
        let what = format!("displace {params}");
        let oracle = {
            let st = h.state().session.active().unwrap();
            let docs: Vec<_> = h.state().session.documents().iter().map(|d| d.doc.clone()).collect();
            std::sync::Arc::new(
                crate::filter_dialog::preview_document_for_target(
                    &st.doc,
                    st.active_layer,
                    DISPLACE,
                    &params,
                    1,
                    None,
                    photocraft_engine::channel_cmds::ChannelTarget::Composite,
                    &docs,
                    &Default::default(),
                    None,
                )
                .unwrap(),
            )
        };
        let plain = h.state().session.active().unwrap().doc.clone();
        let shown = probes_named(&mut h, Some(&what));
        let (mut checked, mut differs) = (0, 0);
        for (p, px) in &shown {
            let (want, alpha) = expected_in(h.state(), &oracle, *p);
            if alpha < 0.999 {
                continue;
            }
            assert!(within(&want, *px), "{what}: at {p:?} the canvas shows {px:?}, the CPU {want:?}");
            checked += 1;
            differs += usize::from(!within(&expected_around(h.state(), &plain, *p, 0).0, *px));
        }
        assert!(checked >= 40 && differs >= 10, "{what}: {checked} probes checked, {differs} differ from the undisplaced image");
    }
    // The map is made once for the session, not per settings change.
    assert_eq!(h.state().filter_gpu_preview.as_ref().map(|p| p.maps.len()), Some(1));
    // The Navigator shows the displacement too: its run gets the open documents, so the map
    // document resolves (it showed the unfiltered document).
    let (nav, _) = navigator_doc(h.state_mut(), 0).expect("the Navigator's picture");
    let k = nav.size.width.max(1);
    let k = h.state().session.active().unwrap().doc.size.width.div_ceil(k);
    let plain = crate::proxy::proxy_document(&h.state().session.active().unwrap().doc, k);
    let last = json!({"horizontal": -30.0, "vertical": 20.0, "fit": "tile", "undefinedAreas": "repeat", "mapDocument": map});
    let want = {
        let st = h.state().session.active().unwrap();
        let docs: Vec<_> = h.state().session.documents().iter().map(|d| d.doc.clone()).collect();
        crate::filter_dialog::preview_document_for_target(
            &st.doc,
            st.active_layer,
            DISPLACE,
            &last,
            k,
            None,
            photocraft_engine::channel_cmds::ChannelTarget::Composite,
            &docs,
            &Default::default(),
            None,
        )
        .unwrap()
    };
    let (shown, plain, want) = (photocraft_compose::flatten(&nav), photocraft_compose::flatten(&plain), photocraft_compose::flatten(&want));
    assert_eq!(shown.px, want.px, "the Navigator: the CPU preview at its factor");
    assert_ne!(shown.px, plain.px, "displaced, not the plain document");
    // Zoomed out: the proxy, with its own reduced map.
    h.state_mut().ui.views[0].zoom = 0.25;
    settle(&mut h, |app| app.filter_gpu_preview.as_ref().is_some_and(|p| p.proxy.as_ref().is_some_and(|g| g.drawn.is_some())));
    assert!(on_gpu(h.state_mut(), 0), "zoomed out on the GPU");
    let maps = h.state().filter_gpu_preview.as_ref().unwrap().maps.iter().map(|(k, _)| k.3).collect::<Vec<_>>();
    assert!(maps.contains(&2), "the proxy's map: {maps:?}");
    // The proxy texture against the CPU's proxy preview (its map reduced the same way).
    let last = json!({"horizontal": -30.0, "vertical": 20.0, "fit": "tile", "undefinedAreas": "repeat", "mapDocument": map});
    let (k, key, size) = gpu_proxy(h.state_mut(), 0).expect("the proxy");
    assert_eq!(k, 2);
    let oracle = {
        let st = h.state().session.active().unwrap();
        let docs: Vec<_> = h.state().session.documents().iter().map(|d| d.doc.clone()).collect();
        crate::filter_dialog::preview_document_for_target(
            &st.doc,
            st.active_layer,
            DISPLACE,
            &last,
            2,
            None,
            photocraft_engine::channel_cmds::ChannelTarget::Composite,
            &docs,
            &Default::default(),
            None,
        )
        .unwrap()
    };
    let (_, tsize, texels) = h.state().gpu.as_ref().unwrap().read_texels(key).expect("the proxy texture");
    assert_eq!(tsize, size);
    let cpu = photocraft_compose::flatten(&oracle);
    let worst = cpu.px.iter().zip(&texels).map(|(c, g)| (0..3).map(|i| (c[i] * c[3] - g[i]).abs()).fold(0.0f32, f32::max)).fold(0.0, f32::max);
    assert!(worst <= 1.5 / 255.0, "the displaced proxy is {:.2}/255 off the CPU's proxy preview", worst * 255.0);
    // No map document: the CPU's (which has none to show either).
    h.state_mut().ui.views[0].zoom = 1.0;
    set(&mut h, &json!({"mapDocument": -1}));
    h.run_steps(4);
    assert!(!on_gpu(h.state_mut(), 0), "no map, no GPU preview");
    // Remembered, so the session isn't measured and built again every frame…
    let refused = h.state().filter_gpu_refused;
    assert!(refused.is_some(), "the refused settings are kept");
    h.run_steps(2);
    assert_eq!(h.state().filter_gpu_refused, refused);
    // …and new settings try again.
    set(&mut h, &json!({"mapDocument": map}));
    settle(&mut h, |app| on_gpu(app, 0));
    assert!(h.state().filter_gpu_refused.is_none());
}

/// Phase 4: the distort filters preview on the GPU at 100 %, matching the CPU preview (a few of
/// them through the app: the mappings themselves are covered in `photocraft-gpu`'s parity tests).
#[test]
fn distort_filters_preview_on_the_gpu() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, mut open)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    let cases = [
        ("filter.distort.twirl", json!({"angle": 120.0})),
        (
            "filter.distort.wave",
            json!({"generators": 3, "wavelengthMin": 30, "wavelengthMax": 200, "amplitudeMin": 10, "amplitudeMax": 40, "type": "sine", "undefinedAreas": "wrap", "seed": 3}),
        ),
        ("filter.distort.polarCoordinates", json!({"mode": "rectangularToPolar"})),
        ("filter.distort.shear", json!({"amount": 60.0, "undefinedAreas": "repeat"})),
    ];
    for (command, params) in cases {
        open = reopen(&mut h, open, command, &params);
        settle(&mut h, |app| on_gpu(app, 0));
        assert!(h.state().filter_preview.as_ref().is_none_or(|p| p.result.is_none()), "{command}: the CPU preview stands aside");
        let what = format!("{command} {params}");
        let oracle = {
            let st = h.state().session.active().unwrap();
            std::sync::Arc::new(crate::filter_dialog::preview_document(&st.doc, st.active_layer, command, &params, 1).unwrap())
        };
        let plain = h.state().session.active().unwrap().doc.clone();
        let shown = probes_named(&mut h, Some(&what));
        let (mut checked, mut differs) = (0, 0);
        for (p, px) in &shown {
            let (want, alpha) = expected_in(h.state(), &oracle, *p);
            if alpha < 0.999 {
                continue;
            }
            assert!(within(&want, *px), "{what}: at {p:?} the canvas shows {px:?}, the CPU {want:?}");
            checked += 1;
            differs += usize::from(!within(&expected_around(h.state(), &plain, *p, 0).0, *px));
        }
        assert!(checked >= 40 && differs >= 10, "{what}: {checked} probes checked, {differs} differ from the undistorted image");
    }
}

/// Phase 4: Lens Blur previews on the GPU at 100 %, matching the CPU preview, with each depth
/// source: none (with Specular Highlights), the layer's transparency, its layer mask and an
/// alpha channel (the second inputs, read as the engine reads them), and noise.
#[test]
fn lens_blur_previews_on_the_gpu() {
    let _guard = photocraft_testkit::gpu_lock();

    // Big enough for a reduced proxy when zoomed out.
    let Some((mut h, mut open)) = harness_sized(4.0, true, [3000, 2400]) else { return };
    if !gpu_path(&h) {
        return;
    }
    h.state_mut()
        .session
        .edit("Depth", |doc, _| {
            let (w, ht) = (doc.bounds().width(), doc.bounds().height());
            let across: Vec<f32> = (0..w * ht).map(|i| (i % w) as f32 / w as f32).collect();
            let down: Vec<f32> = (0..w * ht).map(|i| (i / w) as f32 / ht as f32).collect();
            let mut mask = photocraft_doc::LayerMask::reveal_all();
            mask.surface.write_region(doc.bounds(), &across);
            // Disabled, so it doesn't hide the layer: Lens Blur reads its depth all the same.
            mask.enabled = false;
            doc.layers[0].mask = Some(mask);
            let mut s = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
            s.write_region(doc.bounds(), &down);
            doc.channels.push(photocraft_doc::AlphaChannel::new("Depth", s));
            Ok(())
        })
        .unwrap();
    let cases = [
        json!({"radius": 25, "shape": "hexagon", "brightness": 60, "threshold": 120, "depthMap": "none"}),
        json!({"radius": 20, "shape": "pentagon", "bladeCurvature": 40, "depthMap": "transparency", "focalDistance": 0}),
        json!({"radius": 30, "shape": "octagon", "rotation": 30, "depthMap": "layerMask", "focalDistance": 0}),
        json!({"radius": 15, "depthMap": "channel", "depthChannel": 0, "focalDistance": 60, "invert": true, "noise": 30, "distribution": "gaussian", "seed": 4}),
    ];
    for params in cases.clone() {
        // The dialog's Source menu names an alpha channel `channel:N` (`command_params` splits it).
        let mut fields = params.clone();
        if fields.get("depthMap").and_then(Value::as_str) == Some("channel") {
            let index = fields.as_object_mut().and_then(|o| o.remove("depthChannel")).and_then(|v| v.as_u64()).unwrap_or(0);
            fields["depthMap"] = json!(format!("channel:{index}"));
        }
        open = reopen(&mut h, open, LENS_BLUR, &fields);
        settle(&mut h, |app| on_gpu(app, 0));
        assert!(h.state().filter_preview.as_ref().is_none_or(|p| p.result.is_none()), "{params}: the CPU preview stands aside");
        let what = format!("Lens Blur {params}");
        let oracle = {
            let st = h.state().session.active().unwrap();
            std::sync::Arc::new(crate::filter_dialog::preview_document(&st.doc, st.active_layer, LENS_BLUR, &params, 1).unwrap())
        };
        let plain = h.state().session.active().unwrap().doc.clone();
        let shown = probes_named(&mut h, Some(&what));
        let (mut checked, mut differs) = (0, 0);
        for (p, px) in &shown {
            let (want, alpha) = expected_in(h.state(), &oracle, *p);
            if alpha < 0.999 {
                continue;
            }
            assert!(within(&want, *px), "{what}: at {p:?} the canvas shows {px:?}, the CPU {want:?}");
            checked += 1;
            differs += usize::from(!within(&expected_around(h.state(), &plain, *p, 0).0, *px));
        }
        assert!(checked >= 40 && differs >= 10, "{what}: {checked} probes checked, {differs} differ from the unblurred image");
    }
    // Zoomed out: the proxy, its depth channel reduced the same way, against the CPU's proxy
    // preview (the last case's settings).
    let last = cases.last().unwrap().clone();
    h.state_mut().ui.views[0].zoom = 0.25;
    settle(&mut h, |app| app.filter_gpu_preview.as_ref().is_some_and(|p| p.proxy.as_ref().is_some_and(|g| g.drawn.is_some())));
    assert!(on_gpu(h.state_mut(), 0), "zoomed out on the GPU");
    let depths = h.state().filter_gpu_preview.as_ref().unwrap().depths.iter().map(|(k, _)| k.0).collect::<Vec<_>>();
    assert!(depths.contains(&2), "the proxy's depth map: {depths:?}");
    let (k, key, size) = gpu_proxy(h.state_mut(), 0).expect("the proxy");
    assert_eq!(k, 2);
    let oracle = {
        let st = h.state().session.active().unwrap();
        crate::filter_dialog::preview_document(&st.doc, st.active_layer, LENS_BLUR, &last, 2).unwrap()
    };
    let (_, tsize, texels) = h.state().gpu.as_ref().unwrap().read_texels(key).expect("the proxy texture");
    assert_eq!(tsize, size);
    let cpu = photocraft_compose::flatten(&oracle);
    let worst = cpu.px.iter().zip(&texels).map(|(c, g)| (0..3).map(|i| (c[i] * c[3] - g[i]).abs()).fold(0.0f32, f32::max)).fold(0.0, f32::max);
    assert!(worst <= 1.5 / 255.0, "the lens-blurred proxy is {:.2}/255 off the CPU's proxy preview", worst * 255.0);
}

/// A Lens Blur depth channel belongs to the document the dialog opened on: with another document active under the dialog,
/// the GPU preview refuses it as the CPU preview does, rather than read that document's channel.
#[test]
fn a_depth_channel_of_another_document_is_not_previewed_on_the_gpu() {
    let _guard = photocraft_testkit::gpu_lock();
    let Some((mut h, open)) = harness(4.0, true) else { return };
    if !gpu_path(&h) {
        return;
    }
    let add_channel = |h: &mut Harness| {
        h.state_mut()
            .session
            .edit("Depth", |doc, _| {
                let mut s = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
                s.fill_rect(doc.bounds(), &[0.5]);
                doc.channels.push(photocraft_doc::AlphaChannel::new("Depth", s));
                Ok(())
            })
            .unwrap();
    };
    add_channel(&mut h);
    reopen(&mut h, open, LENS_BLUR, &json!({"radius": 10, "depthMap": "channel:0"}));
    settle(&mut h, |app| on_gpu(app, 0));
    h.state_mut().run("file.new", json!({"width": 2000, "height": 1500})).unwrap();
    add_channel(&mut h);
    let other = h.state().session.active_index().unwrap();
    assert!(!on_gpu(h.state_mut(), other), "the other document's channel is not read");
    assert!(display_doc(h.state_mut(), other).is_none(), "and nothing previews on it");
}
