//! Image › Mode › Bitmap, Halftone Screen (#28982): where the dots sit, how they grow and where
//! they join, against the reference application's measurements at 0°, 72 ppi and 4.5 lines/inch
//! (a 16 x 16 pixel cell whose first cell starts at the image's top-left corner).

use super::*;

const SHAPES: [HalftoneShape; 6] =
    [HalftoneShape::Round, HalftoneShape::Ellipse, HalftoneShape::Line, HalftoneShape::Square, HalftoneShape::Diamond, HalftoneShape::Cross];

/// The measured screen: 72 ppi / 4.5 lines per inch, 0°.
fn measured(shape: HalftoneShape) -> BitmapMethod {
    BitmapMethod::Halftone { cell: 72.0 / 4.5, angle: 0.0, shape }
}

/// A flat 8-bit grey `g` converted with `method`, `w` x `h`.
fn flat(method: BitmapMethod, g: u8, w: usize, h: usize) -> Vec<f32> {
    let mut gray = vec![g as f32 / 255.0; w * h];
    to_bitmap(&mut gray, w, method);
    gray
}

fn white(out: &[f32], w: usize, x: usize, y: usize) -> bool {
    out[y * w + x] == 1.0
}

/// White pixels in the 16 x 16 cell whose top-left pixel is (`cx`, `cy`).
fn cell_white(out: &[f32], w: usize, cx: usize, cy: usize) -> usize {
    (cy..cy + 16).flat_map(|y| (cx..cx + 16).map(move |x| (x, y))).filter(|&(x, y)| white(out, w, x, y)).count()
}

