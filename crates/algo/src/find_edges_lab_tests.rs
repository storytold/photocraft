//! #30261: Find Edges in Lab gives dark lines on white, without a colour cast.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_raster::{from_rgba, to_rgba};

use super::*;

const AREA: Rect = Rect::new(0, 0, 12, 12);
/// The right half, next to a step between x 5 and x 6.
const RIGHT: Rect = Rect::new(6, 0, 12, 12);
const DEPTHS: [SampleType; 3] = [SampleType::U8, SampleType::U16, SampleType::F32];

fn step(format: PixelFormat, left: [f32; 4], right: [f32; 4]) -> Surface {
    let mut s = Surface::new(format);
    s.fill_rect(AREA, &from_rgba(&format, left));
    s.fill_rect(RIGHT, &from_rgba(&format, right));
    s
}

fn edges(s: &Surface) -> Surface {
    apply_in(s, &FilterParams::FindEdges, AREA, AREA, None, AREA)
}

fn assert_rgb(s: &Surface, x: i32, want: f32, what: &str) {
    let rgb = to_rgba(&s.format(), &s.pixel(x, 5));
    assert!(rgb[..3].iter().all(|v| (v - want).abs() <= 1.0 / 255.0), "{what}, x {x}: {rgb:?}, not {want}");
}

#[test]
fn a_flat_area_is_white() {
    for depth in DEPTHS {
        let format = PixelFormat::new(ColorMode::Lab, depth, true);
        for colour in [[0.5, 0.5, 0.5, 1.0], [0.9, 0.2, 0.1, 1.0]] {
            assert_rgb(&edges(&step(format, colour, colour)), 5, 1.0, &format!("{depth:?} {colour:?}"));
        }
    }
}

#[test]
fn a_black_and_white_step_is_black_on_white_and_keeps_alpha() {
    for depth in DEPTHS {
        let src = step(PixelFormat::new(ColorMode::Lab, depth, true), [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 0.5]);
        let out = edges(&src);
        for x in 0..12 {
            let want = if x == 5 || x == 6 { 0.0 } else { 1.0 };
            assert_rgb(&out, x, want, &format!("{depth:?}"));
            assert_eq!(out.pixel(x, 5)[3], src.pixel(x, 5)[3], "{depth:?} alpha at {x}");
        }
    }
}

/// Not measured: a single channel on its own, a or b too, is still filtered like any other.
#[test]
fn a_run_on_one_channel_still_finds_the_edges_of_a_and_b() {
    let format = PixelFormat::new(ColorMode::Lab, SampleType::U8, false);
    let mut src = Surface::new(format);
    src.fill_rect(AREA, &[0.5, 0.0, 0.0]);
    src.fill_rect(RIGHT, &[0.5, 1.0, 1.0]);
    let out = with_one_channel(|| edges(&src));
    assert_eq!((out.pixel(2, 5), out.pixel(5, 5)), (vec![1.0; 3], vec![1.0, 0.0, 0.0]));
    // `kernel` on its own gives the same, away from the border, where this image has no neighbours to read.
    let inner = AREA.inflate(-1);
    let image = Image { ch: 3, rect: AREA, data: src.read_region(AREA) };
    let ctx = Ctx { mode: ColorMode::Lab, alpha: false, bounds: AREA };
    let direct = || kernel(&FilterParams::FindEdges, &image, inner, &ctx);
    assert_eq!(with_one_channel(direct), out.read_region(inner));
    assert_ne!(direct(), out.read_region(inner), "the whole picture gets neutral a and b");
}
