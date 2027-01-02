use super::*;
use crate::{FilterParams, apply_tiled};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_raster::Surface;

#[test]
fn blast_keeps_a_uniform_dark_row_at_the_coordinate_limits() {
    for (x, from_right) in [(i32::MAX - 50, true), (i32::MIN + 45, false), (i32::MAX - 45, true)] {
        let bounds = Rect::new(x, 0, x + 1, 32);
        let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
        let mut src = Image::new(bounds.inflate(50), 1);
        src.data.fill(-1.0);
        for seed in 0..4 {
            assert_eq!(wind(&src, bounds, &ctx, WindMethod::Blast, from_right, seed), src.crop(bounds), "x={x}");
            assert_eq!(wind_direct(&src, bounds, &ctx, WindMethod::Blast, from_right, seed), src.crop(bounds), "direct x={x}");
        }
    }
}

fn image(rect: Rect, n: usize, kind: usize) -> Image {
    let mut img = Image::new(rect, n);
    let mut s = 0x2545_f491u32;
    for (i, v) in img.data.iter_mut().enumerate() {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        *v = match kind {
            0 => (s % 256) as f32 / 255.0,
            1 => ((i / n) % 5) as f32 / 4.0,
            2 => 0.0,
            3 => (s % 65536) as f32 / 65535.0,
            _ => [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.0, -2.0, 3.5, 0.5][s as usize % 7],
        };
    }
    img
}
fn bits(v: Vec<f32>) -> Vec<u32> {
    v.into_iter().map(f32::to_bits).collect()
}
const MODELS: [ColorMode; 8] =
    [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab, ColorMode::Bitmap, ColorMode::Duotone, ColorMode::Indexed, ColorMode::Multichannel];