/// The largest 4-connected area of pixels equal to `colour`.
fn largest_area(out: &[f32], w: usize, h: usize, colour: f32) -> usize {
    let mut seen = vec![false; w * h];
    let mut largest = 0;
    for start in 0..w * h {
        if seen[start] || out[start] != colour {
            continue;
        }
        seen[start] = true;
        let (mut stack, mut area) = (vec![start], 0);
        while let Some(i) = stack.pop() {
            area += 1;
            let (x, y) = (i % w, i / w);
            let next = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)];
            for j in next.into_iter().flatten() {
                if !seen[j] && out[j] == colour {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        largest = largest.max(area);
    }
    largest
}

/// The first grey at which white crosses the cell edge left-right and top-bottom: a pixel pair
/// on either side of the edge between two cells is white in the same row (column).
fn joins(shape: HalftoneShape) -> (u32, u32) {
    let (mut lr, mut tb) = (None, None);
    for g in 0..=255u8 {
        let out = flat(measured(shape), g, 32, 32);
        if lr.is_none() && (0..32).any(|y| white(&out, 32, 15, y) && white(&out, 32, 16, y)) {
            lr = Some(g as u32);
        }
        if tb.is_none() && (0..32).any(|x| white(&out, 32, x, 15) && white(&out, 32, x, 16)) {
            tb = Some(g as u32);
        }
    }
    (lr.unwrap_or(256), tb.unwrap_or(256))
}

#[test]
fn first_white_pixels_sit_at_the_cell_centre() {
    // Measured: white grows from the centre of the cell for Round, Diamond and Ellipse.
    for shape in [HalftoneShape::Round, HalftoneShape::Diamond, HalftoneShape::Ellipse] {
        let first = (1..=255u8).find(|g| flat(measured(shape), *g, 32, 32).contains(&1.0)).unwrap();
        let out = flat(measured(shape), first, 32, 32);
        for (i, _) in out.iter().enumerate().filter(|(_, v)| **v == 1.0) {
            let (x, y) = (i % 32 % 16, i / 32 % 16);
            assert!((7..=8).contains(&x) && (7..=8).contains(&y), "{shape:?}: grey {first} whitens ({x}, {y}) of the cell first");
        }
    }
}

#[test]
fn white_count_tracks_the_grey_and_never_falls() {
    // Measured: the same white count per 256-pixel cell for all six shapes.
    let reference = [(32u8, 32usize), (64, 64), (128, 129), (192, 193), (224, 225)];
    for shape in SHAPES {
        let mut last = 0;
        for g in 0..=255u8 {
            let out = flat(measured(shape), g, 48, 48);
            let n = cell_white(&out, 48, 16, 16);
            assert!(n >= last, "{shape:?}: grey {g} has {n} white pixels, grey {} had {last}", g - 1);
            last = n;
            if let Some(&(_, want)) = reference.iter().find(|(r, _)| *r == g) {
                assert!(n.abs_diff(want) <= 2, "{shape:?}: grey {g} has {n} white pixels, the reference {want}");
            }
        }
        assert_eq!(last, 256, "{shape:?}: white is solid");
    }
}

#[test]
fn round_has_separate_white_dots_in_the_shadows_and_black_dots_in_the_highlights() {
    let (w, h) = (64, 64);
    let shadows = flat(measured(HalftoneShape::Round), 32, w, h);
    // A white dot at every cell centre, black at every cell corner, no white path between cells.
    for (cx, cy) in [(0, 0), (16, 16), (32, 48)] {
        assert!(white(&shadows, w, cx + 7, cy + 7) && white(&shadows, w, cx + 8, cy + 8), "the dot sits at the cell centre");
        assert!(!white(&shadows, w, cx, cy) && !white(&shadows, w, cx + 15, cy + 15), "the cell corner stays black");
    }
    assert!(largest_area(&shadows, w, h, 1.0) <= 40, "white dots stay separate in the shadows");

    let highlights = flat(measured(HalftoneShape::Round), 224, w, h);
    // The black dots sit at the cell corners and leave the cell's middle lines white.
    for (cx, cy) in [(0, 0), (16, 16), (32, 48)] {
        assert!(!white(&highlights, w, cx, cy) && !white(&highlights, w, cx + 15, cy + 15), "a black dot sits at the cell corner");
        assert!((0..16).all(|t| white(&highlights, w, cx + t, cy + 7) && white(&highlights, w, cx + 7, cy + t)), "the cell's middle lines are white");
    }
    assert!(largest_area(&highlights, w, h, 0.0) <= 40, "black dots stay separate in the highlights");
}

#[test]
fn round_ellipse_and_diamond_join_where_the_reference_does() {
    // Measured: Round joins all round at about grey 141, Diamond left-right at about 108 and
    // top-bottom at about 148, Ellipse left-right at about 100 and top-bottom at about 162.
    let (round_lr, round_tb) = joins(HalftoneShape::Round);
    let (diamond_lr, diamond_tb) = joins(HalftoneShape::Diamond);
    let (ellipse_lr, ellipse_tb) = joins(HalftoneShape::Ellipse);
    let got = [(round_lr, round_tb), (diamond_lr, diamond_tb), (ellipse_lr, ellipse_tb)];
    assert!(ellipse_lr < ellipse_tb && diamond_lr < diamond_tb, "Ellipse and Diamond join left-right first: {got:?}");
    assert!(round_lr.abs_diff(round_tb) <= 2, "Round joins on all sides together: {got:?}");
    for (have, want) in [(round_lr, 141), (round_tb, 141), (diamond_lr, 108), (diamond_tb, 148), (ellipse_lr, 100), (ellipse_tb, 162)] {
        assert!(have.abs_diff(want) <= 6, "joins at {got:?}, the reference at about 141/141, 108/148, 100/162");
    }
}

#[test]
fn square_is_a_white_cross_and_cross_a_white_block() {
    let (w, h) = (64, 64);
    // Square at grey 32: a thin white cross that already reaches the neighbouring cells.
    let square = flat(measured(HalftoneShape::Square), 32, w, h);
    assert!((0..h).any(|y| (0..w).all(|x| white(&square, w, x, y))), "a white row runs through every cell");
    assert!((0..w).any(|x| (0..h).all(|y| white(&square, w, x, y))), "a white column runs through every cell");
    // Cross at grey 128: a separate white block in each cell, black along the cell edges.
    let cross = flat(measured(HalftoneShape::Cross), 128, w, h);
    assert!(white(&cross, w, 7, 7) && white(&cross, w, 24, 40), "the block sits at the cell centre");
    assert!((0..w).all(|t| !white(&cross, w, t, 16) && !white(&cross, w, 16, t)), "the cell edges stay black");
    assert!(largest_area(&cross, w, h, 1.0) <= 140, "the blocks stay separate");
    // Line: a horizontal white band over the full width.
    let line = flat(measured(HalftoneShape::Line), 64, w, h);
    assert!((0..w).all(|x| white(&line, w, x, 7) || white(&line, w, x, 8)), "the band runs through the cell centre");
    assert!((0..w).all(|x| !white(&line, w, x, 0) && !white(&line, w, x, 15)), "the cell edges stay black");
}

#[test]
fn the_same_input_gives_the_same_screen_in_every_band() {
    // Noisy edges need not match the reference pixel by pixel, but a band boundary shows no seam.
    let (w, h) = (40, 75);
    let gray: Vec<f32> = (0..w * h).map(|i| ((i % w) as f32 / w as f32 * 0.6 + (i / w) as f32 / h as f32 * 0.4).fract()).collect();
    for shape in SHAPES {
        let mut whole = gray.clone();
        to_bitmap(&mut whole, w, measured(shape));
        let mut again = gray.clone();
        to_bitmap(&mut again, w, measured(shape));
        assert_eq!(whole, again, "{shape:?}");
        for rows in [&[1usize][..], &[7, 13, 30], &[17, 58]] {
            let mut strips = BitmapStrips::new(w, measured(shape));
            let mut out = Vec::new();
            let mut y = 0;
            for &n in rows.iter().cycle() {
                if y >= h {
                    break;
                }
                let n = n.min(h - y);
                let mut part = gray[y * w..(y + n) * w].to_vec();
                strips.convert(&mut part);
                out.extend(part);
                y += n;
            }
            assert_eq!(out, whole, "{shape:?} in strips of {rows:?}");
        }
    }
}

#[test]
fn quarter_turns_turn_the_measured_screen() {
    // Not measured, but a whole-pixel cell at 90°, 180° or 270° is the 0° screen turned: the same
    // white count per cell, and Line's bands stand upright at 90° and 270°.
    for angle in [90.0f32, 180.0, 270.0, -90.0] {
        for shape in SHAPES {
            let method = BitmapMethod::Halftone { cell: 16.0, angle, shape };
            for (g, want) in [(32u8, 32usize), (64, 64), (128, 129), (192, 193), (224, 225)] {
                let n = cell_white(&flat(method, g, 48, 48), 48, 16, 16);
                assert!(n.abs_diff(want) <= 2, "{shape:?} at {angle}°: grey {g} has {n} white pixels, not about {want}");
            }
        }
        let line = flat(BitmapMethod::Halftone { cell: 16.0, angle, shape: HalftoneShape::Line }, 64, 48, 48);
        let column = |x: usize| (0..48).all(|y| white(&line, 48, x, y));
        if angle == 180.0 {
            assert!((0..48).all(|x| !column(x)), "Line stays horizontal at 180°");
        } else {
            assert!((0..48).any(column), "Line stands upright at {angle}°");
        }
    }
}

// The rest passes before and after #28982: what the issue keeps as it is.

#[test]
fn pure_white_and_black_stay_solid() {
    for shape in SHAPES {
        for method in [measured(shape), BitmapMethod::Halftone { cell: 7.3, angle: 45.0, shape }, BitmapMethod::Halftone { cell: 2.0, angle: -30.0, shape }] {
            for level in [0u8, 255] {
                let out = flat(method, level, 50, 41);
                assert!(out.iter().all(|v| *v == level as f32 / 255.0), "{method:?} at {level}");
            }
        }
    }
}

#[test]
fn the_screen_repeats_every_cell_at_zero_degrees() {
    // Cell size is output resolution / frequency.
    for shape in SHAPES {
        for cell in [16.0f32, 10.0, 6.0] {
            let n = cell as usize;
            let method = BitmapMethod::Halftone { cell, angle: 0.0, shape };
            for g in [40u8, 100, 160, 220] {
                let (w, h) = (3 * n + 5, 2 * n + 3);
                let out = flat(method, g, w, h);
                for y in 0..h - n {
                    for x in 0..w - n {
                        assert_eq!(out[y * w + x], out[y * w + x + n], "{shape:?} cell {cell} grey {g} at ({x}, {y})");
                        assert_eq!(out[y * w + x], out[(y + n) * w + x], "{shape:?} cell {cell} grey {g} at ({x}, {y})");
                    }
                }
            }
        }
    }
}

#[test]
fn a_positive_angle_turns_the_screen_clockwise() {
    // Line's bands run along the screen's rows: at +30° they fall to the right on screen.
    let (w, h) = (96, 96);
    let out = flat(BitmapMethod::Halftone { cell: 8.0, angle: 30.0, shape: HalftoneShape::Line }, 128, w, h);
    let agree = |dx: usize, dy: isize| {
        let mut same = 0;
        for y in 20..70usize {
            for x in 10..80 {
                let y2 = (y as isize + dy) as usize;
                same += usize::from(out[y * w + x] == out[y2 * w + x + dx]);
            }
        }
        same
    };
    let (down, up) = (agree(17, 10), agree(17, -10));
    assert!(down * 4 > up * 5, "along +30°: {down} equal pixels, along -30°: {up}");
}

#[test]
fn screens_the_issue_did_not_measure_still_track_the_tone() {
    // Cells that are not a whole number of pixels, and angles other than 0°.
    for shape in SHAPES {
        for (cell, angle) in [(5.5f32, 30.0f32), (7.3, 45.0), (16.0, 45.0), (9.0, 60.0), (2.0, 45.0), (12.5, -15.0)] {
            let method = BitmapMethod::Halftone { cell, angle, shape };
            for g in [64u8, 128, 192] {
                let out = flat(method, g, 120, 120);
                let mean = out.iter().sum::<f32>() / out.len() as f32;
                assert!((mean - g as f32 / 255.0).abs() < 0.12, "{method:?} at grey {g}: mean {mean}");
            }
        }
    }
}

/// FNV-1a over a 0/1 plane.
fn fnv(out: &[f32]) -> u64 {
    out.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| (h ^ u64::from(*v == 1.0)).wrapping_mul(0x0100_0000_01b3))
}

