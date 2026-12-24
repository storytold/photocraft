//! #29055: forced Primaries and Web stand in the table from white down to black.

use super::*;

/// Opaque red, green, blue and a mid tone, then one clear pixel.
fn pixels() -> Vec<[f32; 4]> {
    vec![[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [0.2, 0.4, 0.6, 1.0], [0.0; 4]]
}

#[test]
fn forced_primaries_and_web_run_from_white_to_black_and_no_pixel_changes() {
    for kind in [PaletteKind::Exact, PaletteKind::Selective, PaletteKind::Perceptual, PaletteKind::Adaptive] {
        for (forced, count) in [(Forced::Primaries, 8), (Forced::Web, 216)] {
            for dither in [Dither::None, Dither::Diffusion, Dither::Pattern, Dither::Noise] {
                let mut px = pixels();
                let mut pal = build_palette(&px, kind, 64, forced).unwrap();
                pal.push([255, 255, 255]);
                let clear = pal.len() - 1;
                let mut indices = quantize(&mut px, 5, &pal, dither, 1.0, Some(clear));
                let (old_pal, old_indices) = (pal.clone(), indices.clone());
                order_forced(&mut pal, &mut indices, kind, forced);

                assert!(pal[..count].windows(2).all(|w| w[0] > w[1]), "{kind:?} {forced:?}");
                assert_eq!((pal[0], pal[count - 1]), ([255; 3], [0; 3]), "{kind:?} {forced:?}");
                assert_eq!(pal[count..], old_pal[count..], "the entries after the forced ones stay: {kind:?} {forced:?}");
                assert_eq!(usize::from(indices[4]), clear, "{kind:?} {forced:?} {dither:?}");
                for (&new, &old) in indices.iter().zip(&old_indices) {
                    assert_eq!(pal[usize::from(new)], old_pal[usize::from(old)], "{kind:?} {forced:?} {dither:?}");
                }
            }
        }
    }
}

#[test]
fn black_and_white_and_the_fixed_palettes_keep_their_order() {
    for (kind, forced) in [
        (PaletteKind::Selective, Forced::BlackWhite),
        (PaletteKind::Web, Forced::Primaries),
        (PaletteKind::Uniform, Forced::Primaries),
        (PaletteKind::SystemMac, Forced::Web),
    ] {
        let mut pal = build_palette(&pixels(), kind, 64, forced).unwrap();
        let old = pal.clone();
        let mut indices = [0, 1, 2];
        order_forced(&mut pal, &mut indices, kind, forced);
        assert_eq!((pal, indices), (old, [0, 1, 2]), "{kind:?} {forced:?}");
    }
}
