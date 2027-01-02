//! Duotone to RGB, CMYK and Lab Color mixes the inks in linear light, so the image keeps the
//! brightness it was shown with instead of turning darker (#30451).

use super::*;
use photocraft_doc::DuotoneInk;
use serde_json::json;

/// The stored grays the reference application was measured at.
const GRAYS: [u8; 9] = [0, 32, 64, 96, 128, 160, 192, 224, 255];
/// The measured RGB Color result for one black ink with a straight curve.
const BLACK: [u8; 9] = [0, 59, 99, 132, 161, 186, 211, 234, 255];
/// The measured result for one `#ff8000` ink.
const ORANGE: [[u8; 3]; 9] =
    [[255, 128, 0], [255, 137, 59], [255, 152, 99], [255, 169, 132], [255, 187, 161], [255, 204, 186], [255, 222, 211], [255, 238, 234], [255, 255, 255]];
/// The measured result for black plus `#ff8000`, both with straight curves.
const BLACK_ORANGE: [[u8; 3]; 9] =
    [[0, 0, 0], [59, 27, 7], [99, 56, 33], [132, 85, 65], [160, 116, 99], [186, 148, 135], [211, 183, 175], [233, 218, 214], [255, 255, 255]];
/// Allowed difference in 8-bit levels ("Done when").
const LEVELS: f32 = 4.0;

/// A Duotone document of one pixel row holding `grays`, with `inks`, at `depth` bits.
fn duotone(grays: &[u8], inks: serde_json::Value, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": grays.len(), "height": 1, "depth": 8, "mode": "gray"})).unwrap();
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data: Vec<f32> = grays
            .iter()
            .flat_map(|g| {
                let v = f32::from(*g) / 255.0;
                photocraft_raster::from_rgba(&fmt, [v, v, v, 1.0])
            })
            .collect();
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    let kind = ["monotone", "duotone", "tritone", "quadtone"][inks.as_array().unwrap().len() - 1];
    s.execute("image.mode.duotone", json!({"type": kind, "inks": inks})).unwrap();
    if depth == 16 {
        s.execute("image.mode.bits16", json!({})).unwrap();
    }
    s
}

/// The first three samples of every pixel of the row, in 8-bit levels.
fn row(s: &Session, n: usize) -> Vec<[f32; 3]> {
    let surf = s.active().unwrap().doc.layers[0].surface().unwrap();
    (0..n as i32)
        .map(|x| {
            let p = surf.pixel(x, 0);
            [p[0] * 255.0, p[1] * 255.0, p[2] * 255.0]
        })
        .collect()
}

fn assert_row(got: &[[f32; 3]], want: &[[u8; 3]], what: &str) {
    for ((g, w), gray) in got.iter().zip(want).zip(GRAYS) {
        for (gv, wv) in g.iter().zip(w) {
            assert!((gv - f32::from(*wv)).abs() <= LEVELS, "{what}, stored gray {gray}: got {g:?}, want {w:?}");
        }
    }
}

fn to_rgb(inks: serde_json::Value, depth: u32) -> Vec<[f32; 3]> {
    let mut s = duotone(&GRAYS, inks, depth);
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Rgb);
    row(&s, GRAYS.len())
}

#[test]
fn one_black_ink_keeps_the_brightness_it_was_shown_with() {
    for depth in [8, 16] {
        let got = to_rgb(json!([{"name": "Black", "color": "#000000"}]), depth);
        assert_row(&got, &BLACK.map(|v| [v; 3]), &format!("black, {depth} bit"));
    }
}

#[test]
fn an_orange_ink_alone_and_over_black_match_the_measured_rows() {
    for depth in [8, 16] {
        let got = to_rgb(json!([{"name": "Orange", "color": "#ff8000"}]), depth);
        assert_row(&got, &ORANGE, &format!("#ff8000, {depth} bit"));
        let got = to_rgb(json!([{"name": "Black", "color": "#000000"}, {"name": "Orange", "color": "#ff8000"}]), depth);
        assert_row(&got, &BLACK_ORANGE, &format!("black + #ff8000, {depth} bit"));
    }
}

