//! #25755: a flat Match Color source must not erase target detail.

use super::{LabStats, MatchColor, lab_stats, match_color, match_color_unmeasured};
use std::collections::BTreeSet;

const FLAT: [u8; 3] = [40, 60, 160];
const COLOR_STRIPS: [[u8; 3]; 17] = [
    [255, 0, 0],
    [255, 255, 0],
    [0, 255, 0],
    [0, 255, 255],
    [0, 0, 255],
    [255, 0, 255],
    [200, 50, 50],
    [220, 200, 40],
    [50, 200, 50],
    [40, 190, 210],
    [50, 50, 200],
    [200, 60, 190],
    [255, 128, 0],
    [30, 60, 90],
    [128, 128, 128],
    [240, 230, 220],
    [40, 30, 20],
];

fn pixel([r, g, b]: [u8; 3]) -> [f32; 4] {
    [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]
}

fn keeps_strip_detail(source: &LabStats) {
    // All rows contribute to the target statistics. The measured acceptance checks the color row.
    let mut target: Vec<_> = (0..16).map(|i| pixel([i * 16; 3])).chain([pixel([255; 3])]).chain(COLOR_STRIPS.map(pixel)).collect();
    let before = target.clone();
    let stats = lab_stats(&target, None).unwrap();
    match_color(&mut target, &stats, Some(source), &MatchColor::default());

    let colors: BTreeSet<[u8; 3]> = target[17..].iter().map(|p| std::array::from_fn(|i| (p[i] * 255.0).round() as u8)).collect();
    assert_eq!(colors.len(), COLOR_STRIPS.len(), "each measured color strip keeps a distinct 8-bit result");
    assert!(!colors.contains(&FLAT), "no color strip collapses to the flat source mean");
    assert_ne!(target, before, "the selected source still influences the match");
}

#[test]
fn flat_selected_source_preserves_target_strip_detail() {
    let swatch = pixel(FLAT);
    let source_document = [swatch, pixel([90, 140, 220])];
    let selected_source = lab_stats(&source_document, Some(&[1.0, 0.0])).unwrap();
    assert!(selected_source.std.iter().all(|std| *std <= 1.0e-4));
    keeps_strip_detail(&selected_source);

    let flat_document = [swatch; 8];
    let document_source = lab_stats(&flat_document, None).unwrap();
    assert!(document_source.std.iter().all(|std| *std <= 1.0e-4));
    keeps_strip_detail(&document_source);
}

#[test]
fn flat_saturated_source_keeps_rgb_output_in_gamut() {
    let mut pixels: Vec<[f32; 4]> = (0..17)
        .map(|i| {
            let level = 0.35 + i as f32 * 0.015;
            [level, level * 0.98, level * 0.96, 1.0]
        })
        .collect();
    let target = lab_stats(&pixels, None).unwrap();
    let source_pixel = [[0.96, 0.98, 0.03, 1.0]];
    let source = lab_stats(&source_pixel, None).unwrap();

    match_color(&mut pixels, &target, Some(&source), &MatchColor::default());

    assert!(pixels.iter().flatten().all(|value| value.is_finite()));
    assert!(pixels.iter().all(|pixel| pixel[..3].iter().all(|channel| (0.0..=1.0).contains(channel))));
    assert!(pixels.windows(2).any(|pair| pair[0][..3] != pair[1][..3]), "RGB gamut clipping may reduce detail but must not collapse the entire strip");
}

