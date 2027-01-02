//! #31595: Picture Frame's bevelled frames, line boxes and added ornaments.

use super::render2::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

/// The sixteen designs that existed before #31595, in the order of their numbers.
pub(crate) const OLD_DESIGNS: [&str; 16] = [
    "vineWithFlowers",
    "vineWithLeaves",
    "ivy",
    "roses",
    "daisies",
    "berries",
    "bamboo",
    "waves",
    "zigzag",
    "dots",
    "rope",
    "scallops",
    "doubleLine",
    "snowflakes",
    "stars",
    "hearts",
];

/// FNV-1a over every number of every primitive, in order. Not `DefaultHasher`, whose output may change between Rust
/// versions.
pub(crate) fn prims_hash(prims: &[Prim]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    let mut eat = |v: u32| {
        for b in v.to_le_bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for p in prims {
        match p.shape {
            Shape::Capsule { a, b, ra, rb } => {
                eat(1);
                [a.0, a.1, b.0, b.1, ra, rb].into_iter().for_each(|v| eat(v.to_bits()));
            }
            Shape::Ellipse { c, rx, ry, angle } => {
                eat(2);
                [c.0, c.1, rx, ry, angle].into_iter().for_each(|v| eat(v.to_bits()));
            }
        }
        p.c0.into_iter().for_each(|v| eat(v.to_bits()));
        p.c1.into_iter().for_each(|v| eat(v.to_bits()));
        eat(p.soft.to_bits());
        eat(match p.blend {
            Blend::Normal => 0,
            Blend::Add => 1,
            Blend::Lighten => 2,
        });
    }
    h
}

/// The primitives of the old design `frame` (1 to 16) with every field written out, on a 400 x 300 canvas: the
/// drawing a step recorded before #31595 asks for.
pub(crate) fn old_design_prims(frame: u32) -> Vec<Prim> {
    let spec = FrameSpec { frame, margin: 4.0, size: 50.0, arrangement: 50.0, lines: 2, thickness: 30.0, fade: 0.0, seed: 3, ..Default::default() };
    picture_frame(&spec, Rect::new(0, 0, 400, 300))
}

/// [`prims_hash`] of [`old_design_prims`] for the designs 1 to 16, recorded on main (1bcaaee57bd, which has the Margin scale of #31599) and unchanged by this PR.
pub(crate) const OLD_DESIGN_HASHES: [u64; 16] = [
    0xd1d4_365b_ff5b_3484,
    0xdd77_d111_b14f_5c58,
    0x9925_8428_acb5_6a45,
    0xf753_6c56_2429_b036,
    0xa878_856a_e6be_154d,
    0x5f13_1026_c8c3_ea22,
    0xfe8a_a7b7_71be_d1f3,
    0xcaa7_1122_2760_e5a6,
    0x3393_8ddf_19a7_218d,
    0x6b36_d958_67d0_48a7,
    0x6a54_7a9b_505a_9829,
    0xce14_6682_d03d_3cc5,
    0xbb57_2e9a_539f_dc0a,
    0xeea6_632e_4bba_acc0,
    0x8822_da0e_8d8d_ed1f,
    0x3172_79bb_aa24_583c,
];

#[test]
fn old_designs_keep_their_numbers_and_drawings() {
    assert_eq!(FRAME_STYLES[..16], OLD_DESIGNS);
    let now: Vec<u64> = (1..=16).map(|k| prims_hash(&old_design_prims(k))).collect();
    assert_eq!(now, OLD_DESIGN_HASHES, "now: {now:#018x?}");
}

/// The designs added by #31595: eight frames (two families, four corner kinds each), then eight ornaments.
const BEVELS: [&str; 4] = ["bevelStraight", "bevelRounded", "bevelNotched", "bevelDoubled"];
const LINE_BOXES: [&str; 4] = ["lineBoxStraight", "lineBoxRounded", "lineBoxNotched", "lineBoxDoubled"];
const NEW_ORNAMENTS: [&str; 8] = ["leafPairs", "dotTrail", "twinVines", "cornerBlooms", "leafSprays", "beadedLine", "dashes", "flowersAndLeaves"];

pub(crate) const CANVAS: Rect = Rect::new(0, 0, 400, 300);

/// The 1-based number of the design `name`.
pub(crate) fn number(name: &str) -> u32 {
    FRAME_STYLES.iter().position(|s| *s == name).unwrap_or_else(|| panic!("no design {name}")) as u32 + 1
}

/// The spec the measured frame is calibrated on: Margin 14 and Size 20 put a frame's outer edge 17 px inside a
/// 400 x 300 canvas and make it 15 px wide. Every field is written out, so the test does not move with the defaults.
pub(crate) fn measured(name: &str) -> FrameSpec {
    FrameSpec { frame: number(name), margin: 14.0, size: 20.0, arrangement: 50.0, lines: 1, thickness: 30.0, fade: 0.0, seed: 0, ..Default::default() }
}

pub(crate) fn draw_as(spec: &FrameSpec, sample: SampleType) -> Surface {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
    composite(&mut surface, &picture_frame(spec, CANVAS), CANVAS, None);
    surface
}

pub(crate) fn draw(spec: &FrameSpec) -> Surface {
    draw_as(spec, SampleType::U8)
}

fn alpha(s: &Surface, x: i32, y: i32) -> f32 {
    s.rgba(x, y)[3]
}

pub(crate) fn luma(s: &Surface, x: i32, y: i32) -> f32 {
    let c = s.rgba(x, y);
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

fn region(s: &Surface, r: Rect) -> Vec<f32> {
    s.read_region(r)
}

/// The words of a design's id, each with a capital: what the list shows and announces.
fn name_of(id: &str) -> String {
    let mut name = String::new();
    for (k, c) in id.chars().enumerate() {
        if k == 0 {
            name.extend(c.to_uppercase());
        } else {
            if c.is_uppercase() {
                name.push(' ');
            }
            name.push(c);
        }
    }
    name
}

#[test]
fn bevels_and_line_boxes_come_in_four_corner_kinds() {
    assert_eq!(FRAME_STYLES[16..20], BEVELS);
    assert_eq!(FRAME_STYLES[20..24], LINE_BOXES);
    let corner = Rect::new(10, 10, 70, 70);
    let mid_side = Rect::new(190, 0, 210, 60);
    for family in [BEVELS, LINE_BOXES] {
        let drawn: Vec<Surface> = family.iter().map(|name| draw(&measured(name))).collect();
        for (name, s) in family.iter().zip(&drawn) {
            assert!(region(s, CANVAS).as_chunks::<4>().0.iter().filter(|p| p[3] > 0.5).count() > 500, "{name} draws");
        }
        for a in 0..4 {
            for b in a + 1..4 {
                assert!(region(&drawn[a], corner) != region(&drawn[b], corner), "{} and {} differ at the corner", family[a], family[b]);
            }
        }
        // Straight, rounded and notched differ only at the corners. Doubled is two frames, so its sides differ too.
        // (A side that starts at another point rounds differently, so the sides are compared to well under one 8-bit step.)
        // Premultiplied, since a pixel that is all but transparent has a colour and no weight.
        let premultiplied =
            |s: &Surface| region(s, mid_side).as_chunks::<4>().0.iter().flat_map(|p| [p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]]).collect::<Vec<f32>>();
        let apart = |a: &Surface, b: &Surface| premultiplied(a).iter().zip(premultiplied(b)).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
        assert!(apart(&drawn[0], &drawn[1]) < 0.002, "{}: rounded sides {}", family[1], apart(&drawn[0], &drawn[1]));
        assert!(apart(&drawn[0], &drawn[2]) < 0.002, "{}: notched sides {}", family[2], apart(&drawn[0], &drawn[2]));
        assert!(apart(&drawn[0], &drawn[3]) > 0.5, "{}: doubled sides", family[3]);
    }
}

/// On the measured spec the frame's outer corner is at (17, 17), it is 15 px wide and its corners are 18 px large.
#[test]
fn corner_kinds_shape_the_corner() {
    let straight = draw(&measured("bevelStraight"));
    assert!(alpha(&straight, 17, 17) > 0.5, "a straight corner reaches the corner pixel: {}", alpha(&straight, 17, 17));
    assert_eq!(alpha(&straight, 15, 15), 0.0);
    assert!(alpha(&straight, 24, 24) > 0.99);

    let rounded = draw(&measured("bevelRounded"));
    assert_eq!(alpha(&rounded, 17, 17), 0.0, "a rounded corner leaves the corner pixel empty");
    assert_eq!(alpha(&rounded, 20, 20), 0.0);
    assert!(alpha(&rounded, 27, 27) > 0.99, "the frame runs round the corner");
    // The inside of the turn is rounded too: straight fills (31, 31), rounded leaves it to the picture.
    assert!(alpha(&straight, 30, 30) > 0.99 && alpha(&rounded, 33, 33) == 0.0);

    let notched = draw(&measured("bevelNotched"));
    for (x, y) in [(17, 17), (22, 22), (28, 19), (19, 28)] {
        assert_eq!(alpha(&notched, x, y), 0.0, "the notch is cut out at ({x}, {y})");
    }
    assert!(alpha(&notched, 40, 20) > 0.99, "the top side starts beside the notch");
    assert!(alpha(&notched, 20, 40) > 0.99, "the left side starts beside the notch");
    assert!(alpha(&notched, 34, 34) > 0.99, "the frame runs round the notch");

    let doubled = draw(&measured("bevelDoubled"));
    assert!(alpha(&doubled, 200, 19) > 0.99, "outer frame");
    assert_eq!(alpha(&doubled, 200, 24), 0.0, "the gap between the two frames");
    assert!(alpha(&doubled, 200, 28) > 0.99, "inner frame");
    assert_eq!(alpha(&doubled, 200, 34), 0.0, "inside");

    // The line boxes turn the same corners.
    let line = |name: &str| draw(&measured(name));
    assert!(alpha(&line("lineBoxStraight"), 17, 17) > 0.5);
    assert_eq!(alpha(&line("lineBoxRounded"), 17, 17), 0.0);
    assert_eq!(alpha(&line("lineBoxNotched"), 22, 22), 0.0);
    let twice = line("lineBoxDoubled");
    let crossings = (1..60).filter(|&y| alpha(&twice, 200, y) > 0.5 && alpha(&twice, 200, y - 1) <= 0.5).count();
    assert_eq!(crossings, 2, "a doubled line box is two lines");
    let once = line("lineBoxStraight");
    assert_eq!((1..60).filter(|&y| alpha(&once, 200, y) > 0.5 && alpha(&once, 200, y - 1) <= 0.5).count(), 1);
}

#[test]
fn the_default_is_a_notched_bevel() {
    assert_eq!(FRAME_STYLES[DEFAULT_FRAME as usize - 1], "bevelNotched");
    assert_eq!(FrameSpec::default().frame, DEFAULT_FRAME);
    let from_empty: FrameSpec = serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(from_empty.frame, DEFAULT_FRAME, "a step without `frame`");
}

/// Distance of the pixel centre from the nearest edge of the measured frame's outer box, and from its nearest corner.
fn inside_by(x: i32, y: i32) -> (f32, f32) {
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let d = (fx - 17.0).min(383.0 - fx).min(fy - 17.0).min(283.0 - fy);
    let (cx, cy) = (if fx < 200.0 { 17.0 } else { 383.0 }, if fy < 150.0 { 17.0 } else { 283.0 });
    (d, ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt())
}

#[test]
fn the_default_bevel_is_dark_top_left_light_bottom_right_and_empty_inside() {
    // The default as it is: darker top and left, lighter right and bottom, nothing in the middle.
    let plain = draw(&FrameSpec::default());
    let opaque: Vec<(i32, i32)> = (0..300).flat_map(|y| (0..400).map(move |x| (x, y))).filter(|&(x, y)| alpha(&plain, x, y) > 0.5).collect();
    let (x0, x1) = (opaque.iter().map(|p| p.0).min().unwrap(), opaque.iter().map(|p| p.0).max().unwrap());
    let (y0, y1) = (opaque.iter().map(|p| p.1).min().unwrap(), opaque.iter().map(|p| p.1).max().unwrap());
    let (top, left, right, bottom) = (luma(&plain, 200, y0 + 3), luma(&plain, x0 + 3, 150), luma(&plain, x1 - 3, 150), luma(&plain, 200, y1 - 3));
    assert!(top < right - 0.2 && top < bottom - 0.2 && left < right - 0.2 && left < bottom - 0.2, "top {top} left {left} right {right} bottom {bottom}");
    assert!((120..280).all(|x| (100..200).all(|y| alpha(&plain, x, y) == 0.0)), "the middle stays empty");

    // The measured frame, at every depth.
    for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let s = draw_as(&measured("bevelNotched"), sample);
        let near = |got: [f32; 4], want: [f32; 3], tol: f32| (0..3).all(|k| (got[k] * 255.0 - want[k]).abs() <= tol) && got[3] > 0.99;
        assert!(near(s.rgba(200, 17), [32.0, 42.0, 17.0], 6.0), "{sample:?}: outer edge of the top side {:?}", s.rgba(200, 17).map(|v| v * 255.0));
        assert!(near(s.rgba(375, 150), [155.0, 165.0, 139.0], 8.0), "{sample:?}: right side {:?}", s.rgba(375, 150).map(|v| v * 255.0));
        assert!(near(s.rgba(200, 275), [155.0, 165.0, 139.0], 8.0), "{sample:?}: bottom side {:?}", s.rgba(200, 275).map(|v| v * 255.0));
        assert!(luma(&s, 24, 150) < luma(&s, 375, 150) - 0.2, "{sample:?}: left is darker than right");

        // The outer box and the width.
        let on: Vec<(i32, i32)> = (0..300).flat_map(|y| (0..400).map(move |x| (x, y))).filter(|&(x, y)| alpha(&s, x, y) > 0.5).collect();
        let bounds = [
            on.iter().map(|p| p.0).min().unwrap(),
            on.iter().map(|p| p.1).min().unwrap(),
            on.iter().map(|p| p.0).max().unwrap() + 1,
            on.iter().map(|p| p.1).max().unwrap() + 1,
        ];
        for (got, want) in bounds.iter().zip([17, 17, 383, 283]) {
            assert!((got - want).abs() <= 2, "{sample:?}: outer box {bounds:?}");
        }
        let width = (0..200).filter(|&x| alpha(&s, x, 150) > 0.5).count() as i32;
        assert!((width - 15).abs() <= 2, "{sample:?}: {width} px wide");

        for y in 0..300 {
            for x in 0..400 {
                let (d, from_corner) = inside_by(x, y);
                // Inside the frame's inner edge, which bends round each notch 33 px from the corner.
                if d > 16.5 && from_corner > 34.5 {
                    assert_eq!(alpha(&s, x, y), 0.0, "{sample:?}: inside at ({x}, {y})");
                }
                // The frame is one closed surface: no gap between the outlines it is built from.
                if d > 1.5 && d < 13.5 && from_corner > 19.5 {
                    assert!(alpha(&s, x, y) > 0.99, "{sample:?}: a gap in the frame at ({x}, {y}): {}", alpha(&s, x, y));
                }
            }
        }
    }
}

