//! #31598: Picture Frame's Angle turns the ornaments and Invert swaps a bevelled frame's light and dark.

use super::picture_frame_designs_tests::{CANVAS, OLD_DESIGN_HASHES, draw_as, luma, measured, prims_hash};
use super::render2::*;
use photocraft_color::SampleType;

fn with_angle(name: &str, angle: f32) -> Vec<Prim> {
    picture_frame(&FrameSpec { angle, ..measured(name) }, CANVAS)
}

/// The designs whose ornaments have a direction: leaves, flowers, stars and snowflakes.
const TURNING: [&str; 14] = [
    "vineWithFlowers",
    "vineWithLeaves",
    "ivy",
    "roses",
    "daisies",
    "berries",
    "bamboo",
    "snowflakes",
    "stars",
    "leafPairs",
    "twinVines",
    "cornerBlooms",
    "leafSprays",
    "flowersAndLeaves",
];

#[test]
fn angle_turns_leaves_stars_and_snowflakes() {
    for name in TURNING {
        let (plain, turned) = (with_angle(name, 0.0), with_angle(name, 45.0));
        assert_eq!(plain.len(), turned.len(), "{name}: Angle adds or drops nothing");
        assert_ne!(plain, turned, "{name}: Angle 45 turns the ornaments");
        assert_ne!(turned, with_angle(name, 90.0), "{name}: 45 and 90 differ");
        assert_eq!(plain, with_angle(name, 360.0), "{name}: 0 and 360 are the same");
        assert_eq!(turned, with_angle(name, 405.0), "{name}: a full turn more is the same");
    }
    // A star turns about its centre: every ray keeps its start and moves its tip.
    for (a, b) in with_angle("stars", 0.0).iter().zip(with_angle("stars", 45.0)) {
        let (Shape::Capsule { a: from, b: tip, .. }, Shape::Capsule { a: from2, b: tip2, .. }) = (a.shape, b.shape) else { panic!("a star is rays") };
        assert_eq!(from, from2);
        assert_ne!(tip, tip2);
        let len = |p: (f32, f32), q: (f32, f32)| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt();
        assert!((len(from, tip) - len(from2, tip2)).abs() < 1e-3, "a turned ray keeps its length");
    }
    // The picture changes at every depth, and 360 gives the picture of 0.
    for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for name in ["vineWithLeaves", "stars", "snowflakes"] {
            let shot = |angle: f32| draw_as(&FrameSpec { angle, ..measured(name) }, sample).read_region(CANVAS);
            assert!(shot(0.0) != shot(45.0), "{name} {sample:?}");
            assert!(shot(0.0) == shot(360.0), "{name} {sample:?}");
        }
    }
}

/// Lines, dots, hearts, scallops and the frames have nothing that Angle could turn.
#[test]
fn designs_without_a_direction_ignore_angle() {
    for name in ["waves", "zigzag", "dots", "rope", "scallops", "doubleLine", "hearts", "bevelNotched", "lineBoxRounded", "dotTrail", "beadedLine", "dashes"] {
        assert_eq!(with_angle(name, 0.0), with_angle(name, 45.0), "{name}");
    }
}

#[test]
fn invert_swaps_the_bevel_shading() {
    for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let plain = draw_as(&measured("bevelNotched"), sample);
        let inverted = draw_as(&FrameSpec { invert: true, ..measured("bevelNotched") }, sample);
        // The frame is 15 px wide from 17 px inside the canvas: 3 px in is its outer part, 14 px in its inner edge.
        let outer = |s: &photocraft_raster::Surface| [luma(s, 200, 20), luma(s, 20, 150), luma(s, 379, 150), luma(s, 200, 279)];
        let inner = |s: &photocraft_raster::Surface| [luma(s, 200, 31), luma(s, 31, 150), luma(s, 368, 150), luma(s, 200, 268)];
        let [top, left, right, bottom] = outer(&plain);
        assert!(top < right - 0.2 && left < bottom - 0.2, "{sample:?}: plain is dark top-left, light bottom-right");
        // Inverted: dark on all four sides.
        let sides = outer(&inverted);
        let (lo, hi) = (sides.iter().copied().fold(f32::MAX, f32::min), sides.iter().copied().fold(f32::MIN, f32::max));
        assert!(hi - lo < 0.1 * hi.max(0.01), "{sample:?}: all sides alike {sides:?}");
        assert!(hi < right - 0.2 && hi < bottom - 0.2, "{sample:?}: the light sides turned dark {sides:?}");
        // And a light line along the inner edge, where plain has none at the top and left.
        for (k, (line, side)) in inner(&inverted).into_iter().zip(sides).enumerate() {
            assert!(line > side + 0.2, "{sample:?}: side {k} has a light inner line ({line} against {side})");
        }
        assert!(
            inner(&plain)[0] < inner(&inverted)[0] - 0.2 && inner(&plain)[1] < inner(&inverted)[1] - 0.2,
            "{sample:?}: plain's top and left stay dark to the inner edge"
        );
        // The frame keeps its shape.
        let covered = |s: &photocraft_raster::Surface| s.read_region(CANVAS).as_chunks::<4>().0.iter().map(|p| p[3]).collect::<Vec<_>>();
        assert!(covered(&plain) == covered(&inverted), "{sample:?}");
    }
    for name in ["bevelStraight", "bevelRounded", "bevelNotched", "bevelDoubled"] {
        assert_ne!(picture_frame(&measured(name), CANVAS), picture_frame(&FrameSpec { invert: true, ..measured(name) }, CANVAS), "{name}");
    }
    // Nothing to swap in a line box or an ornament.
    for name in ["lineBoxStraight", "lineBoxDoubled", "vineWithFlowers", "stars", "doubleLine", "leafSprays", "dashes"] {
        assert_eq!(picture_frame(&measured(name), CANVAS), picture_frame(&FrameSpec { invert: true, ..measured(name) }, CANVAS), "{name}");
    }
}

#[test]
fn a_step_without_angle_or_invert_draws_as_before() {
    let empty: FrameSpec = serde_json::from_value(serde_json::json!({"frame": 4})).unwrap();
    assert_eq!((empty.angle, empty.invert), (0.0, false), "a missing Angle turns nothing");
    assert_eq!((FrameSpec::default().angle, FrameSpec::default().invert), (0.0, false));
    // A recorded step: the fields that existed, by name, and no others.
    for k in 1..=16u32 {
        let step = serde_json::json!({"frame": k, "margin": 4.0, "size": 50.0, "arrangement": 50.0, "lines": 2, "thickness": 30.0, "fade": 0.0, "seed": 3});
        let spec: FrameSpec = serde_json::from_value(step).unwrap();
        assert_eq!(prims_hash(&picture_frame(&spec, CANVAS)), OLD_DESIGN_HASHES[k as usize - 1], "design {k}");
        // Angle 0 and 360 written out are the same drawing.
        for angle in [0.0, 360.0] {
            assert_eq!(picture_frame(&FrameSpec { angle, ..spec.clone() }, CANVAS), picture_frame(&spec, CANVAS), "design {k}, angle {angle}");
        }
    }
}
