//! #18333: a lighter pen press paints smaller Art History Brush dabs.

use super::{Generated, PressureFor, RNG_SEED, StampParams, Style, Tip, TipShape, generate_strokes, place_dabs_with_pressure_for, stamp, stamp_strokes};

const SIZE_ONLY: PressureFor = PressureFor { size: true, opacity: false };

#[test]
fn a_tap_scales_its_dab_diameter_by_pressure_and_keeps_full_strength() {
    let tap = |pressure: f32| {
        let dabs = place_dabs_with_pressure_for(&[[50.5, 50.5, pressure]], 41.0, 0.0, Style::LooseLong, RNG_SEED, SIZE_ONLY).unwrap();
        assert_eq!(dabs.len(), 1);
        dabs[0]
    };
    let full = tap(1.0);
    for pressure in [0.5, 0.25, 0.1] {
        let light = tap(pressure);
        assert!((light.radius - full.radius * pressure).abs() < 1.0e-4, "pressure {pressure}: radius {} against {}", light.radius, full.radius);
        assert_eq!((light.x, light.y, light.theta), (full.x, full.y, full.theta), "pressure {pressure}: only the size changes");
        assert_eq!(light.pressure, 1.0, "pressure {pressure}: size pressure alone leaves the opacity full");
    }
}

#[test]
fn each_event_sizes_the_dabs_it_emits() {
    let ramp = [[8.5, 30.5, 0.1], [40.5, 30.5, 0.4], [72.5, 30.5, 0.7], [104.5, 30.5, 1.0]];
    let sized = place_dabs_with_pressure_for(&ramp, 12.0, 0.0, Style::Dab, RNG_SEED, SIZE_ONLY).unwrap();
    let flat = place_dabs_with_pressure_for(&ramp, 12.0, 0.0, Style::Dab, RNG_SEED, PressureFor::default()).unwrap();
    assert_eq!(sized.len(), flat.len(), "spacing stays the full tip's");
    assert!(sized.windows(2).all(|w| w[0].radius <= w[1].radius), "dabs grow along a rising press");
    assert!(sized.first().unwrap().radius < sized.last().unwrap().radius);
    for (a, b) in sized.iter().zip(&flat) {
        assert_eq!((a.x, a.y, a.theta), (b.x, b.y, b.theta), "positions and angles stay as without pressure");
        assert!(a.radius <= b.radius);
    }
}

/// The columns and rows a soft single tap at `pressure` changes, blue onto black: the mark's
/// width and its length (a tap is one dab).
fn painted_extent(pressure: f32) -> (usize, usize) {
    const SIDE: usize = 64;
    let source = [0.0, 0.0, 1.0, 1.0].repeat(SIDE * SIDE);
    let mut dest = [0.0, 0.0, 0.0, 1.0].repeat(SIDE * SIDE);
    let dabs = place_dabs_with_pressure_for(&[[32.5, 32.5, pressure]], 41.0, 0.0, Style::TightShort, RNG_SEED, SIZE_ONLY).unwrap();
    stamp(&mut StampParams {
        dest: &mut dest,
        dest_w: SIDE,
        dest_h: SIDE,
        dest_origin: (0, 0),
        src: &source,
        src_w: SIDE,
        src_h: SIDE,
        src_origin: (0, 0),
        ch: 4,
        dabs: &dabs,
        hardness: 0.0,
        opacity: 1.0,
        flow: 1.0,
        tolerance: 0.0,
        tile: 16,
        selection: None,
        lock_transparent: false,
        alpha: Some(3),
        white: None,
    })
    .unwrap();
    let painted = |x: usize, y: usize| dest[(y * SIDE + x) * 4 + 2] > 0.0;
    let columns = (0..SIDE).filter(|&x| (0..SIDE).any(|y| painted(x, y))).count();
    let rows = (0..SIDE).filter(|&y| (0..SIDE).any(|x| painted(x, y))).count();
    (columns, rows)
}

#[test]
fn a_half_press_paints_a_mark_about_half_as_wide_and_half_as_long() {
    let (full, half, light) = (painted_extent(1.0), painted_extent(0.5), painted_extent(0.1));
    for (what, full, half, light) in [("width", full.0, half.0, light.0), ("length", full.1, half.1, light.1)] {
        assert!(light < half && half < full, "{what}: {light} < {half} < {full}");
        assert!(half.abs_diff(full / 2) <= 2, "{what}: half press {half} px against full {full} px");
    }
}

/// A source that is bright left of x = `EDGE` and dark from there on: strokes started on the edge
/// run along it, so the rows they paint are their length.
const EDGE: f32 = 40.0;

/// The strokes one tap at `at` generates on the edge source.
fn tap(at: [f32; 2], pressure: f32, size: f32, area: f32, style: Style, seed: u32, scales: PressureFor) -> Generated {
    generate_strokes(&[[at[0], at[1], pressure]], Tip { size, spacing: 0.25, across: 1.0 }, area, style, seed, scales, |x, _| {
        Some(if x < EDGE { 1.0 } else { 0.114 })
    })
    .unwrap()
}

