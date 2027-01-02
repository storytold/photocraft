//! Grain Speckle (`filter.gallery.grain`, `grainType = "speckle"`): default contrast boost, clean gradients, visible max-channel edges, and tile independence (#28846).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn speckle_effect(fg: [f32; 4], bg: [f32; 4]) -> GalleryEffect {
    let mut e = GalleryEffect::new(GalleryFilter::Grain);
    assert!(e.set_choice("grainType", "speckle"));
    e.foreground = fg;
    e.background = bg;
    e
}

fn render(s: &Surface, e: GalleryEffect, tile: i32) -> Vec<f32> {
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, BOUNDS, BOUNDS, None, tile, Some(BOUNDS)).read_region(BOUNDS)
}

fn render_in(s: &Surface, bounds: Rect, e: GalleryEffect) -> Vec<f32> {
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, bounds, bounds, None, 16, Some(bounds)).read_region(bounds)
}

fn build_test_surface(mode: ColorMode, alpha: bool) -> Surface {
    let mut s = Surface::new(PixelFormat::new(mode, SampleType::F32, alpha));
    let ch = s.channels();
    let mut buf = vec![0.0f32; (SIDE * SIDE) as usize * ch];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let [r, g, b] = if y < 64 {
                let v = x as f32 / 255.0;
                [v, v, v]
            } else if y < 128 {
                if x < 64 {
                    [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0]
                } else if x < 128 {
                    [50.0 / 255.0, 200.0 / 255.0, 50.0 / 255.0]
                } else if x < 192 {
                    [50.0 / 255.0, 50.0 / 255.0, 200.0 / 255.0]
                } else {
                    [1.0, 128.0 / 255.0, 0.0]
                }
            } else if y < 192 {
                if (112..144).contains(&x) && (144..176).contains(&y) {
                    [128.0 / 255.0; 3]
                } else if x < 128 {
                    [0.0; 3]
                } else {
                    [1.0; 3]
                }
            } else {
                [(4 * x).min(255) as f32 / 255.0; 3]
            };
            let o = (y * SIDE + x) as usize * ch;
            if mode == ColorMode::Grayscale {
                buf[o] = (r + g + b) / 3.0;
            } else {
                buf[o] = r;
                buf[o + 1] = g;
                buf[o + 2] = b;
            }
            if alpha {
                buf[o + ch - 1] = if x < 48 && (128..192).contains(&y) { 0.35 } else { 1.0 };
            }
        }
    }
    s.write_region(BOUNDS, &buf);
    s
}

