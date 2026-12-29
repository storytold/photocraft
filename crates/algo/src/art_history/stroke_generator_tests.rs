//! #18336: an Art History Brush press paints generated strokes: a burst of them over the Area
//! circle, each a run of tip dabs that follows the level lines of the source's brightness, in one
//! colour averaged from the source where it starts. The results are random, so these tests check
//! properties, never pixels.

use super::*;

const STYLES: [Style; 8] =
    [Style::TightShort, Style::TightMedium, Style::TightLong, Style::LooseMedium, Style::LooseLong, Style::Dab, Style::TightCurl, Style::LooseCurl];

fn flat(_: f32, _: f32) -> Option<f32> {
    Some(0.5)
}

/// The test gradient: R = x / 4 and G = y / 4 levels, as 8-bit values, in Rec. 601 brightness.
fn gradient(x: f32, y: f32) -> Option<f32> {
    let level = |v: f32| (v / 4.0).floor().min(255.0) / 255.0;
    Some(0.299 * level(x) + 0.587 * level(y))
}

fn click(at: [f32; 2], size: f32, area: f32, style: Style, seed: u32, light: impl Fn(f32, f32) -> Option<f32>) -> Generated {
    generate_strokes(&[[at[0], at[1], 1.0]], Tip { size, spacing: 0.25, across: 1.0 }, area, style, seed, PressureFor::default(), light).unwrap()
}

fn dabs_of<'a>(g: &'a Generated, s: &Stroke) -> &'a [Dab] {
    &g.dabs[s.first..s.first + s.len]
}

fn path_length(dabs: &[Dab]) -> f32 {
    dabs.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).sum()
}

/// Median path length of an Area 0 click's stroke over 9 clicks.
fn median_length(size: f32, style: Style) -> f32 {
    let mut v: Vec<f32> = (0..9u32)
        .map(|seed| {
            let g = click([100.0, 100.0], size, 0.0, style, seed * 7919, flat);
            path_length(dabs_of(&g, &g.strokes[0]))
        })
        .collect();
    v.sort_by(f32::total_cmp);
    v[4]
}

/// The way from a stroke's first dab to its last, in degrees modulo 180.
fn line_angle(dabs: &[Dab]) -> f32 {
    let (a, b) = (dabs[0], dabs[dabs.len() - 1]);
    (b.y - a.y).atan2(b.x - a.x).to_degrees().rem_euclid(180.0)
}

fn angle_apart(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(180.0);
    d.min(180.0 - d)
}

#[test]
fn area_zero_paints_one_stroke_from_the_click_point() {
    for style in STYLES {
        let g = click([40.0, 60.0], 10.0, 0.0, style, 3, flat);
        assert_eq!(g.strokes.len(), 1, "{style:?}: one stroke");
        let s = g.strokes[0];
        assert_eq!(s.start, [40.0, 60.0], "{style:?}: it starts at the click point");
        let dabs = dabs_of(&g, &s);
        assert_eq!([dabs[0].x, dabs[0].y], [40.0, 60.0], "{style:?}");
        if style == Style::Dab {
            assert_eq!(dabs.len(), 1, "Dab is one dab");
        } else {
            assert!(dabs.len() > 2, "{style:?} is a run of tip dabs: {}", dabs.len());
        }
    }
}

#[test]
fn stroke_length_keeps_the_style_order_and_grows_slower_than_the_tip() {
    let short = median_length(10.0, Style::TightShort);
    let medium = median_length(10.0, Style::TightMedium);
    let long = median_length(10.0, Style::TightLong);
    assert!(short < medium && medium < long, "{short} < {medium} < {long}");
    assert!((1.6..2.5).contains(&(medium / short)), "Medium about twice Short: {medium} / {short}");
    assert!((3.2..5.0).contains(&(long / short)), "Long about four times Short: {long} / {short}");
    for (loose, tight) in [(Style::LooseMedium, medium), (Style::LooseLong, long)] {
        let l = median_length(10.0, loose);
        assert!((l - tight).abs() <= 0.15 * tight, "{loose:?} {l} runs as long as its Tight Style {tight}");
    }
    for style in [Style::TightShort, Style::LooseLong, Style::TightCurl] {
        let (small, big) = (median_length(10.0, style), median_length(20.0, style));
        assert!(big > small && big < 2.0 * small, "{style:?}: doubling the tip makes it longer, less than twice: {small} -> {big}");
    }
}

#[test]
fn a_burst_starts_inside_the_area_circle_and_its_count_follows_area_against_tip() {
    let count = |size: f32, area: f32, style: Style| click([200.0, 200.0], size, area, style, 11, flat).strokes.len();
    for style in STYLES {
        let g = click([200.0, 200.0], 10.0, 100.0, style, 11, flat);
        assert!(g.strokes.iter().all(|s| (s.start[0] - 200.0).hypot(s.start[1] - 200.0) <= 50.0), "{style:?}: every start inside the circle");
        assert_eq!(g.strokes.len(), count(10.0, 100.0, Style::TightShort), "{style:?}: the count does not depend on the Style");
    }
    let (a50, a100) = (count(10.0, 50.0, Style::Dab), count(10.0, 100.0, Style::Dab));
    assert!(a50 >= 20, "a click at Area 50, tip 10 paints a few dozen strokes: {a50}");
    assert!(a100 > a50 + a50 / 2, "Area 100 paints clearly more than Area 50: {a100} vs {a50}");
    assert!(count(20.0, 100.0, Style::Dab) < a100, "a 20 px tip paints fewer than a 10 px tip");
}

