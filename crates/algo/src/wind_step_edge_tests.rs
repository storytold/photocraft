//! Where Wind and Blast start a streak, and which colour it carries (#32455).

use super::*;
use photocraft_color::{PixelFormat, SampleType};

const W: i32 = 60;
const H: i32 = 32;
/// The first column of the dark side, seen in the streak direction.
const EDGE: i32 = 30;

/// Rows of `left` up to `EDGE`, then one column of `mid`, then `right`; mirrored for streaks to the left.
fn rows(mode: ColorMode, sample: SampleType, [left, mid, right]: [u8; 3], mirror: bool) -> Surface {
    let mut s = Surface::new(PixelFormat::new(mode, sample, false));
    for (x0, x1, level) in [(0, EDGE, left), (EDGE, EDGE + 1, mid), (EDGE + 1, W, right)] {
        let rect = if mirror { Rect::new(W - x1, 0, W - x0, H) } else { Rect::new(x0, 0, x1, H) };
        s.fill_rect(rect, &vec![f32::from(level) / 255.0; s.format().channels()]);
    }
    s
}

/// Columns, counted in the streak direction, that differ between the two in any row.
fn changed(a: &Surface, b: &Surface, mirror: bool) -> Vec<i32> {
    let differs = |x: i32| (0..H).any(|y| a.pixel(x, y) != b.pixel(x, y));
    (0..W).filter(|&x| differs(if mirror { W - 1 - x } else { x })).collect()
}

#[test]
fn wind_and_blast_carry_the_bright_side_into_a_darker_step() {
    use WindMethod::{Blast, Wind};
    let canvas = Rect::new(0, 0, W, H);
    // An 8-bit result shows only the streaks a user can see. The 32-bit grey keeps its old cutoff: any drop.
    let (rgb8, gray32) = ((ColorMode::Rgb, SampleType::U8), (ColorMode::Grayscale, SampleType::F32));
    for from_right in [false, true] {
        for (method, (mode, sample), levels, streaks) in [
            (Wind, rgb8, [255, 0, 0], true),
            (Blast, rgb8, [255, 0, 0], true),
            (Wind, rgb8, [0, 255, 255], false),
            (Blast, rgb8, [0, 255, 255], false),
            (Wind, rgb8, [128, 126, 126], true),
            (Wind, rgb8, [128, 127, 127], false),
            (Blast, rgb8, [128, 127, 127], true),
            (Wind, gray32, [128, 127, 127], true),
        ] {
            let case = format!("{method:?} {mode:?} {levels:?} from right {from_right}");
            let src = rows(mode, sample, levels, from_right);
            let filter = FilterParams::Wind { method, from_right, seed: 1 };
            let out = apply_tiled(&src, &filter, canvas, canvas, None, 256, Some(canvas));
            let columns = changed(&src, &out, from_right);
            assert_eq!(!columns.is_empty(), streaks, "{case}");
            assert!(columns.iter().all(|&x| x >= EDGE), "{case}: the bright side changed at {columns:?}");
            let bright = f32::from(levels[0]) / 255.0 + 1e-6;
            let carried = |old: &f32, new: &f32| new > old && *new <= bright;
            for (x, y) in (0..W).flat_map(|x| (0..H).map(move |y| (x, y))) {
                let (old, new) = (src.pixel(x, y), out.pixel(x, y));
                assert!(old == new || old.iter().zip(&new).all(|(o, n)| carried(o, n)), "{case}: {old:?} became {new:?}");
            }
            let tiled = apply_tiled(&src, &filter, canvas, canvas, None, 7, Some(canvas));
            assert_eq!(tiled.read_region(canvas), out.read_region(canvas), "{case}: tiles");
        }
        for method in [Wind, Blast] {
            let filter = FilterParams::Wind { method, from_right, seed: 1 };
            let run = |levels| {
                let src = rows(ColorMode::Rgb, SampleType::U8, levels, from_right);
                let out = apply_tiled(&src, &filter, canvas, canvas, None, 256, Some(canvas));
                (src, out)
            };
            // A dark line before white: the white behind it stays white, also when the streak is only grey.
            for left in [255, 128] {
                let (line, out) = run([left, 0, 255]);
                assert_eq!(changed(&line, &out, from_right), [EDGE], "{method:?} {left} from right {from_right}");
            }
            // A faint step on the dark side does not cut off the white streak that crosses it.
            let (clean, faint) = (run([255, 38, 38]).1, run([255, 40, 38]).1);
            for (x, y) in (0..W).flat_map(|x| (0..H).map(move |y| (x, y))) {
                assert!(faint.pixel(x, y)[0] >= clean.pixel(x, y)[0], "{method:?} from right {from_right}: gap at {x}, {y}");
            }
            // Only the dark side is selected: the white beside the selection still streaks into it.
            let step = rows(ColorMode::Rgb, SampleType::U8, [255, 0, 0], from_right);
            let dark = if from_right { Rect::new(0, 0, W - EDGE, H) } else { Rect::new(EDGE, 0, W, H) };
            let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
            selection.fill_rect(dark, &[1.0]);
            let out = apply_tiled(&step, &filter, dark, dark, Some(&selection), 256, Some(canvas));
            assert!(!changed(&step, &out, from_right).is_empty(), "{method:?} from right {from_right}: selection");
        }
    }
}
