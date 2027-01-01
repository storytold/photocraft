//! Ink Outlines tone stretch and whole-layer black/white points (#28554).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_in, apply_tiled, artistic_fx, output_area, working_bytes};

/// The 256×256 RGB 8-bit reference test image from #28554:
/// - rows 0..64: gray ramp (column x has value x)
/// - rows 64..128: four 64 px flat patches (200,50,50; 50,200,50; 50,50,200; 255,128,0)
/// - rows 128..192: black left half, white right half, 32×32 gray-128 square across the border
/// - rows 192..256: 8 px black and white checker
fn test_image_256() -> Surface {
    let b = Rect::new(0, 0, 256, 256);
    let mut data = vec![0.0f32; 256 * 256 * 4];
    for y in 0..256usize {
        for x in 0..256usize {
            let [r, g, bl] = if y < 64 {
                let v = x as f32 / 255.0;
                [v, v, v]
            } else if y < 128 {
                match x / 64 {
                    0 => [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0],
                    1 => [50.0 / 255.0, 200.0 / 255.0, 50.0 / 255.0],
                    2 => [50.0 / 255.0, 50.0 / 255.0, 200.0 / 255.0],
                    _ => [1.0, 128.0 / 255.0, 0.0],
                }
            } else if y < 192 {
                if (112..144).contains(&x) && (144..176).contains(&y) {
                    let v = 128.0 / 255.0;
                    [v, v, v]
                } else if x < 128 {
                    [0.0, 0.0, 0.0]
                } else {
                    [1.0, 1.0, 1.0]
                }
            } else if ((x / 8) + (y / 8)) % 2 == 0 {
                [0.0, 0.0, 0.0]
            } else {
                [1.0, 1.0, 1.0]
            };
            let o = (y * 256 + x) * 4;
            data[o] = r;
            data[o + 1] = g;
            data[o + 2] = bl;
            data[o + 3] = 1.0;
        }
    }
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.write_region(b, &data);
    s
}

/// The test image with a flat 64-row band of each grey in `bands` appended below it, and the
/// bounds of the result. The shares of black and white are counted after the outlines are drawn
/// (which blur the edges of the checker), so the bands keep them where a test needs them.
fn test_image_with_bands(bands: &[f32]) -> (Surface, Rect) {
    let base = Rect::new(0, 0, 256, 256);
    let b = Rect::new(0, 0, 256, 256 + 64 * bands.len() as i32);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    s.write_region(base, &test_image_256().read_region(base));
    for (i, v) in bands.iter().enumerate() {
        let y = 256 + 64 * i as i32;
        s.fill_rect(Rect::new(0, y, 256, y + 64), &[*v, *v, *v, 1.0]);
    }
    (s, b)
}

fn ink_outlines(stroke: f32, dark: f32, light: f32) -> GalleryEffect {
    let mut e = GalleryEffect::new(GalleryFilter::InkOutlines);
    e.set("strokeLength", stroke);
    e.set("darkIntensity", dark);
    e.set("lightIntensity", light);
    e
}

fn run_ink(src: &Surface, bounds: Rect, area: Rect, effect: GalleryEffect, tile: i32) -> Surface {
    let fp = FilterParams::FilterGallery { effects: vec![effect] };
    apply_tiled(src, &fp, area, bounds, None, tile, Some(bounds))
}

fn mean_rgb(s: &Surface, r: Rect) -> [f32; 3] {
    let px = s.read_region(r);
    let mut sum = [0.0f64; 3];
    let mut count = 0usize;
    for chunk in px.as_chunks::<4>().0 {
        sum[0] += f64::from(chunk[0]);
        sum[1] += f64::from(chunk[1]);
        sum[2] += f64::from(chunk[2]);
        count += 1;
    }
    let n = count.max(1) as f64;
    [(sum[0] / n) as f32, (sum[1] / n) as f32, (sum[2] / n) as f32]
}

fn max_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

fn patch_diff(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).abs().max((a[1] - b[1]).abs()).max((a[2] - b[2]).abs())
}

// Interior rectangles (inset from borders so outlines and stroke blur stay out).
const RED_INNER: Rect = Rect::new(12, 76, 52, 116);
const GREEN_INNER: Rect = Rect::new(76, 76, 116, 116);
const BLUE_INNER: Rect = Rect::new(140, 76, 180, 116);
const ORANGE_INNER: Rect = Rect::new(204, 76, 244, 116);
const GRAY_INNER: Rect = Rect::new(120, 152, 136, 168);

