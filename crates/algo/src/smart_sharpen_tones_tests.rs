//! Smart Sharpen's Shadows and Highlights fades (#32022): the measured edges, and what holds for every setting.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::image::Image;
use crate::{Ctx, FilterParams, Halo, SharpenBlur, SharpenFade, SharpenOptions, apply_in, apply_tiled, kernel};

pub(crate) const CANVAS: Rect = Rect::new(0, 0, 48, 12);
/// The column right of the edge.
pub(crate) const EDGE: i32 = 24;
pub(crate) const DEPTHS: [SampleType; 3] = [SampleType::U8, SampleType::U16, SampleType::F32];

fn fade(amount: f32, width: f32) -> SharpenFade {
    SharpenFade { amount, width, radius: 1.0 }
}

fn fades(shadows: SharpenFade, highlights: SharpenFade) -> SharpenOptions {
    SharpenOptions { shadows, highlights, ..SharpenOptions::default() }
}

fn shadows(amount: f32, width: f32) -> SharpenOptions {
    fades(fade(amount, width), SharpenFade::default())
}

fn highlights(amount: f32, width: f32) -> SharpenOptions {
    fades(SharpenFade::default(), fade(amount, width))
}

/// The settings the edges were measured with: Lens Blur, 100 %, 3 px, Reduce Noise 0 %.
fn lens(options: SharpenOptions) -> FilterParams {
    with(SharpenBlur::Lens, options)
}

fn with(blur: SharpenBlur, options: SharpenOptions) -> FilterParams {
    FilterParams::SmartSharpenRemove { amount: 100.0, radius: 3.0, reduce_noise: 0.0, blur, angle: 0.0, options }
}

/// A canvas with `low` left of a vertical edge and `high` right of it, in levels of 255, in every colour channel.
pub(crate) fn edge(fmt: PixelFormat, low: f32, high: f32) -> Surface {
    let mut s = Surface::new(fmt);
    let n = fmt.channels();
    let data: Vec<f32> = (CANVAS.y0..CANVAS.y1)
        .flat_map(|_| CANVAS.x0..CANVAS.x1)
        .flat_map(|x| {
            (0..n).map(move |c| {
                if fmt.alpha && c + 1 == n {
                    1.0
                } else if x < EDGE {
                    low / 255.0
                } else {
                    high / 255.0
                }
            })
        })
        .collect();
    s.write_region(CANVAS, &data);
    s
}

/// The first channel of the middle row around the edge, `before` pixels left of it and on to `len`, in levels of 255.
pub(crate) fn across(s: &Surface, before: i32, len: usize) -> Vec<f32> {
    let n = s.format().channels();
    let row = s.read_region(Rect::new(EDGE - before, 6, EDGE - before + len as i32, 7));
    row.chunks_exact(n).map(|px| px[0] * 255.0).collect()
}

pub(crate) fn sharpened(fmt: PixelFormat, low: f32, high: f32, p: &FilterParams) -> Surface {
    apply_in(&edge(fmt, low, high), p, CANVAS, CANVAS, None, CANVAS)
}

fn worst(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, |worst: f32, d: f32| if d.is_nan() { f32::INFINITY } else { worst.max(d) })
}

/// A measured row, `before` pixels left of the edge first, is met within 2 levels at 8 bits, where the reference was
/// measured, and at 16 and 32 bits, with and without alpha.
pub(crate) fn assert_row(p: &FilterParams, low: f32, high: f32, before: i32, want: &[f32]) {
    for depth in DEPTHS {
        for alpha in [false, true] {
            let got = across(&sharpened(PixelFormat::new(ColorMode::Rgb, depth, alpha), low, high, p), before, want.len());
            // 8 bits store whole levels; the deeper results are compared as the levels they round to, and 32 bits, which
            // keep what lies beyond black and white, as the levels 8 bits would clip them to.
            let rounded: Vec<f32> = got.iter().map(|g| g.round().clamp(0.0, 255.0)).collect();
            let off = worst(&rounded, want);
            assert!(off <= 2.0, "{p:?} on {low}/{high} at {depth:?}, alpha {alpha}: {got:?} is {off} levels from {want:?}");
        }
    }
}

/// The three measured edges without a fade, two pixels left of the edge first.
const DARK: (f32, f32, &[f32]) = (20.0, 60.0, &[15.0, 8.0, 74.0, 66.0, 61.0]);
const MID: (f32, f32, &[f32]) = (64.0, 192.0, &[49.0, 26.0, 238.0, 210.0]);
const LIGHT: (f32, f32, &[f32]) = (195.0, 235.0, &[190.0, 183.0, 249.0, 241.0, 236.0]);

