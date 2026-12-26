//! #25999: semi-transparent pixels show over the transparency checkerboard mixed in linear light, on the GPU canvas
//! and on the CPU one. The expected colours are the reference application's, read from its screen.

use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;

type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

const WHITE: [u8; 3] = [255, 255, 255];
const GREY: [u8; 3] = [204, 204, 204];
/// 50 % red over a white and a #CCCCCC cell.
const RED_OVER: [[u8; 3]; 2] = [[255, 187, 187], [231, 149, 149]];

/// The app rendering on a real device, its canvas on the GPU or the CPU; `None` without an adapter.
fn harness(gpu: bool, depth: u32) -> Option<Harness> {
    let built = std::panic::catch_unwind(|| {
        egui_kittest::Harness::builder()
            .with_size(egui::vec2(1400.0, 900.0))
            .with_pixels_per_point(1.0)
            .with_max_steps(64)
            .wgpu_setup(crate::gpu_canvas::wgpu_setup())
            .build_eframe(move |cc| {
                PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
                let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
                if let Some(rs) = cc.wgpu_render_state.as_ref().filter(|_| gpu) {
                    app.set_wgpu(rs.clone());
                }
                app
            })
    });
    match built {
        Ok(mut h) => {
            // Outside the catch: a fixture that fails is a failure, not a missing adapter.
            let app = h.state_mut();
            app.run("file.new", json!({"width": 320, "height": 200, "depth": depth, "background": "transparent"})).unwrap();
            // Red at 50 % pixel alpha, an opaque blue, and red on a layer at 50 % opacity.
            fill(app, 32, "#ff0000", 50);
            fill(app, 128, "#0000ff", 100);
            app.run("layer.new.layer", json!({})).unwrap();
            fill(app, 224, "#ff0000", 100);
            app.run("layer.setProps", json!({"opacity": 0.5})).unwrap();
            app.run("select.deselect", json!({})).unwrap();
            app.sync_views();
            app.run("view.actualPixels", json!({})).unwrap();
            h.run_steps(8);
            assert!(!gpu || h.state().perf.gpu, "the canvas draws on the GPU");
            Some(h)
        }
        Err(error) if std::env::var_os("PHOTOCRAFT_REQUIRE_GPU_TESTS").is_some() => std::panic::resume_unwind(error),
        Err(_) => {
            eprintln!("skipping: no GPU adapter");
            None
        }
    }
}

/// Fills the 64 × 64 square at (`x`, 64) of the active layer.
fn fill(app: &mut PhotocraftApp, x: i32, color: &str, opacity: u32) {
    app.run("select.rect", json!({"x": x, "y": 64, "width": 64, "height": 64})).unwrap();
    app.run("edit.fill", json!({"color": color, "opacity": opacity})).unwrap();
}

/// The screen colours at the document points `at`.
fn colors<const N: usize>(h: &mut Harness, at: [[f64; 2]; N]) -> [[u8; 3]; N] {
    let img = h.render().expect("render");
    at.map(|p| {
        let s = testing::to_screen(h.state(), p);
        let [r, g, b, _] = img.get_pixel(s.x.floor() as u32, s.y.floor() as u32).0;
        [r, g, b]
    })
}

/// The colours in the middle of a light and of a dark cell (8 px) inside the square at `x`, at 100 %.
fn cells(h: &mut Harness, x: f64) -> [[u8; 3]; 2] {
    colors(h, [[x + 20.5, 84.5], [x + 28.5, 84.5]])
}

#[track_caller]
fn assert_near(got: [[u8; 3]; 2], want: [[u8; 3]; 2], what: &str) {
    let near = got.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| a.abs_diff(*b) <= 1);
    assert!(near, "{what}: got {got:?}, expected {want:?}");
}