#[test]
fn grain_speckle_tones_clean_flats_max_channel_edges_and_tile_independence() {
    let s = build_test_surface(ColorMode::Rgb, true);
    let out = render(&s, speckle_effect([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]), 256);
    let px = |buf: &[f32], x: i32, y: i32| {
        let o = (y * SIDE + x) as usize * 4;
        [buf[o], buf[o + 1], buf[o + 2]]
    };

    // Ramps stepping by one or four levels match the same tone curve without edge lines.
    for (y, step) in [(32, 1), (224, 4)] {
        for x in 0..SIDE {
            let expected = (2 * (step * x).min(255) - 2).clamp(0, 255) as f32 / 255.0;
            let got = px(&out, x, y)[0];
            assert!((got - expected).abs() < 1.5 / 255.0, "ramp step={step}, x={x} expected {expected}, got {got}");
        }
    }

    // Flat patches stay completely uniform (no scattered speckles or noise) and boost proportionally.
    for y in 80..112 {
        for x in 10..54 {
            let p = px(&out, x, y);
            assert!((p[0] - 1.0).abs() < 1e-4 && (p[1] - 63.75 / 255.0).abs() < 0.02 && (p[2] - 63.75 / 255.0).abs() < 0.02, "red patch ({x},{y})={p:?}");
        }
        // The weaker channels are not all scaled alike: blue's green and green's red rise more.
        for (x, want) in [(100, [67.0, 255.0, 63.0]), (160, [63.0, 72.0, 255.0])] {
            let p = px(&out, x, y);
            assert!(p.iter().zip(want).all(|(got, w)| (got * 255.0 - w).abs() < 1.5), "patch x={x} y={y}: {p:?}");
        }
        for x in 204..244 {
            let p = px(&out, x, y);
            assert!((p[0] - 1.0).abs() < 1e-4 && (p[1] - 128.0 / 255.0).abs() < 0.02 && p[2].abs() < 1e-4, "orange patch ({x},{y})={p:?}");
        }
    }

    // Red next to Green (both max 200) shows NO edge line at x=63..64, nor Orange next to White (both max 255) at y=127..128.
    let rg_63 = px(&out, 63, 96);
    let rg_64 = px(&out, 64, 96);
    assert!(rg_63[0] > 0.98 && rg_64[1] > 0.98, "red/green border must stay bright with no dark line: {rg_63:?}, {rg_64:?}");
    let ow_127 = px(&out, 224, 127);
    let ow_128 = px(&out, 224, 128);
    assert!(ow_127[0] > 0.98 && ow_128[0] > 0.98, "orange/white border must stay bright with no dark line: {ow_127:?}, {ow_128:?}");

    // Blue (max 200) above White (max 255) draws a 2px dark line around y=127..128 (~max 70/255), clear by y=125 and y=130.
    let bw_127 = px(&out, 160, 127);
    let bw_128 = px(&out, 160, 128);
    assert!(
        (bw_127[2] - 70.0 / 255.0).abs() < 1.5 / 255.0 && (bw_128[0] - 70.0 / 255.0).abs() < 1.5 / 255.0,
        "blue/white border must darken 2px line: {bw_127:?}, {bw_128:?}"
    );
    assert!(px(&out, 160, 125)[2] > 0.95 && px(&out, 160, 130)[0] > 0.95, "blue/white line must stay 2px thin");

    // Gray 128 square (112..144, 144..176) next to White (x >= 144) has a black 2px line and bright interior.
    assert!(px(&out, 143, 160)[0] < 0.05 && px(&out, 144, 160)[0] < 0.05, "gray128/white border must draw 2px black line");
    assert!(px(&out, 140, 160)[0] > 0.95 && px(&out, 148, 160)[0] > 0.95, "gray128/white interior must stay white");

    // Independent of foreground/background colors, deterministic, and tile-independent across tile borders (x=128, y=128).
    let out_alt = render(&s, speckle_effect([0.9, 0.2, 0.1, 1.0], [0.1, 0.8, 0.3, 1.0]), 256);
    assert!(out.iter().zip(&out_alt).all(|(a, b)| (a - b).abs() < 1e-6), "Speckle must ignore FG/BG colors");
    let out_t16 = render(&s, speckle_effect([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]), 16);
    let max_tile_diff = out.iter().zip(&out_t16).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(max_tile_diff < 1e-5, "Speckle must be tile-independent, max diff={max_tile_diff}");

    // Alpha stays unchanged, Grayscale documents work.
    for y in 0..SIDE {
        for x in 0..SIDE {
            let expected_a = if x < 48 && (128..192).contains(&y) { 0.35 } else { 1.0 };
            assert!((out[(y * SIDE + x) as usize * 4 + 3] - expected_a).abs() < 1e-5);
        }
    }
    let gray = build_test_surface(ColorMode::Grayscale, false);
    let gray_out = render(&gray, speckle_effect([0.0; 4], [1.0; 4]), 64);
    assert!((gray_out[32 * SIDE as usize + 64] - 126.0 / 255.0).abs() < 1.5 / 255.0);
    assert!(gray_out[160 * SIDE as usize + 143] < 0.05 && gray_out[160 * SIDE as usize + 144] < 0.05);
}