/// `g` stamped with a hard tip onto black: white left of the edge, blue right of it.
fn stamped(g: &Generated, w: usize, h: usize) -> Vec<f32> {
    let source: Vec<f32> = (0..w * h).flat_map(|i| if ((i % w) as f32) < EDGE { [1.0, 1.0, 1.0] } else { [0.0, 0.0, 1.0] }).collect();
    let mut dest = vec![0.0f32; w * h * 3];
    stamp_strokes(
        &mut StampParams {
            dest: &mut dest,
            dest_w: w,
            dest_h: h,
            dest_origin: (0, 0),
            src: &source,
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
    dest
}

/// Median over nine taps of the rows an Area 0 stroke paints along the edge with a 21 px tip.
fn stroke_rows(pressure: f32, style: Style) -> usize {
    const W: usize = 80;
    const H: usize = 560;
    let mut rows: Vec<usize> = (0..9u32)
        .map(|seed| {
            let dest = stamped(&tap([EDGE, 280.0], pressure, 21.0, 0.0, style, seed * 7919, SIZE_ONLY), W, H);
            dest.as_chunks::<{ W * 3 }>().0.iter().filter(|row| row.iter().any(|&v| v > 0.0)).count()
        })
        .collect();
    rows.sort_unstable();
    rows[4]
}

fn path_length(g: &Generated) -> f32 {
    g.dabs.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).sum()
}

/// #21963: the rows measured in the reference application for a 21 px tip.
#[test]
fn a_lighter_press_paints_as_short_a_stroke_as_measured() {
    for (style, pressure, measured) in [
        (Style::LooseLong, 1.0, 208.0f32),
        (Style::LooseLong, 0.75, 159.0),
        (Style::LooseLong, 0.5, 106.5),
        (Style::LooseLong, 0.25, 53.0),
        (Style::LooseLong, 0.1, 23.5),
        (Style::TightShort, 1.0, 60.5),
        (Style::TightShort, 0.5, 31.0),
        (Style::TightShort, 0.25, 15.0),
    ] {
        let rows = stroke_rows(pressure, style) as f32;
        // Strokes vary by up to 8 % from tap to tap.
        assert!((rows - measured).abs() <= 2.0 + 0.05 * measured, "{style:?} at {pressure}: {rows} rows, measured {measured}");
    }
}

#[test]
fn stroke_length_is_linear_in_pressure_and_not_that_of_a_smaller_tip() {
    for style in [Style::TightShort, Style::TightLong, Style::LooseLong, Style::TightCurl, Style::LooseCurl] {
        let length = |pressure: f32, size: f32| path_length(&tap([EDGE, 280.0], pressure, size, 0.0, style, 5, SIZE_ONLY));
        let full = length(1.0, 21.0);
        for pressure in [0.25f32, 0.5, 0.75] {
            let light = length(pressure, 21.0);
            assert!((light - full * pressure).abs() < 0.01 * full, "{style:?} at {pressure}: {light} against {full}");
            assert!(light < 0.97 * length(1.0, 21.0 * pressure), "{style:?} at {pressure}: shorter than a full press with a tip as wide");
        }
    }
}

#[test]
fn a_light_stroke_stays_unbroken_and_only_size_pressure_shortens_it() {
    let light = tap([EDGE, 280.0], 0.25, 21.0, 0.0, Style::LooseLong, 5, SIZE_ONLY);
    assert!(light.dabs.len() > 2);
    assert!(light.dabs.windows(2).all(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y) < 2.0 * w[0].radius), "each dab overlaps the next");

    let full = tap([EDGE, 280.0], 1.0, 21.0, 0.0, Style::LooseLong, 5, SIZE_ONLY);
    assert_eq!(tap([EDGE, 280.0], 0.25, 21.0, 0.0, Style::LooseLong, 5, PressureFor::default()), full, "size pressure off: the full stroke");
}

#[test]
fn a_light_press_keeps_the_area_circle_and_its_strokes() {
    let starts = |pressure: f32| -> Vec<[f32; 2]> {
        tap([EDGE, 280.0], pressure, 9.0, 300.0, Style::TightShort, 5, SIZE_ONLY).strokes.iter().map(|s| s.start).collect()
    };
    assert_eq!(starts(0.3), starts(1.0));
}

/// The colour a stroke takes is averaged over the pressed dab's size, not the full tip's.
#[test]
fn a_light_press_reads_less_of_the_far_side_of_an_edge() {
    // Red of a dab started 3 px inside the blue side; only the white side has red.
    let red = |pressure: f32| {
        let dest = stamped(&tap([43.5, 40.5], pressure, 41.0, 0.0, Style::Dab, 1, SIZE_ONLY), 80, 80);
        dest[(40 * 80 + 43) * 3]
    };
    let (light, half, full) = (red(0.25), red(0.5), red(1.0));
    assert!(light < half && half < full, "{light} < {half} < {full}");
}

/// A pen lifting off reports pressure 0: that event must not leave a dot behind.
#[test]
fn a_press_without_pressure_paints_nothing() {
    for style in [Style::Dab, Style::LooseLong] {
        let dest = stamped(&tap([20.5, 20.5], 0.0, 21.0, 0.0, style, 1, SIZE_ONLY), 80, 40);
        assert!(dest.iter().all(|&v| v == 0.0), "{style:?}");
    }
}
