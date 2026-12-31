//! #29047: Indexed Color Pattern and Noise dither at full strength, matching the measured 8x8
//! threshold matrix on Uniform 8 and Web, keeping Noise repeatable and tone-preserving, and
//! ignoring Amount for Pattern and Noise across all palettes.

use super::*;

#[rustfmt::skip]
const PATTERN_MATRIX: [[u8; 8]; 8] = [
    [255, 127, 223,  95, 247, 119, 215,  87],
    [ 63, 191,  31, 159,  55, 183,  23, 151],
    [207,  79, 239, 111, 199,  71, 231, 103],
    [ 15, 143,  47, 175,   7, 135,  39, 167],
    [243, 115, 211,  83, 251, 123, 219,  91],
    [ 51, 179,  19, 147,  59, 187,  27, 155],
    [195,  67, 227,  99, 203,  75, 235, 107],
    [  3, 131,  35, 163,  11, 139,  43, 171],
];

fn grey_ramp(rows: usize) -> Vec<[f32; 4]> {
    (0..rows).flat_map(|_| (0..256).map(|v| [v as f32 / 255.0, v as f32 / 255.0, v as f32 / 255.0, 1.0])).collect()
}

fn white_shares_by_band(px: &[[f32; 4]], rows: usize) -> [f32; 8] {
    let mut shares = [0.0f32; 8];
    for (band, share) in shares.iter_mut().enumerate() {
        let mut white = 0usize;
        for y in 0..rows {
            for x in (band * 32)..((band + 1) * 32) {
                let p = px[y * 256 + x];
                assert!(
                    (p[0] == 0.0 && p[1] == 0.0 && p[2] == 0.0) || (p[0] == 1.0 && p[1] == 1.0 && p[2] == 1.0),
                    "grey pixel ({x}, {y}) turned coloured: {p:?}"
                );
                if p[0] == 1.0 {
                    white += 1;
                }
            }
        }
        *share = white as f32 / (32 * rows) as f32;
    }
    shares
}

#[test]
fn pattern_uniform_8_matches_measured_matrix_for_all_256_greys_and_bands() {
    let pal = uniform_palette(8);
    let step = measured_dither_step(PaletteKind::Uniform, 8, pal.len());
    assert_eq!(step, Some(1.0));
    let reversed: Vec<Rgb8> = pal.iter().copied().rev().collect();
    for palette in [&pal, &reversed] {
        for v in 0..=255u8 {
            let f = f32::from(v) / 255.0;
            // 16x16 checks tiling across multiple 8x8 cells from top-left.
            let mut px = vec![[f, f, f, 1.0]; 16 * 16];
            quantize_with_step(&mut px, 16, palette, Dither::Pattern, 0.75, None, step);
            for y in 0..16 {
                for x in 0..16 {
                    let want = if v >= PATTERN_MATRIX[y & 7][x & 7] { 1.0 } else { 0.0 };
                    let got = px[y * 16 + x];
                    assert_eq!([got[0], got[1], got[2]], [want; 3], "grey {v} at ({x}, {y})");
                }
            }
        }
    }

    let rows = 64;
    let mut ramp = grey_ramp(rows);
    quantize_with_step(&mut ramp, 256, &pal, Dither::Pattern, 0.75, None, step);
    let shares = white_shares_by_band(&ramp, rows);
    let reference = [0.05f32, 0.18, 0.31, 0.44, 0.56, 0.69, 0.80, 0.93];
    for (band, (&got, &want)) in shares.iter().zip(&reference).enumerate() {
        assert!((got - want).abs() <= 0.02, "Pattern band {band}: got {got:.4}, reference {want:.2}");
    }
}

