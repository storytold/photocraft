//! #28361: spray-can brush tips. The strokes are compared by width and coverage with the measured ones.

use super::*;
use crate::{StrokePoint, dynamics::DabGenerator, render::BrushContext, render::CoverageMap};

fn brush(tip: AirbrushTip) -> BrushSettings {
    BrushSettings { size: 60.0, hardness: 1.0, spacing: 0.01, tip: TipShape::Airbrush(tip).into(), ..Default::default() }
}

fn stroke(b: &BrushSettings, pts: &[StrokePoint]) -> CoverageMap {
    let ctx = BrushContext::new(b);
    let mut dabs = DabGenerator::new(b, 1.0);
    let (mut out, mut dual) = (Vec::new(), Vec::new());
    dabs.push(pts, &mut out, &mut dual);
    dabs.finish(&mut out, &mut dual);
    let (mut map, mut vals) = (CoverageMap::new(0), Vec::new());
    for d in &out {
        let rect = ctx.dab_rect(d, false);
        ctx.rasterize(d, false, rect, &mut vals);
        map.accumulate(rect, &vals, d.opacity, None, None);
    }
    map
}

/// A pen stroke to the right from (300, 200) to (500, 200).
fn line(b: &BrushSettings, pressure: f32, tilt: (f32, f32)) -> CoverageMap {
    let at = |x: f64| StrokePoint { tilt_x: tilt.0, tilt_y: tilt.1, ..StrokePoint::new(x, 200.0, pressure) };
    stroke(b, &[at(300.0), at(500.0)])
}

/// The first and last painted row at `x`.
fn rows(m: &CoverageMap, x: i32) -> (i32, i32) {
    let on = |y: &i32| m.get(x, *y) > 0.5;
    ((0..400).find(on).unwrap_or(0), (0..400).rev().find(on).unwrap_or(-1))
}

fn height(m: &CoverageMap) -> i32 {
    let (first, last) = rows(m, 400);
    last - first + 1
}

/// The share of open pixels along the middle of the stroke.
fn open(m: &CoverageMap) -> f32 {
    let all = (310..490).flat_map(|x| (196..204).map(move |y| (x, y)));
    all.clone().filter(|&(x, y)| m.get(x, y) < 0.5).count() as f32 / all.count() as f32
}

#[test]
fn pressure_narrows_the_spray_and_tilt_stretches_it_as_measured() {
    let b = brush(AirbrushTip::default());
    let cases = [
        (0.1, (0.0, 0.0), 56),
        (0.25, (0.0, 0.0), 46),
        (0.5, (0.0, 0.0), 32),
        (0.75, (0.0, 0.0), 16),
        (1.0, (0.0, 0.0), 3),
        (0.5, (40.0, 0.0), 32),
        (0.5, (0.0, 40.0), 39),
        (0.5, (0.0, 60.0), 56),
    ];
    let got = cases.map(|(pressure, tilt, measured)| (height(&line(&b, pressure, tilt)), measured));
    assert!(got.iter().all(|(got, measured)| (got - measured).abs() <= 2), "painted and measured: {got:?}");
    let mouse = stroke(&b, &[StrokePoint::without_pressure(300.0, 200.0), StrokePoint::without_pressure(500.0, 200.0)]);
    assert!((height(&mouse) - 18).abs() <= 2, "{}", height(&mouse));
}

#[test]
fn distortion_opens_a_cone_only_under_a_leaning_pen() {
    let (plain, wide) = (brush(AirbrushTip::default()), brush(AirbrushTip { distortion: 1.0, ..Default::default() }));
    let map = |m: &CoverageMap| (0..400).flat_map(|y| (0..700).map(move |x| (x, y))).map(|(x, y)| m.get(x, y)).collect::<Vec<_>>();
    assert_eq!(map(&line(&plain, 0.5, (0.0, 0.0))), map(&line(&wide, 0.5, (0.0, 0.0))));
    // One tap leaning to the right: the point is at the pointer and the cone widens to the left.
    let tap = stroke(&wide, &[StrokePoint { tilt_x: 60.0, ..StrokePoint::new(400.0, 200.0, 1.0) }]);
    let width = |x: i32| (0..400).filter(|&y| tap.get(x, y) > 0.3).count();
    assert!(width(390) < width(300) && width(300) < width(200), "{} {} {}", width(390), width(300), width(200));
    assert!((180..=240).contains(&width(180)), "{}", width(180));
    assert_eq!(width(410), 0);
}

