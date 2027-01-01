//! Fresco against the measurements in #28465.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);
const PATCHES: [[u8; 3]; 4] = [[200, 50, 50], [50, 200, 50], [50, 50, 200], [255, 128, 0]];

fn gray(tone: u8) -> [u8; 3] {
    [tone; 3]
}

/// The 256×256 test image from #28465: gray ramp, four flat patches, black/white with a 32 px
/// gray-128 square across the border, and an 8 px black and white checker.
fn picture(x: i32, y: i32) -> [u8; 3] {
    match y / 64 {
        0 => gray(x as u8),
        1 => PATCHES[(x / 64) as usize],
        2 if (112..144).contains(&x) && (144..176).contains(&y) => gray(128),
        2 => gray(if x < 128 { 0 } else { 255 }),
        _ => gray(if (x / 8 + y / 8) % 2 == 0 { 0 } else { 255 }),
    }
}

fn run_gallery(filter: GalleryFilter, color: impl Fn(i32, i32) -> [u8; 3], settings: [f32; 3], tile: i32) -> Vec<[f32; 4]> {
    let mut s = Surface::new(PixelFormat::RGBA8);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let [r, g, b] = color(x, y).map(|v| f32::from(v) / 255.0);
            s.write_pixel(x, y, &[r, g, b, 1.0]);
        }
    }
    let mut e = GalleryEffect::new(filter);
    for (key, value) in ["brushSize", "brushDetail", "texture"].into_iter().zip(settings) {
        e.set(key, value);
    }
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, BOUNDS, BOUNDS, None, tile, Some(BOUNDS)).read_region(BOUNDS);
    out.as_chunks::<4>().0.iter().map(|p| p.map(|v| (v * 255.0).round())).collect()
}

fn fresco(settings: [f32; 3], tile: i32) -> Vec<[f32; 4]> {
    run_gallery(GalleryFilter::Fresco, picture, settings, tile)
}

fn at(pixels: &[[f32; 4]], x: i32, y: i32) -> [f32; 4] {
    pixels[(y * SIDE + x) as usize]
}

fn luma(p: [f32; 4]) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}

fn region_stats(pixels: &[[f32; 4]], take: impl Fn(i32, i32) -> bool) -> (f32, f32) {
    let vals: Vec<f32> = (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y))).filter(|&(x, y)| take(x, y)).map(|(x, y)| luma(at(pixels, x, y))).collect();
    let n = vals.len() as f32;
    let mean = vals.iter().sum::<f32>() / n;
    let var = vals.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n;
    (mean, var.sqrt())
}

fn rgb_mean_and_max_std(pixels: &[[f32; 4]], take: impl Fn(i32, i32) -> bool) -> ([f32; 3], f32) {
    let taken: Vec<[f32; 4]> = (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y))).filter(|&(x, y)| take(x, y)).map(|(x, y)| at(pixels, x, y)).collect();
    let n = taken.len() as f32;
    let mean = std::array::from_fn(|c| taken.iter().map(|p| p[c]).sum::<f32>() / n);
    let max_std = (0..3)
        .map(|c| {
            let var = taken.iter().map(|p| (p[c] - mean[c]).powi(2)).sum::<f32>() / n;
            var.sqrt()
        })
        .fold(0.0f32, f32::max);
    (mean, max_std)
}

