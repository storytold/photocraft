//! Neon Glow (`filter.gallery.neonGlow`): dark lights, tinted midtones, and signed edges with black ink on white (#28477).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, size: f32, br: f32, glow: [f32; 3], tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::NeonGlow);
    e.set("glowSize", size);
    e.set("glowBrightness", br);
    e.foreground = [0.0, 0.0, 0.0, 1.0];
    e.background = [1.0, 1.0, 1.0, 1.0];
    e.color = [glow[0], glow[1], glow[2], 1.0];
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, bounds, bounds, None, tile, Some(bounds)).read_region(bounds)
}

fn rgb_surface(w: i32, h: i32, fill: impl Fn(i32, i32) -> [f32; 4]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..h {
        for x in 0..w {
            s.write_pixel(x, y, &fill(x, y));
        }
    }
    s
}

#[test]
fn neon_glow_ramp_darkens_lights_tints_midtones_and_respects_brightness() {
    let ramp = rgb_surface(SIDE, 16, |x, y| {
        let v = x as f32 / 255.0;
        let a = if (x + y) % 4 == 0 { 0.35 } else { 0.9 };
        [v, v, v, a]
    });
    let rbounds = Rect::new(0, 0, SIDE, 16);
    let def = render_with(&ramp, rbounds, 5.0, 15.0, [0.0, 0.0, 1.0], 256);
    let b50 = render_with(&ramp, rbounds, 5.0, 50.0, [0.0, 0.0, 1.0], 256);
    let b0 = render_with(&ramp, rbounds, 5.0, 0.0, [0.0, 0.0, 1.0], 256);

    let px_at = |buf: &[f32], x: usize| -> [f32; 3] {
        let i = (8 * SIDE as usize + x) * 4;
        [buf[i] * 255.0, buf[i + 1] * 255.0, buf[i + 2] * 255.0]
    };

    // Transparency unchanged.
    for (idx, p) in def.as_chunks::<4>().0.iter().enumerate() {
        let x = idx as i32 % SIDE;
        let y = idx as i32 / SIDE;
        let expected_a = if (x + y) % 4 == 0 { 0.35 } else { 0.9 };
        assert!((p[3] - expected_a).abs() < 1e-6, "alpha changed at ({x},{y})");
    }

    // Away from edges: black and white both become black; dark tones stay neutral; midtones peak and tint.
    let p0 = px_at(&def, 0);
    let p64 = px_at(&def, 64);
    let p128 = px_at(&def, 128);
    let p255 = px_at(&def, 255);
    assert!(p0[2] < 5.0 && p255[2] < 10.0, "ramp ends must stay black/dark, got p0={p0:?}, p255={p255:?}");
    assert!((p64[0] - p64[2]).abs() < 2.0 && p64[0] > 45.0, "dark tones (x=64) should stay neutral gray ~64: {p64:?}");
    assert!(p128[2] > p128[0] + 20.0 && p128[0] > p64[0] && p128[0] > p255[0] + 50.0, "midtones peak and tint with glow: {p128:?}");

    // Glow Brightness 0 returns all black; Glow Brightness 50 follows source up to ~192 then falls.
    assert!(b0.as_chunks::<4>().0.iter().all(|p| p[0] < 1e-4 && p[1] < 1e-4 && p[2] < 1e-4), "brightness 0 must be all black");
    let b50_128 = px_at(&b50, 128);
    let b50_192 = px_at(&b50, 192);
    let b50_255 = px_at(&b50, 255);
    assert!(
        (b50_128[0] - 128.0).abs() < 10.0 && (b50_192[0] - 192.0).abs() < 12.0 && b50_255[0] < 20.0,
        "brightness 50 ramp broken: 128={b50_128:?}, 192={b50_192:?}, 255={b50_255:?}"
    );

    // Glow Color tinting & white glow color stays neutral.
    let red = render_with(&ramp, rbounds, 5.0, 15.0, [1.0, 0.0, 0.0], 256);
    let white = render_with(&ramp, rbounds, 5.0, 15.0, [1.0, 1.0, 1.0], 256);
    let r128 = px_at(&red, 128);
    assert!(r128[0] > r128[2] + 20.0, "red glow must tint R above B: {r128:?}");
    for p in white.as_chunks::<4>().0 {
        assert!((p[0] - p[1]).abs() < 1e-4 && (p[1] - p[2]).abs() < 1e-4, "white glow color must produce neutral gray: {p:?}");
    }
}

