//! Sharpen, Sharpen More (#30248), Sharpen Edges (#30249) and Despeckle (#30193) against the measured values, also on a
//! layer with transparency (#30250). Levels are 0 to 255 at every depth.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::FilterParams::{self, Despeckle, Sharpen, SharpenEdges, SharpenMore};
use crate::apply_tiled;

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 20, y1: 10 };
const DEPTHS: [SampleType; 2] = [SampleType::U8, SampleType::U16];

fn picture(sample: SampleType, alpha: bool, levels: impl Fn(i32, i32) -> [i32; 4]) -> Surface {
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, alpha));
    for (x, y) in (AREA.y0..AREA.y1).flat_map(|y| (AREA.x0..AREA.x1).map(move |x| (x, y))) {
        surface.write_pixel(x, y, &levels(x, y).map(|v| v as f32 / 255.0)[..if alpha { 4 } else { 3 }]);
    }
    surface
}

fn run(filter: &FilterParams, surface: &Surface) -> Surface {
    apply_tiled(surface, filter, AREA, AREA, None, 256, Some(AREA))
}

fn levels(surface: &Surface, x: i32, y: i32) -> Vec<i32> {
    surface.pixel(x, y).iter().map(|v| (v * 255.0).round() as i32).collect()
}

/// A gray picture after `filter`.
fn gray(filter: &FilterParams, sample: SampleType, level: impl Fn(i32, i32) -> i32) -> impl Fn(i32, i32) -> i32 {
    let out = run(filter, &picture(sample, false, |x, y| [level(x, y); 4]));
    move |x, y| {
        let px = levels(&out, x, y);
        assert!(px.iter().all(|v| *v == px[0]), "({x}, {y}): {px:?} is gray");
        px[0]
    }
}

fn near(got: i32, want: i32) -> bool {
    (got - want).abs() <= 1
}

/// A lone pixel of `peak` on `base`: the pixel itself, the one beside it, and the one on its diagonal.
fn lone(filter: &FilterParams, sample: SampleType, base: i32, peak: i32) -> [i32; 3] {
    let at = gray(filter, sample, |x, y| if (x, y) == (9, 5) { peak } else { base });
    assert!(at(11, 5) == base && at(9, 7) == base, "two pixels away nothing changes");
    assert!(at(8, 5) == at(10, 5) && at(9, 4) == at(9, 6) && at(8, 5) == at(9, 4) && at(8, 4) == at(10, 6), "the same on every side");
    [at(9, 5), at(10, 5), at(10, 6)]
}

/// A step from `dark` to `bright`: the last dark pixel and the first bright one.
fn step(filter: &FilterParams, sample: SampleType, dark: i32, bright: i32) -> [i32; 2] {
    let at = gray(filter, sample, |x, _| if x < 10 { dark } else { bright });
    assert!(at(8, 5) == dark && at(11, 5) == bright, "two pixels away nothing changes");
    [at(9, 5), at(10, 5)]
}

#[test]
fn sharpen_and_sharpen_more_are_the_measured_kernels() {
    for sample in DEPTHS {
        assert_eq!(lone(&Sharpen, sample, 64, 96), [128, 56, 64], "{sample:?}");
        assert_eq!(lone(&SharpenMore, sample, 64, 96), [160, 56, 56], "{sample:?}");
        assert_eq!(lone(&Sharpen, sample, 128, 132), [136, 127, 128], "{sample:?}");
        assert_eq!(lone(&SharpenMore, sample, 128, 132), [140, 127, 127], "{sample:?}");
        for (bright, plain, more) in [(72, [62, 74], [58, 78]), (80, [60, 84], [52, 92]), (96, [56, 104], [40, 120])] {
            assert_eq!(step(&Sharpen, sample, 64, bright), plain, "{sample:?}, 64 to {bright}");
            assert_eq!(step(&SharpenMore, sample, 64, bright), more, "{sample:?}, 64 to {bright}");
        }
        let once = run(&Sharpen, &picture(sample, false, |x, y| [if (x, y) == (9, 5) { 96 } else { 64 }; 4]));
        assert_eq!(levels(&run(&Sharpen, &once), 9, 5), [200; 3], "{sample:?}: twice");
    }
}

#[test]
fn sharpen_edges_leaves_noise_and_faint_edges_alone() {
    for sample in DEPTHS {
        for (height, beside) in [(32, 0), (36, 0), (40, -1), (48, -2), (56, -4), (64, -5), (80, -10), (96, -16), (128, -32), (191, -48)] {
            let [pixel, side, diagonal] = lone(&SharpenEdges, sample, 64, 64 + height);
            assert!(pixel == 64 + height && diagonal == 64 && near(side, 64 + beside), "{sample:?}, {height}: {pixel} {side} {diagonal}");
        }
        for (height, change) in [(8, 0), (16, 0), (24, 1), (32, 3), (40, 5), (48, 8), (56, 12), (64, 16), (100, 25)] {
            let [dark, bright] = step(&SharpenEdges, sample, 64, 64 + height);
            assert!(near(dark, 64 - change) && near(bright, 64 + height + change), "{sample:?}, {height}: {dark} {bright}");
        }
        assert_eq!(step(&SharpenEdges, sample, 0, 128), [0, 160], "{sample:?}");
    }
}

