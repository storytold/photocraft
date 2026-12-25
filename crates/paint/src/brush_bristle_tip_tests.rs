//! #28359: brush tips made of single bristles. The strokes are compared by width, number of lines and coverage, as the
//! reference was measured: two equal strokes there differ pixel by pixel.

use super::*;
use crate::{BristleShape, StrokePoint, dynamics::DabGenerator, render::BrushContext, render::CoverageMap};

const FLAT: BristleTip = BristleTip { shape: BristleShape::FlatBlunt, density: 0.31, length: 1.37, thickness: 0.01, stiffness: 0.85 };

fn brush(tip: BristleTip, size: f32) -> BrushSettings {
    BrushSettings { size, spacing: 0.02, tip: TipShape::Bristle(tip).into(), ..Default::default() }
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

/// A stroke to the right along y = 200, by mouse or with a pen.
fn line(b: &BrushSettings, pressure: Option<f32>) -> CoverageMap {
    let at = |x: f64| pressure.map_or_else(|| StrokePoint::without_pressure(x, 200.0), |p| StrokePoint::new(x, 200.0, p));
    stroke(b, &[at(100.0), at(700.0)])
}

/// The coverage down the middle of the stroke.
fn column(m: &CoverageMap) -> Vec<f32> {
    (0..400).map(|y| m.get(400, y)).collect()
}

/// The painted height of the stroke, the lines in it, and the share of that height that is painted.
fn profile(m: &CoverageMap) -> (usize, usize, f32) {
    let on: Vec<bool> = column(m).iter().map(|c| *c > 0.1).collect();
    let (Some(first), Some(last)) = (on.iter().position(|p| *p), on.iter().rposition(|p| *p)) else { return (0, 0, 0.0) };
    let lines = (first..=last).filter(|&y| on[y] && !on[y.saturating_sub(1)]).count();
    let painted = on.iter().filter(|p| **p).count();
    (last - first + 1, lines, painted as f32 / (last - first + 1) as f32)
}

fn ink(m: &CoverageMap) -> f32 {
    column(m).iter().sum()
}

#[test]
fn the_bristle_settings_change_the_stroke_as_measured() {
    let base = line(&brush(FLAT, 80.0), None);
    let (width, lines, share) = profile(&base);
    assert!((65..=90).contains(&width) && lines > 10 && share < 0.9, "separate hairlines over the Size: {width} {lines} {share}");
    assert_eq!(profile(&line(&brush(BristleTip { density: 0.05, ..FLAT }, 80.0), None)).1, 5, "fewer bristles, fewer lines");
    let (_, lines, share) = profile(&line(&brush(BristleTip { thickness: 1.0, ..FLAT }, 80.0), None));
    assert_eq!((lines, share), (1, 1.0), "thick bristles close the stroke");
    assert!(ink(&line(&brush(BristleTip { length: 0.25, ..FLAT }, 80.0), None)) < 0.6 * ink(&base), "short bristles are paler");
    let turned = profile(&line(&BrushSettings { angle: 90.0, ..brush(FLAT, 80.0) }, None)).0;
    assert!(turned < width / 2, "at 90 degrees the flat brush stands on edge: {turned} of {width}");
    // Soft bristles trail: the stroke ends short of the pointer.
    let end = |m: &CoverageMap| (0..800).rev().find(|&x| (0..400).any(|y| m.get(x, y) > 0.1)).unwrap_or(0);
    let soft = line(&brush(BristleTip { stiffness: 0.01, ..FLAT }, 80.0), None);
    assert!(end(&soft) + 10 < end(&base) && ink(&soft) > ink(&base), "{} {}", end(&soft), end(&base));
    // The hairlines of the largest tip are lines, not rows of dots.
    let large = line(&brush(FLAT, MAX_BRISTLE_SIZE), None);
    let inks: Vec<f32> = (300..500).map(|x| (0..400).map(|y| large.get(x, y)).sum()).collect();
    assert!(inks.iter().all(|i| *i > 0.5 * inks[0]) && inks[0] > 5.0, "{inks:?}");
    // Wide spacing prints the tip apart.
    let prints = line(&BrushSettings { spacing: 1.0, ..brush(FLAT, 80.0) }, None);
    let gaps = (150..650).filter(|&x| (0..400).all(|y| prints.get(x, y) == 0.0)).count();
    assert!(gaps > 200, "separate prints: {gaps}");
}

#[test]
fn a_point_widens_with_pressure_and_a_fan_spreads_past_the_size() {
    let of = |shape, pressure| profile(&line(&brush(BristleTip { shape, ..FLAT }, 50.0), pressure));
    let (light, full, mouse) = (of(BristleShape::RoundPoint, Some(0.1)).0, of(BristleShape::RoundPoint, Some(1.0)).0, of(BristleShape::RoundPoint, None));
    assert!(light < mouse.0 && mouse.0 < full && full < 35, "{light} {mouse:?} {full}");
    assert!(mouse.1 == 1, "one closed stroke: {mouse:?}");
    assert!(of(BristleShape::RoundFan, None).0 > 60, "a fan is wider than its Size");
    // The others darken instead.
    let blunt = |p| ink(&line(&brush(FLAT, 50.0), Some(p)));
    assert!(blunt(0.1) < 0.7 * blunt(1.0));
}

#[test]
fn a_click_leaves_bristle_marks_not_a_filled_dab() {
    for shape in BristleShape::ALL {
        for aliased in [false, true] {
            let b = BrushSettings { aliased, ..brush(BristleTip { shape, ..FLAT }, 80.0) };
            let m = stroke(&b, &[StrokePoint::without_pressure(200.0, 200.0)]);
            let r = m.bounds();
            let on: Vec<(i32, i32)> = (r.y0..r.y1).flat_map(|y| (r.x0..r.x1).map(move |x| (x, y))).filter(|&(x, y)| m.get(x, y) > 0.1).collect();
            let span = |f: fn(&(i32, i32)) -> i32| on.iter().map(f).max().unwrap_or(0) - on.iter().map(f).min().unwrap_or(0) + 1;
            let area = span(|p| p.0) * span(|p| p.1);
            assert!(!on.is_empty() && (on.len() as i32) < area * 6 / 10, "{shape:?} aliased {aliased}: {} of {area}", on.len());
        }
    }
}

#[test]
fn a_picked_bristle_preset_keeps_the_size_up_to_its_largest() {
    let preset = crate::presets::builtin().into_iter().find(|p| p.brush.tip.bristles().is_some()).expect("a built-in bristle preset");
    for (size, kept) in [(1000.0, MAX_BRISTLE_SIZE), (19.0, 19.0)] {
        assert_eq!(preset.picked_over(&BrushSettings { size, ..Default::default() }).size, kept);
    }
}

/// Values no control gives, straight into the paint API: finite pixels, no panic.
#[test]
fn hostile_bristle_values_paint_something_finite() {
    for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 1e30] {
        for shape in BristleShape::ALL {
            let b = BrushSettings { size: v, angle: v, ..brush(BristleTip { shape, density: v, length: v, thickness: v, stiffness: v }, 10.0) };
            let m = stroke(&b, &[StrokePoint::new(10.0, 10.0, 1.0), StrokePoint::new(30.0, 12.0, v)]);
            let r = m.bounds();
            assert!((r.y0..r.y1).all(|y| (r.x0..r.x1).all(|x| m.get(x, y).is_finite())));
        }
    }
}
