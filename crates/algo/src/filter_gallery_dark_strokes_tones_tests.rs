//! #28549: Dark Strokes adjusts tones by a per-layer levels stretch on each pixel's largest
//! channel between quantiles set by Black Intensity and White Intensity (5% per unit), keeping
//! hues intact and pixels at 255 unchanged, identically across tiles and sub-area previews.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_in, apply_tiled, working_bytes};

fn dark_strokes(balance: f32, black: f32, white: f32) -> FilterParams {
    let mut e = GalleryEffect::new(GalleryFilter::DarkStrokes);
    e.values.insert("balance".into(), balance);
    e.values.insert("blackIntensity".into(), black);
    e.values.insert("whiteIntensity".into(), white);
    FilterParams::FilterGallery { effects: vec![e] }
}

fn test_surface(pad_white_to: i32) -> Surface {
    let mut s = Surface::new(PixelFormat::RGBA8);
    let mut buf = vec![1.0_f32; (pad_white_to * pad_white_to * 4) as usize];
    let set = |buf: &mut [f32], x: i32, y: i32, r: u8, g: u8, b: u8| {
        let i = ((y * pad_white_to + x) * 4) as usize;
        buf[i] = f32::from(r) / 255.0;
        buf[i + 1] = f32::from(g) / 255.0;
        buf[i + 2] = f32::from(b) / 255.0;
        buf[i + 3] = 1.0;
    };
    for y in 0..256 {
        for x in 0..256 {
            let (r, g, b) = match y / 64 {
                0 => (x as u8, x as u8, x as u8),
                1 => match x / 64 {
                    0 => (200, 50, 50),
                    1 => (50, 200, 50),
                    2 => (50, 50, 200),
                    _ => (255, 128, 0),
                },
                2 => {
                    if (112..144).contains(&x) && (144..176).contains(&y) {
                        (128, 128, 128)
                    } else if x < 128 {
                        (0, 0, 0)
                    } else {
                        (255, 255, 255)
                    }
                }
                _ => {
                    if ((x / 8) + (y / 8)) % 2 == 0 {
                        (0, 0, 0)
                    } else {
                        (255, 255, 255)
                    }
                }
            };
            set(&mut buf, x, y, r, g, b);
        }
    }
    s.write_region(Rect::new(0, 0, pad_white_to, pad_white_to), &buf);
    s
}

fn mean_rgb(s: &Surface, r: Rect) -> [f32; 3] {
    let px = s.read_region(r);
    let mut sum = [0.0_f64; 3];
    let n = (px.len() / 4) as f64;
    for p in px.as_chunks::<4>().0 {
        sum[0] += f64::from(p[0]);
        sum[1] += f64::from(p[1]);
        sum[2] += f64::from(p[2]);
    }
    [(sum[0] / n * 255.0) as f32, (sum[1] / n * 255.0) as f32, (sum[2] / n * 255.0) as f32]
}

