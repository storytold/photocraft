//! A loaded Mixer Brush lasts for a length of stroke, not a number of dabs (#11943): measured with
//! Wet 0, Mix 0, Flow 100, a black load and a 35 px soft round tip at 25 % spacing, a stroke from
//! x 30 to 770 on an empty layer paints solid (alpha 252 or more) to about x 420 at Load 1 %, x 600
//! at Load 5 % and to the end at Load 50 %; then the alpha steps down to about 68 % and fades.

use crate::mixer::{MixerSettings, MixerState, apply_mixer_stroke};
use crate::{BrushSettings, Stroke, StrokePoint};
use photocraft_color::PixelFormat;
use photocraft_raster::Surface;

const Y: f64 = 100.0;

fn stroke(x0: f64, x1: f64, spacing: f32) -> Stroke {
    Stroke {
        brush: BrushSettings { size: 35.0, hardness: 0.0, spacing, pressure_size: false, ..Default::default() },
        points: vec![StrokePoint::new(x0, Y, 1.0), StrokePoint::new(x1, Y, 1.0)],
    }
}

/// Paints the stroke with a fresh black load and returns the alpha (0–255) along its centre line,
/// and the reservoir amount left.
fn paint(load: f32, x0: f64, x1: f64, spacing: f32) -> (impl Fn(i32) -> i32, f32) {
    let mut s = Surface::new(PixelFormat::RGBA8);
    let mut st = MixerState::default();
    st.load([0.0, 0.0, 0.0, 1.0]);
    let m = MixerSettings { wet: 0.0, load, mix: 0.0, flow: 1.0, ..Default::default() };
    apply_mixer_stroke(&mut s, None, &stroke(x0, x1, spacing), &m, &mut st, None, false).unwrap();
    (move |x: i32| (s.rgba(x, Y as i32)[3] * 255.0).round() as i32, st.amount)
}

/// The first x at or after `from` whose alpha falls below 250.
fn runs_out(alpha: &impl Fn(i32) -> i32, from: i32) -> Option<i32> {
    (from..=770).find(|&x| alpha(x) < 250)
}

#[test]
fn the_measured_strokes_stay_solid_as_far_as_the_reference_and_then_drop() {
    for (load, solid_to) in [(0.5, 760), (0.05, 590), (0.01, 410)] {
        let (alpha, _) = paint(load, 30.0, 770.0, 0.25);
        for x in 40..=solid_to {
            assert!(alpha(x) >= 250, "Load {load}: alpha {} at x {x}", alpha(x));
        }
    }
    // After the supply runs out the alpha steps down to 60–75 % and then fades.
    let (alpha, amount) = paint(0.01, 30.0, 770.0, 0.25);
    assert!((150..=200).contains(&alpha(450)), "Load 1 %: alpha {} at x 450", alpha(450));
    assert!((25..=55).contains(&alpha(750)), "Load 1 %: alpha {} at x 750", alpha(750));
    assert!(alpha(480) > alpha(570) && alpha(570) > alpha(690), "it keeps fading");
    assert!(amount < 0.2, "{amount}");
    let (alpha, _) = paint(0.05, 30.0, 770.0, 0.25);
    assert!((153..=191).contains(&alpha(640)), "Load 5 %: alpha {} at x 640", alpha(640));
    assert!(alpha(760) < alpha(640), "Load 5 % fades towards the end");
}

#[test]
fn the_supply_is_a_length_of_stroke() {
    // A 470 px stroke at Load 5 % stays solid to its end.
    let (alpha, amount) = paint(0.05, 300.0, 770.0, 0.25);
    for x in 310..=760 {
        assert!(alpha(x) >= 250, "alpha {} at x {x}", alpha(x));
    }
    assert_eq!(amount, 1.0);
    // At spacing 10 % (two and a half times the dabs) the load runs out at the same place.
    for load in [0.01, 0.05] {
        let wide = runs_out(&paint(load, 30.0, 770.0, 0.25).0, 40).unwrap();
        let dense = runs_out(&paint(load, 30.0, 770.0, 0.10).0, 40).unwrap();
        assert!((wide - dense).abs() <= 30, "Load {load}: spacing 25 % runs out at x {wide}, 10 % at x {dense}");
    }
}

