//! Outer corners of Select > Modify > Border. The four-pixel samples come from #26936.
use super::border;

const W: usize = 400;
const H: usize = 300;

fn band(width: f32) -> Vec<f32> {
    let mut mask = vec![0.0; W * H];
    for y in 100..200 {
        mask[y * W + 100..y * W + 300].fill(1.0);
    }
    border(&mask, W, H, width)
}

#[test]
fn the_measured_corner_is_mirrored_at_all_four_corners() {
    // x and y both run from 95 to 104. The first selected pixel was (100, 100).
    let measured = [
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 63, 63, 63, 63, 63],
        [0, 0, 0, 0, 63, 127, 127, 127, 127, 127],
        [0, 0, 0, 63, 127, 191, 191, 191, 191, 191],
        [0, 0, 63, 127, 191, 255, 255, 255, 255, 255],
        [0, 63, 127, 191, 255, 255, 255, 255, 255, 255],
        [0, 63, 127, 191, 255, 255, 191, 191, 191, 191],
        [0, 63, 127, 191, 255, 255, 191, 127, 127, 127],
        [0, 63, 127, 191, 255, 255, 191, 127, 63, 63],
        [0, 63, 127, 191, 255, 255, 191, 127, 63, 0],
    ];
    let b = band(4.0);
    for (y, row) in (95..).zip(measured) {
        for (x, want) in (95..).zip(row) {
            for y in [y, H - 1 - y] {
                for x in [x, W - 1 - x] {
                    let got = (b[y * W + x] * 255.0).round() as i32;
                    assert!((got - want).abs() <= 1, "({x},{y}) gave {got}, expected {want}");
                }
            }
        }
    }
}

#[test]
fn an_outer_diagonal_step_counts_as_two_steps_from_a_straight_edge() {
    for width in 1..=20 {
        let b = band(width as f32);
        for dx in 1..=width {
            for dy in 1..=width {
                assert_eq!(b[(100 - dy) * W + 100 - dx], b[150 * W + 100 - dx - dy], "width {width}, offset ({dx},{dy})");
            }
        }
    }
}

#[test]
fn fractional_and_wider_bands_keep_their_rounded_corners() {
    for width in [6.5, 21.0] {
        let b = band(width);
        // Offsets 3 and 4 are five pixels from the corner in a straight line.
        assert_eq!(b[96 * W + 97], b[150 * W + 95]);
    }
}