#[test]
fn pattern_web_follows_per_channel_rule_for_greys_and_colours() {
    let pal = web_palette();
    let step = measured_dither_step(PaletteKind::Web, 256, pal.len());
    assert_eq!(step, Some(1.0 / 5.0));
    let expected_channel = |v: u8, x: usize, y: usize| -> u8 {
        let lower = (v / 51) * 51;
        let upper = lower.saturating_add(51);
        if u16::from(v - lower) * 5 >= u16::from(PATTERN_MATRIX[y & 7][x & 7]) { upper } else { lower }
    };

    // Every 8-bit grey level across a 16x16 tiled patch.
    for v in 0..=255u8 {
        let f = f32::from(v) / 255.0;
        let mut px = vec![[f, f, f, 1.0]; 16 * 16];
        quantize_with_step(&mut px, 16, &pal, Dither::Pattern, 0.75, None, step);
        for y in 0..16 {
            for x in 0..16 {
                let want = expected_channel(v, x, y);
                let got = rgb8(&px[y * 16 + x]);
                assert_eq!(got, [want; 3], "Web grey {v} at ({x}, {y})");
            }
        }
    }

    // Colours mixing exact Web levels and values across all five intervals.
    let colours: &[Rgb8] = &[[0, 51, 255], [1, 50, 52], [12, 130, 240], [51, 102, 153], [101, 154, 203], [204, 205, 254], [25, 76, 178], [3, 127, 253]];
    for &[r, g, b] in colours {
        let mut px = vec![[f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]; 8 * 8];
        quantize_with_step(&mut px, 8, &pal, Dither::Pattern, 0.75, None, step);
        for y in 0..8 {
            for x in 0..8 {
                let want = [expected_channel(r, x, y), expected_channel(g, x, y), expected_channel(b, x, y)];
                let got = rgb8(&px[y * 8 + x]);
                assert_eq!(got, want, "Web colour [{r}, {g}, {b}] at ({x}, {y})");
            }
        }
    }
}

#[test]
fn noise_uniform_8_matches_reference_bands_and_is_repeatable_without_tiling() {
    let pal = uniform_palette(8);
    let step = measured_dither_step(PaletteKind::Uniform, 8, pal.len());
    let rows = 64;
    let mut run1 = grey_ramp(rows);
    let mut run2 = run1.clone();
    let idx1 = quantize_with_step(&mut run1, 256, &pal, Dither::Noise, 0.75, None, step);
    let idx2 = quantize_with_step(&mut run2, 256, &pal, Dither::Noise, 0.75, None, step);
    assert_eq!(idx1, idx2, "two Noise runs must give the same indices");
    assert_eq!(run1, run2, "two Noise runs must give the same pixels");

    let shares = white_shares_by_band(&run1, rows);
    let reference = [0.05f32, 0.18, 0.33, 0.43, 0.56, 0.69, 0.80, 0.93];
    for (band, (&got, &want)) in shares.iter().zip(&reference).enumerate() {
        assert!((got - want).abs() <= 0.03, "Noise band {band}: got {got:.4}, reference {want:.2}");
    }

    // Pure black and pure white must never flip.
    for y in 0..rows {
        assert_eq!(rgb8(&run1[y * 256]), [0, 0, 0], "pure black at row {y}");
        assert_eq!(rgb8(&run1[y * 256 + 255]), [255, 255, 255], "pure white at row {y}");
    }

    // No 8x8 repeating matrix on mid grey.
    let mut mid = vec![[0.5, 0.5, 0.5, 1.0]; 32 * 32];
    quantize_with_step(&mut mid, 32, &pal, Dither::Noise, 0.75, None, step);
    let mid = mid.as_slice();
    let tile = |tx: usize, ty: usize| -> Vec<u8> { (0..8).flat_map(|y| (0..8).map(move |x| to8(mid[(ty * 8 + y) * 32 + tx * 8 + x][0]))).collect() };
    assert_ne!(tile(0, 0), tile(1, 0), "Noise must not repeat on an 8x8 grid");
    assert_ne!(tile(0, 0), tile(0, 1), "Noise must not repeat vertically on an 8x8 grid");
}