#[test]
fn defaults_keep_flat_patches_unchanged_with_enough_black_and_white() {
    // Black and white bands keep more than 20% black and 10% white after the outlines are drawn.
    let (src, b) = test_image_with_bands(&[0.0, 1.0]);
    let out = run_ink(&src, b, b, GalleryEffect::new(GalleryFilter::InkOutlines), 256);

    for (name, rect, expected) in [
        ("red", RED_INNER, [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0]),
        ("green", GREEN_INNER, [50.0 / 255.0, 200.0 / 255.0, 50.0 / 255.0]),
        ("blue", BLUE_INNER, [50.0 / 255.0, 50.0 / 255.0, 200.0 / 255.0]),
        ("orange", ORANGE_INNER, [1.0, 128.0 / 255.0, 0.0]),
        ("gray", GRAY_INNER, [128.0 / 255.0; 3]),
    ] {
        let got = mean_rgb(&out, rect);
        let d = patch_diff(got, expected);
        assert!(d < 0.01, "{name} changed at defaults: got {got:?}, expected {expected:?} (diff {d})");
    }
}

#[test]
fn dark_intensity_50_blacks_out_midtones_and_keeps_orange() {
    // A white band puts the darkest 50% of the drawn layer at the 200 of the patches.
    let (src, b) = test_image_with_bands(&[1.0]);
    let out = run_ink(&src, b, b, ink_outlines(4.0, 50.0, 10.0), 256);

    for (name, rect) in [("red", RED_INNER), ("green", GREEN_INNER), ("blue", BLUE_INNER), ("gray", GRAY_INNER)] {
        let got = mean_rgb(&out, rect);
        assert!(patch_diff(got, [0.0; 3]) < 0.01, "{name} should be black at Dark Intensity 50, got {got:?}");
    }
    let orange = mean_rgb(&out, ORANGE_INNER);
    let expected_orange = [1.0, 128.0 / 255.0, 0.0];
    assert!(patch_diff(orange, expected_orange) < 0.01, "orange should stay unchanged at Dark Intensity 50, got {orange:?}");

    // Stronger Dark Intensity darkens midtones monotonically while keeping orange.
    let out30 = run_ink(&src, b, b, ink_outlines(4.0, 30.0, 10.0), 256);
    let out40 = run_ink(&src, b, b, ink_outlines(4.0, 40.0, 10.0), 256);
    let g30 = mean_rgb(&out30, GRAY_INNER)[0];
    let g40 = mean_rgb(&out40, GRAY_INNER)[0];
    assert!(g30 < 128.0 / 255.0 && g40 < g30, "gray should darken monotonically: 30={g30}, 40={g40}");
    assert!(patch_diff(mean_rgb(&out40, ORANGE_INNER), expected_orange) < 0.01);
}

#[test]
fn light_intensity_50_brightens_patches_preserving_channel_proportions() {
    let b = Rect::new(0, 0, 256, 256);
    let src = test_image_256();
    let out = run_ink(&src, b, b, ink_outlines(4.0, 20.0, 50.0), 256);

    let gray = mean_rgb(&out, GRAY_INNER);
    assert!(gray[0] > 150.0 / 255.0, "gray square should brighten at Light Intensity 50, got {gray:?}");

    // Red, green, blue patches reach full brightness on their dominant channel and keep the 50/200 = 0.25 ratio.
    let red = mean_rgb(&out, RED_INNER);
    let green = mean_rgb(&out, GREEN_INNER);
    let blue = mean_rgb(&out, BLUE_INNER);
    assert!(red[0] > 0.98 && (red[1] / red[0] - 0.25).abs() < 0.02 && (red[2] / red[0] - 0.25).abs() < 0.02, "red: {red:?}");
    assert!(green[1] > 0.98 && (green[0] / green[1] - 0.25).abs() < 0.02 && (green[2] / green[1] - 0.25).abs() < 0.02, "green: {green:?}");
    assert!(blue[2] > 0.98 && (blue[0] / blue[2] - 0.25).abs() < 0.02 && (blue[1] / blue[2] - 0.25).abs() < 0.02, "blue: {blue:?}");

    // Orange stays unchanged (does not become paler).
    let orange = mean_rgb(&out, ORANGE_INNER);
    let expected_orange = [1.0, 128.0 / 255.0, 0.0];
    assert!(patch_diff(orange, expected_orange) < 0.01, "orange should not get paler at Light Intensity 50, got {orange:?}");
}