#[test]
fn dark_strokes_stretches_by_layer_quantiles_keeps_hue_and_matches_preview_and_tiles() {
    let s = test_surface(256);
    let bounds = Rect::new(0, 0, 256, 256);
    let defaults = apply_in(&s, &dark_strokes(5.0, 6.0, 2.0), bounds, bounds, None, bounds);

    // Defaults darken by the post-stroke layer quantiles and scale the other channels proportionally
    // (`R / G == 4.0`, `R / B == 4.0`), while pixels with max channel 255 (Orange) stay untouched.
    let red = mean_rgb(&defaults, Rect::new(16, 80, 48, 112));
    assert!(red[0] < 195.0 && red[0] > 140.0, "default red darkened from 200: {red:?}");
    assert!((red[0] / red[1] - 4.0).abs() < 0.05 && (red[0] / red[2] - 4.0).abs() < 0.05, "red hue kept: {red:?}");
    let green = mean_rgb(&defaults, Rect::new(80, 80, 112, 112));
    assert!((green[1] / green[0] - 4.0).abs() < 0.05 && (green[1] / green[2] - 4.0).abs() < 0.05, "green hue kept: {green:?}");
    let blue = mean_rgb(&defaults, Rect::new(144, 80, 176, 112));
    assert!((blue[2] / blue[0] - 4.0).abs() < 0.05 && (blue[2] / blue[1] - 4.0).abs() < 0.05, "blue hue kept: {blue:?}");
    let orange = mean_rgb(&defaults, Rect::new(208, 80, 240, 112));
    assert!((orange[0] - 255.0).abs() < 1.0 && (orange[1] - 128.0).abs() < 2.0 && orange[2] < 1.0, "default orange: {orange:?}");

    // Growing canvas with white shifts the 30% black point past 200: patches go black, orange stays.
    let big = test_surface(512);
    let big_bounds = Rect::new(0, 0, 512, 512);
    let big_out = apply_in(&big, &dark_strokes(5.0, 6.0, 2.0), big_bounds, big_bounds, None, big_bounds);
    let big_red = mean_rgb(&big_out, Rect::new(16, 80, 48, 112));
    let big_orange = mean_rgb(&big_out, Rect::new(208, 80, 240, 112));
    assert!(big_red[0] < 2.0 && big_red[1] < 2.0 && big_red[2] < 2.0, "512x512 red must crush to black: {big_red:?}");
    assert!((big_orange[0] - 255.0).abs() < 1.0 && (big_orange[1] - 128.0).abs() < 2.0, "512x512 orange must stay: {big_orange:?}");

    // When >30% of the layer stays pure black and >10% stays pure white (with `BI=6`, `WI=2`),
    // neither black point nor white point moves: flat gray (128) and Red (200,50,50) stay unchanged,
    // and Balance 0 vs 10 does not shift flat gray or turn orange brown.
    let mut anchored = Surface::new(PixelFormat::RGBA8);
    let mut abuf = vec![0.0_f32; 256 * 256 * 4];
    for y in 0..256 {
        for x in 0..256 {
            let i = (y * 256 + x) * 4;
            let c = if y < 100 {
                [0.0, 0.0, 0.0, 1.0] // ~39% pure black (> 30%)
            } else if y >= 200 {
                [1.0, 1.0, 1.0, 1.0] // ~21% pure white (> 10%)
            } else if x < 85 {
                [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0]
            } else if x < 170 {
                [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]
            } else {
                [1.0, 128.0 / 255.0, 0.0, 1.0]
            };
            abuf[i..i + 4].copy_from_slice(&c);
        }
    }
    anchored.write_region(bounds, &abuf);
    for bal in [0.0, 5.0, 10.0] {
        let out = apply_in(&anchored, &dark_strokes(bal, 6.0, 2.0), bounds, bounds, None, bounds);
        let ar = mean_rgb(&out, Rect::new(20, 120, 65, 180));
        let ag = mean_rgb(&out, Rect::new(105, 120, 150, 180));
        let ao = mean_rgb(&out, Rect::new(190, 120, 235, 180));
        assert!((ar[0] - 200.0).abs() < 1.5 && (ar[1] - 50.0).abs() < 1.5, "anchored bal={bal} red: {ar:?}");
        assert!((ag[0] - 128.0).abs() < 1.5, "anchored bal={bal} gray: {ag:?}");
        assert!((ao[0] - 255.0).abs() < 1.0 && (ao[1] - 128.0).abs() < 1.5, "anchored bal={bal} orange: {ao:?}");
    }

    // Black Intensity 0 leaves the dark end untouched (Red ~ 200, Gray ~ 128).
    let bi0 = apply_in(&s, &dark_strokes(5.0, 0.0, 2.0), bounds, bounds, None, bounds);
    let bi0_red = mean_rgb(&bi0, Rect::new(16, 80, 48, 112));
    let bi0_gray = mean_rgb(&bi0, Rect::new(120, 152, 136, 168));
    assert!((bi0_red[0] - 200.0).abs() < 2.0, "BI=0 red: {bi0_red:?}");
    assert!((bi0_gray[0] - 128.0).abs() < 2.0, "BI=0 gray: {bi0_gray:?}");

    // Black Intensity 10 darkens Gray square to 0 while Orange stays (255, 128, 0).
    let bi10 = apply_in(&s, &dark_strokes(5.0, 10.0, 2.0), bounds, bounds, None, bounds);
    let bi10_gray = mean_rgb(&bi10, Rect::new(120, 152, 136, 168));
    let bi10_orange = mean_rgb(&bi10, Rect::new(208, 80, 240, 112));
    assert!(bi10_gray[0] < 2.0, "BI=10 gray square must be black: {bi10_gray:?}");
    assert!((bi10_orange[0] - 255.0).abs() < 1.0 && (bi10_orange[1] - 128.0).abs() < 2.0, "BI=10 orange: {bi10_orange:?}");

    // White Intensity 10 keeps hues proportional (Red/Green/Blue stay saturated, not mixed with white).
    let wi10 = apply_in(&s, &dark_strokes(5.0, 6.0, 10.0), bounds, bounds, None, bounds);
    let wi10_green = mean_rgb(&wi10, Rect::new(80, 80, 112, 112));
    assert!(wi10_green[1] > 250.0 && wi10_green[0] < 72.0 && wi10_green[2] < 72.0, "WI=10 green must preserve hue: {wi10_green:?}");
    assert!((wi10_green[1] / wi10_green[0] - 4.0).abs() < 0.05, "WI=10 green hue ratio: {wi10_green:?}");
    let gray = mean_rgb(&defaults, Rect::new(120, 152, 136, 168));
    let wi10_gray = mean_rgb(&wi10, Rect::new(120, 152, 136, 168));
    assert!(wi10_gray[0] > gray[0] + 40.0 && wi10_gray[0] < 250.0, "WI=10 gray lifted over defaults ({gray:?}): {wi10_gray:?}");

    // Balance 0 vs 10 keeps Orange at (255, 128, 0).
    let bal10 = apply_in(&s, &dark_strokes(10.0, 6.0, 2.0), bounds, bounds, None, bounds);
    let bal10_orange = mean_rgb(&bal10, Rect::new(208, 80, 240, 112));
    assert!((bal10_orange[0] - 255.0).abs() < 1.0 && (bal10_orange[1] - 128.0).abs() < 2.0, "Balance 10 orange: {bal10_orange:?}");

    // Tile independence & sub-area preview agreement with full-layer OK.
    let tiled_32 = apply_tiled(&s, &dark_strokes(5.0, 6.0, 2.0), bounds, bounds, None, 32, None);
    assert_eq!(tiled_32.read_region(bounds), defaults.read_region(bounds), "must be tile-independent");
    let preview_rect = Rect::new(16, 80, 80, 144);
    let preview = apply_in(&s, &dark_strokes(5.0, 6.0, 2.0), preview_rect, bounds, None, bounds);
    assert_eq!(preview.read_region(preview_rect), defaults.read_region(preview_rect), "preview crop must match full-layer OK");
}

