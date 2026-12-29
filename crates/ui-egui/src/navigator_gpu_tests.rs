//! The Navigator draws the GPU canvas's own texture while the canvas is on the GPU (#4518), so an
//! edit costs it no CPU composite; elsewhere (a flipped view draws on the CPU) it keeps the CPU
//! thumbnail. Renders the real app offscreen; skips without a GPU adapter.

use crate::PhotocraftApp;
use crate::canvas::document_windows;
use crate::render_path::CpuReason;
use serde_json::json;

type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

fn harness() -> Option<Harness> {
    harness_with(|app| {
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 300})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
    })
}

/// The app with the Navigator open and a document made by `setup`.
fn harness_with(setup: fn(&mut PhotocraftApp)) -> Option<Harness> {
    let built = std::panic::catch_unwind(move || {
        egui_kittest::Harness::builder()
            .with_size(egui::vec2(1400.0, 900.0))
            .with_pixels_per_point(1.0)
            .with_max_steps(64)
            .wgpu_setup(crate::gpu_canvas::wgpu_setup())
            .build_eframe(|cc| {
                PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
                let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
                if let Some(rs) = cc.wgpu_render_state.as_ref() {
                    app.set_wgpu(rs.clone());
                }
                crate::panel_docking::show_panel(&mut app, "navigator", Some(true)).unwrap();
                setup(&mut app);
                app.sync_views();
                app
            })
    });
    match built {
        Ok(h) => Some(h),
        Err(_) => {
            eprintln!("skipping: no GPU adapter");
            None
        }
    }
}

/// The Navigator's preview box: the node the framework names for the panel, the smallest one big enough to be
/// the box and not a dock tab.
// PLAN: assumes the preview box is the accessibility node labelled "Navigator" (`Navigator::new(label, ..)`).
fn preview_box(h: &Harness) -> egui::Rect {
    use egui_kittest::kittest::Queryable as _;
    h.get_all_by_label("Navigator")
        .map(|node| node.rect())
        .filter(|r| r.width() >= 40.0 && r.height() >= 40.0)
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("navigator preview drawn")
}

/// The colour at fractions (`fx`, `fy`) of the Navigator's picture: the 400 × 300 document fitted in the box.
fn preview_px(h: &mut Harness, fx: f32, fy: f32) -> [u8; 4] {
    preview_px_of(h, fx, fy, egui::vec2(400.0, 300.0))
}

/// [`preview_px`] for a document of `size`.
fn preview_px_of(h: &mut Harness, fx: f32, fy: f32, size: egui::Vec2) -> [u8; 4] {
    let frame = preview_box(h);
    let scale = (frame.width() / size.x).min(frame.height() / size.y);
    let r = egui::Rect::from_center_size(frame.center(), size * scale);
    let img = h.render().expect("render");
    let (x, y) = ((r.left() + r.width() * fx) as u32, (r.top() + r.height() * fy) as u32);
    img.get_pixel(x, y).0
}

fn near(a: [u8; 4], b: [u8; 3]) -> bool {
    (0..3).all(|i| a[i].abs_diff(b[i]) <= 8)
}

#[test]
fn navigator_draws_the_gpu_canvas_texture_and_follows_edits() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = harness() else { return };
    h.run_steps(8);
    if !h.state().perf.gpu {
        eprintln!("skipping: the canvas fell back to the CPU here");
        return;
    }
    let id = h.state().session.active().expect("doc").doc.id;
    assert!(h.state().navigator_gpu.contains_key(&id), "the Navigator uses the GPU canvas view");
    assert!(!h.state().navigator_textures.contains_key(&id), "no CPU thumbnail was built");
    assert!(near(preview_px(&mut h, 0.25, 0.5), [255, 0, 0]), "left half red");
    assert!(near(preview_px(&mut h, 0.75, 0.5), [255, 255, 255]), "right half white");

    // An edit shows in the Navigator, still without a CPU thumbnail.
    h.state_mut().run("select.rect", json!({"x": 200, "y": 0, "width": 200, "height": 300})).unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    h.run_steps(6);
    assert!(near(preview_px(&mut h, 0.75, 0.5), [0, 0, 255]), "right half now blue");
    assert!(!h.state().navigator_textures.contains_key(&id));

    // Dragging the selected pixels with the Move tool keeps the Navigator on the GPU texture
    // without falling back to a full-document CPU thumbnail composite on the UI thread.
    h.state_mut().ui.tool = crate::state::Tool::Move;
    crate::canvas::tool_event(h.state_mut(), crate::canvas::ToolEvent::Down { x: 250.0, y: 150.0, pressure: 1.0 }, egui::Modifiers::NONE);
    crate::canvas::tool_event(h.state_mut(), crate::canvas::ToolEvent::Move { x: 150.0, y: 150.0, pressure: 1.0 }, egui::Modifiers::NONE);
    h.run_steps(4);
    assert!(h.state().navigator_gpu.contains_key(&id), "Navigator stays on GPU canvas during Move drag");
    assert!(!h.state().navigator_textures.contains_key(&id), "no CPU thumbnail built during Move drag");
    crate::canvas::tool_event(h.state_mut(), crate::canvas::ToolEvent::Up { x: 150.0, y: 150.0 }, egui::Modifiers::NONE);
    h.state_mut().run("select.drop", json!({})).unwrap();
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.state_mut().run("select.deselect", json!({})).unwrap();
    h.run_steps(4);

    // A flipped view draws on the CPU: the Navigator goes back to its CPU thumbnail.
    h.state_mut().ui.views[0].flip_horizontal = true;
    h.run_steps(6);
    assert!(!h.state().navigator_gpu.contains_key(&id), "no GPU view while the canvas draws on the CPU");
    assert!(h.state().navigator_textures.contains_key(&id), "the CPU thumbnail again");
    assert!(near(preview_px(&mut h, 0.25, 0.5), [255, 0, 0]) && near(preview_px(&mut h, 0.75, 0.5), [0, 0, 255]), "same picture, unflipped");
}

