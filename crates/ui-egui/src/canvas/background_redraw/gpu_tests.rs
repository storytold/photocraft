//! Background full CPU redraws (#4024) on a device: the GPU tests skip when there is no adapter.

use super::*;
use photocraft_engine::color_cmds::ColorExt;
use serde_json::json;

struct Gpu {
    harness: egui_kittest::Harness<'static, Box<PhotocraftApp>>,
    observer: GpuCanvas,
}

/// The app on a real device with background jobs, or `None` without a GPU adapter.
fn gpu_app() -> Option<Gpu> {
    let observer = Arc::new(std::sync::Mutex::new(None));
    let observer_out = observer.clone();
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        egui_kittest::Harness::builder()
            .with_size(egui::vec2(1000.0, 700.0))
            .with_pixels_per_point(1.0)
            .with_max_steps(64)
            .wgpu_setup(crate::gpu_canvas::wgpu_setup())
            .build_eframe(move |cc| {
                PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
                let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
                if let Some(rs) = cc.wgpu_render_state.as_ref() {
                    *observer_out.lock().expect("observer") = Some(GpuCanvas::new(rs));
                    app.set_wgpu(rs.clone());
                }
                app.background_jobs = true;
                app
            })
    }));
    let Ok(harness) = built else {
        eprintln!("skipping: no GPU adapter");
        return None;
    };
    let observer = observer.lock().expect("observer").take()?;
    Some(Gpu { harness, observer })
}

/// A document the wgpu compositor leaves to the CPU: its top layer has a Stroke and a Stroke Emboss
/// effect, and also Blend If.
fn cpu_only_document(app: &mut PhotocraftApp, w: u32, h: u32) -> DocId {
    cpu_only_document_with_fill(app, w, h, None)
}

/// A canvas above the production defer threshold, with expensive layer effects confined to
/// a small patch. The patch crosses a block corner so the effect is still rendered by multiple
/// blocks without building full-canvas effect maps under coverage instrumentation.
fn large_cpu_only_document(app: &mut PhotocraftApp) -> DocId {
    let patch = Rect::new(BLOCK - 64, BLOCK - 64, BLOCK + 64, BLOCK + 64);
    cpu_only_document_with_fill(app, 2600, 1700, Some(patch))
}

fn cpu_only_document_with_fill(app: &mut PhotocraftApp, w: u32, h: u32, fill: Option<Rect>) -> DocId {
    app.run("file.new", json!({"width": w, "height": h, "background": "#336699"})).expect("new");
    app.run("layer.new.layer", json!({})).expect("layer");
    if let Some(rect) = fill {
        app.run("select.rect", json!({"x": rect.x0, "y": rect.y0, "width": rect.width(), "height": rect.height()})).expect("select fill area");
    }
    app.run("edit.fill", json!({"color": "#cc8844"})).expect("fill");
    if fill.is_some() {
        app.run("select.deselect", json!({})).expect("deselect");
    }
    app.run("layer.layerStyle.stroke", json!({"size": 2, "color": "#ff0000", "position": "inside"})).expect("stroke");
    app.run("layer.layerStyle.bevelEmboss", json!({"style": "stroke", "size": 6, "depth": 200})).expect("stroke emboss");
    app.run("layer.layerStyle.blendingOptions", json!({"opacity": 60, "blendIf": {"channel": "gray", "underlying": [0, 10, 245, 255]}}))
        .expect("blending options");
    app.session.active().expect("document").doc.id
}

/// The thresholds a small-document test sets on its own canvas (#15370). `SMALL_DEFER_PX` sits
/// under the 786 k px of the document below, so a full refresh of it still reaches the deferred
/// branch, and `SMALL_BLOCK` cuts it into the same 4 × 3 = 12 blocks the 4096 × 3072 ones had at
/// [`BLOCK`]: still more than [`BATCH`], so the held worker really does have blocks left to draw
/// when an edit lands. 256 px is a whole render tile and a power of two, as [`BLOCK`] is, so the
/// blocks here have the shape production draws rather than sub-tile rects. And the 230 × 170 corner
/// edit damages one 256 px tile (65 k px), under `SMALL_DEFER_PX`, so it is still an edit drawn at
/// once. Production canvases keep [`DEFER_PX`] and [`BLOCK`] - see
/// [`redraw_thresholds_belong_to_one_canvas`] and the tests that keep their megabyte documents.
/// `pub(super)` because the block geometry these numbers assume is pinned in `tests`, where it
/// runs on every machine; the canvas parts of them only run here, when an adapter exists (#15430).
pub(super) const SMALL_DEFER_PX: u64 = 100_000;
pub(super) const SMALL_BLOCK: i32 = 256;

/// The document the tests below use: 1024 × 768 = 786 k px, a fifth of the 4.19 MP that the
/// production [`DEFER_PX`] forces, with [`SMALL_DEFER_PX`] and [`SMALL_BLOCK`] on their canvas.
pub(super) const SMALL_W: u32 = 1024;
pub(super) const SMALL_H: u32 = 768;

/// [`gpu_app`] with the deferred-redraw thresholds lowered on the app's own canvas, so its
/// documents can be a megabyte across instead of four (#15370).
fn small_gpu_app() -> Option<Gpu> {
    let g = gpu_app()?;
    let gpu = g.harness.state().gpu.clone().expect("the app's GPU canvas");
    gpu.set_defer_px(SMALL_DEFER_PX);
    gpu.set_redraw_block(SMALL_BLOCK);
    Some(g)
}

/// The thresholds belong to one canvas (#15370): a canvas nobody lowered still defers at
/// [`DEFER_PX`] and cuts at [`BLOCK`], so a test that lowers its own can't move the defer decision
/// of a test running beside it, and no production canvas is affected. The rest of what those
/// numbers assume - the production constants and the block grid they cut the documents into - is
/// pinned in `tests::the_small_test_documents_keep_the_production_block_geometry`, which needs no
/// adapter and so runs everywhere (#15430).
#[test]
fn redraw_thresholds_belong_to_one_canvas() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(g) = small_gpu_app() else { return };
    let app_gpu = g.harness.state().gpu.clone().expect("the app's GPU canvas");
    assert_eq!(app_gpu.defer_px(), SMALL_DEFER_PX, "the test asked for a lower threshold");
    assert_eq!(app_gpu.redraw_block(), SMALL_BLOCK, "and a smaller block");
    assert_eq!(g.observer.defer_px(), crate::gpu_canvas::DEFER_PX, "another canvas on the same device keeps the production threshold");
    assert_eq!(g.observer.redraw_block(), BLOCK, "and the production block side");
}

/// Frames until no redraw is running.
fn settle(g: &mut Gpu) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        g.harness.step();
        if g.harness.state().redraws.is_empty() {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "the redraw didn't finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Run the frame that starts `doc`'s redraw with its worker held before the first batch, and wait
/// until that very worker reaches the hold: the redraw runs, every block still to draw, until the
/// returned guard drops. Without it a test that needs the redraw still running at its next frame
/// races the worker: a fast machine draws the document first, and so does a slow frame (a
/// software adapter's uploads) that keeps taking blocks as they land until the last one.
fn start_held_redraw(g: &mut Gpu, doc: DocId) -> HoldRedraws {
    let held = hold_redraws();
    g.harness.step();
    let generation = g.harness.state().redraws.get(&doc).expect("the frame started a redraw").worker_generation;
    assert!(wait_for_held_redraw(g.harness.state(), doc, generation, std::time::Duration::from_secs(10)), "the redraw worker never reached the pre-batch hold");
    held
}

/// The canvas texture of `doc` against the synchronous CPU refresh of the current document.
fn assert_matches_synchronous(g: &mut Gpu, doc: DocId) {
    let app = g.harness.state_mut();
    let d = app.session.active().expect("document").doc.clone();
    let (display, _) = crate::canvas::canvas_display(app, &d, None);
    let reference = doc.0 ^ (1u64 << 60);
    g.observer.upload_composite(reference, &d, display.as_deref());
    let (_, size, shown) = g.observer.read_texels(doc.0).expect("canvas texture");
    let (_, _, want) = g.observer.read_texels(reference).expect("reference texture");
    assert_eq!(size, [d.size.width, d.size.height]);
    let differ = shown.iter().zip(&want).filter(|(a, b)| a != b).count();
    assert_eq!(differ, 0, "{differ} texels differ from the synchronous refresh");
}

/// The one background-redraw test that keeps today's thresholds: 2600 × 1700 is just over
/// [`DEFER_PX`] (4.19 MP), so this is the production defer decision and the production [`BLOCK`]
/// grid (3 × 2 = 6 blocks, over [`BATCH`]) - a raised constant would stop the frame deferring here
/// (#15370). `kept_composites_go_when_a_small_edit_grows_the_document_past_the_cap` pins the other
/// side of the same default: 2 MP of new pixels does not defer.
#[test]
fn a_full_cpu_refresh_draws_in_the_background_with_the_synchronous_pixels() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = gpu_app() else { return };
    let doc = large_cpu_only_document(g.harness.state_mut());
    // Held, so the frame's later runs can't see the redraw already finished.
    let held = hold_redraws();
    g.harness.step();
    assert!(g.harness.state().redraws.contains_key(&doc), "the frame started a redraw instead of compositing inline");
    drop(held);
    settle(&mut g);
    let app = g.harness.state();
    assert_eq!(app.perf.last_refresh, "background");
    assert!(app.perf.gpu_fallback.as_deref().is_some_and(|f| f.contains("Stroke Emboss")), "{:?}", app.perf.gpu_fallback);
    assert_matches_synchronous(&mut g, doc);
}