#[test]
fn almost_flat_source_scale_is_continuous_with_flat_source() {
    let target_pixels: Vec<[f32; 4]> = (0..16).map(|i| pixel([i * 16, i * 16, i * 16])).collect();
    let target = lab_stats(&target_pixels, None).unwrap();
    let flat = LabStats { mean: [50.0, 10.0, -20.0], std: [0.0; 3], opponent_mean: [0.0; 3], opponent_std: [0.0; 3] };
    let run = |source: &LabStats| {
        let mut pixels = target_pixels.clone();
        match_color(&mut pixels, &target, Some(source), &MatchColor::default());
        pixels
    };
    for spread in [1.0e-6, 1.0e-3] {
        // Near-flat noise or single stray pixels should stay continuous with a truly flat source.
        let almost_flat = LabStats { std: [spread; 3], ..flat };

        let (flat_out, almost_out) = (run(&flat), run(&almost_flat));
        for (a, b) in flat_out.iter().zip(&almost_out) {
            for i in 0..3 {
                assert!((a[i] - b[i]).abs() < 0.02, "spread {spread}: {a:?} vs {b:?}");
            }
        }
        let distinct: BTreeSet<[u8; 3]> = almost_out.iter().map(|p| std::array::from_fn(|i| (p[i] * 255.0).round() as u8)).collect();
        assert!(distinct.len() > 8, "spread {spread}: an almost flat source keeps the target's detail");
    }
}

#[test]
fn soft_edged_near_flat_selection_preserves_target_strip_detail() {
    // A nearly flat source selection with a tiny soft-edge contribution has spread ~1e-3
    // rather than exact 0, and must still keep the target strips distinct.
    let mut source_pixels = vec![pixel(FLAT); 256];
    source_pixels.push(pixel([42, 60, 160]));
    let mut mask = vec![1.0; 256];
    mask.push(0.05);
    let selected_source = lab_stats(&source_pixels, Some(&mask)).unwrap();
    assert!(selected_source.std.iter().any(|&s| s > 1.0e-4 && s < 0.05), "got {:?}", selected_source.std);
    keeps_strip_detail(&selected_source);
}

#[test]
fn flat_source_with_a_few_strongly_different_pixels_preserves_target_strip_detail() {
    // A small share of the weight from a very different color gives a spread of about 0.1..0.5
    // in one channel, which is still visually flat. From 0.5 a source keeps its exact ratio.
    for (stray_weight, lo, hi) in [(0.04, 0.1, 0.2), (0.4, 0.4, 0.5)] {
        let mut source_pixels = vec![pixel(FLAT); 10_000];
        source_pixels.push(pixel([255, 255, 255]));
        let mut mask = vec![1.0; 10_000];
        mask.push(stray_weight);
        let selected_source = lab_stats(&source_pixels, Some(&mask)).unwrap();
        let widest = selected_source.std.iter().copied().fold(0.0, f32::max);
        assert!(widest > lo && widest < hi, "got {:?}", selected_source.std);
        keeps_strip_detail(&selected_source);
    }
}

#[test]
fn low_but_measurable_source_uses_its_full_contrast_ratio() {
    let mut pixels: Vec<[f32; 4]> = (0..32)
        .map(|i| {
            let level = 0.35 + i as f32 * 0.01;
            [level, level, level, 1.0]
        })
        .collect();
    let target = lab_stats(&pixels, None).unwrap();
    let source = LabStats { std: [0.5; 3], ..target };
    assert!(source.std[0] > 1.0e-4);
    assert!(target.std[0] > 1.0e-4);

    match_color(&mut pixels, &target, Some(&source), &MatchColor::default());

    let matched = lab_stats(&pixels, None).unwrap();
    assert!((matched.std[0] - source.std[0]).abs() < 0.02, "measurable source contrast should match its measured spread, got {}", matched.std[0]);

    // A genuine near-neutral source ([80, 80, 80] and [180, 181, 180], b* std ~0.19) keeps its exact chroma ratio.
    let near_neutral = lab_stats(&[pixel([80, 80, 80]), pixel([180, 181, 180])], None).unwrap();
    assert!(near_neutral.std[2] > 0.1 && near_neutral.std[2] < 0.3, "unexpected b* std: {:?}", near_neutral.std);
    let mut target_strips: Vec<[f32; 4]> = COLOR_STRIPS.map(pixel).to_vec();
    let target_strip_stats = lab_stats(&target_strips, None).unwrap();
    match_color(&mut target_strips, &target_strip_stats, Some(&near_neutral), &MatchColor::default());
    let matched_strips = lab_stats(&target_strips, None).unwrap();
    assert!(matched_strips.std[2] < 1.0, "near-neutral source should neutralize target chroma, got {}", matched_strips.std[2]);
}