#[test]
fn the_edges_without_a_fade_are_the_measured_ones() {
    for (low, high, want) in [DARK, MID, LIGHT] {
        assert_row(&lens(SharpenOptions::default()), low, high, 2, want);
    }
}

#[test]
fn shadows_fade_meets_the_measured_edges() {
    let half = lens(shadows(100.0, 50.0));
    assert_row(&half, 20.0, 60.0, 2, &[19.0, 17.0, 67.0, 63.0, 61.0]);
    // The light side of this edge and the whole light edge were measured unchanged.
    assert_row(&half, 64.0, 192.0, 2, &[56.0, 43.0, 238.0, 210.0]);
    assert_row(&half, LIGHT.0, LIGHT.1, 2, LIGHT.2);
    let full = lens(shadows(100.0, 100.0));
    assert_row(&full, 20.0, 60.0, 2, &[19.0, 19.0, 63.0, 61.0, 60.0]);
    assert_row(&full, 64.0, 192.0, 2, &[60.0, 54.0, 226.0, 205.0]);
    assert_row(&full, 195.0, 235.0, 2, &[191.0, 186.0, 248.0, 241.0]);
}

#[test]
fn highlights_fade_meets_the_measured_edges() {
    let half = lens(highlights(100.0, 50.0));
    // The dark edge and the dark side of the middle one were measured unchanged.
    assert_row(&half, DARK.0, DARK.1, 2, DARK.2);
    assert_row(&half, 64.0, 192.0, 2, &[49.0, 26.0, 216.0, 202.0]);
    assert_row(&half, 195.0, 235.0, 2, &[192.0, 189.0, 238.0, 236.0, 235.0]);
    let full = lens(highlights(100.0, 100.0));
    assert_row(&full, 20.0, 60.0, 2, &[16.0, 9.0, 71.0, 65.0]);
    assert_row(&full, 64.0, 192.0, 2, &[53.0, 36.0, 204.0, 197.0]);
    assert_row(&full, 195.0, 235.0, 2, &[194.0, 192.0, 236.0, 235.0]);
}

/// How far the sharpened row is from the edge it was made of, summed over the pixels around the edge.
fn halo_of(fmt: PixelFormat, low: f32, high: f32, p: &FilterParams) -> f32 {
    let plain = across(&edge(fmt, low, high), 6, 12);
    across(&sharpened(fmt, low, high, p), 6, 12).iter().zip(&plain).map(|(a, b)| (a - b).abs()).sum()
}

/// Shadows Fade 100 % at Width 50 % shrinks the halo of the step from 20 to 60 and leaves the one from 195 to 235 as
/// it is, pixel for pixel; Highlights Fade 100 % does the reverse.
#[test]
fn each_fade_shrinks_its_own_end_and_leaves_the_other() {
    let none = lens(SharpenOptions::default());
    for depth in DEPTHS {
        let fmt = PixelFormat::new(ColorMode::Rgb, depth, true);
        for (faded, shrunk, left) in [(lens(shadows(100.0, 50.0)), DARK, LIGHT), (lens(highlights(100.0, 50.0)), LIGHT, DARK)] {
            let (before, after) = (halo_of(fmt, shrunk.0, shrunk.1, &none), halo_of(fmt, shrunk.0, shrunk.1, &faded));
            assert!(after < 0.6 * before, "{faded:?} at {depth:?}: halo {after} of {before}");
            let (a, b) = (sharpened(fmt, left.0, left.1, &none), sharpened(fmt, left.0, left.1, &faded));
            assert!(a.read_region(CANVAS) == b.read_region(CANVAS), "{faded:?} at {depth:?} changed the edge {}/{}", left.0, left.1);
        }
    }
}