/// Free Transform replaces the source pixels even while the GPU texture is still updating.
#[test]
fn artboard_free_transform_uses_current_pixels_during_a_deferred_redraw() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), 720, 320);
    let app = g.harness.state_mut();
    app.run("layer.new.artboard", json!({"rect": [0, 0, 380, 320], "background": "white"})).unwrap();
    let board = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 120, "height": 80})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    assert_eq!(app.session.active().unwrap().doc.artboard_of(layer), Some(board));
    app.ui.tool = crate::state::Tool::Move;
    app.ui.extras.snap = false;
    app.ui.view.show.smart_guides = false;
    app.ui.panels.context_task_bar = false;
    let gpu = app.gpu.clone().expect("the app's GPU canvas");
    gpu.set_defer_px(1);
    settle(&mut g);

    let screen = |g: &Gpu, p| crate::canvas::testing::to_screen(g.harness.state(), p);
    let pixels = |g: &mut Gpu| {
        let points = [[100.0, 88.0], [270.0, 196.0]].map(|p| screen(g, p));
        let image = g.harness.render().unwrap();
        points.map(|p| image.get_pixel(p.x as u32, p.y as u32).0)
    };
    let [original, paper] = pixels(&mut g);
    assert_ne!(original, paper, "the image is visible at its original position");

    let ctx = g.harness.ctx.clone();
    crate::menus::invoke(g.harness.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    let held = start_held_redraw(&mut g, doc);
    let from = screen(&g, [120.0, 100.0]);
    let to = screen(&g, [290.0, 208.0]);
    g.harness.hover_at(from);
    g.harness.step();
    g.harness.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    g.harness.step();
    g.harness.hover_at(to);
    g.harness.run_steps(2);

    assert_eq!(pixels(&mut g), [paper, original], "the canvas must show the image once, at the new position");
    g.harness.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    g.harness.run_steps(2);
    assert!(crate::menus::is_enabled(g.harness.state(), "edit.undo"));
    g.harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    g.harness.run_steps(2);
    assert_eq!(pixels(&mut g), [original, paper], "Ctrl+Z restores the preview position");
    drop(held);
    settle(&mut g);
    assert_eq!(pixels(&mut g), [original, paper], "the finished GPU redraw matches the preview");
}

#[test]
fn an_edit_during_a_redraw_is_not_overwritten_by_blocks_drawn_before_it() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    // Hold the worker before its first batch and wait until this very worker acknowledges that
    // hold: when the fill lands, all 12 blocks of this 4×3 document are still to draw by it.
    // Without the hold a fast machine finishes them before the next frame, so the edit never
    // races the worker and this test only checked a completed redraw; without the per-worker
    // acknowledgement an edit could beat the worker to the hold, and its restarted replacement
    // would satisfy the checks.
    let held = hold_redraws();
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    g.harness.step();
    let generation = g.harness.state().redraws.get(&doc).expect("the frame started a redraw").worker_generation;
    assert!(
        wait_for_held_redraw(g.harness.state(), doc, generation, std::time::Duration::from_secs(10)),
        "the redraw worker never reached the pre-batch hold; an edit would race an unstarted redraw"
    );
    // A corner, drawn last (farthest from the view's centre), changes on a layer of its own while
    // the redraw runs: a small edit, drawn at once.
    g.harness.state_mut().run("layer.new.layer", json!({})).expect("layer");
    g.harness.step();
    g.harness.state_mut().run("select.rect", json!({"x": 780, "y": 580, "width": 230, "height": 170})).expect("select");
    g.harness.step();
    g.harness.state_mut().run("edit.fill", json!({"color": "#22ee22"})).expect("fill");
    g.harness.step();
    assert_eq!(g.harness.state().perf.last_refresh, "rect", "the fill's damage was drawn synchronously");
    // Still running with blocks to draw, and drawing the edited document, not the state before it.
    let current = g.harness.state().session.active().expect("document").doc.clone();
    let r = g.harness.state().redraws.get(&doc).expect("the redraw goes on");
    assert!(r.pending.iter().any(|p| *p), "blocks are still to draw");
    assert!(Arc::ptr_eq(&r.doc, &current) || *r.doc == *current, "the blocks left draw the edit");
    drop(held);
    settle(&mut g);
    assert_matches_synchronous(&mut g, doc);
}

#[test]
fn an_edit_damaging_most_of_a_large_document_is_drawn_in_the_background_too() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    settle(&mut g);
    // Filling most of the Blend If layer touches tiles all over it: the whole canvas (a fill of a
    // small part damages only its own tiles, #9329).
    g.harness.state_mut().run("select.rect", json!({"x": 10, "y": 10, "width": 1000, "height": 740})).expect("select");
    g.harness.step();
    g.harness.state_mut().run("edit.fill", json!({"color": "#22ee22"})).expect("fill");
    assert_eq!(g.harness.state().session.active().expect("document").last_damage, Some(Rect::new(0, 0, SMALL_W as i32, SMALL_H as i32)));
    g.harness.step();
    assert!(g.harness.state().redraws.contains_key(&doc), "not composited inline: {}", g.harness.state().perf.last_refresh);
    settle(&mut g);
    assert_eq!(g.harness.state().perf.last_refresh, "background");
    assert_matches_synchronous(&mut g, doc);
}

#[test]
fn showing_a_hidden_layer_again_reuses_the_redraw_from_before_it_was_hidden() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    let layer = g.harness.state().session.active().and_then(|st| st.active_layer).expect("layer");
    settle(&mut g);
    assert_eq!(g.harness.state().perf.last_refresh, "background");
    g.harness.state_mut().run("layer.setProps", json!({"layer": layer.0, "visible": false})).expect("hide");
    settle(&mut g);
    // Back to the state drawn before: its blocks come back, nothing is composited.
    g.harness.state_mut().run("layer.setProps", json!({"layer": layer.0, "visible": true})).expect("show");
    g.harness.step();
    assert!(g.harness.state().redraws.is_empty(), "no redraw: {}", g.harness.state().perf.last_refresh);
    assert_eq!(g.harness.state().perf.last_refresh, KEPT);
    assert_matches_synchronous(&mut g, doc);
    // A real change composites again. `last_refresh` is only set when that redraw finishes, so
    // check that one started, then that it was a composite rather than kept blocks.
    g.harness.state_mut().run("layer.setProps", json!({"layer": layer.0, "opacity": 0.3})).expect("opacity");
    g.harness.step();
    assert!(g.harness.state().redraws.contains_key(&doc), "not served from kept blocks: {}", g.harness.state().perf.last_refresh);
    settle(&mut g);
    assert_eq!(g.harness.state().perf.last_refresh, "background");
    assert_matches_synchronous(&mut g, doc);
}

/// #6533: over the wgpu compositor, an edit at the top of the stack redraws from the CPU
/// compositor's prefix cache, which the redraw before it filled, with the synchronous pixels.
#[test]
fn an_edit_at_the_top_of_the_stack_redraws_from_the_cached_composite_below_it() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    g.harness.state_mut().run("layer.newAdjustmentLayer.levels", json!({"gamma": 1.2})).expect("levels");
    let levels = g.harness.state().session.active().and_then(|st| st.active_layer).expect("layer");
    settle(&mut g);
    assert_matches_synchronous(&mut g, doc);
    let hits = |g: &Gpu| g.harness.state().gpu.as_ref().expect("gpu canvas").cpu_prefix().hits();
    let before = hits(&g);
    for gamma in [0.8, 1.4] {
        g.harness.state_mut().run("layer.setAdjustment", json!({"layer": levels.0, "gamma": gamma})).expect("settings");
        g.harness.step();
        assert!(g.harness.state().redraws.contains_key(&doc), "a redraw: {}", g.harness.state().perf.last_refresh);
        settle(&mut g);
        assert_matches_synchronous(&mut g, doc);
    }
    // Each redraw's blocks are whole render tiles, every one resumed from its composite below the
    // levels layer.
    let tiles = u64::from(SMALL_W.div_ceil(256) * SMALL_H.div_ceil(256));
    let served = hits(&g) - before;
    assert!(served >= 2 * tiles, "{served} tiles came from the cache");
}

/// Memory Usage lowered while a redraw runs: the finished composite is kept within what it leaves
/// now, not what it left when the redraw began.
#[test]
fn a_redraw_finishing_after_memory_usage_drops_keeps_nothing_over_it() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    let held = start_held_redraw(&mut g, doc);
    // Less than the document's memory_bytes (layers plus history: 6 MB for this 1024x768
    // document): nothing is left for kept composites.
    g.harness.state_mut().session.edit_prefs(|p| p.performance.memory_usage_mb = 1);
    drop(held);
    settle(&mut g);
    assert!(g.harness.state().kept.entries.is_empty(), "a composite was kept over the current cap");
}

