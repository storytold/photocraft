//! #17699: in 8-bit RGB a Hardness below 100 makes the aliased (Pencil) round tip lose single rim
//! pixels from 17 px up, as the reference application does; every erased pixel stays fully
//! erased and the softer hole is part of the harder one. In 16-bit RGB hardness changes nothing,
//! and sizes 1 to 9 keep their pixels at every hardness.

use photocraft_color::{ColorMode, PixelFormat, SampleType};

use super::pencil_disc_rim_tests::{click, click_at_pressure, plain_disc};
use crate::brush::BrushSettings;

const RGB8: PixelFormat = PixelFormat::RGBA8;
const RGB16: PixelFormat = PixelFormat { mode: ColorMode::Rgb, sample: SampleType::U16, alpha: true };

fn tip(size: f32, hardness: f32, erase: bool) -> BrushSettings {
    BrushSettings { aliased: true, hardness, size, erase, pressure_size: false, spacing: 0.25, ..Default::default() }
}

/// The reference's erased pixels per size at hardness 100, 99, 90, 75, 50, 25, 1 and 0.
const COUNTS: [(f32, [usize; 8]); 11] = [
    (13.0, [137, 137, 137, 137, 137, 137, 137, 137]),
    (17.0, [225, 225, 225, 221, 221, 221, 221, 221]),
    (20.0, [316, 316, 316, 316, 316, 316, 316, 316]),
    (25.0, [489, 489, 489, 489, 489, 489, 489, 489]),
    (30.0, [716, 716, 716, 716, 708, 708, 708, 708]),
    (35.0, [973, 973, 973, 973, 965, 957, 949, 949]),
    (40.0, [1264, 1264, 1264, 1264, 1264, 1256, 1256, 1256]),
    (45.0, [1597, 1597, 1597, 1597, 1589, 1581, 1581, 1581]),
    (50.0, [1976, 1976, 1976, 1968, 1968, 1968, 1960, 1960]),
    (60.0, [2828, 2828, 2828, 2828, 2828, 2828, 2828, 2828]),
    (75.0, [4421, 4421, 4421, 4413, 4405, 4397, 4389, 4389]),
];
const HARDNESS: [f32; 8] = [1.0, 0.99, 0.9, 0.75, 0.5, 0.25, 0.01, 0.0];

#[test]
fn eight_bit_counts_follow_the_reference_at_every_hardness() {
    for (size, counts) in COUNTS {
        for (hardness, count) in HARDNESS.into_iter().zip(counts) {
            assert_eq!(click(RGB8, &tip(size, hardness, true)).len(), count, "{size} px, hardness {hardness}");
        }
    }
    for (hardness, count) in [(0.5, 7836), (0.0, 7804)] {
        assert_eq!(click(RGB8, &tip(100.0, hardness, true)).len(), count, "100 px, hardness {hardness}");
    }
}

#[test]
fn softer_holes_lie_inside_the_hard_one() {
    // `click` also checks that every erased pixel is fully erased.
    for size in [35.0, 75.0, 200.0, 500.0] {
        let hard = click(RGB8, &tip(size, 1.0, true));
        for hardness in [0.5, 0.0] {
            let soft = click(RGB8, &tip(size, hardness, true));
            assert!(soft.len() < hard.len(), "{size} px, hardness {hardness}");
            assert!(soft.iter().all(|p| hard.binary_search_by(|q| (q.1, q.0).cmp(&(p.1, p.0))).is_ok()), "{size} px, hardness {hardness}");
        }
    }
}

#[test]
fn sixteen_bit_hardness_changes_nothing() {
    for size in [17.0, 35.0, 50.0, 75.0, 100.0] {
        assert_eq!(click(RGB16, &tip(size, 0.0, true)), click(RGB16, &tip(size, 1.0, true)), "{size} px");
    }
}

#[test]
fn small_sizes_keep_their_pixels_at_every_hardness() {
    for size in [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 9.0] {
        let hard = click(RGB8, &tip(size, 1.0, true));
        for hardness in [0.5, 0.0] {
            assert_eq!(click(RGB8, &tip(size, hardness, true)), hard, "{size} px, hardness {hardness}");
        }
    }
}

#[test]
fn pencil_paints_the_pixels_the_eraser_erases_at_low_hardness() {
    for size in [35.0, 75.0, 300.0] {
        assert_eq!(click(RGB8, &tip(size, 0.0, false)), click(RGB8, &tip(size, 0.0, true)), "{size} px");
    }
}

#[test]
fn pressure_sized_dabs_keep_the_plain_disc() {
    // Pressure for size was not measured: half pressure on a 200 px tip gives the plain 100 px disc.
    for hardness in [1.0, 0.0] {
        let brush = BrushSettings { pressure_size: true, ..tip(200.0, hardness, true) };
        assert_eq!(click_at_pressure(RGB8, &brush, 0.5).len(), plain_disc(100), "hardness {hardness}");
    }
}
