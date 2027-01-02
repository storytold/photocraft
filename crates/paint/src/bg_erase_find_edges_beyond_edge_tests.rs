//! #18062: Find Edges keeps more beyond a colour edge (and noise) than Contiguous.

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba};

use crate::bg_erase::{BgEraseSettings, apply_background_eraser};
use crate::replace::{Limits, Sampling};
use crate::{BrushSettings, Stroke, StrokePoint};

fn rgb(c: [i32; 3]) -> [f32; 4] {
    [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0]
}

/// Eight 100 px colour blocks at y 300-600 as in the issue (block i is (200, 40+20·i, 40)).
fn blocks() -> Surface {
    let fmt = PixelFormat::RGBA8;
    let mut s = Surface::new(fmt);
    s.fill_rect(Rect::new(0, 0, 800, 600), &from_rgba(&fmt, rgb([255, 255, 255])));
    for i in 0..8 {
        let c = [200, 40 + 20 * i, 40];
        let x0 = i * 100;
        s.fill_rect(Rect::new(x0, 300, x0 + 100, 600), &from_rgba(&fmt, rgb(c)));
    }
    s
}

fn click(s: &mut Surface, at: (f64, f64), tol: f32, limits: Limits) {
    let stroke = Stroke {
        brush: BrushSettings { size: 40.0, hardness: 1.0, spacing: 0.25, pressure_size: false, ..Default::default() },
        points: vec![StrokePoint::new(at.0, at.1, 1.0)],
    };
    let bs = BgEraseSettings { sampling: Sampling::Continuous, limits, tolerance: tol, ..Default::default() };
    apply_background_eraser(s, &stroke, &bs, None).unwrap();
}

fn alpha(s: &Surface, x: i32, y: i32) -> i32 {
    (s.rgba(x, y)[3] * 255.0).round() as i32
}

#[test]
fn find_edges_keeps_more_past_a_low_contrast_block_edge() {
    for tol in [0.2f32, 0.5, 1.0] {
        let mut fe = blocks();
        let mut co = blocks();
        click(&mut fe, (90.0, 450.0), tol, Limits::FindEdges);
        click(&mut co, (90.0, 450.0), tol, Limits::Contiguous);
        // First column of block 1 (x 100), right after the edge: not kept more than Contiguous.
        let (f, c) = (alpha(&fe, 100, 450), alpha(&co, 100, 450));
        assert!(f <= c, "tol {tol}: edge column Find Edges {f} should stay at or below Contiguous {c}");
        // Block 1 further under the tip (x 101-105): Find Edges keeps clearly more.
        for x in 101..106 {
            let (f, c) = (alpha(&fe, x, 450), alpha(&co, x, 450));
            assert!(f >= c + 60, "tol {tol} x {x}: Find Edges {f} should keep ≥60 more than Contiguous {c}");
        }
        // Sample-side column at the edge is not erased more than Contiguous.
        assert!(alpha(&fe, 99, 450) + 5 >= alpha(&co, 99, 450), "tol {tol}: sample-side column");
    }
}

/// #33559: a 30-level step is within Tolerance 50, but a quarter of that step exceeds the noise threshold.
#[test]
fn find_edges_keeps_the_contiguous_weight_one_pixel_across_a_flat_colour_step() {
    let fmt = PixelFormat::RGBA8;
    for horizontal in [false, true] {
        let mut base = Surface::new(fmt);
        base.fill_rect(Rect::new(0, 0, 200, 200), &from_rgba(&fmt, rgb([200, 40, 40])));
        let other = if horizontal { Rect::new(0, 100, 200, 200) } else { Rect::new(100, 0, 200, 200) };
        base.fill_rect(other, &from_rgba(&fmt, rgb([200, 70, 40])));
        for (centre, first, next) in [(90.0, 100, 101), (110.0, 99, 98)] {
            let at = if horizontal { (100.0, centre) } else { (centre, 100.0) };
            let mut fe = base.clone();
            let mut co = base.clone();
            click(&mut fe, at, 0.5, Limits::FindEdges);
            click(&mut co, at, 0.5, Limits::Contiguous);
            let across = |s: &Surface, i| if horizontal { alpha(s, 100, i) } else { alpha(s, i, 100) };
            assert_eq!(across(&fe, first), across(&co, first), "first pixel across the edge from {at:?}");
            assert!(across(&fe, next) > across(&co, next), "second pixel across the edge from {at:?}");
        }
    }
}