#[test]
fn dark_strokes_single_tone_crossed_shares_stack_and_grayscale_stay_valid() {
    // Single tone and crossed shares (BI=10, WI=10 -> 50% + 50%): check both U8 and F32 so NaN/Inf remain observable.
    for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA32F] {
        let mut flat = Surface::new(fmt);
        flat.write_region(Rect::new(0, 0, 32, 32), &[0.5_f32, 0.5, 0.5, 0.75].repeat(32 * 32));
        let flat_r = Rect::new(0, 0, 32, 32);
        let out = apply_in(&flat, &dark_strokes(5.0, 10.0, 10.0), flat_r, flat_r, None, flat_r);
        for px in out.read_region(Rect::new(0, 0, 32, 32)).as_chunks::<4>().0 {
            assert!(px[0].is_finite() && (0.0..=1.0).contains(&px[0]));
            assert!((px[3] - 0.75).abs() < 1e-3, "alpha must be preserved");
        }
    }

    // A layer that is one mid-tone keeps it at the default settings: the tone both quantiles land on is not crushed to black.
    for fmt in [PixelFormat::RGBA8, PixelFormat::RGBA32F] {
        let mut flat = Surface::new(fmt);
        let flat_r = Rect::new(0, 0, 32, 32);
        flat.write_region(flat_r, &[200.0_f32 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0].repeat(32 * 32));
        let out = apply_in(&flat, &dark_strokes(5.0, 6.0, 2.0), flat_r, flat_r, None, flat_r);
        let mean = mean_rgb(&out, Rect::new(8, 8, 24, 24));
        assert!((mean[0] - 200.0).abs() < 2.0 && (mean[1] - 50.0).abs() < 2.0, "{fmt:?}: flat red must stay: {mean:?}");
    }

    // A very small channel value scales to finite channels (no infinite factor times a zero channel).
    let tiny = 1e-40_f32;
    let row = Rect::new(0, 0, 5, 1);
    let mut f32_row = Surface::new(PixelFormat::RGBA32F);
    let mut data = Vec::new();
    for px in [[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [tiny, tiny / 2.0, 0.0], [1.0, 1.0, 1.0]] {
        data.extend_from_slice(&[px[0], px[1], px[2], 1.0]);
    }
    f32_row.write_region(row, &data);
    let out = apply_in(&f32_row, &dark_strokes(5.0, 0.0, 10.0), row, row, None, row);
    assert!(out.read_region(row).iter().all(|v| v.is_finite()), "tiny channels must stay finite");

    // A finite negative channel beside a tiny one ends black, not as no number.
    let neg_row = Rect::new(0, 0, 3, 1);
    let mut neg = Surface::new(PixelFormat::RGBA32F);
    let neg_data = [-1.0, tiny, 0.0, 1.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0];
    neg.write_region(neg_row, &neg_data);
    let out = apply_in(&neg, &dark_strokes(5.0, 6.0, 2.0), neg_row, neg_row, None, neg_row);
    assert!(out.read_region(neg_row).iter().all(|v| v.is_finite()), "negative channels must stay finite");

    // Stack with another effect before and after Dark Strokes is tile-independent.
    let s = test_surface(256);
    let bounds = Rect::new(0, 0, 256, 256);
    let mut e0 = GalleryEffect::new(GalleryFilter::Grain);
    e0.values.insert("intensity".into(), 20.0);
    let mut ds = GalleryEffect::new(GalleryFilter::DarkStrokes);
    let mut e2 = GalleryEffect::new(GalleryFilter::DiffuseGlow);
    ds.values.insert("blackIntensity".into(), 6.0);
    e2.values.insert("glowAmount".into(), 4.0);
    let stack = FilterParams::FilterGallery { effects: vec![e0, ds, e2] };
    let t256 = apply_tiled(&s, &stack, bounds, bounds, None, 256, None);
    let t32 = apply_tiled(&s, &stack, bounds, bounds, None, 32, None);
    assert_eq!(t256.read_region(bounds), t32.read_region(bounds), "stack with Dark Strokes must be tile-independent");

    // Grayscale document works without errors and preserves alpha (both U8 and F32).
    for fmt in [PixelFormat::GRAYA8, PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true)] {
        let mut gs = Surface::new(fmt);
        let mut gbuf = Vec::with_capacity(64 * 64 * 2);
        for y in 0..64 {
            for x in 0..64 {
                gbuf.push(x as f32 / 63.0);
                gbuf.push(if y < 32 { 0.5 } else { 1.0 });
            }
        }
        gs.write_region(Rect::new(0, 0, 64, 64), &gbuf);
        let g_r = Rect::new(0, 0, 64, 64);
        let g_out = apply_in(&gs, &dark_strokes(5.0, 6.0, 2.0), g_r, g_r, None, g_r);
        let res = g_out.read_region(Rect::new(0, 0, 64, 64));
        assert!(res.as_chunks::<2>().0.iter().all(|p| p[0].is_finite()));
        assert!((res[1] - 0.5).abs() < 1e-2);
    }
}