#[test]
fn whole_layer_shares_darken_colours_when_canvas_gains_white_area() {
    let b256 = Rect::new(0, 0, 256, 256);
    let b512 = Rect::new(0, 0, 512, 512);
    let small = test_image_256();
    let mut big = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    big.fill_rect(b512, &[1.0, 1.0, 1.0, 1.0]);
    big.write_region(b256, &small.read_region(b256));

    let out_small = run_ink(&small, b256, b256, GalleryEffect::new(GalleryFilter::InkOutlines), 256);
    let out_big = run_ink(&big, b512, b512, GalleryEffect::new(GalleryFilter::InkOutlines), 256);

    for (name, rect) in [("red", RED_INNER), ("green", GREEN_INNER), ("blue", BLUE_INNER), ("gray", GRAY_INNER)] {
        let s = mean_rgb(&out_small, rect);
        let l = mean_rgb(&out_big, rect);
        let s_max = s[0].max(s[1]).max(s[2]);
        let l_max = l[0].max(l[1]).max(l[2]);
        assert!(l_max < 0.02 && l_max < s_max - 0.3, "{name} should darken on 512x512 white canvas: small={s:?}, big={l:?}");
    }
    let orange = mean_rgb(&out_big, ORANGE_INNER);
    assert!(patch_diff(orange, [1.0, 128.0 / 255.0, 0.0]) < 0.01, "orange should stay unchanged on 512x512, got {orange:?}");
}

#[test]
fn tile_independent_and_partial_preview_matches_full_render_alone_and_in_stack() {
    use GalleryFilter as G;
    let b = Rect::new(0, 0, 256, 256);
    let src = test_image_256();
    // Preview sub-window covering only the red/green/blue patches (no black or white area inside it).
    let preview = Rect::new(16, 72, 180, 120);

    let mut src_f32 = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    src_f32.write_region(b, &src.read_region(b));

    let stacks = [
        ("alone", &src, vec![ink_outlines(4.0, 40.0, 10.0)]),
        ("after_and_before_others", &src, vec![GalleryEffect::new(G::Spatter), ink_outlines(4.0, 40.0, 10.0), GalleryEffect::new(G::GlowingEdges)]),
        ("before_cutout", &src_f32, vec![ink_outlines(4.0, 40.0, 10.0), GalleryEffect::new(G::Cutout)]),
        ("after_cutout", &src, vec![GalleryEffect::new(G::Cutout), ink_outlines(4.0, 40.0, 10.0)]),
    ];

    for (name, surface, effects) in stacks {
        let fp = FilterParams::FilterGallery { effects };
        let full_one_tile = apply_tiled(surface, &fp, b, b, None, 256, Some(b));
        let full_small_tiles = apply_tiled(surface, &fp, b, b, None, 32, Some(b));
        let tile_diff = max_diff(&full_one_tile.read_region(b), &full_small_tiles.read_region(b));
        assert!(tile_diff < 1e-3, "{name}: differs across tile sizes by {tile_diff}");

        let partial = apply_tiled(surface, &fp, preview, b, None, 32, Some(b));
        let preview_diff = max_diff(&full_one_tile.read_region(preview), &partial.read_region(preview));
        assert!(preview_diff < 1e-3, "{name}: partial preview differs from full render by {preview_diff}");
    }
}

#[test]
fn single_tone_and_meeting_or_crossing_shares_produce_valid_pixels() {
    let b = Rect::new(0, 0, 64, 64);
    for tone in [[0.0, 0.0, 0.0], [0.5, 0.5, 0.5], [1.0, 1.0, 1.0], [0.8, 0.2, 0.4]] {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
        s.fill_rect(b, &[tone[0], tone[1], tone[2], 1.0]);
        for (dark, light) in [(20.0, 10.0), (50.0, 50.0), (0.0, 0.0), (80.0, 80.0), (20.0, 0.0), (0.0, 10.0), (100.0, 0.0), (0.0, 100.0)] {
            let out = run_ink(&s, b, b, ink_outlines(4.0, dark, light), 32);
            let px = out.read_region(b);
            assert!(
                px.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)),
                "single-tone {tone:?} with dark={dark}, light={light} produced invalid sample"
            );
            // No edges and no tones to spread: a flat layer comes through as it went in.
            let got = mean_rgb(&out, b);
            assert!(patch_diff(got, tone) < 1e-3, "single-tone {tone:?} with dark={dark}, light={light} changed to {got:?}");
        }
    }

    // Shares that meet at level 200 on the 256x256 test image (Dark 50 + Light 50).
    let b256 = Rect::new(0, 0, 256, 256);
    let src = test_image_256();
    let out = run_ink(&src, b256, b256, ink_outlines(4.0, 50.0, 50.0), 64);
    let px = out.read_region(b256);
    assert!(px.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)), "meeting shares produced invalid sample");
    let orange = mean_rgb(&out, ORANGE_INNER);
    assert!(patch_diff(orange, [1.0, 128.0 / 255.0, 0.0]) < 0.01, "orange changed when shares met: {orange:?}");
}