/// #10126: the CPU compositor's prefix cache stays within what Memory Usage leaves, as kept
/// composites do, rather than a fixed amount for the document's life.
#[test]
fn the_prefix_cache_holds_nothing_when_memory_usage_leaves_nothing() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    g.harness.state_mut().run("layer.newAdjustmentLayer.levels", json!({"gamma": 1.2})).expect("levels");
    settle(&mut g);
    let bytes = |g: &Gpu| g.harness.state().gpu.as_ref().expect("gpu canvas").cpu_prefix().bytes();
    assert!(bytes(&g) > 0, "the redraw filled the cache");
    // Less than the document's memory_bytes: nothing is left beside its pixels and History.
    g.harness.state_mut().session.edit_prefs(|p| p.performance.memory_usage_mb = 1);
    let levels = g.harness.state().session.active().and_then(|st| st.active_layer).expect("layer");
    g.harness.state_mut().run("layer.setAdjustment", json!({"layer": levels.0, "gamma": 0.8})).expect("settings");
    settle(&mut g);
    assert_matches_synchronous(&mut g, doc);
    assert_eq!(bytes(&g), 0, "composites cached over Memory Usage");
}

/// The cache is sized when the CPU compositor draws, not in frames the GPU draws: the first CPU redraw must
/// already keep to Memory Usage.
#[test]
fn the_first_cpu_redraw_caches_nothing_when_memory_usage_leaves_nothing() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    g.harness.state_mut().session.edit_prefs(|p| p.performance.memory_usage_mb = 1);
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    g.harness.state_mut().run("layer.newAdjustmentLayer.levels", json!({"gamma": 1.2})).expect("levels");
    settle(&mut g);
    assert_matches_synchronous(&mut g, doc);
    assert_eq!(g.harness.state().gpu.as_ref().expect("gpu canvas").cpu_prefix().bytes(), 0, "composites cached over Memory Usage");
}

/// Composites cached while the GPU compositor was still building go once it draws the document; held, they
/// would have every later frame count the document's memory to size them.
#[test]
fn the_gpu_drawing_a_document_again_frees_its_cached_composites() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let gpu = g.harness.state().gpu.as_ref().expect("gpu canvas").clone();
    gpu.simulate_compositor_build();
    g.harness.state_mut().run("file.new", json!({"width": SMALL_W, "height": SMALL_H, "background": "#336699"})).expect("new");
    g.harness.state_mut().run("layer.newAdjustmentLayer.levels", json!({"gamma": 1.2})).expect("levels");
    g.harness.step();
    settle(&mut g);
    assert!(gpu.cpu_prefix().bytes() > 0, "the CPU redraw filled the cache");
    assert!(gpu.simulate_compositor_completion(true), "test compositor must build");
    g.harness.run_steps(3);
    assert!(on_gpu_canvas(&g), "{:?}", render_path_of(&g));
    assert_eq!(gpu.cpu_prefix().bytes(), 0, "the cached composites outlived the CPU redraw");
}

/// The GPU takes a document over while a CPU redraw of it still runs: tiles the cancelled worker
/// composites afterwards are not kept.
#[test]
fn a_redraw_cancelled_by_the_gpu_leaves_no_cached_composites() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let gpu = g.harness.state().gpu.as_ref().expect("gpu canvas").clone();
    gpu.simulate_compositor_build();
    g.harness.state_mut().run("file.new", json!({"width": SMALL_W, "height": SMALL_H, "background": "#336699"})).expect("new");
    g.harness.state_mut().run("layer.newAdjustmentLayer.levels", json!({"gamma": 1.2})).expect("levels");
    let doc = g.harness.state().session.active().expect("document").doc.clone();
    let held = start_held_redraw(&mut g, doc.id);
    assert!(gpu.simulate_compositor_completion(true), "test compositor must build");
    g.harness.run_steps(3);
    assert!(on_gpu_canvas(&g), "{:?}", render_path_of(&g));
    drop(held);
    // What a worker past its last stop check does with the block it is on.
    let _ = photocraft_compose::render_cached(&doc, Rect::new(0, 0, SMALL_BLOCK, SMALL_BLOCK), &gpu.cpu_prefix());
    assert_eq!(gpu.cpu_prefix().bytes(), 0, "the cancelled redraw filled the cache again");
}

/// One cache serves every open document: the GPU drawing one leaves the composites of another,
/// which only the CPU can draw, for its next edit.
#[test]
fn the_gpu_drawing_one_document_keeps_the_cached_composites_of_another() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    g.harness.state_mut().run("layer.newAdjustmentLayer.levels", json!({"gamma": 1.2})).expect("levels");
    settle(&mut g);
    let prefix = g.harness.state().gpu.as_ref().expect("gpu canvas").cpu_prefix();
    assert_eq!(prefix.owner(), Some(doc), "the CPU redraw filled the cache");
    g.harness.state_mut().run("file.new", json!({"width": SMALL_W, "height": SMALL_H, "background": "#336699"})).expect("new");
    g.harness.run_steps(3);
    assert!(on_gpu_canvas(&g), "{:?}", render_path_of(&g));
    assert_eq!(prefix.owner(), Some(doc), "another document's composites were dropped");
    // Less than the hidden document's memory_bytes: nothing is left for its composites.
    g.harness.state_mut().session.edit_prefs(|p| p.performance.memory_usage_mb = 1);
    g.harness.run_steps(2);
    assert_eq!(prefix.bytes(), 0, "a hidden document's composites stayed over Memory Usage");
}

/// Color Settings › "Blend Text Colors Using Gamma" isn't part of the document, but type layers
/// composite with it: a state drawn before it changed is composited again, not uploaded from
/// blocks drawn with the old gamma. Only the session's setting changes here, not the process-wide
/// gamma compose reads, so tests compositing type layers at the same time aren't affected.
#[test]
fn a_state_drawn_before_the_text_gamma_changed_is_composited_again() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    let layer = g.harness.state().session.active().and_then(|st| st.active_layer).expect("layer");
    settle(&mut g);
    g.harness.state_mut().run("layer.setProps", json!({"layer": layer.0, "visible": false})).expect("hide");
    settle(&mut g);
    g.harness.state_mut().session.color_mut().settings.blend_text_gamma = 1.0;
    g.harness.state_mut().run("layer.setProps", json!({"layer": layer.0, "visible": true})).expect("show");
    g.harness.step();
    assert!(g.harness.state().redraws.contains_key(&doc), "served from blocks of the old gamma: {}", g.harness.state().perf.last_refresh);
    settle(&mut g);
    assert_eq!(g.harness.state().perf.last_refresh, "background");
    assert_matches_synchronous(&mut g, doc);
}

/// The text gamma changing while a redraw runs: its blocks were drawn with both, so it isn't kept.
#[test]
fn a_redraw_across_a_text_gamma_change_is_not_kept() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    let held = start_held_redraw(&mut g, doc);
    g.harness.state_mut().session.color_mut().settings.blend_text_gamma = 1.0;
    drop(held);
    settle(&mut g);
    assert!(g.harness.state().kept.entries.is_empty(), "a composite of two gammas was kept");
}

/// Changed and changed back while a redraw runs: blocks drawn in between still mix both.
#[test]
fn a_redraw_across_a_text_gamma_change_and_back_is_not_kept() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    let gamma = g.harness.state().session.color().settings.blend_text_gamma;
    let held = start_held_redraw(&mut g, doc);
    g.harness.state_mut().session.color_mut().settings.blend_text_gamma = 1.0;
    g.harness.step();
    g.harness.state_mut().session.color_mut().settings.blend_text_gamma = gamma;
    assert!(g.harness.state().redraws.contains_key(&doc), "the redraw finished before the change back");
    drop(held);
    settle(&mut g);
    assert!(g.harness.state().kept.entries.is_empty(), "a composite of two gammas was kept");
}

/// The same while another document is shown: its redraw goes on without being polled, so the
/// change is seen every frame, not only when it shows again.
#[test]
fn a_hidden_documents_redraw_across_a_text_gamma_change_and_back_is_not_kept() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    let gamma = g.harness.state().session.color().settings.blend_text_gamma;
    let held = start_held_redraw(&mut g, doc);
    g.harness.state_mut().run("file.new", json!({"width": 64, "height": 64})).expect("another document");
    g.harness.step();
    g.harness.state_mut().session.color_mut().settings.blend_text_gamma = 1.0;
    g.harness.step();
    g.harness.state_mut().session.color_mut().settings.blend_text_gamma = gamma;
    g.harness.step();
    assert!(g.harness.state().redraws.contains_key(&doc), "the hidden document's redraw stopped");
    let i = g.harness.state().session.documents().iter().position(|st| st.doc.id == doc).expect("document");
    g.harness.state_mut().session.set_active(i);
    drop(held);
    settle(&mut g);
    assert!(g.harness.state().kept.entries.iter().all(|k| k.id != doc), "a composite of two gammas was kept");
}

/// Memory Usage lowered with no redraw running: the kept composites go at the next frame, not
/// only when the next redraw starts.
#[test]
fn kept_composites_go_when_memory_usage_drops_between_redraws() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    settle(&mut g);
    assert!(!g.harness.state().kept.entries.is_empty(), "the finished redraw is kept");
    g.harness.state_mut().session.edit_prefs(|p| p.performance.memory_usage_mb = 1);
    g.harness.step();
    assert!(g.harness.state().redraws.is_empty());
    assert!(g.harness.state().kept.entries.is_empty(), "kept over the current cap");
}