#[test]
fn noise_web_brackets_every_channel_and_keeps_average_tone() {
    let pal = web_palette();
    let step = measured_dither_step(PaletteKind::Web, 256, pal.len());
    let colours: &[Rgb8] = &[[0, 51, 255], [102, 153, 204], [12, 130, 240], [50, 52, 127], [25, 76, 229]];
    let side = 64;
    for &[r, g, b] in colours {
        let orig = [r, g, b];
        let mut run1 = vec![[f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]; side * side];
        let mut run2 = run1.clone();
        let idx1 = quantize_with_step(&mut run1, side, &pal, Dither::Noise, 0.75, None, step);
        let idx2 = quantize_with_step(&mut run2, side, &pal, Dither::Noise, 0.75, None, step);
        assert_eq!(idx1, idx2);

        let mut sums = [0.0f64; 3];
        for p in &run1 {
            let got = rgb8(p);
            for ch in 0..3 {
                let v = orig[ch];
                let lower = (v / 51) * 51;
                let upper = if v % 51 == 0 { lower } else { lower + 51 };
                assert!(got[ch] == lower || got[ch] == upper, "colour {orig:?} ch {ch}: got {}, expected {lower} or {upper}", got[ch]);
                sums[ch] += f64::from(got[ch]);
            }
        }
        for ch in 0..3 {
            let mean = sums[ch] / (side * side) as f64;
            assert!((mean - f64::from(orig[ch])).abs() <= 3.0, "colour {orig:?} ch {ch}: mean {mean:.2}, input {}", orig[ch]);
        }
    }
}