#[test]
fn alpha_unchanged_and_grayscale_supported() {
    // RGBA with varying alpha.
    let b = Rect::new(0, 0, 64, 64);
    let mut rgba_data = vec![0.0f32; 64 * 64 * 4];
    for y in 0..64usize {
        for x in 0..64usize {
            let o = (y * 64 + x) * 4;
            let v = x as f32 / 63.0;
            rgba_data[o] = v;
            rgba_data[o + 1] = v * 0.5;
            rgba_data[o + 2] = 1.0 - v;
            rgba_data[o + 3] = [0.0, 0.25, 0.5, 0.75, 1.0][(x + y) % 5];
        }
    }
    let mut rgba_src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    rgba_src.write_region(b, &rgba_data);
    let rgba_out = run_ink(&rgba_src, b, b, ink_outlines(4.0, 40.0, 30.0), 32).read_region(b);
    for (i, (a_in, a_out)) in rgba_data.as_chunks::<4>().0.iter().zip(rgba_out.as_chunks::<4>().0).enumerate() {
        assert!((a_in[3] - a_out[3]).abs() < 1e-6, "RGBA alpha changed at pixel {i}: {} -> {}", a_in[3], a_out[3]);
    }

    // Grayscale with alpha: >20% black, >10% white, plus mid-gray patch.
    let mut gray_data = vec![0.0f32; 64 * 64 * 2];
    for y in 0..64usize {
        for x in 0..64usize {
            let o = (y * 64 + x) * 2;
            gray_data[o] = if y < 20 {
                0.0
            } else if y < 44 {
                0.5
            } else {
                1.0
            };
            gray_data[o + 1] = if (x + y) % 2 == 0 { 1.0 } else { 0.4 };
        }
    }
    let mut gray_src = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    gray_src.write_region(b, &gray_data);
    let mid = Rect::new(16, 26, 48, 38);

    let out_def = run_ink(&gray_src, b, b, GalleryEffect::new(GalleryFilter::InkOutlines), 32);
    let out_dark = run_ink(&gray_src, b, b, ink_outlines(4.0, 50.0, 10.0), 32);
    let out_light = run_ink(&gray_src, b, b, ink_outlines(4.0, 20.0, 50.0), 32);

    let mean_gray = |s: &Surface| {
        let px = s.read_region(mid);
        let sum: f32 = px.as_chunks::<2>().0.iter().map(|c| c[0]).sum();
        sum / (px.len() / 2).max(1) as f32
    };
    let v_def = mean_gray(&out_def);
    let v_dark = mean_gray(&out_dark);
    let v_light = mean_gray(&out_light);
    assert!((v_def - 0.5).abs() < 0.01, "grayscale mid-gray should stay ~0.5 at defaults, got {v_def}");
    assert!(v_dark < 0.05, "grayscale mid-gray should darken at Dark Intensity 50, got {v_dark}");
    assert!(v_light > 0.95, "grayscale mid-gray should brighten at Light Intensity 50, got {v_light}");

    let gray_out_all = out_dark.read_region(b);
    for (i, (g_in, g_out)) in gray_data.as_chunks::<2>().0.iter().zip(gray_out_all.as_chunks::<2>().0).enumerate() {
        assert!((g_in[1] - g_out[1]).abs() < 1e-6, "Grayscale alpha changed at pixel {i}: {} -> {}", g_in[1], g_out[1]);
    }
}