#[test]
fn load_100_never_runs_out() {
    let (alpha, amount) = paint(1.0, 30.0, 770.0, 0.25);
    assert_eq!(runs_out(&alpha, 40).filter(|&x| x < 765), None);
    assert_eq!(amount, 1.0);
}

#[test]
fn each_stroke_measures_its_own_length() {
    // With the automatic Load off, a second stroke starts from what the first left and measures
    // its supply from its own start.
    let mut s = Surface::new(PixelFormat::RGBA8);
    let mut st = MixerState::default();
    st.load([0.0, 0.0, 0.0, 1.0]);
    let m = MixerSettings { wet: 0.0, load: 0.05, mix: 0.0, flow: 1.0, ..Default::default() };
    apply_mixer_stroke(&mut s, None, &stroke(30.0, 330.0, 0.25), &m, &mut st, None, false).unwrap();
    assert_eq!(st.amount, 1.0, "300 px of a 570 px supply");
    apply_mixer_stroke(&mut s, None, &stroke(30.0, 330.0, 0.25), &m, &mut st, None, false).unwrap();
    assert_eq!(st.amount, 1.0, "the second stroke starts its own 570 px");
}

#[test]
fn a_very_long_stroke_keeps_the_amount_finite() {
    // Thousands of px past the supply the remaining share underflows to zero; the amount must not
    // turn into NaN (0 / 0).
    let (_, amount) = paint(0.01, 0.0, 20_000.0, 1.0);
    assert!(amount.is_finite() && amount >= 0.0, "{amount}");
}

#[test]
fn a_dab_deposits_the_supply_left_at_its_own_distance() {
    // A 35 px tip at spacing 1000 % lays dabs at x 30, 380 and 730. At Load 1 % the supply is 390
    // px of stroke: the dab 350 px in is solid, the one 700 px in is past it and already fading,
    // not painted with the supply left at the dab before.
    let (alpha, _) = paint(0.01, 30.0, 770.0, 10.0);
    assert!(alpha(380) >= 250, "alpha {} at x 380, inside the supply", alpha(380));
    assert!(alpha(730) < 250, "alpha {} at x 730, 700 px into a 390 px supply", alpha(730));
}

#[test]
fn the_supply_counts_the_walked_path_when_the_pointer_doubles_back() {
    // A 35 px tip at spacing 100 % lays a dab every 35 px of walked path. A pointer shuffling
    // 17.5 px forth and back puts every dab on the same centre, so the straight distance between
    // dabs is nil; the walked path still drains the 390 px supply of a Load 1 % brush.
    let walked = 800.0;
    let shuffle: Vec<StrokePoint> = (0..=(walked / 17.5) as usize).map(|i| StrokePoint::new(100.0 + if i % 2 == 0 { 0.0 } else { 17.5 }, Y, 1.0)).collect();
    let amount_of = |points: Vec<StrokePoint>| {
        let mut s = Surface::new(PixelFormat::RGBA8);
        let mut st = MixerState::default();
        st.load([0.0, 0.0, 0.0, 1.0]);
        let m = MixerSettings { wet: 0.0, load: 0.01, mix: 0.0, flow: 1.0, ..Default::default() };
        let brush = BrushSettings { size: 35.0, hardness: 0.0, spacing: 1.0, pressure_size: false, ..Default::default() };
        apply_mixer_stroke(&mut s, None, &Stroke { brush, points }, &m, &mut st, None, false).unwrap();
        st.amount
    };
    let doubled_back = amount_of(shuffle);
    let straight = amount_of(vec![StrokePoint::new(100.0, Y, 1.0), StrokePoint::new(100.0 + walked, Y, 1.0)]);
    assert!(doubled_back < 0.5, "the walked path ran the load down: {doubled_back}");
    assert!((doubled_back - straight).abs() < 0.05, "the same path length drains the same: {doubled_back} against {straight}");
}

