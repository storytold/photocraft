use photocraft_color::{BlendMode, Color};
use photocraft_io::{GradientMethod, gradient_bake::bake_rgb8_tool};
use photocraft_raster::Surface;
use serde_json::json;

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
    let mut params = json!({"from": [100, ROW], "to": [700, ROW], "style": "linear", "colors": ["#000000", "#ffffff"], "classic": true,
        "method": method.name(), "mode": mode.label()});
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
fn dithered_neutral_vivid_light_keeps_black_and_white() {
    for method in [GradientMethod::Smooth, GradientMethod::Perceptual] {
        let dithered = draw(method, BlendMode::VividLight, None, RED);
        let surface = painted_surface(&dithered);
        for (range, expected) in [(50..82, [0.0, 0.0, 0.0, 1.0]), (730..762, [1.0; 4])] {
            for x in range {
                assert_eq!(surface.rgba(x, ROW), expected, "{method:?} at x={x}");
            }
        }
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