#[test]
fn source_guard_is_continuous_across_near_flat_luminance_spread() {
    let target_pixels = COLOR_STRIPS.map(pixel).to_vec();
    let target = lab_stats(&target_pixels, None).unwrap();
    let run = |d: f32| {
        let stats = LabStats { mean: [50.0, 0.0, 0.0], std: [d, 0.001, 0.001], opponent_mean: [0.0; 3], opponent_std: [0.0; 3] };
        let mut pixels = target_pixels.clone();
        match_color_unmeasured(&mut pixels, &target, Some(&stats), &MatchColor::default());
        pixels
    };
    let (below, above) = (run(0.09999), run(0.10001));
    for (a, b) in below.iter().zip(&above) {
        for i in 0..3 {
            assert!((a[i] - b[i]).abs() < 0.05, "{a:?} vs {b:?}");
        }
    }
}

#[test]
fn high_contrast_near_gray_source_reduces_target_chroma() {
    let mut pixels: Vec<_> = (0..64_u32)
        .map(|i| {
            let level = (80 + 100 * i / 63) as u8;
            pixel([level, level, level])
        })
        .collect();
    pixels[63] = pixel([180, 181, 180]);
    let source = lab_stats(&pixels, None).unwrap();
    assert!(source.std[0] > 10.0 && source.std[1] < 0.1 && source.std[2] < 0.1, "{:?}", source.std);
    let mut target = COLOR_STRIPS.map(pixel).to_vec();
    let target_stats = lab_stats(&target, None).unwrap();
    match_color_unmeasured(&mut target, &target_stats, Some(&source), &MatchColor::default());
    let result = lab_stats(&target, None).unwrap();
    assert!(result.std[1] < 1.0 && result.std[2] < 1.0, "{:?}", result.std);
}

#[test]
fn low_contrast_near_gray_source_reduces_target_chroma_when_widest_exceeds_half() {
    let mut pixels: Vec<_> = (0..64_u32)
        .map(|i| {
            let level = (126 + 5 * i / 63) as u8;
            pixel([level, level, level])
        })
        .collect();
    pixels[63] = pixel([131, 132, 131]);
    let source = lab_stats(&pixels, None).unwrap();
    assert!(source.std[0] > 0.5 && source.std[0] < 1.0 && source.std[1] < 0.1 && source.std[2] < 0.1, "{:?}", source.std);
    let mut target = COLOR_STRIPS.map(pixel).to_vec();
    let target_stats = lab_stats(&target, None).unwrap();
    match_color_unmeasured(&mut target, &target_stats, Some(&source), &MatchColor::default());
    let result = lab_stats(&target, None).unwrap();
    assert!(result.std[1] < 1.0 && result.std[2] < 1.0, "{:?}", result.std);
}

#[test]
fn large_flat_rgb_source_has_exactly_zero_lab_deviation() {
    // A million ordinary 8-bit pixels exercises the cancellation in E[x²] - E[x]².
    let flat = pixel(FLAT);
    let source = vec![flat; 1_000_000];
    let stats = lab_stats(&source, None).unwrap();
    assert_eq!(stats.std, [0.0; 3], "identical source pixels have no channel deviation");

    // Centering must not classify a real, low-contrast change as flat.
    let gradient = [pixel(FLAT), pixel([41, 60, 160])];
    let gradient_stats = lab_stats(&gradient, None).unwrap();
    assert!(gradient_stats.std[0] > 0.0, "a real luminance difference retains nonzero deviation");
}
