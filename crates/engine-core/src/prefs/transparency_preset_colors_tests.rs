use super::{CheckerColors, TransparencyAndGamut};

fn preset(grid_colors: CheckerColors) -> [[u8; 3]; 2] {
    TransparencyAndGamut { grid_colors, ..TransparencyAndGamut::default() }.colors()
}

fn luma(c: [u8; 3]) -> u32 {
    u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2])
}

#[test]
fn dark_preset_starts_with_the_darker_cell() {
    let [first, second] = preset(CheckerColors::Dark);
    assert!(luma(first) < luma(second));
}

#[test]
fn tinted_presets_start_with_white_and_tint_the_second_cell() {
    for grid_colors in [CheckerColors::Red, CheckerColors::Orange, CheckerColors::Green, CheckerColors::Blue, CheckerColors::Purple] {
        let [first, second] = preset(grid_colors);
        assert_eq!(first, [255, 255, 255]);
        assert!(luma(second) < luma([255, 255, 255]));
        assert!(second.iter().all(|&c| c >= 160));
    }
}

#[test]
fn light_and_medium_start_with_the_lighter_cell() {
    for grid_colors in [CheckerColors::Light, CheckerColors::Medium] {
        let [first, second] = preset(grid_colors);
        assert!(luma(first) > luma(second));
    }
}
