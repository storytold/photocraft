//! The 8-bit Threshold split on colours whose luminosity is a rounding tie (#26664).

use photocraft_color::SampleType;

use super::threshold_white;

fn white(c: [u8; 3], level: u16) -> bool {
    threshold_white(c.map(|v| f32::from(v) / 255.0), f32::from(level) / 255.0, Some(SampleType::U8))
}

#[test]
fn measured_tie_colours_split_where_the_reference_does() {
    for (c, level) in [([0, 50, 0], 30), ([128, 128, 128], 128), ([0, 0, 50], 5), ([200, 50, 50], 95), ([50, 200, 50], 139), ([255, 128, 0], 152)] {
        assert!(white(c, level), "{c:?} is white at {level}");
        assert!(!white(c, level + 1), "{c:?} is black at {}", level + 1);
    }
}

/// The issue's measured ramps: at every level, the first white x of each row.
#[test]
fn the_measured_ramps_turn_white_at_the_integer_luminance() {
    let rows: [fn(u8) -> [u8; 3]; 8] =
        [|x| [x, x, x], |x| [x, 0, 0], |x| [0, x, 0], |x| [0, 0, x], |x| [x, 100, 0], |x| [0, x, 200], |x| [x, 0, 77], |x| [128, x, x]];
    for (n, row) in rows.iter().enumerate() {
        for level in 1..=255u16 {
            let first = (0..=255).find(|&x| white(row(x), level));
            let want = (0..=255).find(|&x| {
                let [r, g, b] = row(x).map(u32::from);
                (4915 * r + 9667 * g + 1802 * b + 8192) >> 14 >= u32::from(level)
            });
            assert_eq!(first, want, "row {n} at level {level}");
        }
    }
}