#[test]
fn neon_glow_edges_sign_extent_and_channel_average_and_grayscale() {
    let step = rgb_surface(SIDE, SIDE, |x, _| {
        let v = if x < SIDE / 2 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    let row = 128 * SIDE as usize;
    let at_col = |buf: &[f32], x: usize| buf[(row + x) * 4 + 2] * 255.0;

    let sz0 = render_with(&step, BOUNDS, 0.0, 15.0, [0.0, 0.0, 1.0], 256);
    let sz5 = render_with(&step, BOUNDS, 5.0, 15.0, [0.0, 0.0, 1.0], 256);
    let sz24 = render_with(&step, BOUNDS, 24.0, 15.0, [0.0, 0.0, 1.0], 256);
    let sz_neg = render_with(&step, BOUNDS, -24.0, 15.0, [0.0, 0.0, 1.0], 256);

    // Glow Size 0 produces no edge glow; flat black & flat white stay black.
    assert!(at_col(&sz0, 127) < 1.0 && at_col(&sz0, 128) < 1.0, "size 0 must show no edge glow");

    // Positive Glow Size glows only into the light side (x >= 128).
    assert!(at_col(&sz5, 127) < 1.0, "positive size should leave dark side black");
    assert!(at_col(&sz5, 128) > 180.0 && at_col(&sz5, 160) < 10.0, "size 5 edge glow curve unexpected");

    // Glow Size 24 reaches further than Glow Size 5.
    assert!(at_col(&sz24, 152) > at_col(&sz5, 152) + 40.0, "size 24 must glow further than size 5 at 24px out");

    // Negative Glow Size glows only into the dark side (x < 128).
    assert!(at_col(&sz_neg, 128) < 1.0, "negative size should leave light side black");
    assert!(at_col(&sz_neg, 127) > 180.0 && at_col(&sz_neg, 112) > 80.0, "negative size must glow into dark side");

    // Tile independence even at Glow Size 24.
    let tiled24 = render_with(&step, BOUNDS, 24.0, 15.0, [0.0, 0.0, 1.0], 16);
    let worst = tiled24.iter().zip(&sz24).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-3, "Neon Glow must be tile-independent, worst diff={worst}");

    // Flat colors with the same average of R, G, B come out the same.
    let patch_r = rgb_surface(32, 32, |_, _| [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0]);
    let patch_g = rgb_surface(32, 32, |_, _| [50.0 / 255.0, 200.0 / 255.0, 50.0 / 255.0, 1.0]);
    let patch_b = rgb_surface(32, 32, |_, _| [50.0 / 255.0, 50.0 / 255.0, 200.0 / 255.0, 1.0]);
    let pb = Rect::new(0, 0, 32, 32);
    let or = render_with(&patch_r, pb, 5.0, 15.0, [0.0, 0.0, 1.0], 256);
    let og = render_with(&patch_g, pb, 5.0, 15.0, [0.0, 0.0, 1.0], 256);
    let ob = render_with(&patch_b, pb, 5.0, 15.0, [0.0, 0.0, 1.0], 256);
    assert_eq!(&or[..3], &og[..3], "red and green patches with same mean must match");
    assert_eq!(&og[..3], &ob[..3], "green and blue patches with same mean must match");

    // Grayscale document works without error and keeps ramp midtones brightest.
    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    for y in 0..16 {
        for x in 0..SIDE {
            gray.write_pixel(x, y, &[x as f32 / 255.0, 1.0]);
        }
    }
    let out_g = render_with(&gray, Rect::new(0, 0, SIDE, 16), 5.0, 15.0, [0.0, 0.0, 1.0], 256);
    let g_mid = out_g[(8 * SIDE as usize + 128) * 2] * 255.0;
    let g_end = out_g[(8 * SIDE as usize + 255) * 2] * 255.0;
    assert!(g_mid > 60.0 && g_end < 15.0, "grayscale midtone should peak and white fall dark: mid={g_mid}, end={g_end}");
}

#[test]
fn neon_glow_custom_colours_keep_luminance_mix_and_blur() {
    let bounds = Rect::new(0, 0, 32, 4);
    let step = rgb_surface(32, 4, |x, _| {
        let v = if x < 16 { 0.25 } else { 0.5 };
        [v, v, v, 1.0]
    });
    let black = [0.0, 0.0, 0.0, 1.0];
    let white = [1.0, 1.0, 1.0, 1.0];
    let red = [1.0, 0.0, 0.0, 1.0];
    let blue = [0.0, 0.0, 1.0, 1.0];
    for (foreground, background) in [(red, white), (black, blue), (red, blue)] {
        let render = |size, brightness, tile| {
            let mut e = GalleryEffect::new(GalleryFilter::NeonGlow);
            e.foreground = foreground;
            e.background = background;
            e.color = [0.0, 1.0, 0.0, 1.0];
            e.set("glowSize", size);
            e.set("glowBrightness", brightness);
            apply_tiled(&step, &FilterParams::FilterGallery { effects: vec![e] }, bounds, bounds, None, tile, Some(bounds)).read_region(bounds)
        };

        let unlit = render(0.0, 0.0, 32);
        for (c, &v) in unlit.as_chunks::<4>().0[16][..3].iter().enumerate() {
            assert!((v - (foreground[c] + background[c]) * 0.5).abs() < 1e-6, "brightness 0 should keep the luminance mix");
        }

        let lit = render(0.0, 15.0, 32);
        let green = |x: usize| lit[x * 4 + 1];
        assert!(green(15) > green(14), "the legacy blur should read across the edge at size 0");
        for size in [-24.0, 0.0, 24.0] {
            assert_eq!(render(size, 15.0, 16), render(size, 15.0, 32), "legacy blur must agree across tiles at size {size}");
        }
    }
}

#[test]
fn neon_glow_keeps_extreme_f32_colours_finite() {
    let bounds = Rect::new(0, 0, 32, 4);
    let hdr = rgb_surface(32, 4, |x, _| match x % 4 {
        0 => [2e38, 2e38, 2e38, 1.0],
        1 => [-f32::MAX, -f32::MAX, -f32::MAX, 1.0],
        2 => [f32::MAX, f32::MAX, -f32::MAX, 1.0],
        _ => [0.5, 0.5, 0.5, 1.0],
    });
    for size in [-24.0, 0.0, 24.0] {
        let result = render_with(&hdr, bounds, size, 15.0, [0.0, 0.0, 1.0], 16);
        assert!(result.iter().all(|v| v.is_finite()), "finite input should produce finite output at size {size}");
    }
}

#[test]
fn neon_glow_ignores_the_colour_hidden_under_transparent_pixels() {
    let bounds = Rect::new(0, 0, 32, 4);
    let with_hidden = |hidden: f32| rgb_surface(32, 4, |x, _| if x < 16 { [1.0, 1.0, 1.0, 1.0] } else { [hidden, hidden, hidden, 0.0] });
    for size in [-5.0, 5.0] {
        let white = render_with(&with_hidden(1.0), bounds, size, 15.0, [0.0, 0.0, 1.0], 32);
        let black = render_with(&with_hidden(0.0), bounds, size, 15.0, [0.0, 0.0, 1.0], 32);
        for (i, (a, b)) in white.as_chunks::<4>().0.iter().zip(black.as_chunks::<4>().0).enumerate() {
            if a[3] > 0.0 {
                assert_eq!(a, b, "the visible pixel {i} at size {size} must not depend on the colour under transparent ones");
            }
        }
    }
}

#[test]
fn neon_glow_does_not_depend_on_tiles_beside_an_extreme_highlight() {
    let bounds = Rect::new(0, 0, SIDE, 1);
    let row = rgb_surface(SIDE, 1, |x, _| {
        let v = if x == 0 { 2f32.powi(80) } else { 1.0 };
        [v, v, v, 1.0]
    });
    let whole = render_with(&row, bounds, 5.0, 15.0, [0.0, 0.0, 1.0], 256);
    let tiled = render_with(&row, bounds, 5.0, 15.0, [0.0, 0.0, 1.0], 16);
    let worst = whole.iter().zip(&tiled).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-3, "an extreme highlight must not make the glow depend on the tiles, worst diff={worst}");
}

