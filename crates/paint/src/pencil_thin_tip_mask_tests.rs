//! #17759: a rotated Pencil tip squashed thinner than three pixels. The reference keeps the tip's
//! short axis at least 3 px across (its long axis stays the tip's size), so roundness 25 % at
//! angle 30 and a 5 px tip at angle 45 / roundness 50 % paint the masks below, not a thin
//! diagonal line. Only these six measured tips change: tips whose short axis is already 3 px or
//! more, and thin rotated tips that were not measured (other sizes, angles or roundness), paint
//! what they did before.
//!
//! The click lands in pixel (499, 299), left of its centre: odd tips are centred on that pixel,
//! even ones on its top-left corner. Masks are the painted pixels' bounding box, rows top to
//! bottom separated by `/`.

use photocraft_raster::Surface;

use crate::StrokePoint;
use crate::brush::BrushSettings;
use crate::render::render_stroke;

fn pencil(size: f32, angle: f32, roundness: f32, hardness: f32) -> BrushSettings {
    BrushSettings { aliased: true, hardness, size, angle, roundness, pressure_size: false, spacing: 0.25, ..Default::default() }
}

fn paint(b: &BrushSettings, points: &[StrokePoint]) -> Surface {
    let mut s = Surface::new(photocraft_color::PixelFormat::RGBA8);
    render_stroke(&mut s, b, points, None, false, 1.0);
    s
}

/// The painted pixels over `x0..x1`, `y0..y1` as a cropped mask. Panics on a pixel that is
/// painted but not fully opaque (the Pencil paints alpha 255 only).
fn mask(s: &Surface, x0: i32, x1: i32, y0: i32, y1: i32) -> String {
    let mut pix = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let a = s.rgba(x, y)[3];
            if a > 0.0 {
                assert!(a >= 1.0, "pixel ({x}, {y}) has alpha {a}");
                pix.push((x, y));
            }
        }
    }
    let Some(bx0) = pix.iter().map(|p| p.0).min() else { return String::new() };
    let bx1 = pix.iter().map(|p| p.0).max().unwrap_or(bx0);
    let by0 = pix.iter().map(|p| p.1).min().unwrap_or(0);
    let by1 = pix.iter().map(|p| p.1).max().unwrap_or(by0);
    (by0..=by1).map(|y| (bx0..=bx1).map(|x| if pix.contains(&(x, y)) { '#' } else { '.' }).collect::<String>()).collect::<Vec<_>>().join("/")
}

fn click_mask(size: f32, angle: f32, roundness: f32, hardness: f32) -> String {
    let s = paint(&pencil(size, angle, roundness, hardness), &[StrokePoint::new(499.4, 299.4, 1.0)]);
    mask(&s, 480, 520, 280, 320)
}

fn count(m: &str) -> usize {
    m.chars().filter(|&c| c == '#').count()
}

/// The reference's click masks: (size, angle, roundness, mask, painted pixels).
const REFERENCE: [(f32, f32, f32, &str, usize); 6] = [
    (4.0, 30.0, 0.25, "..#./####/####/.#..", 10),
    (5.0, 30.0, 0.25, ".####/#####/####.", 13),
    (6.0, 30.0, 0.25, "...###/.#####/#####./###...", 16),
    (7.0, 30.0, 0.25, "....##./..#####/.#####./#####../.##....", 19),
    (9.0, 30.0, 0.25, "....###/..#####/.#####./#####../###....", 21),
    (5.0, 45.0, 0.5, "...#./.####/.###./####./.#...", 13),
];

