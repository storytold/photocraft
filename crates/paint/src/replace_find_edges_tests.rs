//! #33286: Find Edges fades with the colour distance and stops at sharp steps inside the Tolerance.
//! Expected values are the reference application's, one click with a 100 px hard round tip.

use crate::replace::{Limits, ReplaceSettings, apply_color_replacement};
use crate::{BrushSettings, Stroke, StrokePoint};
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba};

const RED: [f32; 3] = [220.0, 30.0, 30.0];

fn fill(s: &mut Surface, x0: i32, x1: i32, c: [f32; 3]) {
    let fmt = PixelFormat::RGBA8;
    s.fill_rect(Rect::new(x0, 0, x1, 120), &from_rgba(&fmt, [c[0] / 255.0, c[1] / 255.0, c[2] / 255.0, 1.0]));
}

fn click(mut s: Surface, x: f64) -> impl Fn(i32) -> [f32; 3] {
    let stroke = Stroke {
        brush: BrushSettings { size: 100.0, hardness: 1.0, spacing: 0.25, pressure_size: false, ..Default::default() },
        points: vec![StrokePoint::new(x, 60.0, 1.0)],
    };
    let rs = ReplaceSettings { limits: Limits::FindEdges, tolerance: 0.3, color: [0.0, 0.0, 1.0, 1.0], ..Default::default() };
    apply_color_replacement(&mut s, &stroke, &rs, None, false).expect("the stroke fits");
    move |x| {
        let c = s.rgba(x, 60);
        [c[0], c[1], c[2]].map(|v| (v * 255.0).round())
    }
}

fn assert_near(got: [f32; 3], want: [f32; 3], within: f32, what: &str) {
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= within), "{what}: {got:?}, expected {want:?}");
}

#[test]
fn find_edges_fades_along_a_ramp() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    fill(&mut s, 200, 300, RED);
    for x in 300..500 {
        let t = (x - 300) as f32 / 199.0;
        fill(&mut s, x, x + 1, [220.0 + 35.0 * t, 30.0 + 225.0 * t, 30.0 + 225.0 * t].map(f32::round));
    }
    let px = click(s, 320.0);
    for (x, want) in [
        (285, [98.0, 59.0, 209.0]),
        (326, [94.0, 91.0, 252.0]),
        (338, [128.0, 97.0, 218.0]),
        (350, [162.0, 104.0, 187.0]),
        (362, [189.0, 111.0, 163.0]),
        (368, [201.0, 114.0, 152.0]),
    ] {
        assert_near(px(x), want, 8.0, &format!("x {x}"));
    }
}

#[test]
fn a_step_inside_the_tolerance_stops_or_weakens_find_edges() {
    // (red of the 4 px line, the reference on the line at x 150, behind it at x 162).
    for (line, on, behind) in [
        (160.0, [160.0, 30.0, 30.0], RED),
        (190.0, [162.0, 36.0, 78.0], RED),
        (200.0, [129.0, 46.0, 146.0], [189.0, 37.0, 75.0]),
        (210.0, [91.0, 58.0, 214.0], [119.0, 54.0, 178.0]),
    ] {
        let mut s = Surface::new(PixelFormat::RGBA8);
        fill(&mut s, 0, 300, RED);
        fill(&mut s, 148, 152, [line, 30.0, 30.0]);
        let from_the_right = click(s.clone(), 180.0);
        assert_near(from_the_right(138), behind, if behind == RED { 0.0 } else { 12.0 }, &format!("left of the line {line}"));
        let px = click(s, 120.0);
        assert_near(px(120), [67.0, 67.0, 255.0], 2.0, "under the pointer");
        assert_near(px(150), on, if on[0] == line { 0.0 } else { 12.0 }, &format!("on the line {line}"));
        assert_near(px(162), behind, if behind == RED { 0.0 } else { 12.0 }, &format!("behind the line {line}"));
    }
}

#[test]
fn an_edge_softened_over_one_pixel_stops_it_and_grain_does_not() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    for x in 0..200 {
        // Grain of up to 4 levels from pixel to pixel, up and down.
        fill(&mut s, x, x + 1, [220.0 - [0.0, 4.0, 1.0, 5.0, 2.0][x as usize % 5], 30.0, 30.0]);
    }
    for (x, r) in [(147, 205.0), (148, 190.0), (149, 190.0), (150, 190.0), (151, 190.0), (152, 205.0)] {
        fill(&mut s, x, x + 1, [r, 30.0, 30.0]);
    }
    let px = click(s, 120.0);
    assert!(px(80)[2] > 240.0, "grain is no edge: {:?}", px(80));
    assert!(px(162)[2] < 100.0, "behind the softened line: {:?}", px(162));
}
