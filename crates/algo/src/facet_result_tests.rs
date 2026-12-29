use super::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};

fn run_facet(src: &Surface, bounds: Rect, tile: i32) -> Surface {
    apply_tiled(src, &FilterParams::Facet, bounds, bounds, None, tile, Some(bounds))
}

fn fill_u8_rgb(w: i32, h: i32, depth: SampleType, alpha: bool, pixel_at: impl Fn(i32, i32) -> [u8; 4]) -> (Surface, Rect) {
    let bounds = Rect::new(0, 0, w, h);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, alpha));
    for y in 0..h {
        for x in 0..w {
            let [r, g, b, a] = pixel_at(x, y);
            let rf = f32::from(r) / 255.0;
            let gf = f32::from(g) / 255.0;
            let bf = f32::from(b) / 255.0;
            let af = f32::from(a) / 255.0;
            let rect = Rect::new(x, y, x + 1, y + 1);
            if alpha {
                s.fill_rect(rect, &[rf, gf, bf, af]);
            } else {
                s.fill_rect(rect, &[rf, gf, bf]);
            }
        }
    }
    (s, bounds)
}

fn u8_at(s: &Surface, x: i32, y: i32) -> Vec<u8> {
    s.pixel(x, y).iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect()
}

fn fill_5x5_gray_in_r(grid: [[u8; 5]; 5], depth: SampleType) -> (Surface, Rect) {
    fill_u8_rgb(5, 5, depth, false, |x, y| {
        let v = grid[y as usize][x as usize];
        [v, 0, 0, 255]
    })
}

#[test]
fn facet_preserves_gradients_except_next_to_repeated_edges() {
    for (step, edge_low, edge_high) in [(8i32, 3u8, 245u8), (2, 1, 61)] {
        for rising in [true, false] {
            for horizontal in [true, false] {
                let (w, h) = if horizontal { (32, 6) } else { (6, 32) };
                let (src, bounds) = fill_u8_rgb(w, h, SampleType::U8, false, |x, y| {
                    let i = if horizontal { x } else { y };
                    let idx = if rising { i } else { 31 - i };
                    let v = (idx * step) as u8;
                    [v, v, v, 255]
                });
                let out = run_facet(&src, bounds, 256);
                let get = |i: i32| if horizontal { u8_at(&out, i, 3)[0] } else { u8_at(&out, 3, i)[0] };
                let (want_1, want_30) = if rising { (edge_low, edge_high) } else { (edge_high, edge_low) };
                assert_eq!(get(1), want_1, "step={step} rising={rising} horiz={horizontal} at 1");
                assert_eq!(get(30), want_30, "step={step} rising={rising} horiz={horizontal} at 30");
                for i in 2..=29 {
                    let want = ((if rising { i } else { 31 - i }) * step) as u8;
                    assert_eq!(get(i), want, "step={step} rising={rising} horiz={horizontal} at {i}");
                }
            }
        }
    }
}

#[test]
fn facet_keeps_center_of_black_block_with_white_ring_and_flat_3x3_window() {
    // 5x5 tile: center 3x3 is black with a white outer ring -> center stays 0.
    let (ring, ring_bounds) = fill_5x5_gray_in_r(
        [[255, 255, 255, 255, 255], [255, 0, 0, 0, 255], [255, 0, 0, 0, 255], [255, 0, 0, 0, 255], [255, 255, 255, 255, 255]],
        SampleType::U8,
    );
    let ring_out = run_facet(&ring, ring_bounds, 256);
    assert_eq!(u8_at(&ring_out, 2, 2)[0], 0);

    // Only the window in rows 0..=2, cols 1..=3 (top-center) is flat at 50.
    let (flat, flat_bounds) =
        fill_5x5_gray_in_r([[0, 50, 50, 50, 255], [255, 50, 50, 50, 0], [0, 50, 50, 50, 255], [255, 0, 255, 0, 255], [0, 255, 0, 255, 0]], SampleType::U8);
    let flat_out = run_facet(&flat, flat_bounds, 256);
    assert_eq!(u8_at(&flat_out, 2, 2)[0], 50);
}