/// While a large layer follows the pointer as a picture, the canvas's texture has the layer hidden: the Navigator
/// draws the picture over it, so the layer stays in the Navigator instead of vanishing until the release.
#[test]
fn navigator_keeps_showing_a_layer_dragged_as_a_snapshot() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = harness_with(|app| {
        app.background_jobs = false;
        app.run("file.new", json!({"width": 3072, "height": 2048, "background": "white"})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 3072, "height": 2048})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app.ui.tool = crate::state::Tool::Move;
        app.ui.extras.snap = false;
        app.ui.view.show.smart_guides = false;
    }) else {
        return;
    };
    h.run_steps(8);
    if !h.state().perf.gpu {
        eprintln!("skipping: the canvas fell back to the CPU here");
        return;
    }
    let size = egui::vec2(3072.0, 2048.0);
    let id = h.state().session.active().expect("doc").doc.id;
    assert!(h.state().navigator_gpu.contains_key(&id), "the Navigator uses the GPU canvas view");
    assert!(near(preview_px_of(&mut h, 0.5, 0.5, size), [255, 0, 0]), "the layer covers the Navigator before the drag");

    let at = h.state().last_canvas_rect.center();
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(2);
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.run_steps(1);
    h.event(egui::Event::PointerMoved(at + egui::vec2(120.0, 60.0)));
    // The picture is rendered on a thread: frames until the canvas shows the layers hidden under it.
    for _ in 0..200 {
        h.run_steps(1);
        if crate::move_ui::showing(h.state()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(crate::move_ui::snapshot_drag(h.state()) && crate::move_ui::showing(h.state()), "the drag shows its picture, the canvas without the layer");
    h.run_steps(3);
    assert!(h.state().navigator_gpu.contains_key(&id), "the Navigator stays on the GPU canvas's texture");
    // The texture holds the white background there; only the Navigator's own drawing of the picture is red.
    assert!(near(preview_px_of(&mut h, 0.5, 0.5, size), [255, 0, 0]), "the dragged layer is still in the Navigator");
    // The pointer took it 480 document pixels right.
    assert!(near(preview_px_of(&mut h, 0.08, 0.5, size), [255, 255, 255]), "it follows the pointer: the strip it left is empty");
}

/// #8461: of two views of one document side by side only one is mirrored, so one canvas draws on the CPU and the other
/// on the GPU. The document's render path and the Navigator follow its front view and stay put between repaints.
#[test]
fn a_mirrored_view_beside_a_plain_one_keeps_one_render_path() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = harness() else { return };
    h.run_steps(8);
    if !h.state().perf.gpu {
        eprintln!("skipping: the canvas fell back to the CPU here");
        return;
    }
    let ctx = h.ctx.clone();
    for id in ["window.arrange.newWindowForDocument", "window.arrange.twoUpVertical", "view.flipHorizontal"] {
        crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap();
        h.run_steps(8);
    }
    let doc = h.state().session.active().expect("doc").doc.id;
    let mirrored = document_windows::active_key(h.state()).expect("the active view");
    let plain = document_windows::views_of(h.state(), doc).into_iter().find(|key| *key != mirrored).expect("the other view");
    for (front, on_gpu) in [(mirrored, false), (plain, true)] {
        document_windows::activate_view(h.state_mut(), front);
        h.run_steps(8);
        let changes = h.state().render_path.history().count();
        for _ in 0..4 {
            h.run_steps(1);
            let app = h.state();
            // A software adapter (CI's runners) runs the GPU canvas too and is then the reason named.
            let reason = app.render_path.current(doc.0);
            let gpu_canvas = matches!(reason, None | Some(CpuReason::SoftwareAdapter));
            assert_eq!(gpu_canvas, on_gpu, "the front view's path: {reason:?}");
            assert_eq!(app.navigator_gpu.contains_key(&doc), on_gpu, "the Navigator follows the front view");
        }
        assert_eq!(h.state().render_path.history().count(), changes, "repaints change nothing");
    }
}
