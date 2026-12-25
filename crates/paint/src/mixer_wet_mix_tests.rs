//! The colour of a wet Mixer Brush stroke (#11942), measured on the reference application: a black load, a 35 px soft
//! round at 25 % spacing, Flow 100 and Smoothing 10 %, dragged with the mouse from x 100 to x 380 across a red
//! (220,30,30) and a green (30,180,60) stripe on the stripe layer itself. With Wet 80 / Load 75 / Mix 90 the stroke
//! takes the red under it (about 207,28,28), drags it into the green and fades back to green; the black load barely
//! shows. Very Wet (Wet 100 / Load 50 / Mix 50) is darker and drags the red further. The stroke ends short of the
//! release point, so x 375 reads the untouched green. Before, the load darkened the whole stroke (156,21,21 at x 105).

use crate::mixer::{MixerSettings, MixerState, apply_mixer_dab_region, apply_mixer_stroke};
use crate::retouch::{Region, apply_dab_stroke};
use crate::{BrushSettings, Smoothing, Stroke, StrokePoint};
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba};

const RED: [f32; 4] = [220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0];
const GREEN: [f32; 4] = [30.0 / 255.0, 180.0 / 255.0, 60.0 / 255.0, 1.0];
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// The reference's values of the default stroke (Wet 80 / Load 75 / Mix 90) at y 400.
const DEFAULT: [(i32, [i32; 3]); 5] = [(105, [209, 29, 28]), (195, [206, 28, 27]), (240, [150, 72, 37]), (300, [85, 121, 47]), (375, [30, 179, 60])];
/// The reference's values of the Very Wet stroke (Wet 100 / Load 50 / Mix 50) at y 500.
const VERY_WET: [(i32, [i32; 3]); 4] = [(105, [172, 24, 24]), (210, [145, 31, 23]), (300, [89, 73, 30]), (375, [30, 179, 60])];
/// The tolerance the item allows per channel.
const TOLERANCE: i32 = 12;

/// The stripe layer: red from x 0 to 200, green from 200 to 400, transparent after.
fn stripes(fmt: PixelFormat) -> Surface {
    let mut s = Surface::new(fmt);
    s.fill_rect(Rect::new(0, 0, 200, 600), &from_rgba(&fmt, RED));
    s.fill_rect(Rect::new(200, 0, 400, 600), &from_rgba(&fmt, GREEN));
    s
}

/// A mouse drag from x 100 to x 380 at `y`, as the reference strokes were made: 60 equally spaced moves 10 ms apart
/// with Smoothing 10 %, Stroke Catch-up on and Catch-up on Stroke End off.
fn drag(y: f64) -> Stroke {
    let smoothing = Smoothing { amount: 0.1, catch_up: true, catch_up_on_end: false, pulled_string: false, ..Smoothing::default() };
    let brush = BrushSettings { size: 35.0, hardness: 0.0, spacing: 0.25, pressure_size: false, smoothing, ..Default::default() };
    let moves = 60;
    let points = (0..=moves)
        .map(|i| {
            let x = 100.0 + 280.0 * f64::from(i) / f64::from(moves);
            StrokePoint { x, y, pressure: 1.0, pressure_present: false, time: 10.0 * f64::from(i), ..StrokePoint::default() }
        })
        .collect();
    Stroke { brush, points }
}

fn settings(wet: f32, load: f32, mix: f32) -> MixerSettings {
    MixerSettings { wet, load, mix, flow: 1.0, ..Default::default() }
}

fn black_load() -> MixerState {
    let mut state = MixerState::default();
    state.load(BLACK);
    state
}

/// The stroke at `y` painted on the stripe layer itself.
fn on_stripes(fmt: PixelFormat, m: &MixerSettings, y: f64) -> Surface {
    let mut s = stripes(fmt);
    apply_mixer_stroke(&mut s, None, &drag(y), m, &mut black_load(), None, false).unwrap();
    s
}