#[test]
fn there_are_more_ornaments_than_before() {
    assert_eq!(FRAME_STYLES[24..], NEW_ORNAMENTS);
    let ornaments = FRAME_STYLES.len() - BEVELS.len() - LINE_BOXES.len();
    assert!(ornaments > 16, "{ornaments} ornament designs");
    let old: Vec<Vec<f32>> = OLD_DESIGNS.iter().map(|name| region(&draw(&measured(name)), CANVAS)).collect();
    let mut seen: Vec<Vec<f32>> = Vec::new();
    for name in NEW_ORNAMENTS {
        let spec = measured(name);
        let prims = picture_frame(&spec, CANVAS);
        assert!(prims.len() > 8, "{name} draws {} primitives", prims.len());
        assert_eq!(prims, picture_frame(&spec, CANVAS), "{name} is the same for the same seed");
        let px = region(&draw(&spec), CANVAS);
        assert!(px.as_chunks::<4>().0.iter().filter(|p| p[3] > 0.5).count() > 200, "{name} draws");
        assert!(old.iter().all(|o| *o != px), "{name} is not one of the sixteen");
        assert!(seen.iter().all(|o| *o != px), "{name} is not another new design");
        seen.push(px);
    }
}

/// Every new design goes round the whole canvas, with today's field values and with small ornaments spread thin.
#[test]
fn every_new_design_draws_on_all_four_sides() {
    for name in FRAME_STYLES.iter().skip(16) {
        for spec in [
            FrameSpec { frame: number(name), ..Default::default() },
            FrameSpec { frame: number(name), margin: 14.0, size: 20.0, arrangement: 1.0, lines: 5, thickness: 5.0, ..Default::default() },
        ] {
            let s = draw(&spec);
            let any = |r: Rect| region(&s, r).as_chunks::<4>().0.iter().any(|p| p[3] > 0.05);
            assert!(any(Rect::new(100, 0, 300, 75)), "{name}: top");
            assert!(any(Rect::new(100, 225, 300, 300)), "{name}: bottom");
            assert!(any(Rect::new(0, 75, 100, 225)), "{name}: left");
            assert!(any(Rect::new(300, 75, 400, 225)), "{name}: right");
        }
    }
}