#[test]
fn the_other_bitmap_methods_are_unchanged() {
    // 50% Threshold, Pattern Dither and Diffusion Dither (plain and grainy) on a gradient: the
    // planes hash as they did before the halftone change.
    let (w, h) = (61, 37);
    let gray: Vec<f32> = (0..w * h).map(|i| ((i % w) as f32 / w as f32 * 0.8 + (i / w) as f32 / h as f32 * 0.2).fract()).collect();
    let mut got = Vec::new();
    for method in [BitmapMethod::Threshold, BitmapMethod::Pattern, BitmapMethod::Diffusion, BitmapMethod::GrainDiffusion] {
        let mut out = gray.clone();
        to_bitmap(&mut out, w, method);
        got.push(fnv(&out));
    }
    assert_eq!(got, [0x1193_47a7_a0a8_92ad, 0x8dc2_81ef_440c_db21, 0xa8a5_7173_d5cb_76da, 0x2407_8ba2_8ee7_6f67], "{got:x?}");
}

#[test]
fn mirror_pixels_whiten_upper_and_left_first_in_a_cell_that_is_not_a_power_of_two() {
    // A 10 px cell: the position of a pixel and of its mirror image must be exactly opposite, so
    // the tie between them goes to the upper (left) one, as in the 16 px cell.
    let n = 10;
    let line = cell_thresholds(HalftoneShape::Line, n, 0);
    for x in 0..n {
        assert!(line[x] < line[(n - 1) * n + x], "Line: ({x}, 0) whitens at {}, ({x}, 9) at {}", line[x], line[(n - 1) * n + x]);
    }
    let cross = cell_thresholds(HalftoneShape::Cross, n, 0);
    for y in 1..n - 1 {
        assert!(cross[y * n] < cross[y * n + n - 1], "Cross: (0, {y}) whitens at {}, (9, {y}) at {}", cross[y * n], cross[y * n + n - 1]);
    }
    // On the image: a 10 px Line screen at a light grey, where only part of the outer rows is
    // white, has more white in the top row of a cell than in its bottom row.
    let out = flat(BitmapMethod::Halftone { cell: 10.0, angle: 0.0, shape: HalftoneShape::Line }, 235, 20, 20);
    let row = |y: usize| (0..10).filter(|&x| white(&out, 20, x, y)).count();
    assert!(row(0) > row(9), "top row {} white pixels, bottom row {}", row(0), row(9));
}

