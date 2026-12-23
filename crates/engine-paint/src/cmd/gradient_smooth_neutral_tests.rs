use photocraft_color::{BlendMode, Color};
use photocraft_io::{GradientMethod, gradient_bake::bake_rgb8_tool};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const SAMPLE_X: [i32; 5] = [50, 280, 400, 520, 750];
const ROW: i32 = 4;

#[test]
fn neutral_bakes_keep_equal_float_channels_and_exact_end_colors() {
    for method in [GradientMethod::Smooth, GradientMethod::Perceptual] {
        for (start, end) in [(0.0, 1.0), (0.17, 0.83)] {
            let stops = [(0.125, start), (0.5, 0.6), (0.875, end)].map(|(t, gray)| (t, Color::rgb(gray, gray, gray)));
            let baked = bake_rgb8_tool(stops.to_vec(), &[0.3, 0.7], 1.0, method);
            for (t, color) in &baked {
                let [r, g, b] = color.to_rgb();
                assert_eq!([r, g, b], [r; 3], "{method:?} at {t}");
            }
            assert_eq!(baked.first().unwrap().1.to_rgb(), [start; 3]);
            assert_eq!(baked.last().unwrap().1.to_rgb(), [end; 3]);
        }

        let chromatic = vec![(0.0, Color::rgb(0.1, 0.4, 0.8)), (1.0, Color::rgb(0.7, 0.7, 0.7))];
        assert_eq!(bake_rgb8_tool(chromatic.clone(), &[], 1.0, method), photocraft_io::bake_gradient(chromatic, &[], 1.0, method));
    }
}

fn draw(method: GradientMethod, mode: BlendMode, dither: Option<bool>, backdrop: [f32; 4]) -> Session {
    draw_gradient(method, mode, dither, backdrop, json!({"colors": ["#000000", "#ffffff"]}))
}

fn draw_gradient(method: GradientMethod, mode: BlendMode, dither: Option<bool>, backdrop: [f32; 4], mut params: Value) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 8, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    s.edit("Paint the opaque control row", |doc, _| {
        let surface = doc.layers[0].surface_mut().unwrap();
        for x in 0..800 {
            surface.write_pixel(x, ROW, &backdrop);
        }
        Ok(())
    })
    .unwrap();
    params["from"] = json!([100, ROW]);
    params["to"] = json!([700, ROW]);
    params["style"] = json!("linear");
    params["classic"] = json!(true);
    params["method"] = json!(method.name());
    params["mode"] = json!(mode.label());
    if let Some(dither) = dither {
        params["dither"] = json!(dither);
    }
    s.execute("paint.gradient", params).unwrap();
    s
}

fn painted_surface(s: &Session) -> &Surface {
    let state = s.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap()
}

fn sampled_rgb(s: &Session) -> [[u8; 3]; 5] {
    let surface = painted_surface(s);
    SAMPLE_X.map(|x| {
        let [r, g, b, _] = surface.rgba(x, ROW);
        [r, g, b].map(|v| (v * 255.0).round() as u8)
    })
}

#[test]
fn neutral_gradients_preserve_blends_and_the_normal_ramp_over_red() {
    for (method, normal) in [(GradientMethod::Smooth, [0, 42, 99, 162, 255]), (GradientMethod::Perceptual, [0, 35, 99, 171, 255])] {
        for mode in [BlendMode::Hue, BlendMode::Saturation, BlendMode::Color, BlendMode::Normal] {
            let expected = if mode == BlendMode::Normal { normal } else { [76; 5] };
            for ((x, rgb), gray) in SAMPLE_X.into_iter().zip(sampled_rgb(&draw(method, mode, Some(false), RED))).zip(expected) {
                assert_eq!(rgb, [rgb[0]; 3], "{method:?} {mode:?} at x={x}");
                assert!(rgb[0].abs_diff(gray) <= 1, "{method:?} {mode:?} at x={x}: {rgb:?}, expected {gray}");
            }
        }
        let [black, .., white] = sampled_rgb(&draw(method, BlendMode::VividLight, Some(false), RED));
        assert_eq!(black, [0; 3], "{method:?}");
        assert_eq!(white, [255; 3], "{method:?}");
    }
}

