//! #31192: the dabs of a generated stroke follow the tip's Spacing, on a way that does not depend on it.

use super::*;

const SIZE: f32 = 21.0;

fn click(spacing: f32, style: Style, seed: u32) -> Vec<Dab> {
    generate_strokes(&[[200.0, 200.0, 1.0]], Tip { size: SIZE, spacing, across: 1.0 }, 0.0, style, seed, PressureFor::default(), |_, _| Some(0.5)).unwrap().dabs
}

fn gap(a: &Dab, b: &Dab) -> f32 {
    (b.x - a.x).hypot(b.y - a.y)
}

#[test]
fn spacing_sets_the_distance_between_the_dabs() {
    for seed in 0..9 {
        let close = click(0.25, Style::LooseLong, seed);
        assert!(close.windows(2).all(|w| gap(&w[0], &w[1]) <= 0.25 * SIZE + 0.01), "seed {seed}: no gap wider than the Spacing");
        let wide = click(3.0, Style::LooseLong, seed);
        assert!(wide.len() > 1, "seed {seed}");
        for w in wide.windows(2) {
            let d = gap(&w[0], &w[1]) / SIZE;
            assert!((2.8..=3.01).contains(&d), "seed {seed}: dabs {d} tip diameters apart");
        }
        // A tip a fifth as wide as long: also separate, though closer together than the tip is long (#31944).
        let thin = Tip { size: SIZE, spacing: 3.0, across: 0.2 };
        let thin = generate_strokes(&[[200.0, 200.0, 1.0]], thin, 0.0, Style::LooseLong, seed, PressureFor::default(), |_, _| Some(0.5)).unwrap().dabs;
        assert!(thin.len() > wide.len(), "seed {seed}");
        for w in thin.windows(2) {
            let d = gap(&w[0], &w[1]) / (0.2 * SIZE);
            assert!((2.8..=3.01).contains(&d), "seed {seed}: thin dabs {d} widths apart, the last one too");
        }
    }
}

#[test]
fn a_stroke_keeps_its_length_and_way_whatever_the_spacing() {
    for style in [Style::TightShort, Style::TightLong, Style::LooseLong, Style::TightCurl] {
        for seed in 0..9 {
            let (dense, usual) = (click(0.05, style, seed), click(0.25, style, seed));
            assert!(gap(dense.last().unwrap(), usual.last().unwrap()) < 0.02 * SIZE, "{style:?}, seed {seed}: the same end");
            for dab in usual.iter().chain(&click(3.0, style, seed)) {
                let off = dense.iter().map(|d| gap(d, dab)).fold(f32::INFINITY, f32::min);
                assert!(off < 0.05 * SIZE, "{style:?}, seed {seed}: a dab {off} px off the way");
            }
        }
    }
}

/// At 100 % the dabs just touch: the stroke still runs to its end, as at a closer Spacing.
#[test]
fn touching_dabs_reach_the_end_of_the_stroke() {
    for seed in 0..9 {
        let (close, touching) = (click(0.25, Style::LooseLong, seed), click(1.0, Style::LooseLong, seed));
        let off = gap(close.last().unwrap(), touching.last().unwrap());
        assert!(off < 0.02 * SIZE, "seed {seed}: the last dab lies {off} px off the end");
    }
}

/// A long held press starts thousands of strokes: with the narrowest Spacing they still fit.
#[test]
fn a_narrow_spacing_does_not_refuse_a_long_press() {
    for size in [4.0, 300.0] {
        // Just under the distance at which a drag starts its strokes.
        let step = 0.99 * spacing_px(size, 50.0, Style::LooseLong).unwrap();
        let points: Vec<[f32; 3]> = (0..MAX_DABS).map(|i| [i as f32 * step, 0.0, 1.0]).collect();
        let made = generate_strokes(&points, Tip { size, spacing: 0.01, across: 1.0 }, 50.0, Style::LooseLong, 1, PressureFor::default(), |_, _| None).unwrap();
        assert!(made.strokes.len() > MAX_DABS * 9 / 10, "{size} px: {} strokes", made.strokes.len());
        assert!(made.dabs.len() <= MAX_GENERATED_DABS, "{size} px");
    }
}