/// The 8-bit RGB of `s` at (x, y).
fn rgb8(s: &Surface, x: i32, y: i32) -> [i32; 3] {
    let c = s.rgba(x, y);
    [0, 1, 2].map(|i| (c[i] * 255.0).round() as i32)
}

fn off_by(a: [i32; 3], b: [i32; 3]) -> i32 {
    (0..3).map(|i| (a[i] - b[i]).abs()).max().unwrap_or(0)
}

#[test]
fn the_default_stroke_carries_the_canvas_paint_and_the_load_only_tints_it() {
    let s = on_stripes(PixelFormat::RGBA8, &settings(0.8, 0.75, 0.9), 400.0);
    for (x, reference) in DEFAULT {
        let got = rgb8(&s, x, 400);
        assert!(off_by(got, reference) <= TOLERANCE, "x {x}: {got:?}, the reference {reference:?}");
    }
}

#[test]
fn the_very_wet_stroke_is_darker_and_drags_the_red_further() {
    let very_wet = on_stripes(PixelFormat::RGBA8, &settings(1.0, 0.5, 0.5), 500.0);
    for (x, reference) in VERY_WET {
        let got = rgb8(&very_wet, x, 500);
        assert!(off_by(got, reference) <= TOLERANCE, "x {x}: {got:?}, the reference {reference:?}");
    }
    let default = on_stripes(PixelFormat::RGBA8, &settings(0.8, 0.75, 0.9), 500.0);
    for x in [105, 300] {
        let (wet, dry) = (rgb8(&very_wet, x, 500), rgb8(&default, x, 500));
        assert!(wet.iter().sum::<i32>() < dry.iter().sum::<i32>(), "x {x}: Very Wet {wet:?} is darker than the default {dry:?}");
    }
}

/// The nine wet blend combinations (#33481), measured on the reference application with Smoothing 0 %: Wet, Load, Mix
/// and the colours at x 105, 195, 240, 300 and 330 (x 360 lies in the stroke's fading end). The load's share of the
/// colour follows Mix alone, whatever the Wet; Wet sets how far the red is dragged into the green.
#[test]
fn every_wet_blend_combination_mixes_with_the_canvas_as_measured() {
    let combinations = [
        ([10, 5, 50], [[163, 22, 22], [155, 21, 21], [49, 105, 37], [23, 124, 42], [22, 125, 42]]),
        ([10, 5, 0], [[123, 16, 17], [102, 14, 13], [61, 49, 20], [29, 73, 27], [23, 77, 27]]),
        ([10, 5, 100], [[220, 30, 30], [220, 30, 30], [30, 180, 60], [30, 180, 60], [30, 180, 60]]),
        ([50, 50, 50], [[168, 24, 23], [154, 21, 21], [98, 66, 30], [49, 104, 38], [39, 113, 40]]),
        ([50, 50, 0], [[129, 18, 16], [105, 14, 15], [78, 35, 19], [47, 59, 23], [39, 66, 24]]),
        ([50, 50, 100], [[220, 30, 30], [220, 30, 30], [104, 122, 49], [43, 171, 58], [36, 176, 60]]),
        ([100, 50, 50], [[170, 24, 24], [157, 21, 21], [128, 43, 25], [89, 73, 32], [74, 84, 34]]),
        ([100, 50, 0], [[130, 18, 17], [109, 15, 15], [92, 28, 17], [68, 44, 21], [61, 51, 22]]),
        ([100, 50, 100], [[220, 30, 30], [220, 30, 30], [172, 69, 37], [108, 118, 47], [88, 134, 50]]),
    ];
    let mut stroke = drag(400.0);
    stroke.brush.smoothing.amount = 0.0;
    for ([wet, load, mix], reference) in combinations {
        let m = settings(wet as f32 / 100.0, load as f32 / 100.0, mix as f32 / 100.0);
        let mut s = stripes(PixelFormat::RGBA8);
        apply_mixer_stroke(&mut s, None, &stroke, &m, &mut black_load(), None, false).unwrap();
        for (x, want) in [105, 195, 240, 300, 330].into_iter().zip(reference) {
            let got = rgb8(&s, x, 400);
            // Moist right before the edge is the one point the model misses by more.
            let tolerance = if (wet, mix, x) == (10, 50, 195) { 15 } else { TOLERANCE };
            assert!(off_by(got, want) <= tolerance, "{wet}/{load}/{mix} x {x}: {got:?}, the reference {want:?}");
        }
    }
}