#[test]
fn flat_areas_and_ramp_keep_their_colour_across_slider_extremes() {
    let cases = [
        ("defaults", [2.0, 8.0, 1.0]),
        ("brush size 0", [0.0, 8.0, 1.0]),
        ("brush size 10", [10.0, 8.0, 1.0]),
        ("brush detail 0", [2.0, 0.0, 1.0]),
        ("brush detail 10", [2.0, 10.0, 1.0]),
        ("texture 3", [2.0, 8.0, 3.0]),
    ];
    for (label, settings) in cases {
        let out = fresco(settings, SIDE);

        // Flat patches away from borders keep their colour without added contrast or noise.
        for (idx, want) in PATCHES.iter().enumerate() {
            let p = idx as i32;
            let (mean, std_dev) = rgb_mean_and_max_std(&out, |x, y| x / 64 == p && (14..50).contains(&(x % 64)) && (78..114).contains(&y));
            for c in 0..3 {
                assert!((mean[c] - f32::from(want[c])).abs() <= 6.0, "{label}: patch {idx} ch {c} drifted to {:.1}, want {}", mean[c], want[c]);
            }
            assert!(std_dev <= 2.0, "{label}: patch {idx} gained noise (std {std_dev:.2})");
        }

        // Gray ramp away from borders stays smooth and within 6 levels of source x.
        let mut prev = at(&out, 14, 32)[0];
        for x in 14..242 {
            let px = at(&out, x, 32);
            let diff = (px[0] - x as f32).abs();
            assert!(diff <= 6.0, "{label}: ramp at x={x} drifted to {:.1}", px[0]);
            assert!(px[0] + 1.0 >= prev && px[0] - prev <= 4.0, "{label}: ramp banded at x={x} ({prev} -> {})", px[0]);
            prev = px[0];
        }
        // No vertical noise across ramp rows at x = 128.
        let (_, ramp_row_std) = rgb_mean_and_max_std(&out, |x, y| x == 128 && (14..50).contains(&y));
        assert!(ramp_row_std <= 2.0, "{label}: ramp gained noise across rows (std {ramp_row_std:.2})");

        // Black stays 0 and white stays 255 away from edges.
        let (black_mean, _) = region_stats(&out, |x, y| (16..92).contains(&x) && (142..178).contains(&y));
        let (white_mean, _) = region_stats(&out, |x, y| (164..240).contains(&x) && (142..178).contains(&y));
        assert!(black_mean <= 1.0, "{label}: black drifted to {black_mean:.1}");
        assert!(white_mean >= 254.0, "{label}: white drifted to {white_mean:.1}");
    }

    // At defaults the interior of the gray square stays ~128.
    let defaults = fresco([2.0, 8.0, 1.0], SIDE);
    let (sq_mean, _) = region_stats(&defaults, |x, y| (122..134).contains(&x) && (154..166).contains(&y));
    assert!((sq_mean - 128.0).abs() <= 4.0, "defaults: gray square interior drifted to {sq_mean:.1}");
}

#[test]
fn float_samples_use_saturated_brightness_for_edges() {
    let area = Rect::new(0, 0, 16, 16);
    let neighbors = Rect::new(8, 0, 16, 16);
    let params = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(GalleryFilter::Fresco)] };
    let render_neighbors = |sample| {
        let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
        layer.fill_rect(area, &[1.0; 3]);
        layer.write_pixel(7, 8, &[sample; 3]);
        apply_tiled(&layer, &params, area, area, None, 8, Some(area)).read_region(neighbors)
    };

    for (sample, reference) in [(f32::INFINITY, 1.0), (2.0, 1.0), (f32::NEG_INFINITY, 0.0), (f32::NAN, 0.0)] {
        assert_eq!(render_neighbors(sample), render_neighbors(reference), "sample {sample} should affect its neighbors like {reference}");
    }
}

#[test]
fn colour_hidden_under_transparency_does_not_draw_contours() {
    let area = Rect::new(0, 0, 32, 32);
    let params = FilterParams::FilterGallery { effects: vec![GalleryEffect::new(GalleryFilter::Fresco)] };
    let render = |hidden: [f32; 3], tile: i32| {
        let mut layer = Surface::new(PixelFormat::RGBA8);
        for y in 0..32 {
            for x in 0..32 {
                let inside = (8..24).contains(&x) && (8..24).contains(&y);
                let [r, g, b] = if inside { [1.0; 3] } else { hidden };
                layer.write_pixel(x, y, &[r, g, b, if inside { 1.0 } else { 0.0 }]);
            }
        }
        let out = apply_tiled(&layer, &params, area, area, None, tile, Some(area)).read_region(area);
        // Only what shows: the pixels under transparency may hold anything.
        out.as_chunks::<4>().0.iter().filter(|p| p[3] > 0.0).copied().collect::<Vec<_>>()
    };
    let white = render([1.0; 3], 32);
    assert_eq!(white.len(), 16 * 16);
    assert!(white.iter().all(|p| p[..3] == [1.0; 3]), "a white shape has no contour to draw");
    for tile in [32, 8] {
        assert_eq!(render([0.0; 3], tile), white, "black under transparency changed the shape (tile {tile})");
        assert_eq!(render([0.2, 0.9, 0.4], tile), white, "colour under transparency changed the shape (tile {tile})");
    }
}

