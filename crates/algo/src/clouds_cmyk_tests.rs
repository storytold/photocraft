//! #30231: Clouds in a CMYK document convert the foreground and the background to inks and mix the inks by one
//! fraction, instead of mixing in RGB and converting every pixel. Other modes and Difference Clouds keep their result.

use crate::fxutil::{native, rgba, set_rgba};
use crate::image::Image;
use crate::{Ctx, FilterParams, kernel};
use photocraft_color::ColorMode;
use photocraft_geom::Rect;

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];
const ORANGE: [f32; 4] = [0.9, 0.5, 0.1, 1.0];
const TEAL: [f32; 4] = [0.1, 0.6, 0.7, 1.0];

fn ctx(mode: ColorMode, alpha: bool, side: i32) -> Ctx {
    Ctx { bounds: Rect::new(0, 0, side, side), mode, alpha }
}

fn channels(ctx: &Ctx) -> usize {
    let colour = match ctx.mode {
        ColorMode::Cmyk => 4,
        ColorMode::Grayscale => 1,
        _ => 3,
    };
    colour + usize::from(ctx.alpha)
}

/// Clouds (or Difference Clouds over a flat `under`, in sRGB) on the context's bounds.
fn render(ctx: &Ctx, fg: [f32; 4], bg: [f32; 4], difference: bool, under: [f32; 4]) -> Vec<f32> {
    let n = channels(ctx);
    let mut src = Image::new(ctx.bounds, n);
    for px in src.data.chunks_exact_mut(n) {
        set_rgba(ctx, px, under);
    }
    let params = FilterParams::Clouds { seed: 7, difference, foreground: fg, background: bg };
    let out = kernel(&params, &src, ctx.bounds, ctx);
    // The tests compare pixel by pixel, so a short result would leave pixels unchecked.
    assert_eq!(out.len(), src.data.len(), "one output pixel per input pixel");
    out
}

#[test]
fn every_ink_is_mixed_by_the_same_fraction_between_the_two_colours_inks() {
    for (fg, bg) in [(BLACK, WHITE), (ORANGE, TEAL)] {
        let c = ctx(ColorMode::Cmyk, true, 256);
        let (nf, nb) = (native(&c, fg), native(&c, bg));
        let out = render(&c, fg, bg, false, [0.5, 0.5, 0.5, 1.0]);
        // The cloud fraction of each pixel (0 at the foreground, 1 at the background) comes from a matching RGB render,
        // which this change leaves alone, so the inks are not judged by a fraction derived from themselves.
        let rgb = render(&ctx(ColorMode::Rgb, true, 256), fg, bg, false, [0.5, 0.5, 0.5, 1.0]);
        let fractions: Vec<f32> = rgb.as_chunks::<4>().0.iter().map(|p| (p[0] - fg[0]) / (bg[0] - fg[0])).collect();
        assert_eq!(fractions.len(), out.len() / 5, "one fraction per pixel");
        let (mut lowest, mut highest) = (f32::MAX, f32::MIN);
        for (px, &t) in out.as_chunks::<5>().0.iter().zip(&fractions) {
            // Each ink lies at `fg ink + (bg ink - fg ink) * t`; an ink the two colours share stays as it is.
            for k in 0..4 {
                let expected = nf[k] + (nb[k] - nf[k]) * t;
                assert!((px[k] - expected).abs() < 1e-3, "{fg:?} {bg:?}: ink {k} is {} where the fraction {t} gives {expected}", px[k]);
            }
            assert!((-1e-3..=1.0 + 1e-3).contains(&t), "between the two colours: {t}");
            assert_eq!(px[4], 1.0, "the layer becomes opaque");
            lowest = lowest.min(t);
            highest = highest.max(t);
        }
        assert!(highest - lowest > 0.2, "the clouds vary: {lowest}..{highest}");
    }
}

#[test]
fn equal_colours_give_the_inks_of_that_colour() {
    let c = ctx(ColorMode::Cmyk, false, 32);
    let ink = native(&c, ORANGE);
    for px in render(&c, ORANGE, ORANGE, false, WHITE).as_chunks::<4>().0 {
        for k in 0..4 {
            assert!((px[k] - ink[k]).abs() < 1e-5, "{px:?} vs {:?}", &ink[..4]);
        }
    }
}

/// What the other modes (and Difference Clouds everywhere) gave before: the colours mixed in sRGB, converted per pixel.
/// The cloud fraction of each pixel comes from an RGB render, which this change leaves alone.
#[test]
fn the_other_modes_and_difference_clouds_keep_their_result() {
    let side = 256;
    let rgb = ctx(ColorMode::Rgb, false, side);
    let fractions: Vec<f32> = render(&rgb, ORANGE, TEAL, false, WHITE).as_chunks::<3>().0.iter().map(|p| (p[0] - ORANGE[0]) / (TEAL[0] - ORANGE[0])).collect();
    assert!(fractions.iter().any(|t| *t > 0.6) && fractions.iter().any(|t| *t < 0.4), "the clouds vary");
    for (mode, alpha, difference) in [
        (ColorMode::Rgb, true, false),
        (ColorMode::Rgb, false, true),
        (ColorMode::Grayscale, true, false),
        (ColorMode::Lab, true, false),
        (ColorMode::Cmyk, true, true),
        (ColorMode::Cmyk, false, true),
    ] {
        let c = ctx(mode, alpha, side);
        let n = channels(&c);
        let under = [0.8, 0.3, 0.2, 1.0];
        let out = render(&c, ORANGE, TEAL, difference, under);
        let mut below = vec![0.0; n];
        set_rgba(&c, &mut below, under);
        let below = rgba(&c, &below);
        for (px, t) in out.chunks_exact(n).zip(&fractions) {
            let mix: [f32; 3] = std::array::from_fn(|k| ORANGE[k] + (TEAL[k] - ORANGE[k]) * t);
            let colour = if difference {
                [(below[0] - mix[0]).abs(), (below[1] - mix[1]).abs(), (below[2] - mix[2]).abs(), below[3]]
            } else {
                [mix[0], mix[1], mix[2], 1.0]
            };
            let mut expected = vec![0.0; n];
            set_rgba(&c, &mut expected, colour);
            for (e, v) in expected.iter().zip(px) {
                assert!((e - v).abs() < 1e-4, "{mode:?} alpha {alpha} difference {difference}: {px:?} vs {expected:?}");
            }
        }
    }
}