/// An edit too small for a background redraw that grows the document past what Memory Usage
/// leaves: the kept composite goes at the next frame. The test holds the kept state itself, so
/// only the cap can drop it, not History letting go of the state. It keeps today's thresholds and
/// its 2600 × 1700 document: Memory Usage is a whole number of megabytes, so the growth past the
/// cap has to be megabytes of pixels, which is also what keeps it under [`DEFER_PX`] (#15370).
#[test]
fn kept_composites_go_when_a_small_edit_grows_the_document_past_the_cap() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = gpu_app() else { return };
    large_cpu_only_document(g.harness.state_mut());
    settle(&mut g);
    let app = g.harness.state_mut();
    let st = app.session.active().expect("document");
    let held = st.doc.clone();
    let (used, kept) = (st.memory_bytes() as u64, app.kept.bytes());
    assert!(kept > 0, "the finished redraw is kept");
    // Room for the kept composite and 2-3 MB more.
    let mb = (used + kept).div_ceil(1 << 20) + 2;
    app.session.edit_prefs(|p| p.performance.memory_usage_mb = mb as _);
    g.harness.step();
    assert_eq!(g.harness.state().kept.entries.len(), 1, "still within the cap");
    // 2 MP of new pixels (8 MB): under the size that redraws in the background.
    for (cmd, p) in
        [("layer.new.layer", json!({})), ("select.rect", json!({"x": 0, "y": 0, "width": 2000, "height": 1000})), ("edit.fill", json!({"color": "#cc2244"}))]
    {
        g.harness.state_mut().run(cmd, p).expect(cmd);
        g.harness.step();
        assert!(g.harness.state().redraws.is_empty(), "{cmd} redrew in the background");
    }
    assert!(g.harness.state().kept.entries.is_empty(), "kept over the cap after the edit");
    drop(held);
}

/// The same for an older kept composite of another document: every kept document's edits count,
/// not only the newest one's.
#[test]
fn an_older_kept_composite_goes_when_its_document_grows_past_the_cap() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = gpu_app() else { return };
    let a = large_cpu_only_document(g.harness.state_mut());
    settle(&mut g);
    let b = large_cpu_only_document(g.harness.state_mut());
    settle(&mut g);
    let app = g.harness.state_mut();
    let held: Vec<_> = app.session.documents().iter().map(|st| st.doc.clone()).collect();
    assert_eq!(app.kept.entries.iter().map(|k| k.id).collect::<Vec<_>>(), [b, a], "both kept, the second newest");
    let used = app.session.documents().iter().map(|st| st.memory_bytes() as u64).max().unwrap_or(0);
    let mb = (used + app.kept.bytes()).div_ceil(1 << 20) + 2;
    app.session.edit_prefs(|p| p.performance.memory_usage_mb = mb as _);
    let i = app.session.documents().iter().position(|st| st.doc.id == a).expect("document");
    app.session.set_active(i);
    g.harness.step();
    assert_eq!(g.harness.state().kept.entries.len(), 2, "still within the cap");
    for (cmd, p) in
        [("layer.new.layer", json!({})), ("select.rect", json!({"x": 0, "y": 0, "width": 2000, "height": 1000})), ("edit.fill", json!({"color": "#cc2244"}))]
    {
        g.harness.state_mut().run(cmd, p).expect(cmd);
        g.harness.step();
        assert!(g.harness.state().redraws.is_empty(), "{cmd} redrew in the background");
    }
    assert!(g.harness.state().kept.entries.len() < 2, "kept over the cap after the older document grew");
    drop(held);
}

/// A kept state History no longer holds goes at the next frame: its texels aren't held until
/// some later redraw.
#[test]
fn a_kept_state_history_purged_goes_at_the_next_frame() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    let layer = g.harness.state().session.active().and_then(|st| st.active_layer).expect("layer");
    settle(&mut g);
    // Hidden, the document is drawn on the GPU: the kept state is the one before, in History.
    g.harness.state_mut().run("layer.setProps", json!({"layer": layer.0, "visible": false})).expect("hide");
    settle(&mut g);
    assert_eq!(g.harness.state().kept.entries.len(), 1, "the state before hiding is kept");
    g.harness.state_mut().run("edit.purge.histories", json!({})).expect("purge");
    g.harness.step();
    assert!(g.harness.state().redraws.is_empty());
    assert!(g.harness.state().kept.entries.is_empty(), "the purged state's composite is still held");
}

#[test]
fn closing_the_document_stops_its_redraw() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = cpu_only_document(g.harness.state_mut(), SMALL_W, SMALL_H);
    // Held: the close lands while the redraw runs, and a cancelled worker leaves the hold.
    let _held = start_held_redraw(&mut g, doc);
    g.harness.state_mut().run("file.close", json!({"save": false})).expect("close");
    g.harness.step();
    assert!(g.harness.state().redraws.is_empty());
}

#[test]
fn hiding_a_large_layer_over_the_gpu_budget_redraws_in_the_background() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = gpu_app() else { return };
    // A layer covering most, but not all, of the document: hiding it damages a large rect that
    // isn't the whole canvas.
    let app = g.harness.state_mut();
    app.run("file.new", json!({"width": 5000, "height": 2000, "background": "#336699"})).expect("new");
    app.run("layer.new.layer", json!({})).expect("layer");
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 4800, "height": 1800})).expect("select");
    app.run("edit.fill", json!({"color": "#cc8844"})).expect("fill");
    app.run("select.deselect", json!({})).expect("deselect");
    let (doc, layer) = {
        let st = app.session.active().expect("document");
        (st.doc.id, st.active_layer.expect("layer"))
    };
    settle(&mut g);
    assert!(g.harness.state().perf.last_refresh.starts_with("gpu"), "the document fits the GPU: {}", g.harness.state().perf.last_refresh);
    // A budget the pages of one 2048 px page cell fit (about 33 MB here) but not those of the
    // whole width (80 MB), as on a multi-gigabyte PSB. Damage refreshes keep it: `gpu_budget`
    // recomputes it for full ones only. A small edit still draws on the GPU at once.
    g.harness.state_mut().run("layer.new.layer", json!({})).expect("layer");
    g.harness.step();
    g.harness.state_mut().run("select.rect", json!({"x": 100, "y": 100, "width": 64, "height": 64})).expect("select");
    g.harness.step();
    g.observer.set_memory_budget(48 << 20);
    g.harness.state_mut().run("edit.fill", json!({"color": "#22ee22"})).expect("fill");
    g.harness.step();
    assert_eq!(g.harness.state().perf.last_refresh, "gpu-rect", "{:?}", g.harness.state().perf.gpu_fallback);
    g.harness.state_mut().run("select.deselect", json!({})).expect("deselect");
    g.harness.step();
    assert!(g.harness.state().redraws.is_empty());
    g.observer.set_memory_budget(48 << 20);
    g.harness.state_mut().run("layer.setProps", json!({"layer": layer.0, "visible": false})).expect("hide");
    let damage = g.harness.state().session.active().expect("document").last_damage.expect("damage");
    assert!(damage != Rect::new(0, 0, 5000, 2000) && damage.width() as u64 * damage.height() as u64 >= crate::gpu_canvas::DEFER_PX, "{damage:?}");
    g.harness.step();
    assert!(g.harness.state().redraws.contains_key(&doc), "not composited inline: {}", g.harness.state().perf.last_refresh);
    settle(&mut g);
    assert_eq!(g.harness.state().perf.last_refresh, "background");
    let app = g.harness.state();
    assert!(matches!(app.render_path.current(doc.0), Some(crate::render_path::CpuReason::OverBudget { .. })), "{:?}", app.perf.gpu_fallback);
    assert_matches_synchronous(&mut g, doc);
}

/// The active document's render path: its reason's kind.
fn render_path_of(g: &Gpu) -> Option<&'static str> {
    let app = g.harness.state();
    let doc = app.session.active().expect("document").doc.id.0;
    app.render_path.current(doc).map(crate::render_path::CpuReason::kind)
}

/// On the GPU canvas: no reason, or only a software adapter's (CI's runners have one).
fn on_gpu_canvas(g: &Gpu) -> bool {
    matches!(render_path_of(g), None | Some("softwareAdapter"))
}

#[test]
fn gpu_fallback_reason_is_shown_in_the_status_bar() {
    use egui_kittest::kittest::Queryable;
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = gpu_app() else { return };
    cpu_only_document(g.harness.state_mut(), 800, 600);
    g.harness.step();
    settle(&mut g);
    g.harness.run_steps(2);
    assert_eq!(render_path_of(&g), Some("unsupported"));
    // PLAN: assumes the status bar's CPU Rendering message exposes its tooltip text to kittest after a hover (panels-w19).
    g.harness.get_by_label("CPU Rendering").hover();
    g.harness.run_steps(40);
    assert!(g.harness.query_by_label_contains("Stroke Emboss").is_some(), "the tooltip names the cause");
}

