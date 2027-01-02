//! #32403: Internet Standard RGB and Monitor RGB show the document's RGB numbers without converting them.

use super::*;
use crate::display_color::Display;

const INTERNET: &str = "view.proofSetup.internetStandardRgb";
const MONITOR: &str = "view.proofSetup.monitorRgb";
const SIZE: usize = 9;

fn session(mode: &str, depth: u32, profile: &str, monitor: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
    if mode == "rgb" {
        s.execute("edit.assignProfile", json!({"profile": profile})).unwrap();
    }
    s.execute("edit.colorSettings", json!({"monitorProfile": monitor})).unwrap();
    s
}

/// What `display` gets for every colour of a grid of the document's numbers, 8 bits a channel.
fn screen(s: &Session, display: Option<u32>) -> Vec<[u8; 3]> {
    let doc = s.active().unwrap().doc.clone();
    let lut = s.color().gpu_canvas_lut_for(&doc, SIZE, display).unwrap();
    let step = |i: usize| (i * 255).div_ceil(SIZE - 1) as u8;
    lut.map_or_else(
        || (0..SIZE.pow(3)).map(|i| [step(i % SIZE), step(i / SIZE % SIZE), step(i / SIZE / SIZE)]).collect(),
        |lut| lut.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect(),
    )
}

fn proofed(s: &mut Session, id: &str) -> Vec<[u8; 3]> {
    assert_eq!(s.execute(id, json!({})).unwrap()["proofColors"], true);
    screen(s, None)
}

/// The largest difference of a channel anywhere in the grid.
fn apart(a: &[[u8; 3]], b: &[[u8; 3]]) -> u8 {
    a.as_flattened().iter().zip(b.as_flattened()).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
}

#[test]
fn the_numbers_of_an_rgb_document_are_shown_whatever_its_profile() {
    for depth in [8, 16, 32] {
        let numbers = screen(&session("rgb", depth, "srgb", "srgb"), None);
        for monitor in ["srgb", "display-p3"] {
            let srgb_document = screen(&session("rgb", depth, "srgb", monitor), None);
            for profile in ["srgb", "prophoto-compat"] {
                let case = format!("{depth} bits, {profile} on {monitor}");
                let mut s = session("rgb", depth, profile, monitor);
                assert!(apart(&proofed(&mut s, INTERNET), &srgb_document) <= 1, "Internet Standard RGB shows the numbers as sRGB: {case}");
                assert!(apart(&proofed(&mut s, MONITOR), &numbers) <= 1, "Monitor RGB shows the numbers as they are: {case}");
                s.execute("view.proofSetup", json!({"profile": "srgb"})).unwrap();
                if profile != "srgb" {
                    assert!(apart(&screen(&s, None), &srgb_document) > 20, "an sRGB profile of Custom converts: {case}");
                }
            }
            assert_eq!(apart(&numbers, &srgb_document) > 20, monitor != "srgb", "the two entries differ on another monitor");
        }
    }
}

#[test]
fn a_document_without_rgb_numbers_looks_almost_as_without_a_proof() {
    for mode in ["grayscale", "cmyk", "lab"] {
        for monitor in ["srgb", "display-p3"] {
            let mut s = session(mode, 8, "", monitor);
            let plain = screen(&s, None);
            for id in [INTERNET, MONITOR] {
                assert!(apart(&proofed(&mut s, id), &plain) <= 2, "{id}, {mode} on {monitor}");
            }
        }
    }
}

/// A Multichannel document's picture is made in RGB, but its channels are inks (#32403).
#[test]
fn a_multichannel_document_keeps_the_monitor_conversion() {
    let mut s = session("rgb", 8, "srgb", "display-p3");
    s.execute("image.mode.multichannel", json!({})).unwrap();
    let plain = screen(&s, None);
    assert!(apart(&plain, &screen(&session("rgb", 8, "srgb", "srgb"), None)) > 20, "the display changes the picture");
    for id in [INTERNET, MONITOR] {
        assert!(apart(&proofed(&mut s, id), &plain) <= 2, "{id}");
    }
}