#[test]
fn default_dither_keeps_the_rgb8_ramp_neutral_over_red() {
    for method in [GradientMethod::Smooth, GradientMethod::Perceptual] {
        for mode in [BlendMode::Normal, BlendMode::Hue, BlendMode::Saturation, BlendMode::Color] {
            let painted = draw(method, mode, None, RED);
            let surface = painted_surface(&painted);
            for x in 0..800 {
                let [r, g, b, _] = surface.rgba(x, ROW);
                assert_eq!([r, g, b], [r; 3], "{method:?} {mode:?} at x={x}");
            }
        }
    }
}

#[test]
fn normal_dither_keeps_the_exact_ends_and_retains_one_step_of_noise_on_the_ramp() {
    for method in [GradientMethod::Smooth, GradientMethod::Perceptual] {
        let dithered = draw(method, BlendMode::Normal, None, RED);
        let plain = draw(method, BlendMode::Normal, Some(false), RED);
        let dithered = painted_surface(&dithered);
        let plain = painted_surface(&plain);
        for y in 0..8 {
            for (range, expected) in [(0..101, [0.0, 0.0, 0.0, 1.0]), (701..800, [1.0; 4])] {
                for x in range {
                    assert_eq!(dithered.rgba(x, y), expected, "{method:?} at ({x}, {y})");
                }
            }
        }
        let code = |value: f32| (value * 255.0).round() as u8;
        let differences = (101..701).map(|x| code(dithered.rgba(x, ROW)[0]).abs_diff(code(plain.rgba(x, ROW)[0]))).collect::<Vec<_>>();
        assert!(differences.iter().all(|&difference| difference <= 1), "{method:?} dither moves a ramp value by more than one step");
        assert!(differences.contains(&1), "{method:?} keeps dither on the ramp");
    }
}

#[test]
fn dithered_neutral_vivid_light_keeps_black_and_white() {
    for method in [GradientMethod::Smooth, GradientMethod::Perceptual] {
        let dithered = draw(method, BlendMode::VividLight, None, RED);
        let surface = painted_surface(&dithered);
        for (range, expected) in [(0..101, [0.0, 0.0, 0.0, 1.0]), (701..800, [1.0; 4])] {
            for x in range {
                assert_eq!(surface.rgba(x, ROW), expected, "{method:?} at x={x}");
            }
        }
    }
}

#[test]
fn dither_reaches_an_exact_black_stop_inside_the_ramp() {
    for method in [GradientMethod::Smooth, GradientMethod::Perceptual] {
        let gradient = json!({"stops": [[0.0, "#000000"], [0.5, "#000000"], [1.0, "#ffffff"]]});
        let plain = draw_gradient(method, BlendMode::VividLight, Some(false), RED, gradient.clone());
        let dithered = draw_gradient(method, BlendMode::VividLight, None, RED, gradient);
        let plain = painted_surface(&plain);
        let dithered = painted_surface(&dithered);
        assert!((180..320).all(|x| plain.rgba(x, ROW) == [0.0, 0.0, 0.0, 1.0]), "{method:?}: exact black before dithering");
        assert!((180..320).any(|x| dithered.rgba(x, ROW) == RED), "{method:?}: noise still reaches exact black inside the ramp");
    }
}