#[test]
fn every_new_design_is_listed_in_feature_names() {
    let doc = include_str!("../../../docs/feature-names.md");
    let section = doc.split("## Picture Frame designs (filter.render.pictureFrame)").nth(1).expect("a Picture Frame designs section");
    let section = section.split("\n## ").next().unwrap();
    for id in FRAME_STYLES.iter().skip(16) {
        let name = name_of(id);
        assert!(section.contains(&format!("**{name}**")), "{name} is not recorded");
    }
    assert_eq!(FRAME_STYLES.len() - 16, section.matches("**").count() / 2, "the section names the new designs and nothing else");
}

#[test]
fn odd_values_do_not_panic() {
    let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0e9, 1.0e9, 0.0, -0.0];
    for frame in (17..=33).chain([0, 10_000, u32::MAX]) {
        for v in odd {
            for canvas in
                [Rect::new(0, 0, 32, 32), Rect::new(0, 0, 30_000, 32), Rect::new(-50, -50, -10, 100), Rect::new(0, 0, 0, 0), Rect::new(0, 0, 400, 300)]
            {
                let spec = FrameSpec {
                    frame,
                    margin: v,
                    size: v,
                    arrangement: v,
                    thickness: v,
                    fade: v,
                    angle: v,
                    lines: u32::MAX,
                    invert: true,
                    ..Default::default()
                };
                let prims = picture_frame(&spec, canvas);
                // The new designs bound their own work. The first sixteen are as they were.
                assert!(!(17..=32).contains(&frame) || prims.len() < 500_000, "frame {frame}, {v}, {canvas:?}: {} primitives", prims.len());
            }
        }
    }
    // Where the ornaments are too many to place, fewer of them still go all the way round: the walk ends at the
    // bottom and left sides.
    let long = Rect::new(0, 0, 4000, 32);
    for name in NEW_ORNAMENTS {
        let spec = FrameSpec { frame: number(name), size: 1.0, arrangement: 100.0, ..Default::default() };
        let mut s = Surface::new(PixelFormat::RGBA8);
        composite(&mut s, &picture_frame(&spec, long), long, None);
        assert!(s.read_region(Rect::new(100, 16, 1000, 32)).as_chunks::<4>().0.iter().any(|p| p[3] > 0.05), "{name} reaches the end of the frame");
    }
    // A frame as wide as the fields allow stays inside the canvas and keeps its middle free.
    let wide = draw(&FrameSpec { frame: number("bevelNotched"), margin: 30.0, size: 100.0, ..Default::default() });
    assert_eq!(alpha(&wide, 200, 150), 0.0);
    assert!(wide.content_bounds().x0 >= 0 && wide.content_bounds().x1 <= 400);
    let small = Rect::new(0, 0, 32, 32);
    let mut tiny = Surface::new(PixelFormat::RGBA8);
    composite(&mut tiny, &picture_frame(&FrameSpec::default(), small), small, None);
    assert!(!tiny.content_bounds().is_empty() && tiny.rgba(16, 16)[3] == 0.0, "a 32 px canvas still gets a frame with a free middle");
}