#[test]
fn find_edges_keeps_more_beyond_a_thin_matching_line() {
    let fmt = PixelFormat::RGBA8;
    let mut base = Surface::new(fmt);
    base.fill_rect(Rect::new(0, 0, 200, 200), &from_rgba(&fmt, rgb([200, 40, 40])));
    // 2 px line under a 40 px tip clicked at (38,100), same layout as the Contiguous barrier case.
    base.fill_rect(Rect::new(50, 0, 52, 200), &from_rgba(&fmt, rgb([200, 60, 40])));
    let mut fe = base.clone();
    let mut co = base;
    click(&mut fe, (38.0, 100.0), 0.5, Limits::FindEdges);
    click(&mut co, (38.0, 100.0), 0.5, Limits::Contiguous);
    assert!(alpha(&fe, 56, 100) > alpha(&co, 56, 100), "beyond the line Find Edges keeps more");
}

#[test]
fn a_hard_red_green_edge_gives_the_same_result_in_all_three_modes() {
    let fmt = PixelFormat::RGBA8;
    let mut base = Surface::new(fmt);
    base.fill_rect(Rect::new(0, 0, 100, 200), &from_rgba(&fmt, rgb([220, 30, 30])));
    base.fill_rect(Rect::new(100, 0, 200, 200), &from_rgba(&fmt, rgb([30, 180, 60])));
    let run = |limits| {
        let mut s = base.clone();
        click(&mut s, (90.0, 100.0), 0.5, limits);
        s
    };
    let (fe, co, dis) = (run(Limits::FindEdges), run(Limits::Contiguous), run(Limits::Discontiguous));
    for y in 70..130 {
        for x in 60..130 {
            let (f, c, d) = (alpha(&fe, x, y), alpha(&co, x, y), alpha(&dis, x, y));
            assert!(f == c && c == d, "({x},{y}): Find Edges {f}, Contiguous {c}, Discontiguous {d}");
        }
    }
    // The red under the tip is erased and the green kept, so the check above compares real erasing.
    assert_eq!(alpha(&fe, 90, 100), 0);
    assert_eq!(alpha(&fe, 105, 100), 255);
}

#[test]
fn find_edges_keeps_more_on_noise() {
    let fmt = PixelFormat::RGBA8;
    let mut base = Surface::new(fmt);
    for y in 0..200 {
        for x in 0..200 {
            let n = ((x * 17 + y * 31) % 13) as f32 / 12.0;
            let g = (200.0 + (n - 0.5) * 0.05 * 255.0).clamp(0.0, 255.0) as i32;
            base.fill_rect(Rect::new(x, y, x + 1, y + 1), &from_rgba(&fmt, rgb([g, 40, 40])));
        }
    }
    let mut fe = base.clone();
    let mut co = base;
    click(&mut fe, (100.0, 100.0), 0.5, Limits::FindEdges);
    click(&mut co, (100.0, 100.0), 0.5, Limits::Contiguous);
    let (f_sum, c_sum): (i32, i32) =
        (0..200).flat_map(|y| (0..200).map(move |x| (x, y))).fold((0, 0), |(f, c), (x, y)| (f + alpha(&fe, x, y), c + alpha(&co, x, y)));
    assert!(f_sum > c_sum + 5_000, "noisy area: Find Edges keeps clearly more ({f_sum} vs {c_sum})");
}

#[test]
fn find_edges_matches_measured_tolerance_sweep_on_block_document() {
    // #19343: 800x600 block document, click at (90,450), 40 px hard tip, Sampling Continuous.
    // Measured Find Edges kept alpha on block 1 over Tolerance 20/30/50/80/100: 163/124/105/96/92.
    let cases: [(f32, i32, i32); 5] = [(0.20, 163, 90), (0.30, 124, 56), (0.50, 105, 29), (0.80, 96, 16), (1.00, 92, 12)];
    for (tol, want_fe, want_co) in cases {
        let mut fe = blocks();
        let mut co = blocks();
        click(&mut fe, (90.0, 450.0), tol, Limits::FindEdges);
        click(&mut co, (90.0, 450.0), tol, Limits::Contiguous);
        for x in 101..106 {
            let (f, c) = (alpha(&fe, x, 450), alpha(&co, x, 450));
            assert!((c - want_co).abs() <= 8, "tol {tol} x {x}: Contiguous {c}, measured {want_co}");
            assert!((f - want_fe).abs() <= 8, "tol {tol} x {x}: Find Edges {f}, measured {want_fe}");
        }
    }
}

