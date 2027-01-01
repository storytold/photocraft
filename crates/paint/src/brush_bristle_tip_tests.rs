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

/// Whether `(x, y)` is inside the closed ring.
fn inside(ring: &[[f32; 2]], (x, y): (f32, f32)) -> bool {
    let mut odd = false;
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        if (a[1] > y) != (b[1] > y) && x < a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
            odd = !odd;
        }
    }
    odd
}

/// The Full Size outline takes in every mark of a click, along the stroke as well as across it, at a small size and a
/// large one (the bristles are at least a pixel wide, so the proportions change with the size).
#[test]
fn the_full_outline_takes_in_every_bristle_mark() {
    for shape in BristleShape::ALL {
        for size in [6.0, 80.0] {
            let b = brush(BristleTip { shape, density: 1.0, thickness: 0.3, ..FLAT }, size);
            let ring = &crate::outline::tip_outline(&b, true).expect("an outline")[0];
            let m = stroke(&b, &[StrokePoint::without_pressure(200.0, 200.0)]);
            let r = m.bounds();
            let radius = size / 2.0;
            for y in r.y0..r.y1 {
                for x in r.x0..r.x1 {
                    // A pixel of room for the dab's rounding.
                    let at = ((x as f32 + 0.5 - 200.0) / radius, (y as f32 + 0.5 - 200.0) / radius);
                    let grown = (at.0 * radius / (radius + 1.5), at.1 * radius / (radius + 1.5));
                    assert!(m.get(x, y) <= 0.1 || inside(ring, grown), "{shape:?} at size {size}: a mark at {at:?} is outside the outline");
                }
            }
        }
    }
}

#[test]
fn the_full_outline_follows_the_size_of_small_bristles() {
    let width = |size: f32| {
        let b = brush(BristleTip { shape: BristleShape::FlatBlunt, thickness: 0.01, stiffness: 1.0, ..FLAT }, size);
        crate::outline::tip_outline(&b, true).expect("an outline")[0].iter().map(|p| p[1].abs()).fold(0.0, f32::max)
    };
    assert!(width(1.0) > 1.5 * width(300.0), "a hairline is wider than the brush at a tiny size: {} against {}", width(1.0), width(300.0));
}

/// #28359: a sparse tip painted by the Pencil at low pressure keeps its hairlines, wherever the dab falls in the pixel grid.
#[test]
fn a_sparse_pencil_tip_at_low_pressure_still_paints() {
    for shape in [BristleShape::RoundPoint, BristleShape::FlatBlunt, BristleShape::RoundFan] {
        for offset in [0.0, 0.3, 0.6, 0.9] {
            let b = BrushSettings { aliased: true, ..brush(BristleTip { shape, density: 0.01, ..FLAT }, 300.0) };
            let at = |x: f64| StrokePoint::new(x, 200.0 + offset, 0.1);
            let m = stroke(&b, &[at(100.0), at(700.0)]);
            let r = m.bounds();
            // The columns with ink: the bounds take in the whole print, most of it empty.
            let columns: Vec<i32> = (r.x0..r.x1).filter(|&x| (r.y0..r.y1).any(|y| m.get(x, y) > 0.1)).collect();
            let (Some(first), Some(last)) = (columns.first(), columns.last()) else { panic!("{shape:?} offset {offset}: nothing painted") };
            // All along the stroke, not in one place.
            assert!(last - first > 500, "{shape:?} offset {offset}: {first}..{last}");
            let gap = columns.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
            assert!(gap < 50, "{shape:?} offset {offset}: a gap of {gap}");
        }
    }
}

/// #28359: a sparse pointed tip at low pen pressure draws a line, not dots: the pressure shrinks the print, so the dabs
/// lie closer together by as much. A Spacing above 5 % keeps its dots.
#[test]
fn a_sparse_point_at_low_pressure_paints_a_continuous_line() {
    let tip = BristleTip { shape: BristleShape::RoundPoint, density: 0.01, thickness: 0.5, stiffness: 1.0, ..FLAT };
    let ink_columns = |spacing: f32, pressure: f32| {
        let b = BrushSettings { spacing, pressure_size: false, ..brush(tip, 300.0) };
        let at = |x: f64| StrokePoint::new(x, 200.0, pressure);
        let m = stroke(&b, &[at(100.0), at(700.0)]);
        let r = m.bounds();
        (r.x0..r.x1).filter(|&x| (r.y0..r.y1).any(|y| m.get(x, y) > 0.1)).collect::<Vec<i32>>()
    };
    let columns = ink_columns(0.05, 0.1);
    let gap = columns.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
    assert!(columns.len() > 500 && gap <= 1, "{} columns with ink, a gap of {gap}", columns.len());
    let dotted = ink_columns(0.5, 0.1);
    assert!(dotted.windows(2).any(|w| w[1] - w[0] > 1), "a wide Spacing leaves its dots apart");
}

