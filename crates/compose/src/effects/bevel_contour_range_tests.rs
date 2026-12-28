//! #25685: Bevel & Emboss Contour Range (`BevelContour::range`).
//!
//! Reference document: 400 x 300 RGB 8-bit, grey (128,128,128) Background, orange (255,128,0)
//! rectangle at x 100..299, y 75..224. Global Light 120 deg / 30 deg. Inner Bevel, Smooth, Depth
//! 100 %, Up, Size 7 px, Soften 0, Angle 120 deg / 30 deg, Gloss Contour Linear, Highlight Linear
//! Dodge (Add) 50 % white, Shadow Multiply 50 % black. Flattened RGB on column x = 200 at top
//! y 75..81 and bottom y 218..224, with outside rows y 70..74 and y 225..229 staying grey.

use super::{Bevel, BevelStyle, BevelTechnique, Contour, Effect, Rect, bevel_contour_lut};
use photocraft_color::{BlendMode, Color, ColorMode, PixelFormat, SampleType};
use photocraft_doc::adjust::CurvePoint;
use photocraft_doc::{BevelContour, Document, FxCommon, Layer};
use photocraft_geom::Size;

type Pt = (f32, f32, bool);

/// Built-in Cone contour preset (`engine-core::layer_style::CONTOURS`).
const CONE: &[Pt] = &[
    (0.0, 0.0, false),
    (0.172, 0.477, true),
    (0.195, 0.555, true),
    (0.266, 0.711, true),
    (0.383, 0.922, true),
    (0.43, 0.969, true),
    (0.477, 0.992, true),
    (0.523, 0.992, true),
    (0.57, 0.969, true),
    (0.664, 0.859, true),
    (0.703, 0.789, true),
    (0.742, 0.711, true),
    (0.836, 0.477, true),
    (0.859, 0.398, true),
    (0.914, 0.266, true),
    (0.945, 0.156, true),
    (0.977, 0.078, true),
    (1.0, 0.0, false),
];

/// Built-in Cove - Deep contour preset (`engine-core::layer_style::CONTOURS`).
const COVE_DEEP: &[Pt] = &[
    (0.0, 0.258, false),
    (0.344, 0.289, true),
    (0.383, 0.297, true),
    (0.477, 0.352, true),
    (0.57, 0.43, true),
    (0.617, 0.484, true),
    (0.664, 0.57, true),
    (0.703, 0.711, true),
    (0.742, 0.906, true),
    (0.773, 1.0, true),
    (1.0, 1.0, false),
];

/// Built-in Half Round contour preset (`engine-core::layer_style::CONTOURS`).
const HALF_ROUND: &[Pt] = &[
    (0.0, 0.0, false),
    (0.07, 0.18, true),
    (0.195, 0.445, true),
    (0.266, 0.555, true),
    (0.383, 0.703, true),
    (0.523, 0.828, true),
    (0.617, 0.883, true),
    (0.773, 0.945, true),
    (1.0, 1.0, false),
];

fn custom_contour(name: &str, pts: &[Pt]) -> Contour {
    Contour::Custom {
        name: name.into(),
        points: pts.iter().map(|&(input, output, _)| CurvePoint { input, output }).collect(),
        corners: pts.iter().map(|p| p.2).collect(),
    }
}

fn measured_doc(contour: Contour, range: f32) -> Document {
    let grey = Color::rgb(128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0);
    let mut doc = Document::with_background("bevel contour range", Size::new(400, 300), ColorMode::Rgb, SampleType::U8, grey);
    let mut layer = Layer::raster("Shape", PixelFormat::RGBA8);
    layer.surface_mut().unwrap().fill_rect(Rect::new(100, 75, 300, 225), &[1.0, 128.0 / 255.0, 0.0, 1.0]);
    layer.effects.items = vec![Effect::BevelEmboss(Bevel {
        enabled: true,
        style: BevelStyle::InnerBevel,
        technique: BevelTechnique::Smooth,
        depth: 1.0,
        up: true,
        size: 7.0,
        soften: 0.0,
        angle: 120.0,
        altitude: 30.0,
        use_global_light: true,
        gloss_contour: Contour::Linear,
        gloss_anti_alias: false,
        // Effects paint LinearDodge with Porter-Duff alpha, which on white equals Screen (matching
        // the issue note: compare with Screen 50 % highlights when Linear Dodge fill-opacity
        // highlights are not in yet; B on highlights and all channels on shadows are identical).
        highlight: FxCommon::new(BlendMode::Screen, 0.5),
        highlight_color: Color::WHITE,
        shadow: FxCommon::new(BlendMode::Multiply, 0.5),
        shadow_color: Color::BLACK,
        contour: Some(BevelContour { contour, range, anti_alias: false }),
        texture: None,
    })];
    doc.layers.push(layer);
    doc
}