#[test]
fn completed_compositor_build_refreshes_an_unchanged_cached_document() {
    let _gpu = photocraft_testkit::gpu_lock();
    for success in [true, false] {
        let Some(mut g) = gpu_app() else { return };
        let gpu = g.harness.state().gpu.as_ref().expect("GPU canvas").clone();
        gpu.simulate_compositor_build();
        g.harness.state_mut().run("file.new", json!({"width": 400, "height": 300, "background": "#336699"})).expect("new");
        g.harness.step();
        settle(&mut g);
        let doc = g.harness.state().session.active().expect("document").doc.id;
        let revision = g.harness.state().session.active().expect("document").revision;
        assert_eq!(render_path_of(&g), Some("compositorBuilding"));
        assert!(gpu.simulate_compositor_completion(success), "test compositor must build");
        g.harness.step();
        settle(&mut g);
        g.harness.run_steps(2);
        assert_eq!(g.harness.state().session.active().expect("document").revision, revision);
        if success {
            assert!(on_gpu_canvas(&g), "successful build should replace the temporary reason: {:?}", render_path_of(&g));
        } else {
            assert_eq!(render_path_of(&g), Some("compositorBuild"));
            assert!(g.harness.state().perf.gpu_fallback.as_deref().is_some_and(|s| s.contains("simulated build failure")));
            assert_matches_synchronous(&mut g, doc);
        }
    }
}

#[test]
fn a_canvas_over_the_texture_budget_records_its_reason() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = gpu_app() else { return };
    // The app's canvas, not the observer: each `GpuCanvas::new` shares a new budget.
    g.harness.state().gpu.as_ref().expect("gpu canvas").set_canvas_budget(1);
    g.harness.state_mut().run("file.new", json!({"width": 400, "height": 300, "background": "#336699"})).expect("new");
    g.harness.run_steps(3);
    assert_eq!(render_path_of(&g), Some("canvasTooLarge"));
    let doc = g.harness.state().session.active().expect("document").doc.id.0;
    assert_eq!(g.harness.state().render_path.history().filter(|c| c.doc == doc).count(), 1, "once, not every frame");
}

/// Frames until the active document's viewport pages are all rendered exactly and uploaded.
fn settle_pages(g: &mut Gpu) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        g.harness.step();
        let app = g.harness.state();
        let id = app.session.active().expect("document").doc.id;
        // Exact and current, not only held: a quick preview held with no work outstanding is
        // replaced by its exact page once a worker is free (runs 46638880944, 46939677017).
        if app.streams.get(&id).is_some_and(|s| s.stats.wanted > 0 && s.settled()) {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "the viewport pages didn't finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// The screen pixel at the window's centre.
fn centre_pixel(g: &mut Gpu) -> [u8; 4] {
    let img = g.harness.render().expect("render");
    let p = img.get_pixel(img.width() / 2, img.height() / 2);
    p.0
}

/// #5332: a document whose texture set doesn't fit the canvas budget stays on the GPU canvas,
/// drawn from the pages in view instead of the CPU canvas, with the same pixels; an edit
/// re-renders only the pages, and closing it frees them.
#[test]
fn a_canvas_over_the_texture_budget_draws_its_viewport_pages_on_the_gpu() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = gpu_app() else { return };
    g.harness.state_mut().run("file.new", json!({"width": 3000, "height": 2000, "background": "#336699"})).expect("new");
    g.harness.run_steps(3);
    assert!(on_gpu_canvas(&g));
    let whole = centre_pixel(&mut g);
    let gpu = g.harness.state().gpu.clone().expect("gpu canvas");
    let doc = g.harness.state().session.active().expect("document").doc.clone();
    let key = crate::canvas::viewport_pages::stream_key(doc.id.0);
    // Room for pages (half the budget), not for the document's texture set.
    let (set, _) = gpu.canvas_fit(&doc).expect("fit");
    gpu.set_canvas_budget(set - 1);
    settle_pages(&mut g);
    assert!(on_gpu_canvas(&g), "{:?}", render_path_of(&g));
    assert!(gpu.texture_info(doc.id.0).is_none(), "no texture set");
    let (pages, bytes) = gpu.pages(key);
    let stats = g.harness.state().streams[&doc.id].stats.clone();
    assert_eq!(pages.len(), stats.resident);
    assert!(stats.wanted > 0 && stats.last_error.is_none(), "{stats:?}");
    assert!(bytes <= (set - 1) / 2, "pages stay within half the budget: {bytes}");
    let shown = centre_pixel(&mut g);
    assert!((0..3).all(|i| shown[i].abs_diff(whole[i]) <= 2), "pages {shown:?}, texture set {whole:?}");
    // An edit re-renders the pages it reaches.
    let uploads = stats.uploads;
    g.harness.state_mut().run("edit.fill", json!({"color": "#cc8844"})).expect("fill");
    settle_pages(&mut g);
    let stats = g.harness.state().streams[&doc.id].stats.clone();
    assert!(stats.dirtied > 0 && stats.uploads > uploads, "{stats:?}");
    let filled = centre_pixel(&mut g);
    assert!(filled[0] > 0xb0 && filled[2] < 0x60, "the fill is shown: {filled:?}");
    // A small edit re-renders only the part of each page it reaches, into the page held.
    let (held, partial) = (gpu.pages(key).0.len(), stats.partial);
    // (A frame between the steps, as in use: the edit's damage is known one revision at a time.)
    g.harness.state_mut().run("select.rect", json!({"x": 1400, "y": 900, "width": 200, "height": 200})).expect("select");
    settle_pages(&mut g);
    g.harness.state_mut().run("edit.fill", json!({"color": "#22aa22"})).expect("small fill");
    settle_pages(&mut g);
    let stats = g.harness.state().streams[&doc.id].stats.clone();
    assert!(stats.partial > partial, "{stats:?}");
    assert_eq!(gpu.pages(key).0.len(), held, "no new page textures");
    // Just its square is shown: 200 px at about 20% zoom, some 40 screen pixels a side.
    let img = g.harness.render().expect("render");
    let green = img.pixels().filter(|p| p.0[1] > 0x90 && p.0[0] < 0x50 && p.0[2] < 0x50).count();
    assert!((1000..2500).contains(&green), "the small fill is shown: {green} pixels");
    // A budget too small for one page draws it on the CPU canvas, as before.
    gpu.set_canvas_budget(1);
    g.harness.run_steps(3);
    assert_eq!(render_path_of(&g), Some("canvasTooLarge"));
    // Its pages and their work are freed meanwhile (#5332 review).
    assert!(gpu.pages(key).0.is_empty(), "pages freed");
    assert!(!g.harness.state().streams.contains_key(&doc.id), "stream dropped");
    gpu.set_canvas_budget(set - 1);
    settle_pages(&mut g);
    // Closing the document cancels its work and frees its pages.
    g.harness.state_mut().run("file.close", json!({"save": false})).expect("close");
    g.harness.run_steps(3);
    assert!(g.harness.state().streams.is_empty());
    assert!(gpu.pages(key).0.is_empty());
}

/// Runs a Window › Arrange command, as its menu item does, and lets the layout settle.
fn arrange(g: &mut Gpu, command: &str) {
    let ctx = g.harness.ctx.clone();
    crate::menus::invoke(g.harness.state_mut(), &ctx, command, json!({})).expect("arrange");
    g.harness.run_steps(3);
}