/// #31200: with the default 21 px tip and Area 50 a click paints a few strokes, or one curl; a tip
/// that is small against the Area keeps its dozens.
#[test]
fn a_click_with_a_large_tip_paints_a_few_strokes_and_a_single_curl() {
    let count = |size: f32, area: f32, style: Style| click([200.0, 200.0], size, area, style, 11, flat).strokes.len();
    for style in [Style::TightShort, Style::TightMedium, Style::TightLong, Style::LooseMedium, Style::LooseLong] {
        let n = count(21.0, 50.0, style);
        assert!((2..=5).contains(&n), "{style:?}: {n} strokes");
        assert_eq!(count(21.0, 10.0, style), 1, "{style:?}: one stroke at a small Area");
    }
    for style in [Style::TightCurl, Style::LooseCurl] {
        assert_eq!(count(21.0, 50.0, style), 1, "{style:?}");
    }
    for style in STYLES {
        let (small, medium) = (count(10.0, 100.0, style), count(20.0, 100.0, style));
        assert!((60..=90).contains(&small), "{style:?}: a 10 px tip at Area 100 paints {small} strokes");
        assert!((28..=38).contains(&medium), "{style:?}: a 20 px tip at Area 100 paints {medium} strokes");
        let mut last = 0;
        for area in 0..=500u16 {
            let n = burst_count(21.0, f32::from(area), style);
            assert!(n >= last.max(1), "{style:?}: Area {area} paints {n} strokes, a smaller Area {last}");
            last = n;
        }
    }
}

#[test]
fn strokes_follow_the_level_lines_of_the_source() {
    // The level lines of the gradient run perpendicular to (0.299, 0.587).
    let level = (-0.299f32).atan2(0.587).to_degrees().rem_euclid(180.0);
    for seed in [1u32, 2, 3] {
        let g = click([500.0, 500.0], 10.0, 100.0, Style::LooseLong, seed, gradient);
        for s in &g.strokes {
            let a = line_angle(dabs_of(&g, s));
            assert!(angle_apart(a, level) <= 20.0, "seed {seed}: a stroke at {a} deg, the level lines at {level} deg");
        }
    }

    // A flat source: the directions spread over all angles.
    let g = click([500.0, 500.0], 10.0, 100.0, Style::LooseLong, 5, flat);
    let mut bins = [0usize; 4];
    for s in &g.strokes {
        bins[(line_angle(dabs_of(&g, s)) / 45.0) as usize % 4] += 1;
    }
    assert!(bins.iter().all(|&n| n > 0), "every direction occurs on a flat source: {bins:?}");

    // A sharp vertical edge in blue alone: a stroke started on it runs along it.
    let edge = |x: f32, _: f32| Some(0.5 + if x >= 300.0 { 0.114 } else { 0.0 });
    for seed in 0..9u32 {
        let g = click([300.0, 200.0], 40.0, 0.0, Style::TightShort, seed, edge);
        let d = dabs_of(&g, &g.strokes[0]);
        let span = |f: fn(&Dab) -> f32| d.iter().map(f).fold(f32::NEG_INFINITY, f32::max) - d.iter().map(f).fold(f32::INFINITY, f32::min);
        let (w, h) = (span(|d| d.x) + 40.0, span(|d| d.y) + 40.0);
        assert!(h > 1.5 * w, "seed {seed}: the stroke spans {w} x {h} px with the tip");
        assert!(span(|d| d.y) > 3.0 * span(|d| d.x), "seed {seed}: its dabs run along the edge");
    }
}

/// A `w` x `h` RGB source with `f` per pixel, a black destination of the same size, and the
/// stamp of `g` from it.
fn paint(g: &Generated, w: usize, h: usize, f: impl Fn(usize, usize) -> [f32; 3]) -> (Vec<f32>, Vec<f32>) {
    let src: Vec<f32> = (0..h).flat_map(|y| (0..w).flat_map(move |x| (0..3).map(move |c| (x, y, c)))).map(|(x, y, c)| f(x, y)[c]).collect();
    let mut dest = vec![0.0f32; w * h * 3];
    let written = stamp_strokes(
        &mut StampParams {
            dest: &mut dest,
            dest_w: w,
            dest_h: h,
            dest_origin: (0, 0),
            src: &src,
            src_w: w,
            src_h: h,
            src_origin: (0, 0),
            ch: 3,
            dabs: &g.dabs,
            hardness: 1.0,
            opacity: 1.0,
            flow: 1.0,
            tolerance: 0.0,
            tile: 64,
            selection: None,
            lock_transparent: false,
            alpha: None,
            white: None,
        },
        &g.strokes,
        &TipShape::computed(1.0, 0.0),
        None,
    )
    .unwrap();
    assert!(written > 0);
    (src, dest)
}