/// Dash rows keep to the band the layout allows: inside the canvas and off the middle, however many and however thick.
/// Rendering clips to the canvas, so this looks at the primitives before they are clipped.
#[test]
fn deep_stacks_of_dashes_stay_in_the_frame_area() {
    for lines in [30, 15] {
        let spec = FrameSpec { frame: number("dashes"), lines, thickness: 200.0, ..Default::default() };
        let prims = picture_frame(&spec, CANVAS);
        assert!(prims.len() > 8, "{} primitives", prims.len());
        for p in &prims {
            let Shape::Capsule { a, b, ra, rb } = p.shape else { continue };
            let r = ra.max(rb);
            for q in [a, b] {
                assert!(q.0 - r >= 0.0 && q.1 - r >= 0.0 && q.0 + r <= 400.0 && q.1 + r <= 300.0, "{a:?}-{b:?} r {r} leaves the canvas ({lines} lines)");
            }
            // The middle of the picture is further from the stroke's axis than its radius.
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = (dx * dx + dy * dy).max(1e-6);
            let t = (((200.0 - a.0) * dx + (150.0 - a.1) * dy) / len2).clamp(0.0, 1.0);
            let (nx, ny) = (a.0 + t * dx - 200.0, a.1 + t * dy - 150.0);
            assert!((nx * nx + ny * ny).sqrt() > r, "{a:?}-{b:?} r {r} covers the middle ({lines} lines)");
        }
    }
}