/// A larger Tonal Width reaches further into the midtones: an edge in the middle of the range keeps its halo at
/// 50 % and loses part of it at 100 %, and the wider the fade the smaller the halo.
#[test]
fn a_larger_tonal_width_reaches_further_into_the_midtones() {
    for depth in DEPTHS {
        let fmt = PixelFormat::new(ColorMode::Rgb, depth, false);
        let none = lens(SharpenOptions::default());
        for side in [shadows as fn(f32, f32) -> SharpenOptions, highlights] {
            // An edge around the middle of the range: each fade reaches one side of it a little at 50 % and both at 100 %.
            let (low, high) = (120.0, 136.0);
            let halos: Vec<f32> = [0.0, 25.0, 50.0, 75.0, 100.0].iter().map(|w| halo_of(fmt, low, high, &lens(side(100.0, *w)))).collect();
            assert!(halos.windows(2).all(|w| w[1] <= w[0]), "{depth:?}: {halos:?}");
            assert!(halos[4] < 0.75 * halos[0], "{depth:?}: {halos:?}");
            assert_eq!(halos[0], halo_of(fmt, low, high, &none), "a width of 0 reaches no tone");
        }
        // Tones beyond the width keep their sharpening whole.
        assert_eq!(halo_of(fmt, 140.0, 180.0, &lens(shadows(100.0, 50.0))), halo_of(fmt, 140.0, 180.0, &none));
        assert!(halo_of(fmt, 140.0, 180.0, &lens(shadows(100.0, 100.0))) < halo_of(fmt, 140.0, 180.0, &none));
        assert_eq!(halo_of(fmt, 70.0, 110.0, &lens(highlights(100.0, 50.0))), halo_of(fmt, 70.0, 110.0, &none));
        assert!(halo_of(fmt, 70.0, 110.0, &lens(highlights(100.0, 100.0))) < halo_of(fmt, 70.0, 110.0, &none));
    }
}

/// A picture with detail in every direction, values between 0.1 and 0.9.
fn scene(rect: Rect, n: usize, alpha: bool) -> Image {
    let mut img = Image::new(rect, n);
    for (i, px) in img.data.chunks_exact_mut(n).enumerate() {
        let (x, y) = (rect.x0 + (i % rect.width() as usize) as i32, rect.y0 + (i / rect.width() as usize) as i32);
        for (c, v) in px.iter_mut().enumerate() {
            let checks = if ((x + 2 * c as i32).div_euclid(7) + y.div_euclid(5)) % 2 == 0 { 0.3 } else { 0.0 };
            let waves = 0.1 * ((x as f32 * 0.37 + c as f32).sin() + (y as f32 * 0.23).cos() + ((x + y) as f32 * 0.11).sin());
            *v = 0.35 + checks + waves;
        }
        if alpha && let Some(a) = px.last_mut() {
            *a = if (x + 3 * y).rem_euclid(11) == 0 { 0.0 } else { 0.25 + 0.75 * ((x * y).rem_euclid(5) as f32 / 4.0) };
        }
    }
    img
}

fn surface_of(img: &Image, fmt: PixelFormat) -> Surface {
    let mut s = Surface::new(fmt);
    s.write_region(img.rect, &img.data);
    s
}

const BLURS: [SharpenBlur; 3] = [SharpenBlur::Gaussian, SharpenBlur::Lens, SharpenBlur::Motion];

/// With both Fade Amounts at 0 the result is the one without the section, whatever the widths and radii say, for
/// every blur and depth. For Gaussian Blur that is the Gaussian filter itself.
#[test]
fn fade_amounts_of_zero_change_nothing() {
    let rect = Rect::new(-3, -2, 45, 31);
    let idle = fades(SharpenFade { amount: 0.0, width: 100.0, radius: 40.0 }, SharpenFade { amount: 0.0, width: 0.0, radius: 100.0 });
    for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F, PixelFormat::GRAY8] {
        let s = surface_of(&scene(rect, fmt.channels(), fmt.alpha), fmt);
        for blur in BLURS {
            let plain = match blur {
                SharpenBlur::Gaussian => FilterParams::SmartSharpen { amount: 100.0, radius: 3.0, reduce_noise: 0.0 },
                _ => with(blur, SharpenOptions::default()),
            };
            let want = apply_in(&s, &plain, rect, rect, None, rect).read_region(rect);
            for options in [idle, SharpenOptions::default()] {
                let got = apply_in(&s, &with(blur, options), rect, rect, None, rect).read_region(rect);
                assert!(got == want, "{blur:?} in {fmt:?} with {options:?}");
            }
        }
    }
}