// Keep the same daily/full-sweep cases, but expose four independent tests to nextest so one
// large reference comparison cannot hold a runner after its other tests have finished.
fn swept_blocks_match_the_pixel_search_part(part: u64) {
    let bounds = Rect::new(-13, -9, 31, 26);
    // Unless the heights are level-based, the colour mode reaches extrude only through the channel
    // count and whether the samples are CMYK ink, so modes that agree on both repeat those cases.
    // A run takes a quarter of the rest, a different quarter each day.
    let mut seen = std::collections::HashSet::new();
    let sweep = photocraft_testkit::Sweep::new(4);
    let mut case = 0;
    let mut selected = 0;
    for mode in MODELS {
        for alpha in [false, true] {
            let n = PixelFormat::new(mode, SampleType::F32, alpha).channels();
            let ctx = Ctx { bounds, mode, alpha };
            let repeat = !seen.insert((n, alpha, mode == ColorMode::Cmyk));
            for kind in 0..5 {
                let src = image(bounds.inflate(20), n, kind);
                for (si, (size, depth)) in [(2.0, 0.0), (2.0, 255.0), (3.5, 190.0), (8.0, 64.0), (22.0, 255.0), (255.0, 100.0)].into_iter().enumerate() {
                    // For distinct channel layouts each kind and size sees every flag
                    // combination. Repeated layouts keep one level-based case per pair.
                    let first = (kind + si) % 8;
                    for flags in (0..8).filter(|f| (!repeat || f & 1 != 0) && (*f == first || *f == (first + 3) % 8)) {
                        case += 1;
                        if !sweep.includes(case) {
                            continue;
                        }
                        let assigned = selected % 4;
                        selected += 1;
                        if assigned != part {
                            continue;
                        }
                        let spec = ExtrudeSpec {
                            kind: ExtrudeType::Blocks,
                            size,
                            depth,
                            level_based: flags & 1 != 0,
                            solid_front: flags & 2 != 0,
                            mask_incomplete: flags & 4 != 0,
                            seed: 17,
                        };
                        let out = Rect::new(-17, -2, 24, 29);
                        assert_eq!(
                            bits(extrude(&src, out, &ctx, &spec)),
                            bits(extrude_direct(&src, out, &ctx, &spec)),
                            "{mode:?} alpha {alpha} kind {kind} size {size} depth {depth} flags {flags}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn swept_blocks_match_the_pixel_search_part_0() {
    swept_blocks_match_the_pixel_search_part(0);
}

#[test]
fn swept_blocks_match_the_pixel_search_part_1() {
    swept_blocks_match_the_pixel_search_part(1);
}

#[test]
fn swept_blocks_match_the_pixel_search_part_2() {
    swept_blocks_match_the_pixel_search_part(2);
}

#[test]
fn swept_blocks_match_the_pixel_search_part_3() {
    swept_blocks_match_the_pixel_search_part(3);
}

#[test]
fn streak_scatter_matches_the_pixel_search() {
    let bounds = Rect::new(-17, -9, 39, 14);
    let out = bounds.inflate(3);
    for mode in MODELS.into_iter().filter(|mode| !matches!(mode, ColorMode::Bitmap | ColorMode::Duotone)) {
        // These three modes use the same first-channel luma and pixel layout. Keep each mode on
        // the actual path, sharing only the scalar oracle's bits.
        let modes: &[ColorMode] = match mode {
            ColorMode::Grayscale => &[ColorMode::Grayscale, ColorMode::Bitmap, ColorMode::Duotone],
            _ => std::slice::from_ref(&mode),
        };
        for alpha in [false, true] {
            let n = PixelFormat::new(mode, SampleType::F32, alpha).channels();
            assert!(modes.iter().all(|&mode| PixelFormat::new(mode, SampleType::F32, alpha).channels() == n));
            let ctx = Ctx { bounds, mode, alpha };
            for kind in 0..5 {
                let src = image(bounds, n, kind);
                for method in [WindMethod::Wind, WindMethod::Blast, WindMethod::Stagger] {
                    for right in [false, true] {
                        for seed in [0, 1, 777, u32::MAX] {
                            let expected = bits(wind_direct(&src, out, &ctx, method, right, seed));
                            for &mode in modes {
                                let actual_ctx = Ctx { mode, ..ctx };
                                assert_eq!(
                                    bits(wind(&src, out, &actual_ctx, method, right, seed)),
                                    expected,
                                    "{mode:?} alpha {alpha} kind {kind} {method:?} right {right} seed {seed}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn thin_and_partial_windows_match() {
    for bounds in [Rect::new(0, 0, 1, 1), Rect::new(-5, -6, -4, 31), Rect::new(3, 8, 43, 9)] {
        let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
        for src in [image(bounds, 4, 0), image(bounds.inflate(2), 4, 1)] {
            let out = bounds.inflate(2);
            for right in [false, true] {
                assert_eq!(bits(wind(&src, out, &ctx, WindMethod::Blast, right, 17)), bits(wind_direct(&src, out, &ctx, WindMethod::Blast, right, 17)));
            }
            for kind in [ExtrudeType::Blocks, ExtrudeType::Pyramids] {
                let spec = ExtrudeSpec { kind, size: 8.0, depth: 255.0, level_based: true, solid_front: false, mask_incomplete: false, seed: 17 };
                assert_eq!(bits(extrude(&src, out, &ctx, &spec)), bits(extrude_direct(&src, out, &ctx, &spec)));
            }
        }
    }
}

#[test]
fn block_bounds_cover_float_rounding_and_ties() {
    for offset in [0, -(1 << 22), (1 << 22) - 80] {
        let bounds = Rect::new(offset, offset, offset + 64, offset + 49);
        let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
        let src = image(bounds, 4, 1);
        for size in [2.0, 7.0, 19.0] {
            let spec = ExtrudeSpec { kind: ExtrudeType::Blocks, size, depth: 255.0, level_based: true, solid_front: true, mask_incomplete: false, seed: 42 };
            let optimized = extrude::blocks(&src, bounds, &ctx, &spec).expect("supported block bounds");
            assert_eq!(bits(optimized), bits(extrude_direct(&src, bounds, &ctx, &spec)), "offset {offset}, block size {size}");
        }
    }
}

#[test]
fn over_cap_size_two_tile_matches_pixel_search() {
    let bounds = Rect::new(0, 0, 3400, 3400);
    let out = Rect::new(0, 0, 4, 4);
    let ctx = Ctx { bounds, mode: ColorMode::Grayscale, alpha: false };
    let spec = ExtrudeSpec { kind: ExtrudeType::Blocks, size: 2.0, depth: 255.0, level_based: false, solid_front: false, mask_incomplete: false, seed: 42 };
    let (x0, y0) = extrude_grid_origin(bounds, 2);
    let reach = extrude_reach(spec.depth);
    let (cx0, cx1) = extrude_cell_span(out.x0 as f32 + 0.5, (out.x1 - 1) as f32 + 0.5, 1700.0, x0, 2, reach);
    let (cy0, cy1) = extrude_cell_span(out.y0 as f32 + 0.5, (out.y1 - 1) as f32 + 0.5, 1700.0, y0, 2, reach);
    let cells = i64::from(cx1.min((bounds.x1 - 1 - x0) / 2) - cx0.max(0) + 1) * i64::from(cy1.min((bounds.y1 - 1 - y0) / 2) - cy0.max(0) + 1);
    assert!(cells > 262_144, "expected over-cap cell span, got {cells}");
    let src = image(Rect::new(0, 0, (cx1 + 1) * 2, (cy1 + 1) * 2), 1, 0);
    let optimized = extrude::blocks(&src, out, &ctx, &spec).expect("over-cap tile stays on raster path");
    assert_eq!(bits(optimized), bits(extrude_direct(&src, out, &ctx, &spec)));
}

#[test]
fn optional_scratch_rejects_large_and_unsupported_geometry() {
    let bounds = Rect::new(0, 0, 1, 1);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    let src = image(bounds, 4, 0);
    let spec = ExtrudeSpec { kind: ExtrudeType::Blocks, size: 2.0, depth: 255.0, level_based: false, solid_front: true, mask_incomplete: false, seed: 42 };
    assert!(extrude::blocks(&src, Rect::new(0, 0, 4096, 4096), &ctx, &spec).is_none());
    assert!(wind::streaks(&src, Rect::new(0, 0, 1_048_577, 1), &ctx, WindMethod::Blast, false, 0).is_none());
    let far = Ctx { bounds: Rect::new(10_000_000, 0, 10_000_010, 10), ..ctx };
    assert!(extrude::blocks(&src, bounds, &far, &spec).is_none());
}

#[test]
fn storage_selection_and_tile_sizes_match_original_kernels() {
    let bounds = Rect::new(-11, -7, 32, 24);
    let area = Rect::new(-9, -5, 29, 21);
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let fmt = PixelFormat::new(mode, sample, true);
            let ctx = Ctx { bounds, mode, alpha: true };
            let img = image(bounds, fmt.channels(), 3);
            let mut s = Surface::new(fmt);
            s.write_region(bounds, &img.data);
            let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
            let mask: Vec<f32> = (0..bounds.width() as usize * bounds.height() as usize).map(|i| (i % 5) as f32 / 4.0).collect();
            selection.write_region(bounds, &mask);
            let cases = [
                FilterParams::Extrude {
                    kind: ExtrudeType::Blocks,
                    size: 7.0,
                    depth: 170.0,
                    level_based: true,
                    solid_front: false,
                    mask_incomplete: false,
                    seed: 17,
                },
                FilterParams::Wind { method: WindMethod::Blast, from_right: true, seed: 17 },
            ];
            for p in cases {
                let halo = match p {
                    FilterParams::Extrude { .. } => 70,
                    _ => 50, // Blast can read a source 50 pixels upwind (#32457).
                };
                let src = Image::read_clamped(&s, area.inflate(halo), bounds);
                let mut raw = match p {
                    FilterParams::Extrude { kind, size, depth, level_based, solid_front, mask_incomplete, seed } => {
                        extrude_direct(&src, area, &ctx, &ExtrudeSpec { kind, size, depth, level_based, solid_front, mask_incomplete, seed })
                    }
                    FilterParams::Wind { method, from_right, seed } => wind_direct(&src, area, &ctx, method, from_right, seed),
                    _ => continue,
                };
                crate::mix_selection(&mut raw, area, &selection, &src, fmt.alpha);
                let mut want = s.clone();
                want.write_region(area, &raw);
                for tile in [1, 7, 17, 256] {
                    let got = apply_tiled(&s, &p, area, bounds, Some(&selection), tile, Some(bounds));
                    assert_eq!(bits(got.read_region(bounds)), bits(want.read_region(bounds)), "{mode:?} {sample:?} {} tile {tile}", p.label());
                }
            }
        }
    }
}

/// Anisotropic Diffuse averages premultiplied samples: an opaque white pixel ringed by
/// transparent black softens to half-transparent white, not half-transparent grey (the
/// straight average double-counted alpha). The mirror case (transparent centre, opaque
/// white ring) gains the same half-transparent white, and opaque pixels are unchanged.
#[test]
fn anisotropic_diffuse_averages_premultiplied_alpha() {
    let rect = Rect::new(0, 0, 3, 3);
    let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: true };
    for (centre, ring, want) in [
        ([1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 0.0], [1.0, 1.0, 1.0, 0.5]),
        ([0.0, 0.0, 0.0, 0.0], [1.0, 1.0, 1.0, 1.0], [1.0, 1.0, 1.0, 0.5]),
        ([1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0], [0.5, 0.5, 0.5, 1.0]),
    ] {
        let mut src = Image::new(rect, 4);
        for (i, px) in src.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px.copy_from_slice(if i == 4 { &centre } else { &ring });
        }
        // Every neighbour is identical, so the seeded tie-break cannot matter.
        let out = diffuse(&src, rect, &ctx, DiffuseMode::Anisotropic, 7);
        assert_eq!(&out[16..20], &want, "centre {centre:?} ring {ring:?}");
    }
}

/// The premultiplied average is channel-layout generic: unequal semi-transparent
/// alphas weight by coverage, gray+alpha and CMYK+alpha behave like RGBA, a
/// no-alpha surface averages straight (bit-identical to before), and a fully
/// transparent pair loses its hidden straight colour (transparent black, the
/// Fragment/Mosaic `unpremul_px` convention).
#[test]
fn anisotropic_diffuse_premultiplied_alpha_layouts() {
    let rect = Rect::new(0, 0, 3, 3);
    type LayoutCase = (ColorMode, bool, &'static [f32], &'static [f32], &'static [f32]);
    let cases: [LayoutCase; 5] = [
        // Unequal semi-transparent: premul 0.5*(0.75+0)=0.375, alpha 0.5, colour 0.75.
        (ColorMode::Rgb, true, &[1.0, 1.0, 1.0, 0.75], &[0.0, 0.0, 0.0, 0.25], &[0.75, 0.75, 0.75, 0.5]),
        (ColorMode::Grayscale, true, &[1.0, 1.0], &[0.0, 0.0], &[1.0, 0.5]),
        (ColorMode::Cmyk, true, &[1.0, 0.0, 0.0, 0.0, 1.0], &[0.0; 5], &[1.0, 0.0, 0.0, 0.0, 0.5]),
        (ColorMode::Rgb, false, &[1.0, 1.0, 1.0], &[0.0, 0.0, 0.0], &[0.5, 0.5, 0.5]),
        // Hidden colour of a fully transparent pair is discarded.
        (ColorMode::Rgb, true, &[1.0, 0.0, 0.0, 0.0], &[0.0, 1.0, 0.0, 0.0], &[0.0; 4]),
    ];
    for (mode, alpha, centre, ring, want) in cases {
        let n = centre.len();
        let ctx = Ctx { bounds: rect, mode, alpha };
        let mut src = Image::new(rect, n);
        for (i, px) in src.data.chunks_exact_mut(n).enumerate() {
            px.copy_from_slice(if i == 4 { centre } else { ring });
        }
        let out = diffuse(&src, rect, &ctx, DiffuseMode::Anisotropic, 7);
        assert_eq!(&out[4 * n..5 * n], want, "{mode:?} alpha={alpha} centre {centre:?}");
    }
}