#[test]
fn tiny_finite_f32_single_tone_preserves_proportions_without_nan() {
    let b = Rect::new(0, 0, 32, 32);
    for tone in [[1e-40_f32, 5e-41_f32, 0.0], [1e-30_f32, 5e-31_f32, 0.0]] {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
        s.fill_rect(b, &[tone[0], tone[1], tone[2], 1.0]);
        let out = run_ink(&s, b, b, GalleryEffect::new(GalleryFilter::InkOutlines), 32);
        let px = out.read_region(b);
        assert!(px.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)), "tiny single-tone {tone:?} produced invalid sample");
        let got = mean_rgb(&out, b);
        for c in 0..3 {
            if tone[c] == 0.0 {
                assert_eq!(got[c], 0.0, "tiny single-tone {tone:?} zero channel {c} should stay 0, got {}", got[c]);
            } else {
                let rel = (f64::from(got[c]) - f64::from(tone[c])).abs() / f64::from(tone[c]).abs();
                assert!(rel < 1e-4, "tiny single-tone {tone:?} channel {c} relative error {rel} too large (got {})", got[c]);
            }
        }
    }
}

#[test]
fn transparent_pixels_excluded_from_tone_points() {
    // A small visible subject (24x24 = 576 px, ~14% of 64x64) on a mostly transparent black layer.
    // If transparent pixels were counted, they would fill >85% of the histogram at bin 0 and
    // collapse both black and white points to 0 (skipping the stretch).
    let b = Rect::new(0, 0, 64, 64);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(b, &[0.0, 0.0, 0.0, 0.0]);
    // Visible subject: top 8 rows dark (0.2), middle 8 rows mid-gray (0.5), bottom 8 rows light (0.8).
    s.fill_rect(Rect::new(20, 20, 44, 28), &[0.2, 0.2, 0.2, 1.0]);
    s.fill_rect(Rect::new(20, 28, 44, 36), &[0.5, 0.5, 0.5, 1.0]);
    s.fill_rect(Rect::new(20, 36, 44, 44), &[0.8, 0.8, 0.8, 1.0]);

    let out = run_ink(&s, b, b, ink_outlines(4.0, 20.0, 10.0), 32);
    let dark_inner = mean_rgb(&out, Rect::new(24, 22, 40, 26));
    let light_inner = mean_rgb(&out, Rect::new(24, 38, 40, 42));
    assert!(dark_inner[0] < 0.05, "visible dark strip should stretch near black, got {dark_inner:?}");
    assert!(light_inner[0] > 0.95, "visible light strip should stretch near white, got {light_inner:?}");

    // Fully transparent layer produces finite pixels without panicking.
    let mut clear = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    clear.fill_rect(b, &[0.0, 0.0, 0.0, 0.0]);
    let clear_out = run_ink(&clear, b, b, ink_outlines(4.0, 20.0, 10.0), 32);
    assert!(clear_out.read_region(b).iter().all(|v| v.is_finite() && *v == 0.0));
}

#[test]
fn off_canvas_layer_preserves_output_area_and_filters_whole_layer() {
    let canvas = Rect::new(0, 0, 64, 64);
    let content = Rect::new(-32, 0, 96, 64);
    let extent = canvas.union(&content);
    let ink = ink_outlines(4.0, 20.0, 10.0);
    let fp = FilterParams::FilterGallery { effects: vec![ink.clone()] };

    // Ink Outlines without Cutout preserves content-grown output_area (not clipped to canvas)
    // and leaves empty layers untouched.
    assert!(!fp.is_global(), "Ink Outlines alone should not classify output area as bounds-only");
    assert_eq!(output_area(&fp, content, canvas, None), content.inflate(artistic_fx::effect_reach(&ink)));
    assert!(output_area(&fp, Rect::EMPTY, canvas, None).is_empty());

    let with_cutout = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(GalleryFilter::Cutout), ink] };
    assert!(with_cutout.is_global(), "Cutout + Ink Outlines keeps bounds output area");
    assert_eq!(output_area(&with_cutout, content, canvas, None), canvas);

    // Layer has dark (0.2) off-canvas left, mid-gray (0.5) on-canvas, and light (0.8) off-canvas right.
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(Rect::new(-32, 0, 0, 64), &[0.2, 0.2, 0.2, 1.0]);
    s.fill_rect(canvas, &[0.5, 0.5, 0.5, 1.0]);
    s.fill_rect(Rect::new(64, 0, 96, 64), &[0.8, 0.8, 0.8, 1.0]);

    let area = output_area(&fp, content, canvas, None);
    let out = apply_in(&s, &fp, area, canvas, None, extent);

    // Both off-canvas regions are filtered and stretched toward black / white.
    let left_off = mean_rgb(&out, Rect::new(-24, 16, -8, 48));
    let right_off = mean_rgb(&out, Rect::new(72, 16, 88, 48));
    assert!(left_off[0] < 0.05, "left off-canvas region should be filtered and darkened, got {left_off:?}");
    assert!(right_off[0] > 0.95, "right off-canvas region should be filtered and brightened, got {right_off:?}");

    // A partial preview restricted to the canvas measures the same whole-layer extent and matches
    // the full render on the canvas interior.
    let preview = apply_in(&s, &fp, canvas, canvas, None, extent);
    let preview_diff = max_diff(&out.read_region(canvas), &preview.read_region(canvas));
    assert!(preview_diff < 1e-5, "off-canvas partial preview should match full render, diff {preview_diff}");
}

