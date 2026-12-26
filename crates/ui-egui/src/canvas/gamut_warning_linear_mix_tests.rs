//! #26000: with View › Gamut Warning on and its opacity below 100 %, a flagged pixel shows the linear-light mix of its
//! colour and the warning colour, as measured in the reference application. Drawn by the whole app on a real device.

use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 255, 0];
const GREY: [u8; 3] = [128; 3];

/// The app on a real device showing a document of a blue, a green (both outside the default CMYK gamut) and a mid grey
/// band, or `None` without a GPU adapter. Only creating the renderer may be skipped: a panic in the app's own setup
/// fails the test.
fn bands() -> Option<App> {
    let device = std::panic::catch_unwind(|| {
        Harness::<Box<PhotocraftApp>>::builder()
            .with_size(egui::vec2(1000.0, 700.0))
            .with_pixels_per_point(1.0)
            .with_max_steps(64)
            .wgpu_setup(crate::gpu_canvas::wgpu_setup())
    });
    let builder = match device {
        Ok(builder) => builder,
        Err(error) if std::env::var_os("PHOTOCRAFT_REQUIRE_GPU_TESTS").is_some() => std::panic::resume_unwind(error),
        Err(_) => {
            eprintln!("skipping: no GPU adapter");
            return None;
        }
    };
    let mut h = builder.build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        if let Some(rs) = cc.wgpu_render_state.as_ref() {
            app.set_wgpu(rs.clone());
        }
        app
    });
    run(&mut h, "file.new", json!({"width": 240, "height": 240, "background": "#808080"}));
    for (y, color) in [(0, "#0000ff"), (80, "#00ff00")] {
        run(&mut h, "select.rect", json!({"x": 0, "y": y, "width": 240, "height": 80}));
        run(&mut h, "edit.fill", json!({"color": color}));
    }
    run(&mut h, "select.deselect", json!({}));
    run(&mut h, "view.actualPixels", json!({}));
    assert!(h.state().gpu.is_some(), "the canvas draws on the device");
    Some(h)
}

fn run(h: &mut App, id: &str, params: serde_json::Value) {
    h.state_mut().run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    h.run_steps(4);
}

fn warning(h: &mut App, color: &str, opacity: u32) {
    run(h, "prefs.set", json!({"path": "transparencyAndGamut", "value": {"gamutWarningColor": color, "gamutWarningOpacity": opacity}}));
}

/// The colours on screen at `at`.
fn shown(h: &mut App, at: [[u32; 2]; 3]) -> [[u8; 3]; 3] {
    h.run_steps(4);
    let img = h.render().expect("render");
    at.map(|[x, y]| {
        let [r, g, b, _] = img.get_pixel(x, y).0;
        [r, g, b]
    })
}

/// Where the blue, green and grey bands are on screen: the middle one of the pixels in each colour.
fn band_centres(h: &mut App) -> [[u32; 2]; 3] {
    h.run_steps(4);
    let img = h.render().expect("render");
    [BLUE, GREEN, GREY].map(|color| {
        let found: Vec<[u32; 2]> = img.enumerate_pixels().filter(|(_, _, p)| p.0[..3] == color).map(|(x, y, _)| [x, y]).collect();
        assert!(found.len() > 10_000, "the {color:?} band is on screen: {} pixels", found.len());
        let (mut xs, mut ys): (Vec<_>, Vec<_>) = found.iter().map(|p| (p[0], p[1])).unzip();
        xs.sort_unstable();
        ys.sort_unstable();
        [xs[xs.len() / 2], ys[ys.len() / 2]]
    })
}

fn close(got: [u8; 3], want: [u8; 3]) -> bool {
    got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1)
}

#[test]
fn a_flagged_pixel_mixes_with_the_warning_colour_in_linear_light() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = bands() else { return };
    let at = band_centres(&mut h);
    run(&mut h, "view.gamutWarning", json!({"on": true}));
    // Measured in the reference application.
    for (color, opacity, blue, green) in [
        ("#999999", 50, [111, 111, 212], [111, 212, 111]),
        ("#999999", 37, [96, 96, 224], [96, 224, 96]),
        ("#ff00ff", 50, [188, 0, 255], [188, 188, 188]),
        ("#ff00ff", 1, [25, 0, 255], [25, 254, 25]),
        ("#999999", 100, [153, 153, 153], [153, 153, 153]),
        ("#ff00ff", 100, [255, 0, 255], [255, 0, 255]),
    ] {
        warning(&mut h, color, opacity);
        let [b, g, grey] = shown(&mut h, at);
        assert!(close(b, blue), "{color} at {opacity} %: blue shows {b:?}, measured {blue:?}");
        assert!(close(g, green), "{color} at {opacity} %: green shows {g:?}, measured {green:?}");
        assert_eq!(grey, GREY, "{color} at {opacity} %: a colour inside the gamut stays");
    }
}

/// Cases nobody measured keep the mix of the encoded values, also in a document that was 8-bit RGB a moment ago.
#[test]
fn other_depths_modes_and_monitors_keep_the_encoded_mix() {
    let _gpu = photocraft_testkit::gpu_lock();
    let Some(mut h) = bands() else { return };
    let at = band_centres(&mut h);
    warning(&mut h, "#ff00ff", 50);
    for (what, id, params) in [
        ("16-bit", "image.mode.bits16", json!({})),
        ("a Display P3 monitor", "edit.colorSettings", json!({"monitorProfile": "display-p3"})),
        ("Lab", "image.mode.lab", json!({})),
    ] {
        // Each case starts from 8-bit RGB on an sRGB monitor, warning on.
        run(&mut h, "view.gamutWarning", json!({"on": true}));
        let measured = shown(&mut h, at)[0];
        assert!(close(measured, [188, 0, 255]), "before {what}: {measured:?}");
        run(&mut h, id, params);
        let warned = shown(&mut h, at)[0];
        run(&mut h, "view.gamutWarning", json!({"on": false}));
        let plain = shown(&mut h, at)[0];
        let mix = std::array::from_fn(|i| ((u16::from(plain[i]) + u16::from([255, 0, 255u8][i])) / 2) as u8);
        assert!(close(warned, mix), "{what}: {plain:?} shows {warned:?} under the warning, not {mix:?}");
        match what {
            "a Display P3 monitor" => run(&mut h, "edit.colorSettings", json!({"monitorProfile": "auto"})),
            _ => run(&mut h, "edit.undo", json!({})),
        }
    }
}