#[test]
fn dark_strokes_ignores_transparent_hidden_pixels_keeps_endpoint_shares_and_accounts_memory() {
    // Transparent pixels storing black on 90%+ of the canvas must not collapse visible midtones,
    // and an all-transparent layer must stay valid without panicking.
    let sparse_bounds = Rect::new(0, 0, 320, 320);
    let mut sparse = Surface::new(PixelFormat::RGBA8);
    let mut sbuf = vec![0.0_f32; 320 * 320 * 4]; // alpha=0, RGB=[0,0,0] (>93% of canvas)
    for y in 120..204 {
        for x in 120..200 {
            let i = (y * 320 + x) * 4;
            let c = if y < 155 {
                [0.0, 0.0, 0.0, 1.0] // >30% of visible remains pure black after blur
            } else if y < 175 {
                [0.5, 0.5, 0.5, 1.0]
            } else {
                [1.0, 1.0, 1.0, 1.0] // >10% of visible remains pure white after blur
            };
            sbuf[i..i + 4].copy_from_slice(&c);
        }
    }
    sparse.write_region(sparse_bounds, &sbuf);
    let sparse_out = apply_in(&sparse, &dark_strokes(5.0, 6.0, 2.0), sparse_bounds, sparse_bounds, None, sparse_bounds);
    let mid = mean_rgb(&sparse_out, Rect::new(136, 164, 184, 166));
    assert!((mid[0] - 128.0).abs() < 2.0, "transparent black must not blow out visible gray: {mid:?}");

    let bounds = Rect::new(0, 0, 64, 64);
    let all_hidden = Surface::new(PixelFormat::RGBA8);
    let hidden_out = apply_in(&all_hidden, &dark_strokes(5.0, 6.0, 2.0), bounds, bounds, None, bounds);
    assert!(hidden_out.read_region(bounds).iter().all(|v| v.is_finite()));

    // Endpoint-share rounding guard: 3x1 [black, 0.5 gray, white] has 33.3% black and 33.3% white
    // (> 30% for intensity 6), so neither BI=6/WI=2 nor BI=2/WI=6 may move the gray pixel.
    let row3 = Rect::new(0, 0, 3, 1);
    let mut r3 = Surface::new(PixelFormat::RGBA32F);
    r3.write_region(row3, &[0.0, 0.0, 0.0, 1.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0]);
    for (bi, wi) in [(6.0, 2.0), (2.0, 6.0)] {
        let out = apply_in(&r3, &dark_strokes(5.0, bi, wi), row3, row3, None, row3);
        let px = out.read_region(row3);
        assert!((px[4] - 0.5).abs() < 1e-5, "3x1 gray shifted at BI={bi}, WI={wi}: {:?}", &px[4..7]);
    }
    // Exact-threshold share (30% black, 30% white at BI=6, WI=6) also stays anchored.
    let row10 = Rect::new(0, 0, 10, 1);
    let mut r10 = Surface::new(PixelFormat::RGBA32F);
    let mut b10 = Vec::with_capacity(40);
    for i in 0..10 {
        let v = if i < 3 {
            0.0
        } else if i < 7 {
            0.5
        } else {
            1.0
        };
        b10.extend_from_slice(&[v, v, v, 1.0]);
    }
    r10.write_region(row10, &b10);
    let out10 = apply_in(&r10, &dark_strokes(5.0, 6.0, 6.0), row10, row10, None, row10);
    let px10 = out10.read_region(row10);
    assert!((px10[5 * 4] - 0.5).abs() < 1e-5, "10x1 exact-threshold gray shifted: {:?}", &px10[20..24]);

    // Admission accounts for Dark Strokes' whole-image working buffers and Glass whole-image prefix.
    let big = Rect::new(0, 0, 4096, 4096);
    let pencil = GalleryEffect::new(GalleryFilter::ColoredPencil);
    let ds = GalleryEffect::new(GalleryFilter::DarkStrokes);
    let glass = GalleryEffect::new(GalleryFilter::Glass);
    let ds_bytes = working_bytes(&FilterParams::FilterGallery { effects: vec![ds.clone()] }, big, big, 4);
    let pencil_bytes = working_bytes(&FilterParams::FilterGallery { effects: vec![pencil.clone()] }, big, big, 4);
    assert!(ds_bytes > pencil_bytes && ds_bytes >= 4096 * 4096 * 28, "ds_bytes={ds_bytes}");

    let glass_ds = working_bytes(&FilterParams::FilterGallery { effects: vec![glass.clone(), ds] }, big, big, 4);
    let glass_only = working_bytes(&FilterParams::FilterGallery { effects: vec![glass] }, big, big, 4);
    assert!(glass_ds > glass_only && glass_ds - ds_bytes >= 4096 * 4096 * 40, "glass_ds={glass_ds}, ds_bytes={ds_bytes}");

    // Effects before Dark Strokes run over the whole image once during preparation, Cutout or not, and the tiles start after
    // the last Dark Strokes: admission charges that pass.
    let stack = |effects: Vec<GalleryEffect>| working_bytes(&FilterParams::FilterGallery { effects }, big, big, 4);
    let glowing = GalleryEffect::new(GalleryFilter::GlowingEdges);
    let ds = GalleryEffect::new(GalleryFilter::DarkStrokes);
    let pencil_ds = stack(vec![pencil, ds.clone()]);
    let glowing_ds = stack(vec![glowing, ds.clone()]);
    assert!(pencil_ds >= ds_bytes + 4096 * 4096 * 48 - 4096 * 4096 * 28, "pencil_ds={pencil_ds}, ds_bytes={ds_bytes}");
    assert!(glowing_ds >= ds_bytes + 4096 * 4096 * 20, "glowing_ds={glowing_ds}, ds_bytes={ds_bytes}");
}