#[test]
fn find_edges_beyond_two_pixel_line_matches_measured_amount() {
    // #19343: 2 px line of (200,60,40) inside (200,40,40) at Tolerance 50.
    // Beyond the line, Find Edges keeps ~105 (Contiguous keeps ~29).
    let fmt = PixelFormat::RGBA8;
    let mut base = Surface::new(fmt);
    base.fill_rect(Rect::new(0, 0, 200, 200), &from_rgba(&fmt, rgb([200, 40, 40])));
    base.fill_rect(Rect::new(50, 0, 52, 200), &from_rgba(&fmt, rgb([200, 60, 40])));
    let mut fe = base.clone();
    let mut co = base;
    click(&mut fe, (38.0, 100.0), 0.5, Limits::FindEdges);
    click(&mut co, (38.0, 100.0), 0.5, Limits::Contiguous);
    for x in 52..57 {
        let (f, c) = (alpha(&fe, x, 100), alpha(&co, x, 100));
        assert!((c - 29).abs() <= 6, "x {x}: Contiguous {c}, measured 29");
        assert!((f - 105).abs() <= 8, "x {x}: Find Edges {f}, measured 105");
    }
}

#[test]
fn find_edges_monochromatic_noise_keeps_measured_range() {
    // #19343: 5% monochromatic noise on (200,40,40), Tolerance 50.
    // Contiguous keeps 0-25; Find Edges keeps alpha in the 19-124 range.
    let fmt = PixelFormat::RGBA8;
    let mut base = Surface::new(fmt);
    let mut state = 0x1234_5678u32;
    for y in 0..200 {
        for x in 0..200 {
            // Deterministic pseudo-random monochromatic noise in [-13, +13] (~5% of 255).
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let u = ((state >> 16) & 0xFF) as f32 / 255.0;
            let delta = ((u - 0.5) * 26.0).round() as i32;
            let c = [200 + delta, 40 + delta, 40 + delta];
            base.fill_rect(Rect::new(x, y, x + 1, y + 1), &from_rgba(&fmt, rgb(c)));
        }
    }
    // Pin the hotspot to the base colour so noise deltas are symmetric around the sample.
    base.fill_rect(Rect::new(100, 100, 101, 101), &from_rgba(&fmt, rgb([200, 40, 40])));
    let mut fe = base.clone();
    let mut co = base;
    click(&mut fe, (100.0, 100.0), 0.5, Limits::FindEdges);
    click(&mut co, (100.0, 100.0), 0.5, Limits::Contiguous);

    let (mut fe_min, mut fe_max) = (255, 0);
    let mut co_max = 0;
    for y in 86..115 {
        for x in 86..115 {
            let dx = x - 100;
            let dy = y - 100;
            // Inside the 40 px hard tip (radius 20), away from the hotspot and tip border.
            if dx * dx + dy * dy <= 14 * 14 && dx * dx + dy * dy >= 3 * 3 {
                let (f, c) = (alpha(&fe, x, y), alpha(&co, x, y));
                fe_min = fe_min.min(f);
                fe_max = fe_max.max(f);
                co_max = co_max.max(c);
            }
        }
    }
    assert!(co_max <= 25, "Contiguous max alpha {co_max} should be <= 25");
    assert!(fe_min >= 19, "Find Edges min alpha {fe_min} should be >= 19");
    assert!(fe_max <= 124, "Find Edges max alpha {fe_max} should be <= 124");
    assert!(fe_max >= 80, "Find Edges max alpha {fe_max} should reach into the measured noise range");
}

#[test]
fn find_edges_smooth_gradient_leaves_faint_residue() {
    // #19343: a smooth gradient leaves a faint residue of alpha 0-12 where Contiguous erases to 0.
    let fmt = PixelFormat::RGBA8;
    let mut base = Surface::new(fmt);
    for x in 0..200 {
        let g = 40 + (x * 120) / 199;
        base.fill_rect(Rect::new(x, 0, x + 1, 200), &from_rgba(&fmt, rgb([200, g, 40])));
    }
    let mut fe = base.clone();
    let mut co = base;
    click(&mut fe, (50.0, 100.0), 0.5, Limits::FindEdges);
    click(&mut co, (50.0, 100.0), 0.5, Limits::Contiguous);
    for x in 36..65 {
        let (f, c) = (alpha(&fe, x, 100), alpha(&co, x, 100));
        if c == 0 {
            assert!(f <= 12, "x {x}: Find Edges {f} should stay within 0-12 residue where Contiguous is 0");
        } else {
            assert!((f - c).abs() <= 12, "x {x}: Find Edges {f} should stay close to Contiguous {c}");
        }
    }
}
