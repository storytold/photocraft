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
fn harness(gpu: bool) -> Option<Harness> {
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
            app.run("file.new", json!({"width": 320, "height": 200, "background": "transparent"})).unwrap();
            // Red at 50 % pixel alpha, an opaque blue, and red on a layer at 50 % opacity.
            fill(app, 32, "#ff0000", 50);
            fill(app, 128, "#0000ff", 100);
            app.run("layer.new.layer", json!({})).unwrap();
            fill(app, 224, "#ff0000", 100);
            app.run("layer.setProps", json!({"opacity": 0.5})).unwrap();
            app.run("select.deselect", json!({})).unwrap();
            app.run("prefs.set", json!({"path": "general.animatedZoom", "value": false})).unwrap();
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

/// The screen colours at the document points `at`, all of one frame.
fn colors(h: &mut Harness, at: &[[f64; 2]]) -> Vec<[u8; 3]> {
    let img = h.render().expect("render");
    let color = |p: &[f64; 2]| {
        let s = testing::to_screen(h.state(), *p);
        let [r, g, b, _] = img.get_pixel(s.x.floor() as u32, s.y.floor() as u32).0;
        [r, g, b]
    };
    at.iter().map(color).collect()
}

/// The middle of a light and of a dark cell (8 px) inside the square at `x`, at 100 %.
fn cells(x: f64) -> [[f64; 2]; 2] {
    [[x + 20.5, 84.5], [x + 28.5, 84.5]]
}

#[track_caller]
fn assert_near(got: &[[u8; 3]], want: &[[u8; 3]], what: &str) {
    let near = got.len() == want.len() && got.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| a.abs_diff(*b) <= 1);
    assert!(near, "{what}: got {got:?}, expected {want:?}");
}

/// At 100 %: 50 % pixel alpha and 50 % layer opacity show the mix, opaque pixels and empty cells their own colour.
#[track_caller]
fn assert_mixed(h: &mut Harness, what: &str) {
    let [alpha, opacity, opaque] = [32.0, 224.0, 128.0].map(cells);
    let at = [alpha, opacity, opaque, [[4.5, 4.5], [12.5, 4.5]]].concat();
    assert_near(&colors(h, &at), &[RED_OVER, RED_OVER, [[0, 0, 255]; 2], [WHITE, GREY]].concat(), what);
}

/// The view shows a cell's colour under an empty pixel and the same cell's mix under a translucent one, along two rows of
/// one column pattern, 64 document pixels apart: the square and the empty area above it. Both cell colours occur.
#[track_caller]
fn assert_cells_under_the_mix(h: &mut Harness, what: &str) {
    let columns = (0..32).map(|x| 32.5 + f64::from(x));
    let at: Vec<_> = columns.flat_map(|x| [[x, 20.5], [x, 84.5]]).collect();
    let got = colors(h, &at);
    assert!([WHITE, GREY].iter().all(|cell| got.contains(cell)), "{what}: both cells are sampled");
    for (column, pair) in got.chunks(2).enumerate() {
        let cell = [WHITE, GREY].iter().position(|c| *c == pair[0]).unwrap_or_else(|| panic!("{what}: {:?} is no cell", pair[0]));
        assert_near(&pair[1..], &[RED_OVER[cell]], &format!("{what}, column {column}"));
    }
}

fn run(h: &mut Harness, commands: &[&str]) {
    for id in commands {
        h.state_mut().run(id, json!({})).unwrap();
    }
    h.run_steps(8);
}

fn to_16_bits(h: &mut Harness) {
    run(h, &["image.mode.bits16"]);
    assert_eq!(h.state().session.active().unwrap().doc.depth, photocraft_doc::SampleType::U16);
}