/// Wait for both side-by-side documents without changing which document has focus.
fn settle_shown_pages(g: &mut Gpu, shown: [DocId; 2]) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        g.harness.step();
        let app = g.harness.state();
        if shown.iter().all(|id| app.streams.get(id).is_some_and(|s| s.stats.wanted > 0 && s.settled())) {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "the shown viewport pages didn't finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// #5332 review: the open documents share one texture budget rather than each having all of
/// it. A document alone on screen keeps the whole budget; one in a background tab gives its
/// textures up when the shown one needs the room; and documents shown side by side split it,
/// a document over its share drawing from viewport pages.
#[test]
fn open_documents_share_one_texture_budget_with_the_shown_ones_first() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = gpu_app() else { return };
    let gpu = g.harness.state().gpu.clone().expect("gpu canvas");
    let new = |g: &mut Gpu| {
        g.harness.state_mut().run("file.new", json!({"width": 3000, "height": 2000, "background": "#336699"})).expect("new");
        g.harness.run_steps(3);
        assert!(on_gpu_canvas(g), "{:?}", render_path_of(g));
        g.harness.state().session.active().expect("document").doc.clone()
    };
    let a = new(&mut g);
    let (set, _) = gpu.canvas_fit(&a).expect("fit");
    // Room for one texture set and a half: a document alone on screen has all of it.
    let budget = set + set / 2;
    gpu.set_canvas_budget(budget);
    assert_eq!(gpu.canvas_fit(&a), Some((set, budget)), "alone, the whole budget");
    assert!(gpu.texture_info(a.id.0).is_some());
    // A second tab: the shown document's texture set takes the room of the background one's.
    let b = new(&mut g);
    assert_eq!(gpu.canvas_fit(&b), Some((set, budget)));
    assert!(gpu.texture_info(b.id.0).is_some());
    assert!(gpu.texture_info(a.id.0).is_none(), "the background document's textures are freed");
    // Back to the first tab: it gets its texture set back and the other gives its up.
    g.harness.state_mut().session.set_active(0);
    g.harness.run_steps(3);
    assert!(on_gpu_canvas(&g), "{:?}", render_path_of(&g));
    assert!(gpu.texture_info(a.id.0).is_some());
    assert!(gpu.texture_info(b.id.0).is_none());
    // Side by side, they split the budget: neither set fits its half, so both draw from pages.
    arrange(&mut g, "window.arrange.twoUpVertical");
    assert_eq!(gpu.canvas_fit(&a), Some((set, budget / 2)));
    assert_eq!(gpu.canvas_fit(&b), Some((set, budget - budget / 2)));
    let shown = [a.id, b.id];
    settle_shown_pages(&mut g, shown);
    assert!(on_gpu_canvas(&g), "{:?}", render_path_of(&g));
    let streams = &g.harness.state().streams;
    assert!(streams.contains_key(&a.id) && streams.contains_key(&b.id), "both on pages");
    assert!(gpu.texture_info(a.id.0).is_none() && gpu.texture_info(b.id.0).is_none());
    // Once both documents have exact pages, focus alone must not replace or re-upload them.
    // The same pages stay held; the tile order they are listed in may change.
    let resident = |g: &Gpu| {
        shown.map(|id| {
            let (mut ids, rest) = gpu.pages(crate::canvas::viewport_pages::stream_key(id.0));
            ids.sort_unstable();
            ((ids, rest), g.harness.state().streams[&id].stats.uploads)
        })
    };
    let held = resident(&g);
    g.harness.state_mut().session.set_active(1);
    g.harness.run_steps(3);
    settle_shown_pages(&mut g, shown);
    assert_eq!(gpu.canvas_fit(&a), Some((set, budget / 2)));
    assert_eq!(resident(&g), held, "no churn in either document on a switch");
    // Back to tabs: the shown document has the whole budget, and its texture set, again.
    arrange(&mut g, "window.arrange.consolidateAllToTabs");
    assert_eq!(gpu.canvas_fit(&b), Some((set, budget)));
    assert!(on_gpu_canvas(&g), "{:?}", render_path_of(&g));
    assert!(gpu.texture_info(b.id.0).is_some());
}

#[test]
fn a_flipped_view_records_why_it_draws_on_the_cpu() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = gpu_app() else { return };
    g.harness.state_mut().run("file.new", json!({"width": 400, "height": 300, "background": "#336699"})).expect("new");
    g.harness.run_steps(3);
    assert!(on_gpu_canvas(&g));
    g.harness.state_mut().ui.views[0].flip_horizontal = true;
    g.harness.run_steps(3);
    assert_eq!(render_path_of(&g), Some("viewTransform"));
    g.harness.state_mut().ui.views[0].flip_horizontal = false;
    g.harness.run_steps(3);
    assert!(on_gpu_canvas(&g), "back on the GPU");
}

/// [`cpu_only_document`] at [`SMALL_W`] × [`SMALL_H`], its view at `zoom` over the whole document
/// instead of fitted.
fn zoomed_out_document(g: &mut Gpu, zoom: f32) -> DocId {
    zoomed_out_document_with_fill(g, zoom, None)
}

fn zoomed_out_document_with_fill(g: &mut Gpu, zoom: f32, fill: Option<Rect>) -> DocId {
    let app = g.harness.state_mut();
    let doc = cpu_only_document_with_fill(app, SMALL_W, SMALL_H, fill);
    app.sync_views();
    let idx = app.session.active_index().expect("document");
    let view = &mut app.ui.views[idx];
    (view.zoom, view.center) = (zoom, [SMALL_W as f32 / 2.0, SMALL_H as f32 / 2.0]);
    view.pending.clear();
    doc
}

/// Frames until `doc`'s reduced first picture has landed; its mip level.
fn land_reduced_picture(g: &mut Gpu, doc: DocId) -> u32 {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let r = g.harness.state().redraws.get(&doc).expect("the redraw runs");
        if let Some((level, _, _)) = &r.shown {
            return *level;
        }
        assert!(r.preview.is_some(), "the redraw has a reduced first picture");
        assert!(std::time::Instant::now() < deadline, "the reduced picture didn't land");
        std::thread::sleep(std::time::Duration::from_millis(2));
        g.harness.step();
    }
}

#[test]
fn a_zoomed_out_redraw_shows_a_reduced_picture_before_its_blocks() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    // 4×3 blocks shown at 20%: level 2.
    let doc = zoomed_out_document(&mut g, 0.2);
    // The worker draws the reduced picture, then is held before its first batch of blocks.
    let held = start_held_redraw(&mut g, doc);
    let level = land_reduced_picture(&mut g, doc);
    assert_eq!(level, 2);
    let r = g.harness.state().redraws.get(&doc).expect("the redraw runs");
    assert_eq!(r.left, r.blocks.len(), "the reduced picture came before every block");
    let (_, size, early) = g.observer.read_level(doc.0, level).expect("level");
    assert_eq!(size, [SMALL_W >> level, SMALL_H >> level]);
    drop(held);
    settle(&mut g);
    let (_, _, done) = g.observer.read_level(doc.0, level).expect("level");
    // Inside the layer's edge effects the document is flat colour, so there the reduced picture
    // is already the finished level (the texture starts out transparent). The stroke and bevel
    // along the canvas edge are drawn at the reduced scale and may differ there.
    assert!(done.iter().all(|t| t[3] > 0.99), "the finished level is opaque");
    let (w, h) = (size[0] as usize, size[1] as usize);
    let inside = |i: usize| (4..w - 4).contains(&(i % w)) && (4..h - 4).contains(&(i / w));
    let differ = early.iter().zip(&done).enumerate().filter(|&(i, (a, b))| inside(i) && a.iter().zip(*b).any(|(x, y)| (x - y).abs() > 2.0 / 255.0)).count();
    assert_eq!(differ, 0, "{differ} texels of the reduced picture differ from the finished level");
    assert_eq!(g.harness.state().perf.last_refresh, "background");
    assert_matches_synchronous(&mut g, doc);
}

#[test]
fn a_finished_block_leaves_the_reduced_picture_of_its_pending_neighbours_alone() {
    pending_blocks_keep_the_reduced_picture(false);
}

#[test]
fn a_redraw_continued_on_the_same_state_keeps_putting_its_reduced_picture_back() {
    // Started again on the same document (#5561 review): the landed picture went with the old
    // redraw, so finished blocks' mip rebuilds left seams in their pending neighbours.
    pending_blocks_keep_the_reduced_picture(true);
}