#[test]
fn dither_keeps_inset_stop_plateaus_exact_and_reaches_the_ramp() {
    let gradient = json!({
        "stops": [[0.25, "#000000"], [0.375, "#000000"], [0.625, "#ffffff"]],
        "transparency": [[0.0, 75], [0.125, 100], [0.875, 100], [1.0, 75]],
        "reverse": true,
    });
    for method in [GradientMethod::Smooth, GradientMethod::Perceptual] {
        let plain = draw_gradient(method, BlendMode::VividLight, Some(false), RED, gradient.clone());
        let dithered = draw_gradient(method, BlendMode::VividLight, None, RED, gradient.clone());
        let plain = painted_surface(&plain);
        let dithered = painted_surface(&dithered);
        let black = [0.0, 0.0, 0.0, 1.0];
        // The reversed white and black plateaus both extend into the fully opaque area.
        for (plateau, expected) in [(196..321, [1.0; 4]), (557..607, black)] {
            for x in plateau {
                assert_eq!(plain.rgba(x, ROW), expected, "{method:?}, dither off at x={x}");
                assert_eq!(dithered.rgba(x, ROW), expected, "{method:?}, dither on at x={x}");
            }
        }
        assert!((491..541).all(|x| plain.rgba(x, ROW) == black), "{method:?}: exact black inside the ramp");
        assert!((491..541).any(|x| dithered.rgba(x, ROW) == RED), "{method:?}: dither stays on inside the ramp");
    }
}

#[test]
fn neutral_vivid_light_still_dithers_the_interior() {
    for method in [GradientMethod::Smooth, GradientMethod::Perceptual] {
        let backdrop = [0.5, 0.5, 0.5, 1.0];
        let dithered = draw(method, BlendMode::VividLight, None, backdrop);
        let plain = draw(method, BlendMode::VividLight, Some(false), backdrop);
        assert!((280..520).any(|x| painted_surface(&dithered).rgba(x, ROW) != painted_surface(&plain).rgba(x, ROW)), "{method:?}");
    }
}

#[test]
fn off_grid_inset_stops_keep_vivid_light_plateaus_exact() {
    for method in [GradientMethod::Perceptual, GradientMethod::Smooth] {
        for transparency in [json!([]), json!([[0.0, 75], [0.125, 100], [0.875, 100], [1.0, 75]])] {
            let gradient = json!({"stops": [[0.253, "#000000"], [0.627, "#ffffff"]], "transparency": transparency});
            for dither in [None, Some(false)] {
                let painted = draw_gradient(method, BlendMode::VividLight, dither, RED, gradient.clone());
                let surface = painted_surface(&painted);
                // Both samples lie between bake-grid positions, on the plateau side of their stop.
                assert_eq!(surface.rgba(252, ROW), [0.0, 0.0, 0.0, 1.0], "{method:?}, {dither:?}: black plateau");
                assert_eq!(surface.rgba(478, ROW), [1.0; 4], "{method:?}, {dither:?}: white plateau");
                if dither == Some(false) {
                    assert_eq!(surface.rgba(253, ROW), RED, "{method:?}: just inside the black stop");
                    assert_eq!(surface.rgba(476, ROW), RED, "{method:?}: just inside the white stop");
                }
            }
        }
    }
}

#[test]
fn a_coincident_edge_keeps_its_sampling_and_the_opposite_plateau_stays_exact() {
    let black = [0.0, 0.0, 0.0, 1.0];
    let white = [1.0; 4];
    for (stops, near_start, near_end) in [
        (json!([[0.253, "#000000"], [0.253, "#808080"], [0.627, "#ffffff"]]), RED, white),
        (json!([[0.253, "#000000"], [0.627, "#808080"], [0.627, "#ffffff"]]), black, RED),
    ] {
        let gradient = json!({"stops": stops});
        for method in [GradientMethod::Smooth, GradientMethod::Perceptual] {
            for dither in [None, Some(false)] {
                let painted = draw_gradient(method, BlendMode::VividLight, dither, RED, gradient.clone());
                let surface = painted_surface(&painted);
                // The adjacent sample still straddles the coincident transition. The distinct edge has an exact plateau.
                assert_eq!(surface.rgba(252, ROW), near_start, "{method:?}, {dither:?}, start of {gradient}");
                assert_eq!(surface.rgba(478, ROW), near_end, "{method:?}, {dither:?}, end of {gradient}");
            }
        }
    }
}