#[test]
fn defaults_add_dark_stroke_between_blue_and_orange_patches() {
    let out = fresco([2.0, 8.0, 1.0], SIDE);
    let blue_interior = luma(at(&out, 160, 96));
    let orange_interior = luma(at(&out, 224, 96));
    let border_min = (189..=195).map(|x| luma(at(&out, x, 96))).fold(f32::MAX, f32::min);
    assert!(
        border_min + 15.0 < blue_interior.min(orange_interior),
        "expected a dark stroke along blue/orange border: min={border_min:.1}, blue={blue_interior:.1}, orange={orange_interior:.1}"
    );
}

#[test]
fn larger_brush_size_gives_wider_strokes() {
    let small = fresco([0.0, 8.0, 1.0], SIDE);
    let large = fresco([10.0, 8.0, 1.0], SIDE);
    let stroke_width = |pixels: &[[f32; 4]]| {
        (172..212)
            .filter(|&x| {
                let src = picture(x, 96);
                let src_l = 0.299 * f32::from(src[0]) + 0.587 * f32::from(src[1]) + 0.114 * f32::from(src[2]);
                luma(at(pixels, x, 96)) + 10.0 < src_l
            })
            .count()
    };
    let w_small = stroke_width(&small);
    let w_large = stroke_width(&large);
    assert!(w_small > 0 && w_large > w_small, "expected Brush Size 10 stroke ({w_large} px) wider than Brush Size 0 ({w_small} px)");
}

#[test]
fn checker_darkens_and_grows_darker_with_brush_size() {
    let checker_mean = |size: f32| {
        let out = fresco([size, 8.0, 1.0], SIDE);
        region_stats(&out, |x, y| (16..240).contains(&x) && (204..244).contains(&y)).0
    };
    let m0 = checker_mean(0.0);
    let m2 = checker_mean(2.0);
    let m10 = checker_mean(10.0);
    assert!(m10 < m2 && m2 < m0 && m0 < 120.0, "expected checker to darken with Brush Size: size0={m0:.1}, size2={m2:.1}, size10={m10:.1}");
}

#[test]
fn lower_brush_detail_gives_more_strokes_and_darker_checker() {
    let d0 = fresco([2.0, 0.0, 1.0], SIDE);
    let d10 = fresco([2.0, 10.0, 1.0], SIDE);
    let (m0, _) = region_stats(&d0, |x, y| (16..240).contains(&x) && (204..244).contains(&y));
    let (m10, _) = region_stats(&d10, |x, y| (16..240).contains(&x) && (204..244).contains(&y));
    assert!(m0 + 5.0 < m10, "expected Brush Detail 0 checker ({m0:.1}) darker than Brush Detail 10 ({m10:.1})");

    let darkened_pixels = |pixels: &[[f32; 4]]| {
        (0..SIDE)
            .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let src = picture(x, y);
                let src_l = 0.299 * f32::from(src[0]) + 0.587 * f32::from(src[1]) + 0.114 * f32::from(src[2]);
                luma(at(pixels, x, y)) + 15.0 < src_l
            })
            .count()
    };
    let s0 = darkened_pixels(&d0);
    let s10 = darkened_pixels(&d10);
    assert!(s0 > s10, "expected more stroke pixels at Brush Detail 0 ({s0}) than Brush Detail 10 ({s10})");

    // Texture 3 produces a crisper ornament (higher std dev in the checker) than Texture 1.
    let t1 = fresco([2.0, 8.0, 1.0], SIDE);
    let t3 = fresco([2.0, 8.0, 3.0], SIDE);
    let (_, std1) = region_stats(&t1, |x, y| (16..240).contains(&x) && (204..244).contains(&y));
    let (_, std3) = region_stats(&t3, |x, y| (16..240).contains(&x) && (204..244).contains(&y));
    assert!(std3 > std1 + 5.0, "expected Texture 3 checker std ({std3:.1}) > Texture 1 ({std1:.1})");
}