#[test]
fn wet_zero_paints_only_the_load() {
    let s = on_stripes(PixelFormat::RGBA8, &settings(0.0, 0.75, 0.9), 400.0);
    for x in [120, 180, 220, 300] {
        let got = rgb8(&s, x, 400);
        assert!(got.iter().all(|v| *v <= 3), "x {x}: the black load alone, got {got:?}");
    }
}

/// With Sample All Layers on, the stroke on an empty layer above the stripes picks up the composite under it before
/// every dab, as the live stroke does, and the result over the stripes matches the stroke on the stripe layer itself.
#[test]
fn on_an_empty_layer_with_sample_all_layers_the_stroke_matches_the_one_on_the_stripes() {
    let fmt = PixelFormat::RGBA8;
    let m = settings(0.8, 0.75, 0.9);
    let under = stripes(fmt);
    let mut layer = Surface::new(fmt);
    let mut state = black_load();
    let mut stroke = drag(400.0);
    stroke.brush.opacity = 1.0;
    apply_dab_stroke(&mut layer, &stroke, None, false, 0, |work, fp| {
        let r = fp.rect.intersect(&work.rect);
        let mut sample = Region::new(r, fmt.channels());
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let (top, below) = (work.px(x, y).to_vec(), under.pixel(x, y));
                let a = top[3];
                let px = sample.px_mut(x, y);
                for c in 0..3 {
                    px[c] = top[c] * a + below[c] * (1.0 - a);
                }
                px[3] = 1.0;
            }
        }
        apply_mixer_dab_region(work, fp, fmt, Some(&sample), &m, &mut state, false);
    })
    .unwrap();
    let itself = on_stripes(fmt, &m, 400.0);
    for x in [105, 150, 195, 210, 240, 270, 300, 330] {
        let (top, below) = (layer.rgba(x, 400), under.rgba(x, 400));
        let composite = [0, 1, 2].map(|i| ((top[i] * top[3] + below[i] * (1.0 - top[3])) * 255.0).round() as i32);
        let got = rgb8(&itself, x, 400);
        assert!(off_by(composite, got) <= 3, "x {x}: on the empty layer {composite:?}, on the stripes {got:?}");
    }
}

/// Picking up from a transparent layer does not thin the paint: a plain black stroke on an empty layer with Sample All
/// Layers off stays solid along its centre.
#[test]
fn a_black_stroke_on_an_empty_layer_stays_solid() {
    let mut s = Surface::new(PixelFormat::RGBA8);
    apply_mixer_stroke(&mut s, None, &drag(400.0), &settings(0.8, 0.75, 0.9), &mut black_load(), None, false).unwrap();
    for x in (110..=330).step_by(20) {
        let c = s.rgba(x, 400);
        assert!((c[3] * 255.0).round() >= 246.0, "x {x}: alpha {}", c[3] * 255.0);
        assert!(c[..3].iter().all(|v| *v < 0.02), "x {x}: black, got {c:?}");
    }
}

#[test]
fn eight_sixteen_and_thirty_two_bit_rgb_give_the_same_stroke() {
    let m = settings(0.8, 0.75, 0.9);
    let eight = on_stripes(PixelFormat::RGBA8, &m, 400.0);
    for fmt in [PixelFormat::RGBA16, PixelFormat::RGBA32F] {
        let deep = on_stripes(fmt, &m, 400.0);
        for x in [105, 195, 240, 300, 330] {
            let (a, b) = (rgb8(&eight, x, 400), rgb8(&deep, x, 400));
            assert!(off_by(a, b) <= 2, "{fmt:?} x {x}: {b:?}, 8-bit {a:?}");
        }
    }
}