/// Monitor RGB ends at the profile of the display the window is on, also when that changes.
#[test]
fn each_display_gets_its_own_picture() {
    let display = |id: u32, builtin: Builtin| Display {
        id,
        name: format!("Display {id}"),
        frame: [f64::from(id) * 100.0, 0.0, 100.0, 100.0],
        profile_name: None,
        icc: Some(Arc::new(builtin.profile().to_bytes().to_vec())),
    };
    let mut s = session("rgb", 8, "prophoto-compat", "auto");
    s.color_mut().set_displays(Ok(vec![display(1, Builtin::Srgb), display(2, Builtin::DisplayP3)]));
    s.execute(INTERNET, json!({})).unwrap();
    assert!(apart(&screen(&s, Some(1)), &screen(&s, Some(2))) > 20, "the sRGB numbers are converted to the second display");
    s.execute(MONITOR, json!({})).unwrap();
    assert!(apart(&screen(&s, Some(1)), &screen(&s, Some(2))) <= 1, "both displays get the numbers");
    let doc = s.active().unwrap().doc.clone();
    assert_ne!(s.color().display_signature_for(&doc, Some(1)), s.color().display_signature_for(&doc, Some(2)));
}

/// The numbers of a linear profile are shown too, not their sRGB encoding.
#[test]
fn a_linear_profile_has_no_say() {
    let numbers = screen(&session("rgb", 8, "srgb", "srgb"), None);
    for depth in [8, 16] {
        let mut s = session("rgb", depth, "linear-srgb", "srgb");
        for id in [INTERNET, MONITOR] {
            let shown = proofed(&mut s, id);
            // The canvas looks a number up under its encoding.
            let at = |i: usize| photocraft_color::convert::srgb_to_linear(i as f32 / (SIZE - 1) as f32) * 255.0;
            for i in 0..SIZE {
                let gray = shown[i * (1 + SIZE + SIZE * SIZE)];
                assert!(gray.iter().all(|&v| (f32::from(v) - at(i)).abs() <= 1.0), "{id}, {depth} bits, step {i}: {gray:?}");
            }
        }
        s.execute("view.proofColors", json!({"on": false})).unwrap();
        assert!(apart(&screen(&s, None), &numbers) <= 1, "without a proof the encoded picture shows");
    }
}

/// The canvas keeps its picture until the signature changes: a mode change under the proof must change it.
#[test]
fn a_mode_change_under_the_proof_is_drawn_anew() {
    for mode in ["image.mode.cmyk", "image.mode.lab", "image.mode.grayscale", "image.mode.multichannel"] {
        let mut s = session("rgb", 8, "srgb", "display-p3");
        proofed(&mut s, MONITOR);
        let now = |s: &Session| {
            let doc = s.active().unwrap().doc.clone();
            (s.color().display_signature(&doc), screen(s, None))
        };
        let before = now(&s);
        s.execute(mode, json!({})).unwrap();
        let after = now(&s);
        assert!(apart(&before.1, &after.1) > 20, "{mode}: the picture changes");
        assert_ne!(before.0, after.0, "{mode}: so the canvas builds it again");
        s.execute("edit.undo", json!({})).unwrap();
        assert!(now(&s) == before, "{mode}: undo brings the first picture back");
    }
}

/// The transform spot inks take over the canvas is the one the canvas uses.
#[test]
fn the_display_transform_agrees_with_the_picture() {
    for (mode, profile) in [("rgb", "prophoto-compat"), ("rgb", "srgb"), ("lab", ""), ("cmyk", "")] {
        for id in [INTERNET, MONITOR] {
            let mut s = session(mode, 8, profile, "display-p3");
            let shown = proofed(&mut s, id);
            let doc = s.active().unwrap().doc.clone();
            let t = s.color().display_transform(&doc).unwrap();
            for (i, want) in shown.iter().enumerate() {
                let at = |n: usize| ((n * 255).div_ceil(SIZE - 1) as f32 / 255.0).min(1.0);
                let got = eval3(&t, &[at(i % SIZE), at(i / SIZE % SIZE), at(i / SIZE / SIZE)]).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
                assert!(got.iter().zip(want).all(|(a, b)| a.abs_diff(*b) <= 2), "{id}, {mode} {profile}: {got:?}, {want:?}");
            }
        }
    }
}