/// Converts a Linear Dodge (Add) 50 % white highlight pixel on orange `(255, 128, 0)` to its
/// Screen 50 % white equivalent (`R` and `B` are identical; on highlight pixels `B > 0`, Screen
/// lifts `G` by `127/255` of `B` instead of `B`; shadow and neutral pixels are unchanged).
fn screen_equivalent(rgb: [u8; 3]) -> [u8; 3] {
    if rgb[2] == 0 {
        rgb
    } else {
        let g = (128.0 + f32::from(rgb[2]) * (127.0 / 255.0)).round() as u8;
        [rgb[0], g, rgb[2]]
    }
}

fn rgb_at(buf: &crate::Buffer, x: i32, y: i32) -> [u8; 3] {
    let w = buf.rect.width() as usize;
    let p = buf.px[(y - buf.rect.y0) as usize * w + (x - buf.rect.x0) as usize];
    [(p[0] * 255.0).round() as u8, (p[1] * 255.0).round() as u8, (p[2] * 255.0).round() as u8]
}

fn assert_outside_grey(buf: &crate::Buffer, case: &str) {
    for y in (70..75).chain(225..230) {
        assert_eq!(rgb_at(buf, 200, y), [128, 128, 128], "{case}: outside row y={y} changed");
    }
}

fn assert_band(buf: &crate::Buffer, y0: i32, expected_ld: &[[u8; 3]], tol: u8, case: &str) {
    for (i, &want_ld) in expected_ld.iter().enumerate() {
        let y = y0 + i as i32;
        let got = rgb_at(buf, 200, y);
        let want = screen_equivalent(want_ld);
        for ch in 0..3 {
            assert!(got[ch].abs_diff(want[ch]) <= tol, "{case}, y={y} ch={ch}: got {got:?}, expected {want:?} (LinearDodge ref {want_ld:?}, tol {tol})");
        }
    }
}

#[test]
fn linear_range_50_matches_measured_profile() {
    let doc = measured_doc(Contour::Linear, 0.5);
    let buf = crate::render(&doc, doc.bounds());
    assert_outside_grey(&buf, "Linear 50%");
    let top = [[255, 230, 102], [255, 230, 102], [255, 230, 102], [255, 226, 98], [255, 216, 88], [255, 193, 65], [255, 154, 26]];
    let bot = [[227, 114, 0], [170, 85, 0], [127, 64, 0], [127, 64, 0], [127, 64, 0], [127, 64, 0], [127, 64, 0]];
    assert_band(&buf, 75, &top, 2, "Linear 50% top");
    assert_band(&buf, 218, &bot, 2, "Linear 50% bottom");
}

#[test]
fn cone_range_100_keeps_measured_profile() {
    let doc = measured_doc(custom_contour("Cone", CONE), 1.0);
    let buf = crate::render(&doc, doc.bounds());
    assert_outside_grey(&buf, "Cone 100%");
    let top = [[143, 72, 0], [127, 64, 0], [127, 64, 0], [127, 64, 0], [127, 64, 0], [132, 66, 0], [212, 106, 0]];
    let bot = [[255, 166, 38], [255, 211, 83], [255, 227, 99], [255, 230, 102], [255, 231, 103], [255, 230, 102], [255, 207, 79]];
    assert_band(&buf, 75, &top, 7, "Cone 100% top");
    assert_band(&buf, 218, &bot, 4, "Cone 100% bottom");
}

#[test]
fn cone_range_50_flips_outer_edge_to_highlight_and_matches_profile() {
    let doc = measured_doc(custom_contour("Cone", CONE), 0.5);
    let buf = crate::render(&doc, doc.bounds());
    assert_outside_grey(&buf, "Cone 50%");
    let top = [[255, 214, 86], [255, 230, 102], [127, 64, 0], [127, 64, 0], [127, 64, 0], [127, 64, 0], [170, 85, 0]];
    let bot = [[255, 193, 65], [255, 230, 102], [255, 229, 101], [255, 228, 100], [255, 223, 95], [127, 64, 0], [127, 64, 0]];
    assert_band(&buf, 75, &top, 2, "Cone 50% top");
    assert_band(&buf, 218, &bot, 2, "Cone 50% bottom");
}

#[test]
fn cove_deep_range_50_matches_measured_ramp_and_flat_interior() {
    // Built-in Cove - Deep reaches its 1.0 plateau at 0.773 (thinned from 38 Satin samples),
    // while the reference preset reaches 1.0 at 0.75; test both the shipped preset's ramp pixels
    // and the exact 0.75-plateau profile.
    let doc = measured_doc(custom_contour("Cove - Deep", COVE_DEEP), 0.5);
    let buf = crate::render(&doc, doc.bounds());
    assert_outside_grey(&buf, "Cove - Deep 50%");
    let top = [[255, 164, 36], [255, 212, 84], [255, 226, 98], [255, 229, 101]];
    assert_band(&buf, 75, &top, 3, "Cove - Deep 50% top ramp");
    assert_band(&buf, 80, &[[255, 128, 0], [255, 128, 0]], 0, "Cove - Deep 50% top interior");
    let bot = [[127, 64, 0], [127, 64, 0], [132, 66, 0], [215, 108, 0]];
    assert_band(&buf, 221, &bot, 3, "Cove - Deep 50% bottom ramp");
    assert_band(&buf, 218, &[[255, 128, 0], [255, 128, 0]], 0, "Cove - Deep 50% bottom interior");

    let mut exact_pts = COVE_DEEP.to_vec();
    exact_pts[9] = (0.75, 1.0, true);
    let doc_exact = measured_doc(custom_contour("Cove - Deep", &exact_pts), 0.5);
    let buf_exact = crate::render(&doc_exact, doc_exact.bounds());
    let full_top = [[255, 164, 36], [255, 212, 84], [255, 226, 98], [255, 229, 101], [255, 128, 0], [255, 128, 0], [255, 128, 0]];
    let full_bot = [[255, 128, 0], [255, 128, 0], [255, 128, 0], [127, 64, 0], [127, 64, 0], [132, 66, 0], [215, 108, 0]];
    assert_band(&buf_exact, 75, &full_top, 3, "Cove - Deep (0.75 knot) 50% top");
    assert_band(&buf_exact, 218, &full_bot, 3, "Cove - Deep (0.75 knot) 50% bottom");
}