#[test]
fn half_transparent_pixels_mix_with_the_checkerboard_in_linear_light() {
    let _gpu = photocraft_testkit::gpu_lock();
    for (gpu, depth) in [(true, 8), (false, 8), (true, 16), (false, 16)] {
        let Some(mut h) = harness(gpu, depth) else { return };
        let case = format!("gpu {gpu}, {depth} bits");
        assert_near(cells(&mut h, 32.0), RED_OVER, &format!("{case}: pixel alpha"));
        assert_near(cells(&mut h, 224.0), RED_OVER, &format!("{case}: layer opacity"));
        assert_near(cells(&mut h, 128.0), [[0, 0, 255]; 2], &format!("{case}: opaque pixels"));
        assert_near(colors(&mut h, [[4.5, 4.5], [12.5, 4.5]]), [WHITE, GREY], &format!("{case}: empty cells"));
    }
}

#[test]
fn a_flagged_pixel_shows_the_gamut_warning_colour_at_its_alpha() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = harness(true, 8) else { return };
    h.state_mut().run("prefs.set", json!({"path": "transparencyAndGamut", "value": {"gamutWarningColor": "#999999", "gamutWarningOpacity": 100}})).unwrap();
    h.state_mut().run("view.gamutWarning", json!({"on": true})).unwrap();
    h.run_steps(8);
    assert_near(cells(&mut h, 224.0), [[212; 3], [181; 3]], "layer opacity");
}

/// Compare with Original: the opened image is seen through the view the current one is, so an unedited pixel is the same
/// on both sides of the line, whatever the canvas draws with.
#[test]
fn an_unedited_image_looks_the_same_on_both_sides_of_a_comparison() {
    let _gpu = photocraft_testkit::gpu_lock();
    for gpu in [true, false] {
        let Some(mut h) = harness(gpu, 8) else { return };
        // The copy opens with the squares in it.
        h.state_mut().run("image.duplicate", json!({})).unwrap();
        h.state_mut().run("view.actualPixels", json!({})).unwrap();
        h.run_steps(8);
        let shown = |h: &mut Harness| colors(h, [[52.5, 84.5], [60.5, 84.5], [148.5, 84.5], [244.5, 84.5], [4.5, 4.5]]);
        let plain = shown(&mut h);
        for view in ["plain", "view.gamutWarning", "view.proofColors", "red channel"] {
            match view {
                "plain" => {}
                "red channel" => h.state_mut().session.active_mut().unwrap().channel_view.color_hidden = vec![false, true, true],
                id => drop(h.state_mut().run(id, json!({"on": true})).unwrap()),
            }
            h.run_steps(8);
            let current = shown(&mut h);
            assert!(view == "plain" || current != plain || !gpu && view != "red channel", "{view}, gpu {gpu}: the canvas shows the view");
            // The line at the right edge: everything left of it is the opened image.
            crate::canvas::compare_split::command(h.state_mut(), &json!({"position": 1.0})).unwrap();
            h.run_steps(8);
            let opened = shown(&mut h);
            let near = current.iter().flatten().zip(opened.iter().flatten()).all(|(a, b)| a.abs_diff(*b) <= 2);
            assert!(near, "{view}, gpu {gpu}: current {current:?}, opened {opened:?}");
            crate::canvas::compare_split::command(h.state_mut(), &json!({"on": false})).unwrap();
            if view.starts_with("view.") {
                h.state_mut().run(view, json!({"on": false})).unwrap();
            }
            h.run_steps(4);
        }
    }
}

/// An image converted to 32 bits after it was opened: the exposure its view has is no edit, so the opened one shows it.
#[test]
fn the_32_bit_preview_shows_on_both_sides_of_a_converted_image() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = harness(true, 8) else { return };
    h.state_mut().run("image.duplicate", json!({})).unwrap();
    h.state_mut().run("image.mode.bits32", json!({})).unwrap();
    h.state_mut().run("view.actualPixels", json!({})).unwrap();
    h.run_steps(8);
    let blue = |h: &mut Harness| colors(h, [[148.5, 84.5]])[0];
    let plain = blue(&mut h);
    h.state_mut().run("view.thirtyTwoBitPreviewOptions", json!({"exposure": -2.0})).unwrap();
    h.run_steps(8);
    let current = blue(&mut h);
    assert!(current[2] < plain[2], "the exposure darkens the current image: {plain:?}, {current:?}");
    crate::canvas::compare_split::command(h.state_mut(), &json!({"position": 1.0})).unwrap();
    h.run_steps(8);
    let opened = blue(&mut h);
    assert!(current.iter().zip(opened).all(|(a, b)| a.abs_diff(b) <= 2), "current {current:?}, opened {opened:?}");
}

