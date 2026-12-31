//! Bit-for-bit equivalence tests for banded `PaletteBuilder` and `QuantizeStrips` against whole-image
//! `build_palette` and `quantize` (#35277).

use super::*;

fn sample_image(w: usize, h: usize, with_clear: bool) -> Vec<[f32; 4]> {
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let r = (x as f32 + 0.5) / w as f32;
            let g = (y as f32 + 0.5) / h as f32;
            let b = ((x * 7 + y * 13) % 31) as f32 / 30.0;
            let a = if with_clear && (x + y * 3) % 17 == 0 {
                0.0
            } else if with_clear && (x + y) % 11 == 0 {
                0.3
            } else {
                1.0
            };
            px.push([r, g, b, a]);
        }
    }
    px
}

fn exact_sample_image(w: usize, h: usize, with_clear: bool) -> Vec<[f32; 4]> {
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let idx = (x * 3 + y * 5) % 40;
            let r = ((idx * 6) % 256) as f32 / 255.0;
            let g = ((idx * 17) % 256) as f32 / 255.0;
            let b = ((idx * 29) % 256) as f32 / 255.0;
            let a = if with_clear && (x + y * 5) % 19 == 0 { 0.2 } else { 1.0 };
            px.push([r, g, b, a]);
        }
    }
    px
}

#[test]
fn palette_builder_in_strips_matches_build_palette_for_all_kinds() {
    let (w, h) = (37, 29);
    for with_clear in [false, true] {
        let rich = sample_image(w, h, with_clear);
        let exact = exact_sample_image(w, h, with_clear);
        for strip_rows in [1usize, 5, 7, 13] {
            for kind in [
                PaletteKind::Exact,
                PaletteKind::Adaptive,
                PaletteKind::Perceptual,
                PaletteKind::Selective,
                PaletteKind::Web,
                PaletteKind::Uniform,
                PaletteKind::SystemMac,
                PaletteKind::SystemWindows,
            ] {
                let px = if kind == PaletteKind::Exact { &exact } else { &rich };
                for forced in [Forced::None, Forced::BlackWhite, Forced::Primaries, Forced::Web] {
                    for colors in [6usize, 16, 64] {
                        let expected = build_palette(px, kind, colors, forced).unwrap();
                        let mut builder = PaletteBuilder::new(kind, colors, forced);
                        for chunk in px.chunks(w * strip_rows) {
                            builder.feed(chunk).unwrap();
                        }
                        assert_eq!(builder.has_clear(), with_clear, "{kind:?} {forced:?} {colors} {strip_rows}");
                        let got = builder.finish(colors).unwrap();
                        assert_eq!(got, expected, "{kind:?} {forced:?} {colors} with_clear={with_clear} strip={strip_rows}");
                    }
                }
            }
        }
    }
}

#[test]
fn palette_builder_exact_early_aborts_above_256_colours() {
    let px = sample_image(32, 32, false);
    let mut builder = PaletteBuilder::new(PaletteKind::Exact, 256, Forced::None);
    let mut saw_err = false;
    for chunk in px.chunks(32 * 5) {
        if let Err(PaletteError::TooManyColors(msg)) = builder.feed(chunk) {
            assert!(msg.contains("256"), "{msg}");
            saw_err = true;
            break;
        }
    }
    assert!(saw_err, "Exact must fail as soon as more than 256 distinct colours appear");
}

#[test]
fn quantize_strips_matches_whole_image_bit_for_bit_for_all_dithers() {
    let (w, h) = (37, 29);
    for with_clear in [false, true] {
        let src = sample_image(w, h, with_clear);
        let pal = build_palette(&src, PaletteKind::Adaptive, 16, Forced::BlackWhite).unwrap();
        let transparent = with_clear.then_some(pal.len());
        for dither in [Dither::None, Dither::Pattern, Dither::Noise, Dither::Diffusion] {
            for amount in [0.75f32, 1.0] {
                let mut whole_px = src.clone();
                let whole_idx = quantize(&mut whole_px, w, &pal, dither, amount, transparent);
                for strip_rows in [1usize, 5, 7] {
                    let mut banded_px = src.clone();
                    let mut banded_idx = Vec::with_capacity(src.len());
                    let mut strips = QuantizeStrips::try_new(w, &pal, dither, amount, transparent).unwrap();
                    let mut scratch = Vec::new();
                    for chunk in banded_px.chunks_mut(w * strip_rows) {
                        // Fill scratch with a sentinel to verify clear pixels with transparent=None
                        // still write 0 rather than leaving stale bytes behind.
                        scratch.clear();
                        scratch.resize(chunk.len(), 0xAA);
                        strips.quantize_strip_into(chunk, &mut scratch);
                        banded_idx.extend_from_slice(&scratch);
                    }
                    assert_eq!(banded_idx, whole_idx, "indices mismatch for {dither:?} amount={amount} with_clear={with_clear} strip={strip_rows}");
                    assert_eq!(banded_px, whole_px, "pixels mismatch for {dither:?} amount={amount} with_clear={with_clear} strip={strip_rows}");
                }
            }
        }
    }
}