#[test]
fn a_frequency_above_the_output_resolution_stays_on_the_sampled_screen() {
    // The command passes resolution / frequency unclamped: a cell under 2 px (72 ppi at 144 lpi
    // is 0.5 px) is drawn on the sampled 2 px screen, as before, even at 0° and quarter turns.
    for (cell, angle) in [(0.5f32, 0.0f32), (1.0, 0.0), (1.0, 90.0), (1.5, 180.0)] {
        let strips = BitmapStrips::new(8, BitmapMethod::Halftone { cell, angle, shape: HalftoneShape::Round });
        assert!(matches!(strips.kind, StripKind::Halftone { cell: c, .. } if c == 2.0), "cell {cell} at {angle}° takes the per-pixel matrix");
    }
    // A whole 2 px cell keeps the matrix.
    let strips = BitmapStrips::new(8, BitmapMethod::Halftone { cell: 2.0, angle: 0.0, shape: HalftoneShape::Round });
    assert!(matches!(strips.kind, StripKind::HalftoneCell { n: 2, .. }), "a 2 px cell at 0° uses the matrix");
}

/// Only a whole-pixel cell gets the matrix that repeats every `n` pixels: a cell a hair over 2 px (144 ppi at 71.9975
/// lines/inch) stays on the sampled screen at its own pitch. A cell that is whole but for the rounding of the division
/// (300 ppi at 2.4 lines/inch, 125 px) still gets the matrix (review on #34408).
#[test]
fn only_whole_pixel_cells_get_the_matrix() {
    let matrix = |cell: f32| {
        matches!(BitmapStrips::new(8, BitmapMethod::Halftone { cell, angle: 0.0, shape: HalftoneShape::Round }).kind, StripKind::HalftoneCell { .. })
    };
    let fractional = 144.0_f32 / 71.9975_f64 as f32;
    assert!(fractional > 2.0 && fractional < 2.001, "{fractional}");
    assert!(!matrix(fractional), "a cell of {fractional} px is not whole");
    let rounded = 300.0_f32 / 2.4_f64 as f32;
    assert_ne!(rounded, 125.0, "the division rounds");
    assert!(matrix(rounded), "a cell of {rounded} px is 125 px but for rounding");
    assert!(matrix(2.0) && matrix(16.0) && !matrix(5.5));
}