#[test]
fn facet_picks_by_variance_not_range_and_separates_channels() {
    // Top-left 3x3 has eight 0 and one 100 (variance ~988, mean 11); bottom-right has four 0 and five 70 (variance ~1210).
    let (var_doc, var_bounds) =
        fill_5x5_gray_in_r([[100, 0, 0, 255, 255], [0, 0, 0, 255, 255], [0, 0, 0, 70, 70], [255, 255, 70, 70, 0], [255, 255, 70, 0, 0]], SampleType::U8);
    let var_out = run_facet(&var_doc, var_bounds, 256);
    assert_eq!(u8_at(&var_out, 2, 2)[0], 11);

    // Channels are separate: red flat at 100 in top-left, green flat at 100 in top-right, blue 0 everywhere.
    let (sep_doc, sep_bounds) = fill_u8_rgb(5, 5, SampleType::U8, false, |x, y| {
        let r = if x < 3 && y < 3 {
            100
        } else if (x + y) % 2 == 0 {
            255
        } else {
            0
        };
        let g = if x >= 2 && y < 3 {
            100
        } else if (x + y) % 2 == 0 {
            255
        } else {
            0
        };
        [r, g, 0, 255]
    });
    let sep_out = run_facet(&sep_doc, sep_bounds, 256);
    assert_eq!(u8_at(&sep_out, 2, 2), vec![100, 100, 0]);
}

#[test]
fn facet_breaks_ties_centered_first_else_reading_order_across_depths() {
    let cases: [([[u8; 5]; 5], u8, &str); 4] = [
        (
            [[7, 7, 100, 193, 193], [7, 7, 100, 193, 193], [7, 7, 100, 193, 193], [255, 0, 255, 0, 255], [255, 0, 255, 0, 255]],
            162,
            "top-left (38) vs top-right (162)",
        ),
        (
            [[7, 7, 7, 255, 255], [7, 7, 7, 0, 0], [100, 100, 100, 255, 255], [193, 193, 193, 0, 0], [193, 193, 193, 255, 255]],
            162,
            "top-left (38) vs bottom-left (162)",
        ),
        (
            [[0, 255, 0, 11, 0], [255, 0, 11, 0, 11], [200, 189, 100, 11, 0], [189, 200, 189, 0, 255], [200, 189, 200, 255, 0]],
            184,
            "top-right (16) vs bottom-left (184)",
        ),
        (
            [[9, 8, 8, 255, 0], [8, 100, 100, 192, 0], [8, 100, 100, 192, 255], [255, 191, 192, 192, 0], [0, 255, 0, 255, 0]],
            151,
            "top-left (49) vs centered (151)",
        ),
    ];

    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for (grid, want, label) in cases {
            let (src, bounds) = fill_5x5_gray_in_r(grid, depth);
            let out = run_facet(&src, bounds, 256);
            assert_eq!(u8_at(&out, 2, 2)[0], want, "{label} at {depth:?}");
        }
    }
}