/// At 200 % a cell is 4 document pixels and at 50 % it is 16. A mirrored view draws on the CPU, its cells running left
/// from the document's corner.
#[test]
fn half_transparent_pixels_mix_with_the_checkerboard_in_linear_light() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = harness(true) else { return };
    assert_mixed(&mut h, "GPU canvas");
    run(&mut h, &["view.zoomIn"]);
    assert_eq!((h.state().ui.views[0].zoom, h.state().perf.gpu), (2.0, true));
    assert_cells_under_the_mix(&mut h, "200 %");
    run(&mut h, &["view.actualPixels", "view.zoomOut", "view.zoomOut"]);
    assert_eq!((h.state().ui.views[0].zoom, h.state().perf.gpu), (0.5, true));
    assert_cells_under_the_mix(&mut h, "50 %");

    run(&mut h, &["view.actualPixels"]);
    h.state_mut().ui.views[0].flip_horizontal = true;
    h.run_steps(8);
    assert_cells_under_the_mix(&mut h, "mirrored");
    h.state_mut().ui.views[0].flip_horizontal = false;

    // A flagged pixel shows the gamut warning colour at its alpha.
    let warning = json!({"path": "transparencyAndGamut", "value": {"gamutWarningColor": "#999999", "gamutWarningOpacity": 100}});
    h.state_mut().run("prefs.set", warning).unwrap();
    h.state_mut().run("view.gamutWarning", json!({"on": true})).unwrap();
    h.run_steps(8);
    assert!(h.state().perf.gpu, "the unmirrored view is back on the GPU");
    assert_near(&colors(&mut h, &cells(224.0)), &[[212; 3], [181; 3]], "gamut warning");
    h.state_mut().run("view.gamutWarning", json!({"on": false})).unwrap();

    to_16_bits(&mut h);
    assert!(h.state().perf.gpu, "16 bits stay on the GPU");
    assert_mixed(&mut h, "GPU canvas, 16 bits");
}

/// An edit refreshes only its damage in the CPU canvas's texture, whose texels hold the checkerboard; other cell
/// colours refresh it all.
#[test]
fn the_cpu_canvas_mixes_the_cells_and_follows_edits_and_the_grid_setting() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = harness(false) else { return };
    assert_mixed(&mut h, "CPU canvas");
    run(&mut h, &["view.zoomIn"]);
    assert_cells_under_the_mix(&mut h, "200 %");
    run(&mut h, &["view.actualPixels"]);

    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("layer.setProps", json!({"layer": layer.0, "opacity": 1.0})).unwrap();
    h.run_steps(4);
    assert_near(&colors(&mut h, &cells(224.0)), &[[255, 0, 0]; 2], "opaque after the edit");
    let grid = json!({"path": "transparencyAndGamut", "value": {"gridColors": "custom", "customLight": "#cccccc", "customDark": "#ffffff"}});
    h.state_mut().run("prefs.set", grid).unwrap();
    h.run_steps(4);
    assert_near(&colors(&mut h, &cells(32.0)), &[RED_OVER[1], RED_OVER[0]], "swapped cells");
    to_16_bits(&mut h);
    assert_near(&colors(&mut h, &cells(32.0)), &[RED_OVER[1], RED_OVER[0]], "swapped cells, 16 bits");
}

/// Compare with Original: the opened image is seen through the view the current one is, so an unedited pixel is the same
/// on both sides of the line, whatever the canvas draws with.
#[test]
fn an_unedited_image_looks_the_same_on_both_sides_of_a_comparison() {
    let _gpu = photocraft_testkit::gpu_lock();
    for gpu in [true, false] {
        let Some(mut h) = harness(gpu) else { return };
        // The copy opens with the squares in it.
        h.state_mut().run("image.duplicate", json!({})).unwrap();
        h.state_mut().run("view.actualPixels", json!({})).unwrap();
        // Below 100 % the warning's mix differs between linear light and the encoded values.
        let warning = json!({"path": "transparencyAndGamut", "value": {"gamutWarningColor": "#999999", "gamutWarningOpacity": 50}});
        h.state_mut().run("prefs.set", warning).unwrap();
        h.run_steps(8);
        let shown = |h: &mut Harness| colors(h, &[[52.5, 84.5], [60.5, 84.5], [148.5, 84.5], [244.5, 84.5], [4.5, 4.5]]);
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
    let Some(mut h) = harness(true) else { return };
    h.state_mut().run("image.duplicate", json!({})).unwrap();
    h.state_mut().run("image.mode.bits32", json!({})).unwrap();
    h.state_mut().run("view.actualPixels", json!({})).unwrap();
    h.run_steps(8);
    let blue = |h: &mut Harness| colors(h, &[[148.5, 84.5]])[0];
    let plain = blue(&mut h);
    h.state_mut().run("view.thirtyTwoBitPreviewOptions", json!({"exposure": -2.0})).unwrap();
    h.run_steps(8);
    let current = blue(&mut h);
    assert!(current[2] < plain[2], "the exposure darkens the current image: {plain:?}, {current:?}");
    crate::canvas::compare_split::command(h.state_mut(), &json!({"on": true, "view": "single"})).unwrap();
    h.run_steps(8);
    let opened = blue(&mut h);
    assert!(current.iter().zip(opened).all(|(a, b)| a.abs_diff(b) <= 2), "current {current:?}, opened {opened:?}");
}