#[test]
fn padded_stroke_blur_preserves_extent_clamped_boundary() {
    // 8x8 vertical gradient y / 7 with strokeLength=4 (radius 2) and zero tone intensities.
    // With extent-clamped padding, diagonal line_blur3 at (0, 3) averages (1+2+3+4+5)/(5*7) = 3/7,
    // whereas an unpadded window would return 18/35 (~0.51428574).
    let b = Rect::new(0, 0, 8, 8);
    let mut data = vec![0.0f32; 8 * 8 * 4];
    for y in 0..8usize {
        let v = y as f32 / 7.0;
        for x in 0..8usize {
            let o = (y * 8 + x) * 4;
            data[o] = v;
            data[o + 1] = v;
            data[o + 2] = v;
            data[o + 3] = 1.0;
        }
    }
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.write_region(b, &data);

    let fp = FilterParams::FilterGallery { effects: vec![ink_outlines(4.0, 0.0, 0.0)] };
    let out = apply_in(&s, &fp, b, b, None, b);
    let px = out.read_region(Rect::new(0, 3, 1, 4));
    let expected = 3.0 / 7.0;
    assert!((px[0] - expected).abs() < 1e-5, "border pixel (0, 3) should match extent-clamped padded line_blur ({expected}), got {}", px[0]);

    // Direct apply_tiled with unclipped output_area extending past `extent` keeps original alpha (0)
    // outside `extent` instead of copying clamped opaque alpha.
    let unclipped = output_area(&fp, b, b, None);
    let out_unclipped = apply_tiled(&s, &fp, unclipped, b, None, 32, Some(b));
    let outside = out_unclipped.read_region(Rect::new(-1, 3, 0, 4));
    assert_eq!(outside[3], 0.0, "pixel outside extent must remain transparent, got alpha {}", outside[3]);
}

#[test]
fn working_bytes_charges_ink_outlines_preparation_and_trailing_tiles() {
    let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().expect("thread pool");
    let canvas = Rect::new(0, 0, 4096, 4096);
    let area = canvas.size().area();
    let ink = GalleryEffect::new(GalleryFilter::InkOutlines);
    let glow = GalleryEffect::new(GalleryFilter::DiffuseGlow);
    let cutout = GalleryEffect::new(GalleryFilter::Cutout);
    let stack = |effects: &[&GalleryEffect]| FilterParams::FilterGallery { effects: effects.iter().map(|e| (*e).clone()).collect() };
    let bytes = |p: &FilterParams| pool.install(|| working_bytes(p, canvas, canvas, 4));

    let lone_cutout = bytes(&stack(&[&cutout]));
    let lone_ink = bytes(&stack(&[&ink]));
    let glow_then_ink = bytes(&stack(&[&glow, &ink]));
    let ink_pad = artistic_fx::prepared_halo(std::slice::from_ref(&ink));
    let ink_padded = canvas.inflate(ink_pad).size().area();
    let glow_ink_pad = artistic_fx::prepared_halo(&[glow.clone(), ink.clone()]);
    let glow_ink_padded = canvas.inflate(glow_ink_pad).size().area();
    let retained_px = area * 3 * 4;
    let source_delta = (ink_padded - area) * 4 * 4;
    let padded_working = ink_padded * 12 * 4;

    // Ink Outlines retains its prepared RGB pixels (3 f32/px over the unpadded domain) AND runs
    // whole-image working memory (12 f32/px) + float source (4 f32/px) over its padded window.
    assert_eq!(lone_ink, lone_cutout + source_delta + retained_px + padded_working);
    assert_eq!(glow_then_ink, lone_ink + (glow_ink_padded - ink_padded) * (4 + 12) * 4);

    // When trailing tile workers exceed the whole-image preparation phase (512x512 splits into
    // four 256x256 tiles, each inflated by Diffuse Glow's reach), `after` dominates `before`.
    let tiled = Rect::new(0, 0, 512, 512);
    let tiled_ink = pool.install(|| working_bytes(&stack(&[&ink]), tiled, tiled, 4));
    let tiled_ink_glow = pool.install(|| working_bytes(&stack(&[&ink, &glow]), tiled, tiled, 4));
    assert!(tiled_ink_glow > tiled_ink, "trailing Diffuse Glow tile workers should increase admission over lone Ink Outlines: {tiled_ink_glow} vs {tiled_ink}");
}