/// The fades hold back the sharpening of every blur: black keeps none of it under a full Shadows fade, white none
/// under a full Highlights fade, and a Fade Amount in between lies in between.
#[test]
fn the_fades_hold_back_every_blur() {
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::F32, false);
    for blur in BLURS {
        // An edge from black to middle grey, 32 bits so nothing is clipped: the black side stays black.
        let black = sharpened(fmt, 0.0, 128.0, &with(blur, shadows(100.0, 100.0)));
        assert!(across(&black, 6, 6).iter().all(|v| *v == 0.0), "{blur:?}: {:?}", across(&black, 6, 6));
        assert!(across(&sharpened(fmt, 0.0, 128.0, &with(blur, SharpenOptions::default())), 6, 6).iter().any(|v| *v < -1.0), "{blur:?}");
        let white = sharpened(fmt, 128.0, 255.0, &with(blur, highlights(100.0, 100.0)));
        assert!(across(&white, 0, 6).iter().all(|v| *v == 255.0), "{blur:?}: {:?}", across(&white, 0, 6));

        let halos: Vec<f32> = [0.0, 30.0, 60.0, 100.0].iter().map(|f| halo_of(fmt, 20.0, 60.0, &with(blur, shadows(*f, 50.0)))).collect();
        assert!(halos.windows(2).all(|w| w[1] < w[0]), "{blur:?}: {halos:?}");
        // Both fades at once hold back more than either.
        let both = halo_of(fmt, 64.0, 192.0, &with(blur, fades(fade(100.0, 100.0), fade(100.0, 100.0))));
        for one in [shadows(100.0, 100.0), highlights(100.0, 100.0)] {
            assert!(both < halo_of(fmt, 64.0, 192.0, &with(blur, one)), "{blur:?}");
        }
    }
}

/// The two Radius settings are kept with the filter and do not change the pixels (not measured in #32022).
#[test]
fn the_radius_settings_do_not_change_the_pixels() {
    let rect = Rect::new(0, 0, 40, 30);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    let img = scene(rect, 4, true);
    for blur in BLURS {
        let of = |radius: f32| {
            let half = SharpenFade { amount: 70.0, width: 60.0, radius };
            kernel(&with(blur, fades(half, half)), &img, rect, &ctx)
        };
        assert!(of(1.0) == of(100.0), "{blur:?}");
    }
}

/// The tone of a pixel is its brightness, not each channel's own value: a dark blue is a shadow in all its channels.
#[test]
fn the_tone_is_the_brightness_of_the_pixel() {
    let rect = Rect::new(0, 0, 24, 12);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: false };
    let mut blue = Image::new(rect, 3);
    for (i, px) in blue.data.chunks_exact_mut(3).enumerate() {
        px.copy_from_slice(if i % 24 < 12 { &[0.0, 0.0, 0.6] } else { &[0.0, 0.0, 1.0] });
    }
    let change = |options: SharpenOptions| -> f32 { worst(&kernel(&lens(options), &blue, rect, &ctx), &blue.data) };
    assert!(change(SharpenOptions::default()) > 0.05);
    // Rec. 601 puts pure blue at 11 % brightness: a Shadows fade over the dark half of the range holds most of it back.
    assert!(change(shadows(100.0, 50.0)) < 0.4 * change(SharpenOptions::default()));
    assert_eq!(change(highlights(100.0, 50.0)), change(SharpenOptions::default()));
}

/// Every colour model and channel count runs, also one a filter on a single channel hands over.
#[test]
fn every_colour_model_fades() {
    let rect = Rect::new(0, 0, 30, 20);
    for (mode, channels) in
        [(ColorMode::Grayscale, 1), (ColorMode::Rgb, 3), (ColorMode::Cmyk, 4), (ColorMode::Lab, 3), (ColorMode::Rgb, 1), (ColorMode::Cmyk, 1)]
    {
        for alpha in [false, true] {
            let n = channels + usize::from(alpha);
            let ctx = Ctx { bounds: rect, mode, alpha };
            let img = scene(rect, n, alpha);
            for blur in BLURS {
                let plain = kernel(&with(blur, SharpenOptions::default()), &img, rect, &ctx);
                let faded = kernel(&with(blur, fades(fade(100.0, 100.0), fade(100.0, 100.0))), &img, rect, &ctx);
                assert_eq!(faded.len(), img.data.len());
                assert!(faded.iter().all(|v| v.is_finite()), "{mode:?} x{n} {blur:?}");
                let (kept, all) = (worst(&faded, &img.data), worst(&plain, &img.data));
                assert!(all > 0.0 && kept < all, "{mode:?} x{n} {blur:?}: {kept} of {all}");
                for (before, after) in img.data.chunks_exact(n).zip(faded.chunks_exact(n)).filter(|_| alpha) {
                    assert_eq!(before[n - 1], after[n - 1], "{mode:?} {blur:?} changed coverage");
                    if before[n - 1] == 0.0 {
                        assert_eq!(before, after, "{mode:?} {blur:?} changed a pixel without coverage");
                    }
                }
            }
        }
    }
    // CMYK counts ink: its dark tones are the high values, and a Shadows fade holds those back.
    let ctx = Ctx { bounds: rect, mode: ColorMode::Cmyk, alpha: false };
    let mut ink = Image::new(rect, 4);
    for (i, px) in ink.data.chunks_exact_mut(4).enumerate() {
        px.copy_from_slice(if i % 30 < 15 { &[0.0, 0.0, 0.0, 0.95] } else { &[0.0, 0.0, 0.0, 0.75] });
    }
    let change = |options: SharpenOptions| worst(&kernel(&lens(options), &ink, rect, &ctx), &ink.data);
    assert!(change(shadows(100.0, 50.0)) < 0.75 * change(SharpenOptions::default()));
    assert_eq!(change(highlights(100.0, 50.0)), change(SharpenOptions::default()));
}

