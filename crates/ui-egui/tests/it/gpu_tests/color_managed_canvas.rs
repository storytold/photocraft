//! The canvas is colour-managed (#46): a Display P3 document shows its colours converted to
//! the (sRGB) monitor on the GPU canvas (display LUT) and on the CPU canvas (flipped views draw
//! through the CPU path); sRGB documents are shown unchanged. Skips when no GPU adapter with
//! 32-bit float render targets exists (like `crates/gpu/tests/it/parity.rs`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use photocraft_ui_egui::PhotocraftApp;
use serde_json::json;

type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// Cancels the open dialog `id` names (the `dialog` of a menu invoke reply), as its Cancel button does.
fn close_dialog(harness: &mut egui_kittest::Harness<'_, Box<PhotocraftApp>>, id: serde_json::Value) {
    let ctx = harness.ctx.clone();
    let (request, _) = photocraft_ui_egui::control::ControlRequest::new("ui.dialog.cancel", json!({"dialog": id}));
    let photocraft_ui_egui::control::Reply::Done(reply) = photocraft_ui_egui::control::handle(harness.state_mut(), &ctx, &request) else {
        panic!("ui.dialog.cancel did not finish")
    };
    assert_eq!(reply["ok"], true, "the dialog closes: {reply}");
}

/// Share device/app setup, not frames: each profile still renders its own GPU and CPU canvas.
fn harness() -> Option<(Harness, photocraft_ui_egui::gpu_canvas::GpuCanvas)> {
    let float_targets = Arc::new(AtomicBool::new(false));
    let ft = float_targets.clone();
    let observer = Arc::new(std::sync::Mutex::new(None));
    let observer_out = observer.clone();
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        egui_kittest::Harness::builder().with_size(egui::vec2(1000.0, 700.0)).with_pixels_per_point(1.0).with_max_steps(64).wgpu().build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            crate::longer_scratch_wait();
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
            if let Some(rs) = cc.wgpu_render_state.as_ref() {
                ft.store(photocraft_gpu::Compositor::preferred_acc_format(&rs.adapter) == eframe::wgpu::TextureFormat::Rgba32Float, Ordering::SeqCst);
                *observer_out.lock().expect("GPU observer lock") = Some(photocraft_ui_egui::gpu_canvas::GpuCanvas::new(rs));
                app.set_wgpu(rs.clone());
            }
            app
        })
    }));
    let Ok(harness) = built else {
        eprintln!("skipping: no GPU adapter");
        return None;
    };
    if !float_targets.load(Ordering::SeqCst) {
        eprintln!("skipping: adapter can't render Rgba32Float");
        return None;
    }
    let observer = observer.lock().expect("GPU observer lock").clone().expect("GPU observer");
    Some((harness, observer))
}