#[test]
fn grain_speckle_ignores_hidden_and_clamps_highlight_edges() {
    let bounds = Rect::new(0, 0, 6, 1);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    let normal = [1.0, 0.25, 0.0, 1.0];
    for hidden in [0.0, 1.0] {
        s.write_region(
            bounds,
            [[hidden, hidden, hidden, 0.0], normal, normal, [1.5, 0.25, -0.5, 1.0], [f32::INFINITY, 0.25, f32::NEG_INFINITY, 1.0], normal].as_flattened(),
        );
        for intensity in [40.0, 0.0] {
            let mut effect = speckle_effect([0.0; 4], [1.0; 4]);
            effect.set("intensity", intensity);
            let params = FilterParams::FilterGallery { effects: vec![effect] };
            let out = apply_tiled(&s, &params, bounds, bounds, None, 16, Some(bounds)).read_region(bounds);
            assert_eq!(out[3], 0.0);
            for (x, p) in out.as_chunks::<4>().0.iter().enumerate().skip(1) {
                assert!(p.iter().zip(normal).all(|(got, expected)| (got - expected).abs() < 1e-6), "hidden={hidden}, intensity={intensity}, x={x}: {p:?}");
            }
        }
    }
}

#[test]
fn grain_speckle_keeps_the_tone_boost_and_edge_at_non_default_settings() {
    let bounds = Rect::new(0, 0, 32, 1);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    let mut input = [1.0; 32];
    input[16..].fill(200.0 / 255.0);
    s.write_region(bounds, &input);
    let run = |intensity: f32, contrast: f32| {
        let mut effect = speckle_effect([0.0; 4], [1.0; 4]);
        effect.set("intensity", intensity);
        effect.set("contrast", contrast);
        let params = FilterParams::FilterGallery { effects: vec![effect] };
        apply_tiled(&s, &params, bounds, bounds, None, 16, Some(bounds)).read_region(bounds)
    };
    // Intensity 0 scatters nothing: the row only goes through Contrast, so no boost and no edge line.
    let contrast = |v: f32, co: f32| (0.5 + (v - 0.5) / (2.0 - co * 2.0)).clamp(0.0, 1.0);
    for (x, got) in run(0.0, 75.0).iter().enumerate() {
        assert!((got - contrast(input[x], 0.75)).abs() < 1e-5, "Intensity 0, Contrast 75, x={x}: {got}");
    }
    for (x, got) in run(0.0, 50.0).iter().enumerate() {
        assert!((got - input[x]).abs() < 1e-5, "Intensity 0, Contrast 50, x={x}: {got}");
    }
    // Other Intensity values pull the pixels the hash picks (a share of Intensity / 10 percent) 85% towards the
    // foreground, black here, and leave the rest as they are.
    for intensity in [20.0, 41.0, 100.0] {
        let mut dots = 0;
        for (x, got) in run(intensity, 50.0).iter().enumerate() {
            let dot = crate::noise::hash01(x as i32, 0, 6, 211) < intensity / 100.0 * 0.1;
            dots += usize::from(dot);
            let expected = if dot { 0.15 * input[x] } else { input[x] };
            assert!((got - expected).abs() < 1e-5, "Intensity {intensity}, x={x}: {got}, expected {expected}");
        }
        if intensity > 40.0 {
            assert!(dots > 0, "Intensity {intensity} picks no dot in this row, so the test cannot tell dots from unchanged input");
        }
    }
}

#[test]
fn grain_speckle_colour_does_not_jump_between_nearly_tied_channels() {
    let bounds = Rect::new(0, 0, 2, 1);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    let c = |r: f32, g: f32, b: f32| [r / 255.0, g / 255.0, b / 255.0];
    s.write_region(bounds, [c(128.0, 0.0, 127.0), c(127.0, 0.0, 128.0)].as_flattened());
    let out = render_in(&s, bounds, speckle_effect([0.0; 4], [1.0; 4]));
    let (a, b) = (out[1] * 255.0, out[4] * 255.0);
    assert!((a - b).abs() < 1.0, "green {a} vs {b}");
}
