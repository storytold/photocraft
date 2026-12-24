//! #28529: in a CMYK document the Classic gradient is blended as in an sRGB document, and every
//! pixel becomes inks through the document's own CMYK profile.

use std::sync::Arc;

use craft_cms::Builtin;
use photocraft_color::convert::{CmykSpace, rgb_to_cmyk, with_cmyk_space};
use serde_json::json;

use crate::Session;

const METHODS: [&str; 3] = ["smooth", "perceptual", "linear"];
const BLACK_WHITE: [&str; 2] = ["#000000", "#ffffff"];
const LIGHT_BLUE: [&str; 2] = ["#accbee", "#e7f0fd"];
const RED_BLUE: [&str; 2] = ["#ff0000", "#0000ff"];

fn fogra39() -> Option<Arc<Vec<u8>>> {
    Some(Builtin::CoatedFogra39.profile().to_bytes())
}

/// An 800x100 document with an empty layer, tagged with `profile`.
fn session(mode: &str, depth: u32, profile: Option<Arc<Vec<u8>>>) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 100, "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
    Arc::make_mut(s.active_mut().unwrap().doc_mut()).icc_profile = profile;
    s
}

fn drag(s: &mut Session, colors: [&str; 2], method: &str, mode: &str) {
    let p = json!({"from": [100, 50], "to": [700, 50], "colors": colors, "method": method, "classic": true, "dither": false, "mode": mode});
    s.execute("paint.gradient", p).unwrap();
}

fn pixel(s: &Session, x: i32, y: i32) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y).to_vec()
}

fn row(s: &Session) -> Vec<Vec<f32>> {
    (0..800).map(|x| pixel(s, x, 50)).collect()
}

/// The measured rule at every pixel: the ramp of an sRGB document, each colour converted by the profile.
#[test]
fn every_pixel_is_the_rgb_ramp_through_the_document_profile() {
    let icc = fogra39();
    let space = CmykSpace::for_profile(icc.as_ref());
    assert!(space.is_some(), "the profile must build a CMYK space, or both sides use the built-in conversion");
    for (depth, step) in [(8, 1.0 / 255.0), (16, 0.001)] {
        for (colors, method) in [BLACK_WHITE, LIGHT_BLUE, RED_BLUE].into_iter().flat_map(|c| METHODS.map(|m| (c, m))) {
            let mut rgb = session("rgb", 16, None);
            drag(&mut rgb, colors, method, "normal");
            let mut cmyk = session("cmyk", depth, icc.clone());
            drag(&mut cmyk, colors, method, "normal");
            for (x, (inks, c)) in row(&cmyk).iter().zip(row(&rgb)).enumerate() {
                let want = with_cmyk_space(space.as_ref(), || rgb_to_cmyk([c[0], c[1], c[2]]));
                assert!(inks.iter().zip(want).all(|(a, b)| (a - b).abs() <= step), "{depth} bit {colors:?} {method} x {x}: {inks:?}, want {want:?}");
            }
        }
    }
}

/// Tiles are painted on worker threads: a draw inside one tile and one over all of them agree.
#[test]
fn one_tile_and_many_tiles_get_the_same_inks() {
    let mut whole = session("cmyk", 8, fogra39());
    drag(&mut whole, RED_BLUE, "smooth", "normal");
    let mut part = session("cmyk", 8, fogra39());
    part.execute("select.rect", json!({"x": 300, "y": 40, "width": 100, "height": 20})).unwrap();
    drag(&mut part, RED_BLUE, "smooth", "normal");
    assert_eq!(row(&part)[300..400], row(&whole)[300..400]);
}

/// Multiply on inks (#18662) over blank paper leaves the source's inks: the profile's, as in Normal.
#[test]
fn blend_modes_on_inks_take_the_profile_too() {
    let icc = fogra39();
    let space = CmykSpace::for_profile(icc.as_ref());
    assert!(space.is_some(), "the profile must build a CMYK space, or both sides use the built-in conversion");
    let mut s = session("cmyk", 16, icc);
    s.execute("edit.fill", json!({"color": "#ffffff"})).unwrap();
    drag(&mut s, RED_BLUE, "smooth", "multiply");
    for (x, rgb) in [(50, [1.0, 0.0, 0.0]), (750, [0.0, 0.0, 1.0])] {
        let (got, want) = (pixel(&s, x, 50), with_cmyk_space(space.as_ref(), || rgb_to_cmyk(rgb)));
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.001), "x {x}: {got:?}, want {want:?}");
    }
}

/// Not measured, so unchanged: no profile, and 32 bit with one, use the built-in conversion.
#[test]
fn no_profile_and_32_bit_keep_the_built_in_conversion() {
    for (depth, profile) in [(8, None), (16, None), (32, fogra39())] {
        let mut s = session("cmyk", depth, profile);
        assert_eq!(s.active().unwrap().doc.mode, photocraft_color::ColorMode::Cmyk);
        drag(&mut s, RED_BLUE, "linear", "normal");
        let got = pixel(&s, 0, 50);
        let want = with_cmyk_space(None, || rgb_to_cmyk([1.0, 0.0, 0.0]));
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0), "{depth} bit: {got:?}, want {want:?}");
    }
}

/// Not measured, so unchanged: Dither on, Smoothness below 100, a transparent stop and more than two
/// colours give the same pixels with the profile as without it.
#[test]
fn gradients_that_were_not_measured_keep_the_built_in_conversion() {
    let icc = fogra39();
    assert!(CmykSpace::for_profile(icc.as_ref()).is_some());
    let variants = [
        json!({"dither": true}),
        json!({"dither": false, "smoothness": 50}),
        json!({"dither": false, "transparency": [[0, 100], [1, 50]]}),
        json!({"dither": false, "colors": ["#ff0000", "#00ff00", "#0000ff"]}),
    ];
    for extra in variants {
        let mut p = json!({"from": [100, 50], "to": [700, 50], "colors": RED_BLUE, "method": "smooth", "classic": true});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let mut with = session("cmyk", 8, icc.clone());
        with.execute("paint.gradient", p.clone()).unwrap();
        let mut without = session("cmyk", 8, None);
        without.execute("paint.gradient", p).unwrap();
        assert_eq!(row(&with), row(&without), "{extra}");
    }
}