/// Renders one 512² document of `rgb` tagged with `profile`; returns the median colour of
/// a patch at the centre of the canvas, for the GPU and CPU canvas. Colour failures are
/// accumulated so the other profile's independent oracles still run.
fn render(
    harness: &mut Harness,
    observer: &photocraft_ui_egui::gpu_canvas::GpuCanvas,
    profile: &str,
    rgb: [f32; 3],
    reopen: bool,
    failures: &mut Vec<String>,
) -> ([u8; 3], [u8; 3]) {
    // Outside the catch_unwind: a failing setup command fails the test instead of reading as
    // "no GPU adapter" (#760).
    let hex = format!("#{:02x}{:02x}{:02x}", (rgb[0] * 255.0).round() as u8, (rgb[1] * 255.0).round() as u8, (rgb[2] * 255.0).round() as u8);
    let app = harness.state_mut();
    let previous_doc = app.session.active().map(|state| state.doc.id);
    app.run("file.new", json!({"width": 512, "height": 512, "mode": "rgb", "depth": 8})).expect("new");
    app.run("edit.assignProfile", json!({"profile": profile})).expect("assign");
    app.run("edit.fill", json!({"color": hex})).expect("fill");
    // Native loading starts at revision one; preserve that collision in the reopen case.
    if reopen {
        app.session.active_mut().expect("active document").revision = 1;
    }
    let doc_id = app.session.active().expect("new active document").doc.id;
    if profile == "srgb" {
        assert_ne!(previous_doc, Some(doc_id), "sRGB must render a new document after P3");
        assert!(!observer.has(doc_id.0, [512, 512]), "the new sRGB canvas has not been uploaded yet");
    }
    let sample = |harness: &mut egui_kittest::Harness<'_, Box<PhotocraftApp>>| {
        harness.run_steps(6);
        let img = harness.render().expect("render");
        // The document is fitted into the canvas area: its centre lies on the document.
        let (cx, cy) = (img.width() as i32 * 2 / 5, img.height() as i32 / 2);
        let mut px: Vec<[u8; 3]> = Vec::new();
        for dy in -4..=4 {
            for dx in -4..=4 {
                let p = img.get_pixel((cx + dx) as u32, (cy + dy) as u32);
                px.push([p[0], p[1], p[2]]);
            }
        }
        px.sort();
        px[px.len() / 2]
    };
    let gpu = sample(harness);
    if profile == "srgb" {
        let app = harness.state();
        assert_eq!(app.session.active().expect("sRGB remains active").doc.id, doc_id);
        let current = photocraft_ui_egui::render_path::inspect(app)["current"].clone();
        // A software wgpu adapter still draws the GPU canvas; a view/compositor fallback does not.
        assert!(current.is_null() || current["kind"] == "softwareAdapter", "sRGB screenshot used a fallback: {current}");
        let (format, size, texels) = observer.read_texels(doc_id.0).expect("fresh sRGB GPU canvas after unflipping the view");
        // The 8-bit display texture stores premultiplied, sRGB-encoded RGBA; this fill is opaque.
        assert_eq!(format, eframe::wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(size, [512, 512]);
        let pixel = texels[256 * 512 + 256];
        assert_eq!(pixel[3], 1.0);
        for (got, value) in pixel[..3].iter().zip(rgb) {
            let expected = (value * 255.0).round();
            assert!((got * 255.0 - expected).abs() <= 1.0, "sRGB GPU canvas texel: {pixel:?}, input {rgb:?}");
        }
    }
    if reopen {
        let doc = harness.state().session.active().expect("active document").doc.clone();
        let id = doc.id;
        let bytes = photocraft_format::save_to_bytes(&doc, &photocraft_format::SaveOptions::default()).expect("save native document");
        drop(doc);
        let (request, _) = photocraft_ui_egui::control::ControlRequest::new("ui.menu.invoke", json!({"id":"filter.blur.gaussianBlur"}));
        let ctx = harness.ctx.clone();
        let response = photocraft_ui_egui::control::handle(harness.state_mut(), &ctx, &request);
        let photocraft_ui_egui::control::Reply::Done(opened) = response else { panic!("the filter dialog did not open") };
        let filter_dialog = opened["result"]["dialog"].clone();
        assert!(filter_dialog.as_str().is_some_and(|id| id.parse::<u64>().is_ok()), "the menu reply names the dialog: {opened}");
        harness.run_steps(6);
        let preview = id.0 ^ (1u64 << 61);
        assert!(observer.has(preview, [512, 512]), "filter preview uploaded");
        harness.state_mut().run("file.close", json!({})).expect("close");
        assert!(!observer.has(preview, [512, 512]), "close releases preview resources");
        // No repaint between close and reopen: sync_views must release the old resource/signature.
        let reopened = photocraft_format::load_from_bytes(&bytes).expect("load native document");
        assert_eq!(reopened.id, id, "native loading preserves document ID");
        harness.state_mut().session.add_document(reopened, None);
        harness.state_mut().sync_views();
        harness.run_steps(6);
        assert!(observer.has(preview, [512, 512]), "same-ID reopen uploads the still-open filter preview again");
        // PLAN: the sheet names `app.framework.dialogs.close(id)`; an integration test sees only the public API and the host has no `close`, so the dialog closes through the `ui.dialog.cancel` request.
        close_dialog(harness, filter_dialog);
        let after_reopen = sample(harness);
        if !(0..3).all(|i| gpu[i].abs_diff(after_reopen[i]) <= 1) {
            failures.push(format!("{profile}: GPU native reopen changed display color: {gpu:?} -> {after_reopen:?}"));
        }
        let (request, _) = photocraft_ui_egui::control::ControlRequest::new("ui.menu.invoke", json!({"id":"image.adjustments.brightnessContrast"}));
        let photocraft_ui_egui::control::Reply::Done(opened) = photocraft_ui_egui::control::handle(harness.state_mut(), &ctx, &request) else {
            panic!("the adjustment dialog did not open")
        };
        let adjustment_dialog = opened["result"]["dialog"].clone();
        assert!(adjustment_dialog.as_str().is_some_and(|id| id.parse::<u64>().is_ok()), "the menu reply names the dialog: {opened}");
        photocraft_ui_egui::adjust_preview::display_doc(harness.state_mut(), 0).expect("adjustment preview");
        harness.state_mut().run("file.close", json!({})).expect("close adjustment owner");
        assert!(photocraft_ui_egui::adjust_preview::shown_key(harness.state()).is_none(), "close drops adjustment preview state before same-ID reopen");
        harness.state_mut().session.add_document(photocraft_format::load_from_bytes(&bytes).expect("reopen adjustment owner"), None);
        harness.state_mut().sync_views();
        photocraft_ui_egui::adjust_preview::display_doc(harness.state_mut(), 0).expect("rebuilt adjustment preview");
        close_dialog(harness, adjustment_dialog);
    }
    let active = harness.state().session.active_index().expect("the document is open");
    harness.state_mut().ui.views[active].flip_horizontal = true;
    let cpu = sample(harness);
    eprintln!("{profile}: gpu {gpu:?} cpu {cpu:?}");
    (gpu, cpu)
}