/// Each block landing after the reduced picture leaves the picture whole under every pending
/// block; with `continued`, the redraw is first started again on the same state once it is in.
/// The test hands the blocks over itself, one a frame, so every frame has finished and pending
/// blocks however fast the machine composites them.
fn pending_blocks_keep_the_reduced_picture(continued: bool) {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    // Flat colour: the reduced picture is opaque everywhere, and the texture starts transparent.
    let doc = zoomed_out_document(&mut g, 0.2);
    let held = start_held_redraw(&mut g, doc);
    let level = land_reduced_picture(&mut g, doc);
    let k = 1 << level;
    let ctx = g.harness.ctx.clone();
    let app = g.harness.state_mut();
    let d = app.session.active().expect("document").doc.clone();
    let (display, _) = crate::canvas::canvas_display(app, &d, None);
    if continued {
        // The app's own canvas: its block side is the one the running redraw was cut with.
        let gpu = app.gpu.clone().expect("the app's GPU canvas");
        start(app, &ctx, &gpu, d.clone(), display.clone(), d.bounds(), 1.0, d.bounds(), None, 0.0);
        assert!(app.redraws.get(&doc).is_some_and(|r| r.shown.is_some()), "the continued redraw keeps the landed picture");
    }
    // The held worker stops; the blocks come from here instead.
    let r = app.redraws.get_mut(&doc).expect("the redraw runs");
    r.stop.store(true, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    r.rx = rx;
    let (format, blocks) = (r.format, r.blocks.clone());
    assert!(r.pending.iter().all(|p| *p), "no block landed before the reduced picture");
    drop(held);
    for (i, b) in blocks.iter().enumerate() {
        let texels = crate::gpu_canvas::display_texels(format, display.as_deref(), &photocraft_compose::render(&d, *b));
        tx.send(Piece::Block { block: i, texels }).expect("the redraw takes blocks");
        g.harness.step();
        let r = g.harness.state().redraws.get(&doc).expect("the redraw runs until its channel closes");
        assert_eq!(r.left, blocks.len() - i - 1, "block {i} landed");
        // Every pending block's part of the level is still the opaque reduced picture, edges included.
        let (_, size, texels) = g.observer.read_level(doc.0, level).expect("level");
        for p in r.blocks.iter().zip(&r.pending).filter(|(_, p)| **p).map(|(b, _)| reduce(*b, k)) {
            let clear = (p.y0..p.y1)
                .flat_map(|y| (p.x0..p.x1).map(move |x| (x, y)))
                .filter(|&(x, y)| texels[y as usize * size[0] as usize + x as usize][3] < 0.99)
                .count();
            assert_eq!(clear, 0, "after block {i}: {clear} texels of pending block {p:?} (level {level}) lost the reduced picture");
        }
    }
    drop(tx);
    settle(&mut g);
    assert_matches_synchronous(&mut g, doc);
}

/// Start `doc`'s redraw, zoomed out, with its reduced first picture still to land: the worker is
/// stopped and the test hands the pieces over through the returned channel. Also the generation of
/// the stopped worker.
fn redraw_before_its_first_picture(g: &mut Gpu, doc: DocId) -> (std::sync::mpsc::Sender<Piece>, u64) {
    g.harness.step();
    let r = g.harness.state_mut().redraws.get_mut(&doc).expect("the redraw runs");
    assert!(r.preview.is_some(), "the reduced picture is still to land");
    r.stop.store(true, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    r.rx = rx;
    (tx, r.worker_generation)
}

/// The primary button at the document point `at`, down or up, in a frame of its own.
fn move_button(g: &mut Gpu, at: [f64; 2], pressed: bool) {
    let pos = crate::canvas::testing::to_screen(g.harness.state(), at);
    g.harness.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    g.harness.step();
}

/// Press the Move tool on the active layer and drag it by each of `offsets`, a frame apiece. The canvas has shown the document.
fn drag_layer(g: &mut Gpu, offsets: &[f64]) {
    let app = g.harness.state_mut();
    (app.ui.tool, app.ui.tool_options.move_auto_select, app.ui.extras.snap) = (crate::state::Tool::Move, false, false);
    app.ui.view.show.smart_guides = false;
    drag_layer_on(g, &[0.0]);
    move_button(g, [512.0, 384.0], true);
    drag_layer_on(g, offsets);
}

/// Go on with that drag.
fn drag_layer_on(g: &mut Gpu, offsets: &[f64]) {
    for d in offsets {
        let pos = crate::canvas::testing::to_screen(g.harness.state(), [512.0 + d, 384.0]);
        g.harness.event(egui::Event::PointerMoved(pos));
        g.harness.step();
    }
}

/// Stand in for the worker of `doc`'s redraw: the returned channel hands its pieces over. Also the worker's generation.
fn take_over_worker(g: &mut Gpu, doc: DocId) -> (SyncSender<Piece>, u64) {
    let r = g.harness.state_mut().redraws.get_mut(&doc).expect("the redraw runs");
    r.stop.store(true, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::sync_channel(BATCH);
    r.rx = rx;
    (tx, r.worker_generation)
}

#[test]
fn steps_faster_than_the_first_picture_let_it_land_and_then_draw_the_newest_state() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = zoomed_out_document(&mut g, 0.2);
    let (tx, generation) = redraw_before_its_first_picture(&mut g, doc);
    for opacity in [0.5, 0.4, 0.3] {
        g.harness.state_mut().run("layer.setProps", json!({"opacity": opacity})).expect("opacity");
        g.harness.step();
        let r = g.harness.state().redraws.get(&doc).expect("the redraw runs");
        assert_eq!(r.worker_generation, generation, "a step replaced the redraw before its first picture landed");
    }
    let (level, rect) = (2, Rect::new(0, 0, SMALL_W as i32 >> 2, SMALL_H as i32 >> 2));
    let r = g.harness.state().redraws.get(&doc).expect("the redraw runs");
    let texels = crate::gpu_canvas::display_texels(r.format, None, &photocraft_compose::render(&preview_document(&r.doc, 1 << level), rect));
    tx.send(Piece::Preview { level, rect, texels }).expect("the redraw takes the picture");
    // The frame the picture lands in goes on with the last step, though nothing else changes.
    g.harness.step();
    let app = g.harness.state();
    let newest = &app.session.active().expect("document").doc;
    if let Some(r) = app.redraws.get(&doc) {
        assert_ne!(r.worker_generation, generation, "the landed picture's redraw went on");
        assert!(Arc::ptr_eq(&r.doc, newest) || *r.doc == **newest, "the new redraw draws the last step");
    }
    settle(&mut g);
    assert_matches_synchronous(&mut g, doc);
}

#[test]
fn a_move_drag_faster_than_its_redraw_shows_a_step_and_then_the_newest_one() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = zoomed_out_document(&mut g, 0.2);
    let layer = g.harness.state().session.active().and_then(|st| st.active_layer).expect("layer");
    settle(&mut g);
    let shown = |g: &Gpu| {
        let app = g.harness.state();
        let revision = app.session.active().expect("document").revision;
        crate::move_ui::shown_layer_offset(app, doc, revision, layer)
    };
    drag_layer(&mut g, &[40.0]);
    let (tx, generation) = take_over_worker(&mut g, doc);
    drag_layer_on(&mut g, &[80.0, 120.0]);
    assert_eq!(shown(&g), Some((40, 0)), "the canvas stays at the step being drawn");
    assert_eq!(g.harness.state().redraws[&doc].worker_generation, generation, "a step replaced the redraw before it showed anything");
    let r = &g.harness.state().redraws[&doc];
    let (level, rect) = (2, Rect::new(0, 0, SMALL_W as i32 >> 2, SMALL_H as i32 >> 2));
    let texels = crate::gpu_canvas::display_texels(r.format, None, &photocraft_compose::render(&preview_document(&r.doc, 1 << level), rect));
    tx.send(Piece::Preview { level, rect, texels }).expect("the redraw takes the picture");
    // The pointer rests: the frame the picture lands in goes on with the newest step.
    g.harness.step();
    assert_eq!(shown(&g), Some((120, 0)));
    // That step leaves a strip of the view unchanged, and still gets its reduced picture.
    land_reduced_picture(&mut g, doc);
    move_button(&mut g, [632.0, 384.0], false);
    settle(&mut g);
    assert_matches_synchronous(&mut g, doc);
}

#[test]
fn an_edit_small_enough_to_draw_at_once_does_not_wait_for_the_first_picture() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = zoomed_out_document(&mut g, 0.2);
    let (_tx, generation) = redraw_before_its_first_picture(&mut g, doc);
    let app = g.harness.state_mut();
    // Inside one 256 px tile, so its damage is under the canvas's defer threshold.
    app.run("select.rect", json!({"x": 300, "y": 300, "width": 40, "height": 40})).expect("select");
    app.run("edit.fill", json!({"color": "#00ff00"})).expect("fill");
    g.harness.step();
    let r = g.harness.state().redraws.get(&doc).expect("the redraw goes on");
    assert_ne!(r.worker_generation, generation, "the edit was held back");
    settle(&mut g);
    assert_matches_synchronous(&mut g, doc);
}

#[test]
fn a_large_layer_that_leaves_a_margin_waits_for_the_first_picture_too() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = zoomed_out_document_with_fill(&mut g, 0.2, Some(Rect::new(40, 40, 900, 700)));
    settle(&mut g);
    let step = |g: &mut Gpu, opacity: f64| g.harness.state_mut().run("layer.setProps", json!({"opacity": opacity})).expect("opacity");
    step(&mut g, 0.5);
    let damage = g.harness.state().session.active().expect("document").last_damage.expect("damage");
    assert!(!damage.contains_rect(&Rect::new(0, 0, SMALL_W as i32, SMALL_H as i32)), "the layer leaves a margin");
    let (tx, generation) = redraw_before_its_first_picture(&mut g, doc);
    step(&mut g, 0.4);
    g.harness.step();
    let r = g.harness.state().redraws.get(&doc).expect("the redraw runs");
    assert_eq!(r.worker_generation, generation, "a step replaced the redraw before its first picture landed");
    drop(tx);
    settle(&mut g);
    assert_matches_synchronous(&mut g, doc);
}

#[test]
fn a_change_that_waited_is_drawn_when_the_worker_ends_without_a_picture() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = zoomed_out_document(&mut g, 0.2);
    let (tx, generation) = redraw_before_its_first_picture(&mut g, doc);
    g.harness.state_mut().run("layer.setProps", json!({"opacity": 0.3})).expect("opacity");
    g.harness.step();
    assert_eq!(g.harness.state().redraws.get(&doc).map(|r| r.worker_generation), Some(generation), "the change waits");
    let landed = g.harness.state().redraw_landed;
    drop(tx);
    g.harness.step();
    // The document area's version holds this count: without it the area may replay its old picture.
    assert_ne!(g.harness.state().redraw_landed, landed, "the area draws again though nothing landed");
    settle(&mut g);
    assert_matches_synchronous(&mut g, doc);
}

#[test]
fn going_back_to_a_kept_state_does_not_wait_for_the_first_picture() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = zoomed_out_document(&mut g, 0.2);
    settle(&mut g);
    // Opacity, not hiding: without the layer the GPU could draw the document.
    g.harness.state_mut().run("layer.setProps", json!({"opacity": 0.3})).expect("opacity");
    let (_tx, _) = redraw_before_its_first_picture(&mut g, doc);
    g.harness.state_mut().run("edit.undo", json!({})).expect("undo");
    g.harness.step();
    assert!(!g.harness.state().redraws.contains_key(&doc), "the kept composite waited");
    assert_eq!(g.harness.state().perf.last_refresh, KEPT);
    assert_matches_synchronous(&mut g, doc);
}