/// #28359: one bristle leaves a mark with a single Pencil click wherever it falls in the pixel grid: where a fan's print
/// is drawn about as large as it is, and where light pressure shrinks a large one to a few pixels.
#[test]
fn a_pencil_click_with_one_bristle_always_marks() {
    let mut small = brush(BristleTip { density: 0.01, ..FLAT }, 300.0);
    small.pressure_size = true;
    let fan = |shape| brush(BristleTip { shape, density: 0.01, thickness: 0.01, stiffness: 1.0, ..FLAT }, 300.0);
    small.tip = TipShape::Bristle(BristleTip { shape: BristleShape::RoundPoint, density: 0.01, ..FLAT }).into();
    for (b, pressure) in [(fan(BristleShape::RoundFan), 1.0), (fan(BristleShape::FlatFan), 1.0), (small, 0.03)] {
        for angle in [0.0, 5.0, 20.0, 45.0, 70.0] {
            for size in [293.0, 297.0, 300.0] {
                let b = BrushSettings { aliased: true, angle, size, ..b.clone() };
                let m = stroke(&b, &[StrokePoint::new(400.0, 400.0, pressure)]);
                let r = m.bounds();
                assert!((r.y0..r.y1).any(|y| (r.x0..r.x1).any(|x| m.get(x, y) > 0.1)), "{:?} at {angle} degrees, size {size}", b.tip.bristles());
            }
        }
    }
}

/// #28359: a small pointed brush at a low pen pressure is a print under a pixel across, and still marks: a click and a
/// horizontal stroke, at whole and at fractional coordinates, with and without the Pencil's aliasing.
#[test]
fn a_small_point_at_low_pressure_still_marks() {
    let marked = |m: &CoverageMap| {
        let r = m.bounds();
        (r.y0..r.y1).any(|y| (r.x0..r.x1).any(|x| m.get(x, y) > 0.0))
    };
    for aliased in [false, true] {
        for size in [1.0, 2.0, 3.0] {
            let b = BrushSettings { aliased, pressure_size: false, ..brush(BristleTip::default(), size) };
            for pressure in [0.0, 0.1, 0.3] {
                for (x, y) in [(200.0, 200.0), (200.5, 200.5), (200.25, 200.75), (200.0, 200.5), (200.5, 200.0)] {
                    let click = stroke(&b, &[StrokePoint::new(x, y, pressure)]);
                    assert!(marked(&click), "click at {x},{y}: aliased {aliased}, size {size}, pressure {pressure}");
                    let horizontal = stroke(&b, &[StrokePoint::new(100.0, y, pressure), StrokePoint::new(300.0, y, pressure)]);
                    let row = |m: &CoverageMap| (150..250).filter(|&c| (0..400).any(|r| m.get(c, r) > 0.0)).count();
                    assert_eq!(row(&horizontal), 100, "stroke at y {y}: aliased {aliased}, size {size}, pressure {pressure}");
                }
            }
        }
    }
}

/// A timed dab at the end of a segment that laid no distance dab carries the bristles' contact on, so the next
/// distance dab starts from there; a timed dab inside a segment does not pull it back.
#[test]
fn a_timed_dab_at_the_end_of_a_segment_moves_the_bristles_on() {
    let soft = BristleTip { stiffness: 0.5, length: 1.0, ..FLAT };
    let b = BrushSettings { spacing: 1.0, build_up: true, build_up_rate: 10.0, ..brush(soft, 80.0) };
    let at = |x: f64, time: f64| StrokePoint { time, ..StrokePoint::new(x, 200.0, 1.0) };
    let mut dabs = DabGenerator::new(&b, 1.0);
    let (mut out, mut dual) = (Vec::new(), Vec::new());
    dabs.push(&[at(100.0, 0.0), at(150.0, 100.0), at(120.0, 101.0)], &mut out, &mut dual);
    dabs.finish(&mut out, &mut dual);
    let last = out.last().expect("a dab").center.x;
    // The bristles were left near 141 (the lag short of the pointer), not at 100: the next one is dragged from there.
    assert!(last > 125.0, "the next dab starts from the timed contact: {last}");
}

/// A timed dab newer than the last contact moves it, also against the direction of travel after a reversal; an older one
/// does not.
#[test]
fn a_timed_dab_moves_the_bristles_when_it_is_newer() {
    let soft = BristleTip { stiffness: 0.5, length: 1.0, ..FLAT };
    let mut dabs = crate::dynamics::DabBuilder::new(&BrushSettings { build_up: true, ..brush(soft, 80.0) });
    let mut touch = |x: f64, time: f64, timed: bool| {
        let point = StrokePoint { time, ..StrokePoint::new(x, 200.0, 1.0) };
        let mut out = Vec::new();
        dabs.build(&crate::dynamics::StepInput { point, direction: std::f32::consts::PI, initial_direction: 0.0, step: 1, path: 0.0, timed }, &mut out);
        out.last().map(|d| d.center.x)
    };
    // The bristles lag 9 px behind the pointer.
    touch(85.0, 0.0, false);
    assert!(touch(97.0, 10.0, true).is_some_and(|x| x > 87.0));
    assert!(touch(77.0, 11.0, false).is_some(), "the pointer is out of the lag of the timed contact, near 88");
    assert!(touch(100.0, 5.0, true).is_some_and(|x| x > 90.0), "the older dab paints");
    assert_eq!(touch(78.0, 12.0, false), None, "but leaves the contact near 86");
}