/// A Margin or Size too large for f32 is the largest one, not the smallest.
#[test]
fn infinite_margin_and_size_clamp_to_the_top_of_the_range() {
    for name in BEVELS.into_iter().chain(LINE_BOXES) {
        let at = |margin: f32, size: f32| picture_frame(&FrameSpec { margin, size, ..measured(name) }, CANVAS);
        assert_eq!(prims_hash(&at(f32::INFINITY, 20.0)), prims_hash(&at(100.0, 20.0)), "{name}: Margin");
        assert_eq!(prims_hash(&at(14.0, f32::INFINITY)), prims_hash(&at(14.0, 100.0)), "{name}: Size");
        assert_eq!(prims_hash(&at(f32::NEG_INFINITY, 20.0)), prims_hash(&at(1.0, 20.0)), "{name}: Margin low");
    }
}

#[test]
fn fade_leaves_frames_alone_and_a_small_doubled_frame_is_doubled() {
    for name in BEVELS.into_iter().chain(LINE_BOXES) {
        let plain = picture_frame(&measured(name), CANVAS);
        let faded = picture_frame(&FrameSpec { fade: 50.0, ..measured(name) }, CANVAS);
        assert_eq!(prims_hash(&plain), prims_hash(&faded), "{name}: Fade has no ornaments to act on");
    }
    // Under about 3 px the gap cannot show, but the primitives still differ: the doubled bevel is two bands at any
    // width, on a 32 px canvas at the default Size and at a Size of 1.
    let small = Rect::new(0, 0, 32, 32);
    let draw = |name: &str, size: f32, canvas: Rect| prims_hash(&picture_frame(&FrameSpec { frame: number(name), size, ..Default::default() }, canvas));
    assert_ne!(draw("bevelDoubled", 20.0, small), draw("bevelStraight", 20.0, small));
    assert_ne!(draw("bevelDoubled", 1.0, CANVAS), draw("bevelStraight", 1.0, CANVAS));
    // At the measured width the gap between the two bands is open: the middle of the frame is clearer than in the
    // straight one.
    let middle = |name: &str| draw_as(&measured(name), SampleType::U8).rgba(200, 24)[3];
    assert!(middle("bevelDoubled") < middle("bevelStraight") - 0.5, "{} against {}", middle("bevelDoubled"), middle("bevelStraight"));
}