/// [`zoomed_out_document`] at `zoom` with a 400 × 400 selection around a green square, drawn,
/// and the Patch tool in Destination mode: each previewed offset changes 160 k px.
fn patch_document(g: &mut Gpu, zoom: f32) -> DocId {
    let doc = zoomed_out_document(g, zoom);
    settle(g);
    let app = g.harness.state_mut();
    app.run("select.rect", json!({"x": 150, "y": 150, "width": 80, "height": 80})).expect("select");
    app.run("edit.fill", json!({"color": "#22ee22"})).expect("fill");
    app.run("select.rect", json!({"x": 60, "y": 60, "width": 400, "height": 400})).expect("select patch");
    app.ui.tool = crate::state::Tool::Patch;
    app.ui.tool_options.patch_mode = "destination".into();
    settle(g);
    doc
}

/// Where the document point `at` is on screen.
fn screen(g: &Gpu, at: [f64; 2]) -> egui::Pos2 {
    crate::canvas::testing::to_screen(g.harness.state(), at)
}

/// The view shows less than the defer threshold of a Patch drag's much larger change. The preview
/// is drawn whole, not cut to the view, so it waits for the first picture all the same.
#[test]
fn a_small_view_of_a_large_unclipped_preview_waits_for_the_first_picture() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = patch_document(&mut g, 0.5);
    // Pan so the view ends 300 px into the document.
    let app = g.harness.state_mut();
    let size = crate::canvas::testing::view(app).expect("view").rect.size();
    let idx = app.session.active_index().expect("document");
    app.ui.views[idx].center = [300.0 - size.x, 300.0 - size.y];
    settle(&mut g);
    let view = crate::canvas::testing::view(g.harness.state()).expect("view");
    let seen = crate::canvas::visible_doc_rect(&view).intersect(&Rect::new(0, 0, SMALL_W as i32, SMALL_H as i32));
    assert!(!seen.is_empty() && u64::from(seen.width()) * u64::from(seen.height()) < SMALL_DEFER_PX, "a small view: {seen:?}");
    g.harness.drag_at(screen(&g, [150.0, 150.0]));
    g.harness.step();
    g.harness.hover_at(screen(&g, [170.0, 150.0]));
    let (_tx, generation) = redraw_before_its_first_picture(&mut g, doc);
    g.harness.hover_at(screen(&g, [150.0, 170.0]));
    g.harness.step();
    let r = g.harness.state().redraws.get(&doc).expect("the redraw runs");
    assert_eq!(r.worker_generation, generation, "a step replaced the redraw before its first picture landed");
}

/// A Patch drag released while its last preview waits for the first picture: the canvas still
/// shows an earlier offset, whose heal the commit's damage doesn't cover.
#[test]
fn releasing_a_patch_drag_that_waited_leaves_no_earlier_heal_behind() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = patch_document(&mut g, 0.2);
    let [press, first, last] = [[260.0, 260.0], [760.0, 260.0], [260.0, 540.0]].map(|at| screen(&g, at));
    g.harness.drag_at(press);
    g.harness.step();
    g.harness.hover_at(first);
    let (tx, generation) = redraw_before_its_first_picture(&mut g, doc);
    g.harness.hover_at(last);
    g.harness.step();
    let r = g.harness.state().redraws.get(&doc).expect("the redraw runs");
    assert_eq!(r.worker_generation, generation, "the last offset waits");
    let (format, blocks, healed) = (r.format, r.blocks.clone(), r.doc.clone());
    let revision = g.harness.state().session.active().expect("document").revision;
    g.harness.event(egui::Event::PointerButton { pos: last, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    g.harness.step();
    let app = g.harness.state_mut();
    assert_ne!(app.session.active().expect("document").revision, revision, "release commits the patch: {}", app.ui.status);
    // The first offset's worker had its picture and blocks on the way.
    let (display, _) = crate::canvas::canvas_display(app, &healed, None);
    let texels = |d: &Document, rect| crate::gpu_canvas::display_texels(format, display.as_deref(), &photocraft_compose::render(d, rect));
    let (level, rect) = (2, Rect::new(0, 0, SMALL_W as i32 >> 2, SMALL_H as i32 >> 2));
    tx.send(Piece::Preview { level, rect, texels: texels(&preview_document(&healed, 1 << level), rect) }).expect("the redraw takes the picture");
    for (block, b) in blocks.iter().enumerate() {
        tx.send(Piece::Block { block, texels: texels(&healed, *b) }).expect("the redraw takes blocks");
    }
    g.harness.step();
    drop(tx);
    settle(&mut g);
    assert_matches_synchronous(&mut g, doc);
}

#[test]
fn a_small_layer_follows_the_pointer_while_the_document_is_redrawn() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut g) = small_gpu_app() else { return };
    let doc = zoomed_out_document(&mut g, 0.2);
    let app = g.harness.state_mut();
    app.run("layer.new.layer", json!({})).expect("layer");
    app.run("select.rect", json!({"x": 480, "y": 350, "width": 64, "height": 64})).expect("select");
    app.run("edit.fill", json!({"color": "#22ee22"})).expect("fill");
    app.run("select.deselect", json!({})).expect("deselect");
    let layer = app.session.active().and_then(|st| st.active_layer).expect("layer");
    settle(&mut g);
    // The whole document is redrawn when the drag begins, not taken from the composite just kept.
    let ctx = g.harness.ctx.clone();
    let app = g.harness.state_mut();
    let d = app.session.active().expect("document").doc.clone();
    let (display, _) = crate::canvas::canvas_display(app, &d, None);
    let gpu = app.gpu.clone().expect("the app's GPU canvas");
    app.kept.trim(0);
    start(app, &ctx, &gpu, d.clone(), display, d.bounds(), 1.0, d.bounds(), None, 0.0);
    let _pieces = take_over_worker(&mut g, doc);
    drag_layer(&mut g, &[40.0]);
    let _pieces = take_over_worker(&mut g, doc);
    drag_layer_on(&mut g, &[80.0]);
    let app = g.harness.state();
    let revision = app.session.active().expect("document").revision;
    assert_eq!(crate::move_ui::shown_layer_offset(app, doc, revision, layer), Some((80, 0)));
}

/// A layer over the defer threshold but under half of the view, dragged while blocks of the whole
/// view are left from an earlier redraw. Zoomed out, its step still gets a reduced picture; at
/// 100 %, it waits only for the blocks of its own change.
#[test]
fn a_move_step_does_not_wait_for_blocks_left_from_an_earlier_redraw() {
    let _gpu = photocraft_testkit::gpu_lock();
    for zoom in [0.2, 1.0] {
        let Some(mut g) = small_gpu_app() else { return };
        let doc = zoomed_out_document(&mut g, zoom);
        let app = g.harness.state_mut();
        app.run("layer.new.layer", json!({})).expect("layer");
        app.run("select.rect", json!({"x": 352, "y": 224, "width": 320, "height": 320})).expect("select");
        app.run("edit.fill", json!({"color": "#22ee22"})).expect("fill");
        app.run("select.deselect", json!({})).expect("deselect");
        let layer = app.session.active().and_then(|st| st.active_layer).expect("layer");
        settle(&mut g);
        let ctx = g.harness.ctx.clone();
        let app = g.harness.state_mut();
        let d = app.session.active().expect("document").doc.clone();
        let (display, _) = crate::canvas::canvas_display(app, &d, None);
        let gpu = app.gpu.clone().expect("the app's GPU canvas");
        app.kept.trim(0);
        start(app, &ctx, &gpu, d.clone(), display, d.bounds(), zoom, d.bounds(), None, 0.0);
        let (tx, _) = take_over_worker(&mut g, doc);
        if zoom <= 0.5 {
            // The earlier redraw's picture is in; its blocks are still to come.
            let r = &g.harness.state().redraws[&doc];
            let (level, rect) = (2, Rect::new(0, 0, SMALL_W as i32 >> 2, SMALL_H as i32 >> 2));
            let texels = crate::gpu_canvas::display_texels(r.format, None, &photocraft_compose::render(&preview_document(&r.doc, 1 << level), rect));
            tx.send(Piece::Preview { level, rect, texels }).expect("the redraw takes the picture");
            g.harness.step();
        }
        drag_layer(&mut g, &[40.0]);
        let (tx, _) = take_over_worker(&mut g, doc);
        let r = &g.harness.state().redraws[&doc];
        let change = Rect::new(352, 224, 712, 544);
        if zoom <= 0.5 {
            assert!(r.preview.is_some(), "the step has a reduced picture to wait for");
        } else {
            let own: Vec<(usize, Rect)> = r.blocks.iter().copied().enumerate().filter(|(_, b)| !b.intersect(&change).is_empty()).collect();
            assert!(r.left > own.len(), "blocks outside the step's change are left");
            let (format, state) = (r.format, r.doc.clone());
            for (block, b) in own {
                let texels = crate::gpu_canvas::display_texels(format, None, &photocraft_compose::render(&state, b));
                tx.send(Piece::Block { block, texels }).expect("the redraw takes blocks");
                g.harness.step();
            }
            drag_layer_on(&mut g, &[80.0]);
            let app = g.harness.state();
            let revision = app.session.active().expect("document").revision;
            assert_eq!(crate::move_ui::shown_layer_offset(app, doc, revision, layer), Some((80, 0)));
        }
    }
}