fn close(a: [u8; 3], b: [f32; 3], tol: f32) -> bool {
    (0..3).all(|i| (a[i] as f32 - b[i]).abs() <= tol)
}

#[test]
fn display_p3_and_srgb_keep_their_gpu_and_cpu_canvas_colors() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some((mut harness, observer)) = harness() else { return };
    let mut failures = Vec::new();
    // P3 (0.8, 0.5, 0.3) → sRGB (216.7, 122.9, 64.3) (see engine display_color_tests); raw would be (204, 128, 77).
    for (profile, reopen, expected, cpu_tolerance, gpu_tolerance) in
        [("display-p3", true, [216.7, 122.9, 64.3], 2.0, 3.0), ("srgb", false, [204.0, 128.0, 77.0], 1.0, 1.0)]
    {
        let (gpu, cpu) = render(&mut harness, &observer, profile, [0.8, 0.5, 0.3], reopen, &mut failures);
        for (backend, got, tolerance) in [("CPU", cpu, cpu_tolerance), ("GPU", gpu, gpu_tolerance)] {
            if !close(got, expected, tolerance) {
                failures.push(format!("{profile} {backend} canvas {got:?}, expected {expected:?} within {tolerance}"));
            }
        }
        // The next profile starts with a fresh document and the GPU path, without retaining
        // the previous case's previews, pixels or CPU flip. Only the expensive harness stays.
        harness.state_mut().run("file.close", json!({})).expect("close profile case");
        assert!(harness.state().session.documents().is_empty(), "{profile}: case document closed");
    }
    assert!(failures.is_empty(), "canvas colour cases failed:\n{}", failures.join("\n"));
}