/// Masks main already painted like the reference (sizes 4 to 9 at 0/100, 45/100, 0/50 and 45/50,
/// except size 5 at 45/50), which this change keeps.
const KEPT: [(f32, f32, f32, &str); 23] = [
    (4.0, 0.0, 1.0, ".##./####/####/.##."),
    (4.0, 45.0, 1.0, ".##./####/####/.##."),
    (4.0, 0.0, 0.5, "####/####"),
    (4.0, 45.0, 0.5, "..#./.###/###./.#.."),
    (5.0, 0.0, 1.0, ".###./#####/#####/#####/.###."),
    (5.0, 45.0, 1.0, ".###./#####/#####/#####/.###."),
    (5.0, 0.0, 0.5, ".###./#####/.###."),
    (6.0, 0.0, 1.0, ".####./######/######/######/######/.####."),
    (6.0, 45.0, 1.0, ".####./######/######/######/######/.####."),
    (6.0, 0.0, 0.5, "######/######"),
    (6.0, 45.0, 0.5, ".###/####/####/###."),
    (7.0, 0.0, 1.0, "..###../.#####./#######/#######/#######/.#####./..###.."),
    (7.0, 45.0, 1.0, "..###../.#####./#######/#######/#######/.#####./..###.."),
    (7.0, 0.0, 0.5, ".#####./#######/.#####."),
    (7.0, 45.0, 0.5, "..###/.####/#####/####./###.."),
    (8.0, 0.0, 1.0, "..####../.######./########/########/########/########/.######./..####.."),
    (8.0, 45.0, 1.0, "..####../.######./########/########/########/########/.######./..####.."),
    (8.0, 0.0, 0.5, ".######./########/########/.######."),
    (8.0, 45.0, 0.5, "...###/..####/.#####/#####./####../###..."),
    (9.0, 0.0, 1.0, "..#####../.#######./#########/#########/#########/#########/#########/.#######./..#####.."),
    (9.0, 45.0, 1.0, "..#####../.#######./#########/#########/#########/#########/#########/.#######./..#####.."),
    (9.0, 0.0, 0.5, "..#####../#########/#########/#########/..#####.."),
    (9.0, 45.0, 0.5, "....###/..#####/.######/.#####./######./#####../###...."),
];

#[test]
fn thin_rotated_tips_paint_the_reference_masks() {
    for (size, angle, roundness, want, n) in REFERENCE {
        let got = click_mask(size, angle, roundness, 1.0);
        assert_eq!(got, want, "size {size} at {angle}° / {roundness}");
        assert_eq!(count(&got), n, "size {size} at {angle}° / {roundness}");
    }
}

#[test]
fn masks_that_already_matched_are_kept() {
    for (size, angle, roundness, want) in KEPT {
        assert_eq!(click_mask(size, angle, roundness, 1.0), want, "size {size} at {angle}° / {roundness}");
    }
}

#[test]
fn hardness_does_not_change_the_masks() {
    for (size, angle, roundness, want, _) in REFERENCE {
        for hardness in [0.5, 0.0] {
            assert_eq!(click_mask(size, angle, roundness, hardness), want, "size {size} at {angle}° / {roundness}, hardness {hardness}");
        }
    }
    for (size, angle, roundness, want) in KEPT {
        for hardness in [0.5, 0.0] {
            assert_eq!(click_mask(size, angle, roundness, hardness), want, "size {size} at {angle}° / {roundness}, hardness {hardness}");
        }
    }
}

#[test]
fn a_stroke_keeps_the_thin_tip_shape_along_its_length() {
    // Spacing goes by the short axis (1 px here): dabs 20 px apart, so each can be read alone.
    let b = BrushSettings { spacing: 20.0, ..pencil(4.0, 30.0, 0.25, 1.0) };
    let s = paint(&b, &[StrokePoint::new(440.4, 299.4, 1.0), StrokePoint::new(560.4, 299.4, 1.0)]);
    let mut dabs = 0;
    for x0 in (430..570).step_by(20) {
        let m = mask(&s, x0, x0 + 20, 290, 310);
        if m.is_empty() {
            continue;
        }
        assert_eq!(m, "..#./####/####/.#..", "dab in x {x0}..{}", x0 + 20);
        dabs += 1;
    }
    assert!(dabs >= 5, "only {dabs} dabs");
}

/// Thin rotated tips the reference was not measured at keep the masks main painted (the plain
/// ellipse test), also at hardness 50 and 0.
const UNMEASURED: [(f32, f32, f32, &str); 7] = [
    (8.0, 30.0, 0.25, "....##/..###./.###../##...."),
    (8.0, 30.0, 0.1, ".....#/...##./.##.../#....."),
    (5.0, 30.0, 0.1, "...##/..#../##..."),
    (10.0, 30.0, 0.25, ".......#/....####/..#####./.#####../####..../#......."),
    (5.0, 60.0, 0.25, "..#/.##/.#./##./#.."),
    (6.0, 45.0, 0.25, "...#/.##./.##./#..."),
    // Its roundness is raised to 25 % for the ellipse, which must not make it a measured tip.
    (4.0, 30.0, 0.1, ".#/#."),
];

#[test]
fn unmeasured_thin_tips_keep_the_masks_main_painted() {
    for (size, angle, roundness, want) in UNMEASURED {
        for hardness in [1.0, 0.5, 0.0] {
            assert_eq!(click_mask(size, angle, roundness, hardness), want, "size {size} at {angle}° / {roundness}, hardness {hardness}");
        }
    }
}