#[test]
fn result_is_tile_independent_and_deterministic() {
    for settings in [[2.0, 8.0, 1.0], [10.0, 0.0, 3.0]] {
        let whole = fresco(settings, SIDE);
        let again = fresco(settings, SIDE);
        assert_eq!(whole, again, "Fresco must be deterministic for {settings:?}");
        let tiled = fresco(settings, 48);
        assert!(
            whole.iter().zip(&tiled).all(|(a, b)| (0..4).all(|c| (a[c] - b[c]).abs() <= 1.0)),
            "tiled rendering diverged from whole image for {settings:?}"
        );
    }
}

#[test]
fn dry_brush_keeps_its_previous_behaviour() {
    let db_t3 = run_gallery(GalleryFilter::DryBrush, picture, [2.0, 0.0, 3.0], SIDE);
    let db_d0 = run_gallery(GalleryFilter::DryBrush, picture, [2.0, 0.0, 1.0], SIDE);
    let db_d10 = run_gallery(GalleryFilter::DryBrush, picture, [2.0, 10.0, 1.0], SIDE);
    // Dry Brush still posterizes and adds texture noise on flat patches (unlike Fresco).
    let (_, patch_std) = rgb_mean_and_max_std(&db_t3, |x, y| (14..50).contains(&x) && (78..114).contains(&y));
    assert!(patch_std > 2.0, "Dry Brush should still add texture on flat patches (std {patch_std:.2})");
    // Dry Brush at Brush Detail 0 still produces coarser ramp levels than at Brush Detail 10.
    let distinct = |pixels: &[[f32; 4]]| {
        let mut vals: Vec<i32> = (14..242).map(|x| at(pixels, x, 32)[0] as i32).collect();
        vals.sort_unstable();
        vals.dedup();
        vals.len()
    };
    assert!(distinct(&db_d0) < distinct(&db_d10), "Dry Brush should still posterize more at Brush Detail 0");
    // Dry Brush stays tile-independent.
    let db_tiled = run_gallery(GalleryFilter::DryBrush, picture, [2.0, 8.0, 1.0], 48);
    let db_whole = run_gallery(GalleryFilter::DryBrush, picture, [2.0, 8.0, 1.0], SIDE);
    assert!(db_whole.iter().zip(&db_tiled).all(|(a, b)| (0..4).all(|c| (a[c] - b[c]).abs() <= 1.0)));
}

#[test]
fn transparency_stays_unchanged_and_grayscale_works() {
    // Varying alpha across the image must stay bit-for-bit unchanged.
    let mut rgba = Surface::new(PixelFormat::RGBA8);
    let mut want_alpha = Vec::with_capacity((SIDE * SIDE) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let [r, g, b] = picture(x, y).map(|v| f32::from(v) / 255.0);
            let a = [0.0, 0.25, 0.6, 1.0][((x / 64 + y / 64) % 4) as usize];
            rgba.write_pixel(x, y, &[r, g, b, a]);
            want_alpha.push((a * 255.0).round());
        }
    }
    let e = GalleryEffect::new(GalleryFilter::Fresco);
    let out = apply_tiled(&rgba, &FilterParams::FilterGallery { effects: vec![e.clone()] }, BOUNDS, BOUNDS, None, SIDE, Some(BOUNDS)).read_region(BOUNDS);
    for (i, px) in out.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!((px[3] * 255.0).round(), want_alpha[i], "alpha changed at pixel {i}");
    }

    // Grayscale document works: flat gray stays flat, checker darkens.
    let mut gray_surf = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in 0..SIDE {
        for x in 0..SIDE {
            let [r, g, b] = picture(x, y);
            let v = (0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)) / 255.0;
            gray_surf.write_pixel(x, y, &[v]);
        }
    }
    let gray_out = apply_tiled(&gray_surf, &FilterParams::FilterGallery { effects: vec![e] }, BOUNDS, BOUNDS, None, SIDE, Some(BOUNDS)).read_region(BOUNDS);
    let gray_at = |x: i32, y: i32| (gray_out[(y * SIDE + x) as usize] * 255.0).round();
    assert!((gray_at(128, 160) - 128.0).abs() <= 4.0, "grayscale square interior drifted");
    let checker_mean: f32 = (204..244).flat_map(|y| (16..240).map(move |x| gray_at(x, y))).sum::<f32>() / (40.0 * 224.0);
    assert!(checker_mean < 110.0, "grayscale checker should darken (got {checker_mean:.1})");
}