/// The path length of the last pixel-grid step of a stroke through `points`.
fn last_step_path(points: &[(f64, f64)]) -> f64 {
    use crate::dynamics::{PathWalker, StepInput};
    let mut walker = PathWalker::new(None).pixel_grid(0.5);
    let mut last = 0.0;
    let mut out = |s: StepInput| last = s.path;
    for &(x, y) in points {
        walker.push(StrokePoint::new(x, y, 1.0), &|_| 1.0, &mut out);
    }
    walker.finish(&mut out);
    last
}

#[test]
fn the_path_does_not_depend_on_how_the_input_is_cut_into_points() {
    // A collinear point added to a straight pixel-grid stroke walks the same length, so its supply
    // is the same.
    let whole = last_step_path(&[(0.6, 0.1), (390.01, 0.1)]);
    let cut = last_step_path(&[(0.6, 0.1), (389.99, 0.1), (390.01, 0.1)]);
    assert!((whole - cut).abs() < 0.05, "{whole} against {cut}");
}

/// The reservoir amount left after the first dab a stroke delivers, whose path is `path`, with the
/// brush in `st` (loaded with black).
fn amount_after_first_dab_in(mut st: MixerState, path: f32) -> f32 {
    use crate::retouch::Region;
    use crate::{BrushContext, mixer::apply_mixer_dab};
    use photocraft_geom::Rect;
    let brush = BrushSettings { size: 35.0, hardness: 0.0, pressure_size: false, ..Default::default() };
    let mut dab = crate::dabs(&Stroke { brush: brush.clone(), points: vec![StrokePoint::new(100.0, Y, 1.0)] })[0];
    dab.path = path;
    let fp = BrushContext::new(&brush).footprint(&dab, 0);
    let surface = Surface::new(PixelFormat::RGBA8);
    let mut work = Region::read(&surface, Rect::new(0, 0, 200, 200));
    let m = MixerSettings { wet: 0.0, load: 0.01, mix: 0.0, flow: 1.0, ..Default::default() };
    apply_mixer_dab(&mut work, &fp, PixelFormat::RGBA8, None, &m, &mut st, false);
    st.amount
}

fn amount_after_first_dab(path: f32) -> f32 {
    let mut st = MixerState::default();
    st.load([0.0, 0.0, 0.0, 1.0]);
    amount_after_first_dab_in(st, path)
}

#[test]
fn the_first_delivered_dab_is_charged_for_the_path_walked_before_it() {
    // Dabs before it can go undelivered (a zero Size Fade), so the first one that is can already
    // lie far along the stroke: 600 px in, it is past a 390 px supply and deposits less.
    let at_start = amount_after_first_dab(0.0);
    let far_along = amount_after_first_dab(600.0);
    assert_eq!(at_start, 1.0, "a first dab at zero distance keeps the full supply");
    assert!(far_along < at_start, "{far_along} against {at_start}");
}

#[test]
fn the_path_of_the_last_cell_does_not_depend_on_a_split_inside_it() {
    // The last cell's centre lies past the segment's end; splitting the line inside that cell must
    // not shorten the path recorded for it.
    for end in [390.49, 390.99] {
        let whole = last_step_path(&[(0.1, 0.1), (end, 0.1)]);
        let cut = last_step_path(&[(0.1, 0.1), (390.01, 0.1), (end, 0.1)]);
        assert!((whole - cut).abs() < 0.05, "end {end}: {whole} against {cut}");
    }
}

#[test]
fn a_later_strokes_first_dab_is_charged_for_its_path_like_a_first_ones() {
    // The session keeps the mixer state between strokes. After a stroke whose dabs were numbered
    // higher, the next stroke's first delivered dab, far along its path, still counts that path.
    let black = [0.0, 0.0, 0.0, 1.0];
    let mut st = MixerState::default();
    st.begin_stroke(black);
    let m = MixerSettings { wet: 0.0, load: 0.01, mix: 0.0, flow: 1.0, ..Default::default() };
    apply_mixer_stroke(&mut Surface::new(PixelFormat::RGBA8), None, &stroke(30.0, 770.0, 0.25), &m, &mut st, None, false).unwrap();
    st.end_stroke(black, false, true);
    st.begin_stroke(black);
    let after_first = amount_after_first_dab(600.0);
    assert!(after_first < 1.0);
    assert_eq!(amount_after_first_dab_in(st, 600.0), after_first, "a later stroke's first dab");
}