#[test]
fn dark_strokes_stretches_distinct_tone_points_however_close() {
    // Tone points a hair apart still stretch linearly, and a tone just below white is not exempt as white.
    let row = Rect::new(0, 0, 3, 1);
    let stretch = |tones: [f32; 3]| {
        let mut s = Surface::new(PixelFormat::RGBA32F);
        let data: Vec<f32> = tones.iter().flat_map(|&v| [v, v, v, 1.0]).collect();
        s.write_region(row, &data);
        let out = apply_in(&s, &dark_strokes(5.0, 2.0, 2.0), row, row, None, row).read_region(row);
        [out[0], out[4], out[8]]
    };
    let tiny = stretch([0.0, 2e-7, 4e-7]);
    assert!((tiny[1] - 0.5).abs() < 0.05 && (tiny[2] - 1.0).abs() < 1e-3, "tiny span left unstretched: {tiny:?}");
    let near_white = stretch([0.999_998_8, 0.999_999_05, 1.0]);
    assert!((near_white[1] - 0.2).abs() < 0.05, "tone just below white was skipped: {near_white:?}");
}

#[test]
fn dark_strokes_stack_is_tile_independent_with_a_cutout_before_and_effects_around() {
    let s = test_surface(256);
    let bounds = Rect::new(0, 0, 256, 256);
    let mut ds = GalleryEffect::new(GalleryFilter::DarkStrokes);
    ds.values.insert("blackIntensity".into(), 6.0);
    for effects in [
        vec![GalleryEffect::new(GalleryFilter::DryBrush), ds.clone()],
        vec![GalleryEffect::new(GalleryFilter::Cutout), GalleryEffect::new(GalleryFilter::DryBrush), ds.clone()],
        vec![GalleryEffect::new(GalleryFilter::Cutout), ds.clone(), GalleryEffect::new(GalleryFilter::DryBrush)],
    ] {
        let stack = FilterParams::FilterGallery { effects };
        let whole = apply_tiled(&s, &stack, bounds, bounds, None, 256, None);
        let tiled = apply_tiled(&s, &stack, bounds, bounds, None, 32, None);
        assert_eq!(whole.read_region(bounds), tiled.read_region(bounds));
    }
}