#[test]
fn trailing_effects_read_the_processed_halo_at_the_layer_border() {
    // Ink Outlines with both tone intensities at 0, then Glowing Edges: the border pixels of a
    // whole-layer render match the same pixels rendered in a window away from any layer edge.
    let layer = Rect::new(0, 0, 8, 8);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..8 {
        let v = y as f32 / 7.0;
        s.fill_rect(Rect::new(0, y, 8, y + 1), &[v, v, v, 1.0]);
    }
    let mut glow = GalleryEffect::new(GalleryFilter::GlowingEdges);
    glow.set("smoothness", 1.0);
    glow.set("edgeWidth", 1.0);
    let fp = FilterParams::FilterGallery { effects: vec![ink_outlines(4.0, 0.0, 0.0), glow] };
    let whole = apply_tiled(&s, &fp, layer, layer, None, 8, Some(layer));
    let tiled = apply_tiled(&s, &fp, layer, layer, None, 2, Some(layer));
    assert!(max_diff(&whole.read_region(layer), &tiled.read_region(layer)) < 1e-5, "tiling changed a border pixel");
    let corner = whole.read_region(Rect::new(0, 0, 1, 1));
    assert!(corner[0] > 0.05, "Glowing Edges at the layer corner saw a cut-off neighbourhood: {corner:?}");
}

#[test]
fn whole_layer_source_check_has_no_area_cap_but_the_memory_budget() {
    let fp = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(GalleryFilter::InkOutlines)] };
    // An ordinary layer is never refused by the check, whatever its area.
    let layer = Rect::new(0, 0, 2048, 2048);
    assert!(crate::gallery_global_source_fits(&fp, layer, layer, Some(layer), 4));
    // A window no memory budget could hold (or one that overflows) is refused before it is read.
    let giant = Rect::new(0, 0, 400_000, 400_000);
    assert!(!crate::gallery_global_source_fits(&fp, giant, giant, Some(giant), 4));
}

#[test]
fn selected_render_measures_tone_points_over_the_whole_layer() {
    // Gray bands 0.2 / 0.5 / 0.8, Dark Intensity 20 and Light Intensity 0: the middle band is
    // stretched darker by the whole layer's points. A selection inside that band must not make
    // the points come from the selection alone (a single tone, which would leave it unstretched).
    let layer = Rect::new(0, 0, 64, 64);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(Rect::new(0, 0, 64, 32), &[0.2, 0.2, 0.2, 1.0]);
    s.fill_rect(Rect::new(0, 32, 64, 48), &[0.5, 0.5, 0.5, 1.0]);
    s.fill_rect(Rect::new(0, 48, 64, 64), &[0.8, 0.8, 0.8, 1.0]);
    let fp = FilterParams::FilterGallery { effects: vec![ink_outlines(4.0, 20.0, 0.0)] };
    let inner = Rect::new(16, 38, 48, 42);
    let whole = apply_tiled(&s, &fp, layer, layer, None, 32, Some(layer));
    let mut selection = Surface::with_default(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false), &[0.0]);
    selection.fill_rect(inner.inflate(2), &[1.0]);
    let selected = apply_tiled(&s, &fp, inner.inflate(2), inner.inflate(2), Some(&selection), 32, Some(layer));
    let (a, b) = (mean_rgb(&whole, inner), mean_rgb(&selected, inner));
    assert!(patch_diff(a, [0.5, 0.5, 0.5]) > 0.05, "the whole layer should stretch the middle band: {a:?}");
    assert!(patch_diff(a, b) < 1e-3, "selected pixels differ from the same pixels of the whole-layer render: {a:?} vs {b:?}");
}
