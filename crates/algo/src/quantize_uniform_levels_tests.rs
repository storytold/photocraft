//! Which colours the Uniform palette holds: black and white below eight, else an equal-step cube.

use super::*;

#[test]
fn fewer_than_eight_colors_give_black_and_white() {
    for colors in 2..8 {
        for forced in [Forced::None, Forced::BlackWhite] {
            let pal = build_palette(&[], PaletteKind::Uniform, colors, forced).unwrap();
            assert_eq!(pal, vec![[0, 0, 0], [255, 255, 255]], "{colors} colours, {forced:?}");
        }
    }
}

#[test]
fn clear_pixels_keep_the_start_of_the_cube() {
    let px = [[1.0, 0.0, 0.0, 1.0], [0.0; 4]];
    let pal = build_palette(&px, PaletteKind::Uniform, 7, Forced::None).unwrap();
    assert_eq!(pal, uniform_palette(8)[..7]);
}

#[test]
fn halfway_levels_take_the_lower_value() {
    for (colors, levels) in [
        (8, vec![0, 255]),
        (27, vec![0, 127, 255]),
        (64, vec![0, 85, 170, 255]),
        (125, vec![0, 64, 127, 191, 255]),
        (216, vec![0, 51, 102, 153, 204, 255]),
    ] {
        let pal = build_palette(&[], PaletteKind::Uniform, colors, Forced::None).unwrap();
        assert_eq!(pal.len(), colors);
        for channel in 0..3 {
            let mut got: Vec<u8> = pal.iter().map(|c| c[channel]).collect();
            got.sort_unstable();
            got.dedup();
            assert_eq!(got, levels, "{colors} colours, channel {channel}");
        }
    }
}