/// White stays paper white and full ink prints the ink colour, at both ends exactly.
#[test]
fn white_stays_white_and_full_ink_is_the_ink_colour() {
    for (color, solid) in [("#ff8000", [1.0, 128.0 / 255.0, 0.0]), ("#0040ff", [0.0, 64.0 / 255.0, 1.0]), ("#000000", [0.0; 3])] {
        let d = Duotone { inks: vec![DuotoneInk::new("Ink", solid)], psd_raw: None };
        let white = d.render(1.0);
        let full = d.render(0.0);
        for k in 0..3 {
            assert!((white[k] - 1.0).abs() < 1e-5, "{color}: white {white:?}");
            assert!((full[k] - solid[k]).abs() < 1e-5, "{color}: full ink {full:?}");
        }
        let got = to_rgb(json!([{"name": "Ink", "color": color}]), 8);
        assert_eq!(got[GRAYS.len() - 1].map(f32::round), [255.0; 3], "{color}");
        assert_eq!(got[0].map(f32::round), solid.map(|v| (v * 255.0).round()), "{color}");
    }
}

/// A coloured ink keeps its hue at every tint (#2383): the channels keep the order and the
/// ratios of the ink, red stays full and blue grows with green.
#[test]
fn a_coloured_ink_keeps_its_hue() {
    let got = to_rgb(json!([{"name": "Orange", "color": "#ff8000"}]), 8);
    for (p, gray) in got.iter().zip(GRAYS) {
        assert!(p[0] >= 254.5 && p[0] >= p[1] && p[1] >= p[2], "stored gray {gray}: {p:?}");
    }
    let got = to_rgb(json!([{"name": "Blue", "color": "#0040ff"}]), 8);
    for (p, gray) in got.iter().zip(GRAYS) {
        assert!(p[2] >= 254.5 && p[2] >= p[1] && p[1] >= p[0], "stored gray {gray}: {p:?}");
    }
}

/// Lab Color and CMYK Color start from the colours RGB Color gives: converting the Duotone
/// directly gives what converting its RGB Color result gives.
#[test]
fn lab_and_cmyk_start_from_the_rgb_colours() {
    let inks = json!([{"name": "Black", "curve": [[0, 0], [50, 30], [100, 100]]}, {"name": "Orange", "color": "#ff8000"}]);
    for (mode, command) in [(ColorMode::Lab, "image.mode.lab"), (ColorMode::Cmyk, "image.mode.cmyk")] {
        for depth in [8, 16] {
            let mut via_rgb = duotone(&GRAYS, inks.clone(), depth);
            via_rgb.execute("image.mode.rgb", json!({})).unwrap();
            via_rgb.execute(command, json!({})).unwrap();
            let mut direct = duotone(&GRAYS, inks.clone(), depth);
            direct.execute(command, json!({})).unwrap();
            let (a, b) = (&via_rgb.active().unwrap().doc, &direct.active().unwrap().doc);
            assert_eq!((a.mode, b.mode), (mode, mode));
            let (a, b) = (a.layers[0].surface().unwrap(), b.layers[0].surface().unwrap());
            for x in 0..GRAYS.len() as i32 {
                let (pa, pb) = (a.pixel(x, 0), b.pixel(x, 0));
                for k in 0..mode.color_channels() {
                    assert!((pa[k] - pb[k]).abs() <= 1.0 / 255.0, "{command}, {depth} bit, x {x}: via RGB {pa:?}, direct {pb:?}");
                }
            }
        }
    }
}

/// The flat export draws the inks through the Duotone display gradient; over all 256 grays it
/// matches the conversion to RGB Color within 4 levels, dark grays included.
#[test]
fn the_flat_export_matches_the_rgb_conversion() {
    let grays: Vec<u8> = (0..=255).collect();
    for inks in [
        json!([{"name": "Black", "color": "#000000"}]),
        json!([{"name": "Black", "color": "#000000"}, {"name": "Orange", "color": "#ff8000"}]),
        json!([{"name": "Black", "curve": [[0, 0], [50, 30], [100, 100]]}, {"name": "Orange", "color": "#ff8000"}]),
        // A knee right next to black: the inks' bare paper bends fastest there, between evenly spaced stops.
        json!([{"name": "Black", "curve": [[0, 0], [87.5, 0], [100, 100]]}]),
    ] {
        let mut s = duotone(&grays, inks.clone(), 8);
        let png = photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap();
        let shown = photocraft_io::import("flat.png", &png.bytes).unwrap().document;
        let flat = photocraft_compose::flatten(&shown);
        s.execute("image.mode.rgb", json!({})).unwrap();
        let converted = row(&s, grays.len());
        for (x, c) in converted.iter().enumerate() {
            let f = flat.px[x];
            for k in 0..3 {
                assert!((f[k] * 255.0 - c[k]).abs() <= LEVELS, "{inks}, stored gray {x}: export {f:?}, conversion {c:?}");
            }
        }
    }
}