#[test]
fn despeckle_softens_noise_and_keeps_strong_edges() {
    for sample in DEPTHS {
        for (height, want) in
            [(16, [2, 2, 1]), (32, [5, 5, 2]), (48, [7, 6, 3]), (64, [9, 6, 4]), (96, [14, 5, 4]), (128, [18, 0, 3]), (192, [27, 0, 0]), (255, [36, 0, 0])]
        {
            let got = lone(&Despeckle, sample, 0, height);
            assert!(got.iter().zip(want).all(|(got, want)| near(*got, want)), "{sample:?}, {height}: {got:?}, not {want:?}");
        }
        let got = lone(&Despeckle, sample, 128, 176);
        assert!(got.iter().zip([135, 134, 131]).all(|(got, want)| near(*got, want)), "{sample:?}: {got:?} on gray");
        for (height, want) in [(8, [2, 6]), (16, [5, 11]), (24, [6, 18]), (32, [6, 26]), (40, [5, 35]), (48, [5, 43]), (56, [3, 53]), (60, [1, 59])] {
            let [dark, bright] = step(&Despeckle, sample, 0, height);
            assert!(near(dark, want[0]) && near(bright, want[1]), "{sample:?}, {height}: {dark} {bright}, not {want:?}");
        }
        for height in [64, 100, 128, 192, 255] {
            assert_eq!(step(&Despeckle, sample, 0, height), [0, height], "{sample:?}");
        }
        let corner = gray(&Despeckle, sample, |x, y| if (x, y) == (0, 0) { 255 } else { 0 });
        assert_eq!([corner(0, 0), corner(1, 0), corner(0, 1), corner(1, 1)], [255, 0, 0, 0], "{sample:?}");
        let once = run(&Despeckle, &picture(sample, false, |x, y| [if (x, y) == (9, 5) { 255 } else { 0 }; 4]));
        assert_eq!(levels(&run(&Despeckle, &once), 9, 5), [5; 3], "{sample:?}: twice");
    }
}

#[test]
fn a_strong_edge_in_one_channel_does_not_change_another() {
    let surface = picture(SampleType::U8, false, |x, _| if x < 10 { [0; 4] } else { [255, 24, 0, 0] });
    for (filter, dark, bright) in [(SharpenEdges, 0, 25), (Despeckle, 6, 18)] {
        let out = run(&filter, &surface);
        let (left, right) = (levels(&out, 9, 5), levels(&out, 10, 5));
        assert!((left[0], right[0], left[2], right[2]) == (0, 255, 0, 0), "{filter:?}: {left:?} {right:?}");
        assert!(near(left[1], dark) && near(right[1], bright), "{filter:?}: {left:?} {right:?}");
    }
}

/// The layer of #30250: opaque red, then green at half opacity, then nothing.
#[test]
fn alpha_changes_like_a_colour_and_empty_pixels_do_not_tint() {
    let layer = |x: i32, _: i32| match x {
        0..5 => [255, 0, 0, 255],
        5..10 => [0, 255, 0, 128],
        _ => [0; 4],
    };
    for sample in DEPTHS {
        let surface = picture(sample, true, layer);
        for (filter, beside_red, beside_nothing) in [(Sharpen, 96, 160), (SharpenEdges, 96, 160), (SharpenMore, 33, 224), (Despeckle, 128, 128)] {
            let out = run(&filter, &surface);
            for x in 0..20 {
                let [r, g, b, a] = layer(x, 5);
                let a = if x == 5 {
                    beside_red
                } else if x == 9 {
                    beside_nothing
                } else {
                    a
                };
                let got = levels(&out, x, 5);
                assert!(near(got[3], a) && (a == 0 || got[..3] == [r, g, b]), "{filter:?}, {sample:?}, {x}: {got:?}");
            }
        }
        // A faint edge of alpha is softened like one of colour, and what becomes visible has the colour beside it.
        for (left, right, want) in [([90, 40, 200, 255], [90, 40, 200, 230], [249, 236]), ([90, 40, 200, 25], [0; 4], [19, 6])] {
            let out = run(&Despeckle, &picture(sample, true, |x, _| if x < 10 { left } else { right }));
            for (got, want) in [levels(&out, 9, 5), levels(&out, 10, 5)].into_iter().zip(want) {
                assert!(got[..3] == [90, 40, 200] && near(got[3], want), "{sample:?}, {right:?}: {got:?}, not {want}");
            }
        }
    }
}

/// The sums of the kernels are larger than what a 32-bit picture holds, their results are not.
#[test]
fn huge_values_stay_finite() {
    let huge = 1e38f32;
    for alpha in [false, true] {
        let surface = |middle: f32| {
            let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, alpha));
            s.fill_rect(AREA, &[huge, huge, huge, 1.0][..if alpha { 4 } else { 3 }]);
            s.write_pixel(9, 5, &[middle, middle, middle, 1.0][..if alpha { 4 } else { 3 }]);
            s
        };
        for filter in [Sharpen, SharpenMore, SharpenEdges, Despeckle] {
            assert_eq!(run(&filter, &surface(huge)).read_region(AREA), surface(huge).read_region(AREA), "{filter:?}: a flat area stays");
        }
        for (filter, want) in [(Sharpen, -1.0), (SharpenMore, -2.0)] {
            let got = run(&filter, &surface(0.0)).pixel(9, 5)[0] / huge;
            assert!((got - want).abs() < 1e-5, "{filter:?}: {got}");
        }
        for filter in [SharpenEdges, Despeckle] {
            assert!(run(&filter, &surface(0.0)).read_region(AREA).iter().all(|v| v.is_finite()), "{filter:?}");
        }
    }
}

/// A soft selection mixes with what the file can hold, not with a value past white.
#[test]
fn a_soft_selection_mixes_the_limited_result() {
    let mut half = Surface::new(PixelFormat::GRAY8);
    half.fill_rect(AREA, &[0.5]);
    let surface = picture(SampleType::U8, false, |x, _| [if x < 10 { 0 } else { 240 }; 4]);
    let out = apply_tiled(&surface, &Sharpen, AREA, AREA, Some(&half), 256, Some(AREA));
    assert!(levels(&out, 10, 5).iter().all(|v| near(*v, 247)), "{:?}", levels(&out, 10, 5));
}