#[test]
fn a_stroke_is_one_colour_the_source_at_its_start() {
    let (w, h) = (256usize, 256usize);
    let level = |v: usize| (v / 4) as f32 / 255.0;
    for (style, seed) in [(Style::TightMedium, 1u32), (Style::LooseLong, 2), (Style::TightCurl, 3)] {
        let g = click([128.0, 128.0], 10.0, 0.0, style, seed, gradient);
        let (_, dest) = paint(&g, w, h, |x, y| [level(x), level(y), 0.0]);
        // The pixels well inside the stroke's dabs, where the hard tip covers them fully.
        let inner: Vec<[f32; 3]> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|&(x, y)| g.dabs.iter().any(|d| (x as f32 + 0.5 - d.x).hypot(y as f32 + 0.5 - d.y) < d.radius - 1.0))
            .map(|(x, y)| {
                let i = (y * w + x) * 3;
                [dest[i], dest[i + 1], dest[i + 2]]
            })
            .collect();
        assert!(inner.len() > 20, "{style:?}");
        let at_start = [level(128), level(128)];
        for px in &inner {
            for c in 0..2 {
                assert!((px[c] - at_start[c]).abs() <= 2.0 / 255.0, "{style:?}: {px:?} is the source at the start {at_start:?}");
            }
        }
    }
}

#[test]
fn at_a_hard_edge_the_colour_lies_between_and_moves_to_the_far_side_with_the_tip() {
    // Blue is 1 from x = 100 on; the strokes start 3 px inside the blue side.
    let (w, h) = (200usize, 200usize);
    let edge = |x: f32, _: f32| Some(if x >= 100.0 { 0.114 } else { 0.0 });
    let blue = |size: f32| {
        let g = click([103.5, 100.5], size, 0.0, Style::Dab, 1, edge);
        let (_, dest) = paint(&g, w, h, |x, _| [0.2, 0.2, if x >= 100 { 1.0 } else { 0.0 }]);
        dest[(100 * w + 103) * 3 + 2]
    };
    let (b10, b20, b40) = (blue(10.0), blue(20.0), blue(40.0));
    assert!(b10 < 1.0 && b40 > 0.0, "in between: {b10}, {b40}");
    assert!(b10 > b20 && b20 > b40, "a larger tip reads more of the far side: {b10} > {b20} > {b40}");
}

#[test]
fn the_same_press_gives_the_same_strokes() {
    let pts = [[50.0, 50.0, 1.0], [90.0, 60.0, 0.8], [130.0, 40.0, 0.6]];
    let run =
        |seed| generate_strokes(&pts, Tip { size: 12.0, spacing: 0.25, across: 1.0 }, 60.0, Style::LooseCurl, seed, PressureFor::default(), gradient).unwrap();
    assert_eq!(run(4), run(4), "replayable");
    assert_ne!(run(4), run(5), "the seed changes the strokes");
}

/// Tips beyond the measured sizes keep the slower growth, so a huge brush's strokes do not run
/// far across the canvas or past the engine's size limit.
#[test]
fn strokes_of_large_tips_grow_more_slowly_and_without_a_jump() {
    let growth = |from: f32, to: f32| stroke_length(to, Style::LooseLong).unwrap() / stroke_length(from, Style::LooseLong).unwrap();
    assert!(growth(200.0, 400.0) < 0.95 * growth(20.0, 40.0));
    let mut last = 0.0;
    for size in 1..=5000u16 {
        let len = stroke_length(f32::from(size), Style::LooseLong).unwrap();
        assert!(len > last, "a larger tip never paints a shorter stroke: {size} px");
        last = len;
    }
}

#[test]
fn tapered_strokes_fit_the_dab_budget_when_pressure_steps_shorten_the_spacing() {
    use std::cmp::Ordering;

    let tip = Tip { size: 20.0, spacing: 0.25, across: 1.0 };
    let scales = PressureFor { size: true, opacity: false };
    // The first path can still pack more strokes into the taper. The second needs full spacing.
    for (high, low, density) in [(1.125, 2.125, Ordering::Greater), (29.0, 0.015625, Ordering::Equal)] {
        let mut points = vec![[10.0, 30.0, 0.1]];
        let mut x = 10.0;
        for _ in 0..1400 {
            x += high;
            points.push([x, 30.0, 1.0]);
            x += low;
            points.push([x, 30.0, 0.1]);
        }
        let full = generate_strokes(&points, tip, 3.125, Style::Dab, 1, scales, flat).unwrap();
        let tapered = generate_tapered_strokes(&points, tip, 3.125, Style::Dab, 1, scales, flat).unwrap();
        assert!(tapered.dabs.len() <= MAX_DABS);
        assert_eq!(tapered.dabs.len().cmp(&full.dabs.len()), density);
        assert!(tapered.dabs.iter().any(|d| d.radius < tip.size / 2.0));
    }
}