#[test]
fn amount_has_no_effect_on_pattern_and_noise_for_any_palette() {
    let source: Vec<[f32; 4]> = (0..32 * 32)
        .map(|i| {
            let (x, y) = (i % 32, i / 32);
            [x as f32 / 31.0, y as f32 / 31.0, ((x + y) % 32) as f32 / 31.0, 1.0]
        })
        .collect();
    let selective = build_palette(&source, PaletteKind::Selective, 16, Forced::BlackWhite).unwrap();
    let palettes: &[(&str, PaletteKind, usize, Vec<Rgb8>)] = &[
        ("uniform 8", PaletteKind::Uniform, 8, uniform_palette(8)),
        ("web", PaletteKind::Web, 256, web_palette()),
        ("uniform 27", PaletteKind::Uniform, 27, uniform_palette(27)),
        ("uniform 216", PaletteKind::Uniform, 216, uniform_palette(216)),
        ("uniform 256", PaletteKind::Uniform, 256, uniform_palette(256)),
        ("mac", PaletteKind::SystemMac, 256, mac_palette()),
        ("windows", PaletteKind::SystemWindows, 256, windows_palette()),
        ("selective 16", PaletteKind::Selective, 16, selective),
    ];

    for (name, kind, colors, pal) in palettes {
        let step = measured_dither_step(*kind, *colors, pal.len());
        for dither in [Dither::Pattern, Dither::Noise] {
            let mut at100 = source.clone();
            let idx100 = quantize_with_step(&mut at100, 32, pal, dither, 1.0, None, step);
            for amount in [0.0f32, 0.25, 0.75] {
                let mut px = source.clone();
                let idx = quantize_with_step(&mut px, 32, pal, dither, amount, None, step);
                assert_eq!(idx, idx100, "{name} {dither:?} at amount {amount} must match amount 1.0");
                assert_eq!(px, at100, "{name} {dither:?} pixels at amount {amount} must match amount 1.0");
            }
        }
    }

    // Unmeasured palettes (including Uniform 216 and 256, which build the 6x6x6 web cube,
    // and Uniform 16, which builds the 2x2x2 cube) keep today's cube-root shift at Amount 100.
    for (name, kind, colors, pal) in [
        ("uniform 16", PaletteKind::Uniform, 16, uniform_palette(16)),
        ("uniform 27", PaletteKind::Uniform, 27, uniform_palette(27)),
        ("uniform 216", PaletteKind::Uniform, 216, uniform_palette(216)),
        ("uniform 256", PaletteKind::Uniform, 256, uniform_palette(256)),
        ("mac", PaletteKind::SystemMac, 256, mac_palette()),
    ] {
        let step = measured_dither_step(kind, colors, pal.len());
        assert_eq!(step, None, "{name} must not select a measured cube step");
        let spread = (1.0 / (pal.len() as f32).cbrt().max(1.0)).min(0.5);
        let lookup = Nearest::new(pal.iter().map(|c| c.map(f32::from)));
        for dither in [Dither::Pattern, Dither::Noise] {
            let mut got = source.clone();
            let got_idx = quantize_with_step(&mut got, 32, &pal, dither, 0.75, None, step);
            let expected_idx: Vec<u8> = (0..32 * 32)
                .map(|i| {
                    let (x, y) = (i % 32, i / 32);
                    let shift = if dither == Dither::Pattern { bayer8(x, y) * spread } else { (hash01(x, y, 7) - 0.5) * spread };
                    let c = [source[i][0] + shift, source[i][1] + shift, source[i][2] + shift].map(|v| v.clamp(0.0, 1.0) * 255.0);
                    lookup.find(c) as u8
                })
                .collect();
            assert_eq!(got_idx, expected_idx, "{name} {dither:?} must keep today's Amount-100 shift");
        }
    }

    // Confirm Uniform 216/256 actually differ from Web on Pattern and Noise even though the palette entries match.
    let cube = web_palette();
    assert_eq!(uniform_palette(216), cube);
    assert_eq!(uniform_palette(256), cube);
    for dither in [Dither::Pattern, Dither::Noise] {
        let mut web_px = source.clone();
        let web_idx = quantize_with_step(&mut web_px, 32, &cube, dither, 0.75, None, measured_dither_step(PaletteKind::Web, 256, cube.len()));
        let mut uni_px = source.clone();
        let uni_idx = quantize_with_step(&mut uni_px, 32, &cube, dither, 0.75, None, measured_dither_step(PaletteKind::Uniform, 216, cube.len()));
        assert_ne!(uni_idx, web_idx, "Uniform 216 {dither:?} must not use Web's measured shifts");
    }
}

#[test]
fn diffusion_none_and_bayer8_keep_existing_behaviour() {
    let pal = uniform_palette(8);
    let source = grey_ramp(8);

    // Diffusion still honours Amount, and Amount 0 matches None.
    let mut none_px = source.clone();
    let none_idx = quantize(&mut none_px, 256, &pal, Dither::None, 0.75, None);
    let mut diff0 = source.clone();
    let diff0_idx = quantize(&mut diff0, 256, &pal, Dither::Diffusion, 0.0, None);
    let mut diff75 = source.clone();
    let diff75_idx = quantize(&mut diff75, 256, &pal, Dither::Diffusion, 0.75, None);
    let mut diff100 = source.clone();
    let diff100_idx = quantize(&mut diff100, 256, &pal, Dither::Diffusion, 1.0, None);
    assert_eq!(diff0_idx, none_idx, "Diffusion at Amount 0 must equal None");
    assert_ne!(diff75_idx, none_idx, "Diffusion at Amount 75 must dither");
    assert_ne!(diff75_idx, diff100_idx, "Diffusion must still vary with Amount");

    // bayer8 values stay untouched for Bitmap and Save for Web.
    for (y, row) in PATTERN_MATRIX.iter().enumerate() {
        for (x, &entry) in row.iter().enumerate() {
            let m = (255 - entry) / 4;
            let expected = (f32::from(m) + 0.5) / 64.0 - 0.5;
            assert_eq!(bayer8(x, y), expected, "bayer8({x}, {y}) changed");
        }
    }
}