/// A mirrored view draws on the CPU, its cells running left from the document's corner; at 200 % a cell is 4 document
/// pixels and at 50 % (the GPU canvas alone) it is 16. All show a cell's colour under an empty pixel and the same
/// cell's mix under a translucent one.
#[test]
fn mirrored_and_zoomed_views_keep_the_cells_under_the_mix() {
    let _gpu = photocraft_testkit::gpu_lock();
    for (gpu, view) in [(true, &[][..]), (false, &["view.zoomIn"]), (true, &["view.zoomIn"]), (true, &["view.zoomOut", "view.zoomOut"])] {
        let Some(mut h) = harness(gpu, 8) else { return };
        h.state_mut().ui.view.flip_horizontal = view.is_empty();
        for zoom in view {
            h.state_mut().run(zoom, json!({})).unwrap();
        }
        h.run_steps(30);
        // Two rows of one column pattern, 64 document pixels apart: the square and the empty area above it.
        for x in 0..16 {
            let x = 48.5 + f64::from(x);
            let [empty, mixed] = colors(&mut h, [[x, 20.5], [x, 84.5]]);
            let at = [WHITE, GREY].iter().position(|c| *c == empty).unwrap_or_else(|| panic!("{view:?}, gpu {gpu}: {empty:?} is no cell"));
            assert_near([mixed; 2], [RED_OVER[at]; 2], &format!("{view:?}, gpu {gpu}, column {x}"));
        }
    }
}

/// An edit refreshes only its damage in the CPU canvas's texture, whose texels hold the checkerboard; other cell
/// colours refresh it all.
#[test]
fn the_cpu_canvas_follows_edits_and_the_grid_setting() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = harness(false, 8) else { return };
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("layer.setProps", json!({"layer": layer.0, "opacity": 1.0})).unwrap();
    h.run_steps(4);
    assert_near(cells(&mut h, 224.0), [[255, 0, 0]; 2], "opaque after the edit");
    let grid = json!({"path": "transparencyAndGamut", "value": {"gridColors": "custom", "customLight": "#cccccc", "customDark": "#ffffff"}});
    h.state_mut().run("prefs.set", grid).unwrap();
    h.run_steps(4);
    assert_near(cells(&mut h, 32.0), [RED_OVER[1], RED_OVER[0]], "swapped cells");
}

/// View › Compare with Original: an image nobody changed shows the same colours as the original and as the current one.
#[test]
fn the_compared_original_mixes_with_the_checkerboard_as_the_canvas_does() {
    let _gpu = photocraft_testkit::gpu_lock();
    for gpu in [true, false] {
        let Some(mut h) = harness(gpu, 8) else { return };
        let app = h.state_mut();
        let doc = photocraft_doc::Document::clone(&app.session.active().unwrap().doc);
        app.session.add_document(doc, None);
        app.sync_views();
        app.run("view.actualPixels", json!({})).unwrap();
        h.run_steps(8);
        let current = cells(&mut h, 32.0);
        assert_near(current, RED_OVER, &format!("gpu {gpu}: current"));
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "view.compareWithOriginal", json!({"position": 1.0})).unwrap();
        h.run_steps(8);
        assert!(crate::canvas::compare_split::on(h.state()));
        assert_near(cells(&mut h, 32.0), current, &format!("gpu {gpu}: original"));
    }
}