#[test]
fn hardness_grains_and_blobs_change_the_stroke() {
    let spray = |tip: AirbrushTip| line(&brush(tip), 0.5, (0.0, 0.0));
    let base = spray(AirbrushTip::default());
    assert_eq!(open(&base), 0.0);
    let partial = |m: &CoverageMap| (0..400).filter(|&y| (0.05..0.95).contains(&m.get(400, y))).count();
    let soft = line(&BrushSettings { hardness: 0.01, ..brush(AirbrushTip::default()) }, 0.5, (0.0, 0.0));
    assert!(partial(&soft) > partial(&base) + 4, "a soft edge");
    assert!(open(&spray(AirbrushTip { granularity: 1.0, ..Default::default() })) > 0.2, "grains stay apart");
    let blobs = |spatter_amount| spray(AirbrushTip { spatter_size: 0.2, spatter_amount, ..Default::default() });
    let (many, few) = (blobs(200.0), blobs(5.0));
    assert!(open(&few) > open(&many) + 0.1, "fewer blobs leave more open: {} {}", open(&few), open(&many));
    let edge = |m: &CoverageMap| (320..480).map(|x| rows(m, x).0).collect::<std::collections::BTreeSet<_>>().len();
    assert!(edge(&many) > edge(&base) + 3, "an uneven edge");
    // A click always leaves a mark.
    let click = stroke(&brush(AirbrushTip { spatter_size: 0.5, spatter_amount: 1.0, ..Default::default() }), &[StrokePoint::without_pressure(300.0, 200.0)]);
    assert!((250..350).any(|x| (150..250).any(|y| click.get(x, y) > 0.5)));
}

/// A click with the smallest tip, all blobs and no grain paints, whether it lands on a pixel's corner or its middle.
#[test]
fn a_one_pixel_click_marks_wherever_it_lands() {
    let tip = AirbrushTip { spatter_size: 1.0, spatter_amount: 1.0, granularity: 0.0, ..Default::default() };
    for seed in 0..40 {
        let b = BrushSettings { size: 1.0, seed, ..brush(tip) };
        for (x, y) in [(300.0, 200.0), (300.5, 200.5), (300.0, 200.5), (300.5, 200.0), (300.25, 200.75)] {
            let click = stroke(&b, &[StrokePoint::without_pressure(x, y)]);
            assert!((296..305).any(|px| (196..205).any(|py| click.get(px, py) > 0.1)), "seed {seed} at ({x}, {y})");
        }
    }
}

/// The dab's rectangle holds all of its paint, whichever way the pen leans.
#[test]
fn the_dab_rectangle_holds_the_whole_spray() {
    let tips = [AirbrushTip { distortion: 1.0, ..Default::default() }, AirbrushTip { distortion: 0.3, spatter_size: 0.6, ..Default::default() }];
    for tip in tips {
        let b = BrushSettings { hardness: 0.01, ..brush(tip) };
        let ctx = BrushContext::new(&b);
        for (tilt_x, tilt_y) in [(60.0, 0.0), (-50.0, 30.0), (0.0, 70.0), (20.0, -60.0)] {
            let (mut out, mut dual) = (Vec::new(), Vec::new());
            let mut dabs = DabGenerator::new(&b, 1.0);
            dabs.push(&[StrokePoint { tilt_x, tilt_y, ..StrokePoint::new(400.3, 400.6, 0.4) }], &mut out, &mut dual);
            dabs.finish(&mut out, &mut dual);
            let (own, all) = (ctx.dab_rect(&out[0], false), photocraft_geom::Rect::new(0, 0, 800, 800));
            let (mut inside, mut whole) = (Vec::new(), Vec::new());
            ctx.rasterize(&out[0], false, own, &mut inside);
            ctx.rasterize(&out[0], false, all, &mut whole);
            let (inside, whole) = (inside.iter().sum::<f32>(), whole.iter().sum::<f32>());
            assert!(whole > 0.0 && (whole - inside).abs() < whole * 1e-3, "{tip:?} {tilt_x} {tilt_y}: {inside} of {whole}");
        }
    }
}

#[test]
fn a_picked_airbrush_preset_keeps_the_size_up_to_its_largest() {
    let preset = crate::presets::builtin().into_iter().find(|p| p.brush.tip.airbrush().is_some()).expect("a built-in airbrush preset");
    for (size, kept) in [(1000.0, MAX_AIRBRUSH_SIZE), (19.0, 19.0)] {
        assert_eq!(preset.picked_over(&BrushSettings { size, ..Default::default() }).size, kept);
    }
}

/// Values no control gives, straight into the paint API: finite pixels, no panic.
#[test]
fn hostile_airbrush_values_paint_something_finite() {
    for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 1e30] {
        let tip = AirbrushTip { distortion: v, granularity: v, spatter_size: v, spatter_amount: v };
        for size in [v, 10.0] {
            let b = BrushSettings { size, angle: v, hardness: v, spacing: 0.5, ..brush(tip) };
            let m = stroke(&b, &[StrokePoint::new(10.0, 10.0, 1.0), StrokePoint { tilt_x: v, tilt_y: v, ..StrokePoint::new(30.0, 12.0, v) }]);
            let r = m.bounds();
            assert!((r.y0..r.y1).all(|y| (r.x0..r.x1).all(|x| m.get(x, y).is_finite())));
        }
    }
}