/// A pixel gets the same value whichever tile computes it, and a tile reads no further than without a fade.
#[test]
fn tiles_of_any_size_give_the_same_pixels() {
    let rect = Rect::new(-9, -5, 70, 44);
    let options = fades(fade(80.0, 70.0), fade(40.0, 30.0));
    for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F, PixelFormat::GRAY8] {
        let s = surface_of(&scene(rect, fmt.channels(), fmt.alpha), fmt);
        for blur in BLURS {
            let p = with(blur, options);
            let whole = apply_tiled(&s, &p, rect, rect, None, 256, Some(rect)).read_region(rect);
            for tile in [7, 32] {
                let tiled = apply_tiled(&s, &p, rect, rect, None, tile, Some(rect)).read_region(rect);
                assert!(whole == tiled, "{blur:?} in {fmt:?} with tiles of {tile}");
            }
            let plain = match blur {
                SharpenBlur::Gaussian => FilterParams::SmartSharpen { amount: 100.0, radius: 3.0, reduce_noise: 0.0 },
                _ => with(blur, SharpenOptions::default()),
            };
            assert_eq!(p.halo(), plain.halo(), "{blur:?}");
            assert!(matches!(p.halo(), Halo::Radius(r) if r > 0));
        }
    }
}

/// Settings that make no sense give a picture, not a crash.
#[test]
fn hostile_fades_do_not_crash() {
    let rect = Rect::new(0, 0, 24, 18);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    let mut img = scene(rect, 4, true);
    img.data[4 * 30] = f32::NAN;
    img.data[4 * 31 + 1] = f32::INFINITY;
    img.data[4 * 32 + 2] = -1e30;
    let wild = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 1e30, 50.0];
    for blur in BLURS {
        for &amount in &wild {
            for &width in &wild {
                let odd = SharpenFade { amount, width, radius: amount };
                let p = with(blur, fades(odd, odd));
                let _ = p.halo();
                assert_eq!(kernel(&p, &img, rect, &ctx).len(), img.data.len(), "{p:?}");
            }
        }
        let p = with(blur, fades(fade(100.0, 100.0), fade(100.0, 100.0)));
        assert!(kernel(&p, &img, Rect::new(5, 5, 5, 9), &ctx).is_empty());
        assert_eq!(kernel(&p, &img, Rect::new(100, 100, 104, 103), &ctx).len(), 4 * 3 * 4);
        let only_alpha = Image::new(rect, 1);
        assert_eq!(kernel(&p, &only_alpha, rect, &ctx), only_alpha.data);
    }
}

/// A filter stored before the section existed reads back without a fade, one without a fade is stored as it was, and
/// one with fades reads back as written.
#[test]
fn stored_settings_read_back() {
    let old = r#"{"filter":"smartSharpenRemove","amount":100.0,"radius":3.0,"reduceNoise":0.0,"blur":"lens","angle":0.0}"#;
    let plain = lens(SharpenOptions::default());
    assert_eq!(serde_json::from_str::<FilterParams>(old).unwrap(), plain);
    assert_eq!(serde_json::to_string(&plain).unwrap(), old);
    assert_eq!(SharpenOptions::default().shadows, SharpenFade { amount: 0.0, width: 50.0, radius: 1.0 });
    assert_eq!(SharpenOptions::default().highlights, SharpenFade { amount: 0.0, width: 50.0, radius: 1.0 });
    for blur in BLURS {
        let p = with(blur, fades(SharpenFade { amount: 35.0, width: 80.0, radius: 7.0 }, fade(100.0, 20.0)));
        let text = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<FilterParams>(&text).unwrap(), p, "{text}");
        assert_eq!(p.label(), "Smart Sharpen");
    }
    // A part of the settings fills the rest with the defaults.
    let part = r#"{"filter":"smartSharpenRemove","amount":100.0,"radius":3.0,"reduceNoise":0.0,"blur":"lens","options":{"shadows":{"amount":40.0}}}"#;
    assert_eq!(serde_json::from_str::<FilterParams>(part).unwrap(), lens(shadows(40.0, 50.0)));
}