#[test]
fn half_round_range_0_saturates_band_to_measured_wall() {
    let doc = measured_doc(custom_contour("Half Round", HALF_ROUND), 0.0);
    let buf = crate::render(&doc, doc.bounds());
    assert_outside_grey(&buf, "Half Round 0%");
    let top = [[255, 192, 64], [255, 192, 64], [255, 192, 64], [255, 192, 64], [255, 192, 64], [255, 192, 64], [255, 195, 67]];
    let bot = [[127, 64, 0], [127, 64, 0], [127, 64, 0], [127, 64, 0], [127, 64, 0], [127, 64, 0], [127, 64, 0]];
    assert_band(&buf, 75, &top, 2, "Half Round 0% top");
    assert_band(&buf, 218, &bot, 2, "Half Round 0% bottom");
}

/// The same document with other styles and techniques, highlight Screen 50 % white, measured on the
/// reference application: x 200, y 65..80 (the layer's edge is at y 75). An Outer Bevel takes the
/// contour from the lower half of the height profile, a chisel climbs only its own half (also at
/// Range 100 %), and an Emboss draws the same at every Range.
#[test]
fn range_follows_the_style_and_technique() {
    const G: [u8; 3] = [128; 3];
    const O: [u8; 3] = [255, 128, 0];
    const S: [u8; 3] = [127, 64, 0];
    let grey = |v: u8| [v; 3];
    let cone = || custom_contour("Cone", CONE);
    let cases = [
        (
            "inner chisel, Cone 50 %",
            (BevelStyle::InnerBevel, BevelTechnique::ChiselHard, cone(), 0.5, 2),
            [G, G, G, G, G, G, G, G, G, G, [255, 177, 98], [255, 178, 101], [255, 178, 100], [254, 127, 0], S, S],
        ),
        (
            "outer chisel, Cone 50 %",
            (BevelStyle::OuterBevel, BevelTechnique::ChiselHard, cone(), 0.5, 5),
            [G, grey(179), grey(177), grey(178), grey(178), grey(131), grey(64), grey(64), grey(64), grey(64), O, O, O, O, O, O],
        ),
        (
            "outer chisel, Cone 100 %",
            (BevelStyle::OuterBevel, BevelTechnique::ChiselHard, cone(), 1.0, 6),
            [G, grey(170), grey(179), grey(178), grey(178), grey(177), grey(174), grey(167), grey(153), grey(129), O, O, O, O, O, O],
        ),
        (
            "emboss, Linear 20 %",
            // Up to 6 levels off at Range 100 % too: the blur of an even width, not Range.
            (BevelStyle::Emboss, BevelTechnique::Smooth, Contour::Linear, 0.2, 6),
            [G, G, G, G, G, G, grey(139), grey(157), grey(169), grey(175), [255, 175, 95], [255, 169, 82], [255, 157, 59], [255, 139, 23], O, O],
        ),
    ];
    for (case, (style, technique, contour, range, tol), want) in cases {
        let mut doc = measured_doc(contour, range);
        let Effect::BevelEmboss(b) = &mut doc.layers[1].effects.items[0] else { panic!("no bevel") };
        (b.style, b.technique) = (style, technique);
        let buf = crate::render(&doc, doc.bounds());
        for (y, want) in (65..).zip(want) {
            let got = rgb_at(&buf, 200, y);
            assert!((0..3).all(|k| got[k].abs_diff(want[k]) <= tol), "{case}, y {y}: {got:?}, measured {want:?}");
        }
    }
}

#[test]
fn bevel_contour_lut_handles_extreme_and_non_finite_ranges() {
    for range in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 0.5, 1.0, 2.0] {
        let doc = measured_doc(custom_contour("Half Round", HALF_ROUND), range);
        let Effect::BevelEmboss(b) = &doc.layers[1].effects.items[0] else { panic!("no bevel") };
        let lut = bevel_contour_lut(b).unwrap();
        assert_eq!(lut.len(), 4096);
        assert!(lut.iter().all(|v| v.is_finite()), "non-finite LUT value at range {range}");
    }
}