#[test]
fn facet_keeps_dots_squares_hard_steps_and_independent_alpha() {
    // Lone 255 on black -> 28 and neighbours stay 0; 2x2 white -> 28; 4x4 white -> 255; hard step preserved.
    let (lone, lone_bounds) = fill_u8_rgb(9, 9, SampleType::U8, false, |x, y| {
        let v = if x == 4 && y == 4 { 255 } else { 0 };
        [v, v, v, 255]
    });
    let lone_out = run_facet(&lone, lone_bounds, 256);
    assert_eq!(u8_at(&lone_out, 4, 4)[0], 28);
    for dy in -2..=2 {
        for dx in -2..=2 {
            if dx != 0 || dy != 0 {
                assert_eq!(u8_at(&lone_out, 4 + dx, 4 + dy)[0], 0, "neighbour ({dx},{dy})");
            }
        }
    }

    let (sq2, sq2_bounds) = fill_u8_rgb(10, 10, SampleType::U8, false, |x, y| {
        let v = if (4..6).contains(&x) && (4..6).contains(&y) { 255 } else { 0 };
        [v, v, v, 255]
    });
    let sq2_out = run_facet(&sq2, sq2_bounds, 256);
    for y in 4..6 {
        for x in 4..6 {
            assert_eq!(u8_at(&sq2_out, x, y)[0], 28, "2x2 at ({x},{y})");
        }
    }

    let (sq4, sq4_bounds) = fill_u8_rgb(12, 12, SampleType::U8, false, |x, y| {
        let v = if (4..8).contains(&x) && (4..8).contains(&y) { 255 } else { 0 };
        [v, v, v, 255]
    });
    let sq4_out = run_facet(&sq4, sq4_bounds, 256);
    for y in 4..8 {
        for x in 4..8 {
            assert_eq!(u8_at(&sq4_out, x, y)[0], 255, "4x4 at ({x},{y})");
        }
    }

    // Opaque red block next to empty pixels keeps its colour and alpha on both sides.
    let (alpha_doc, alpha_bounds) = fill_u8_rgb(12, 8, SampleType::U8, true, |x, _y| if x < 6 { [255, 0, 0, 255] } else { [0, 0, 0, 0] });
    let alpha_out = run_facet(&alpha_doc, alpha_bounds, 256);
    assert_eq!(u8_at(&alpha_out, 5, 4), vec![255, 0, 0, 255]);
    assert_eq!(u8_at(&alpha_out, 6, 4), vec![0, 0, 0, 0]);

    // Alpha as a 4th channel chooses its own window independently of colour.
    let (alpha_ind, alpha_ind_bounds) = fill_u8_rgb(5, 5, SampleType::U8, true, |x, y| {
        let r = if x < 3 && y < 3 {
            200
        } else if (x + y) % 2 == 0 {
            255
        } else {
            0
        };
        let a = if x >= 2 && y < 3 {
            100
        } else if (x + y) % 2 == 0 {
            255
        } else {
            0
        };
        [r, 0, 0, a]
    });
    let alpha_ind_out = run_facet(&alpha_ind, alpha_ind_bounds, 256);
    assert_eq!(u8_at(&alpha_ind_out, 2, 2), vec![200, 0, 0, 100]);
}

#[test]
fn facet_fast_direct_and_tiled_paths_match() {
    let (src, bounds) = fill_u8_rgb(17, 13, SampleType::U8, true, |x, y| {
        [((x * 13 + y * 5) % 256) as u8, ((x * 7 + y * 19) % 256) as u8, ((x * 3 + y * 11) % 256) as u8, if x > 8 { 255 } else { 128 }]
    });
    let whole = run_facet(&src, bounds, 256);
    let tiled_1 = run_facet(&src, bounds, 1);
    let tiled_5 = run_facet(&src, bounds, 5);
    assert_eq!(whole.read_region(bounds), tiled_1.read_region(bounds));
    assert_eq!(whole.read_region(bounds), tiled_5.read_region(bounds));

    // Direct path (when src halo < 2) matches fast path (both read zero outside bounds).
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    let full_img = Image::read(&src, bounds.inflate(3));
    let partial_img = Image::read(&src, bounds);
    let fast_raw = pixelate::facet(&full_img, bounds, &ctx);
    let direct_raw = pixelate::facet(&partial_img, bounds, &ctx);
    assert_eq!(fast_raw, direct_raw);
}

#[test]
fn facet_keeps_a_smooth_ramp_whose_samples_round_differently_in_f32() {
    // Every window across the ramp has the same variance in the source values, but the f32
    // samples (value / 255) round so that the windows' computed variances differ by a few 1e-6.
    for base in [124u8, 126, 62, 28, 190] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for rising in [true, false] {
                for horizontal in [true, false] {
                    let (src, bounds) = fill_5x5_gray_in_r(
                        std::array::from_fn(|y| {
                            std::array::from_fn(|x| {
                                let i = if horizontal { x } else { y };
                                let i = if rising { i } else { 4 - i };
                                base + 2 * i as u8
                            })
                        }),
                        depth,
                    );
                    let out = run_facet(&src, bounds, 256);
                    assert_eq!(u8_at(&out, 2, 2)[0], base + 4, "base={base} {depth:?} rising={rising} horiz={horizontal}");
                }
            }
        }
    }
}