/// The smallest x any primitive of the drawing reaches.
fn left_edge(prims: &[Prim]) -> f32 {
    prims
        .iter()
        .map(|p| match p.shape {
            Shape::Capsule { a, b, ra, rb } => (a.0 - ra).min(b.0 - rb),
            Shape::Ellipse { c, rx, .. } => c.0 - rx,
        })
        .fold(f32::INFINITY, f32::min)
}

#[test]
fn the_whole_margin_range_moves_a_frame_in() {
    let mut prev = left_edge(&picture_frame(&FrameSpec { margin: 1.0, ..measured("bevelNotched") }, CANVAS));
    for margin in [14.0, 50.0, 75.0, 90.0, 100.0] {
        let now = left_edge(&picture_frame(&FrameSpec { margin, ..measured("bevelNotched") }, CANVAS));
        assert!(now > prev, "Margin {margin} puts the frame further in than the step before: {now} against {prev}");
        prev = now;
    }
}

#[test]
fn the_whole_size_range_widens_a_frame() {
    // How many pixels of the left side the row through the middle crosses.
    let width = |margin: f32, size: f32| {
        let spec = FrameSpec { margin, size, ..measured("bevelStraight") };
        let drawn = draw_as(&spec, SampleType::U8);
        let solid: Vec<bool> = (0..200).map(|x| drawn.rgba(x, 150)[3] >= 0.5).collect();
        solid.iter().skip_while(|o| !**o).take_while(|o| **o).count()
    };
    for margin in [14.0, 100.0] {
        let mut prev = width(margin, 1.0);
        for size in [20.0, 40.0, 70.0, 90.0, 100.0] {
            let now = width(margin, size);
            assert!(now > prev, "Margin {margin}: Size {size} is wider than the step before: {now} against {prev}");
            prev = now;
        }
    }
}