/// 32 Neon Glows of the largest size are the most the gallery accepts; their reach must still fit one tile's source window.
#[test]
fn a_full_stack_of_wide_neon_glows_fits_the_window_limit() {
    let mut e = GalleryEffect::new(GalleryFilter::NeonGlow);
    e.foreground = [0.0, 0.0, 0.0, 1.0];
    e.background = [1.0, 1.0, 1.0, 1.0];
    e.set("glowSize", 24.0);
    let stack = |brightness: f32| {
        let mut e = e.clone();
        e.set("glowBrightness", brightness);
        vec![e; 32]
    };
    assert_eq!(crate::artistic_fx::reach(&stack(0.0)), 0, "solid Foreground reads no neighbour");

    // The guard counts a tile's whole window, wherever the image ends, so the tile must leave room for the reach.
    let effects = stack(15.0);
    let reach = crate::artistic_fx::reach(&effects) as usize;
    let params = FilterParams::FilterGallery { effects };
    let auto = crate::auto_tile(&params, BOUNDS);
    let tile = crate::fit_gallery_tile(&params, BOUNDS, 4, auto);
    assert!(tile > 0 && tile < auto, "the tile must narrow for a reach of {reach}, got {tile} of {auto}");
    let samples = (tile as usize + 2 * reach).pow(2) * (4 + 12);
    assert!(samples <= crate::WINDOW_SAMPLE_LIMIT, "a tile's window must fit the limit, holds {samples}");
    let row = Rect::new(0, 0, auto, 1);
    let source = rgb_surface(auto, 1, |_, _| [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(crate::surface_auto_tile(&source, &params, BOUNDS), tile, "the automatic entry points run the narrowed tile");
    // A tile the caller passes stays as it is, even when its number equals the automatic one: its window is refused, not narrowed.
    let explicit = crate::apply_tiled_with(&source, &params, row, row, None, auto, Some(row), &photocraft_raster::Interrupt::NONE);
    assert!(explicit.is_none(), "an explicit tile of {auto} px must not be narrowed");
}
