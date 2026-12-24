//! Match Color runs on every core and gives the bits of one pass over the pixels in order.

use super::{LAB_BLOCK, LabStats, MatchColor, lab_stats, match_color};
use photocraft_color::convert::{lab_to_srgb, srgb_to_lab};

/// The statistics in one pass, a pixel at a time.
fn stats_in_order(px: &[[f32; 4]], mask: Option<&[f32]>) -> Option<LabStats> {
    let (mut sum, mut sq, mut wsum, mut reference) = ([0.0f64; 3], [0.0f64; 3], 0.0f64, None);
    for (i, q) in px.iter().enumerate() {
        let w = f64::from(q[3] * mask.map_or(1.0, |m| m.get(i).copied().unwrap_or(0.0)));
        if w <= 0.0 {
            continue;
        }
        let lab = srgb_to_lab([q[0], q[1], q[2]]);
        let reference = *reference.get_or_insert(lab.map(f64::from));
        for k in 0..3 {
            let delta = f64::from(lab[k]) - reference[k];
            sum[k] += w * delta;
            sq[k] += w * delta * delta;
        }
        wsum += w;
    }
    let reference: [f64; 3] = reference.filter(|_| wsum > 0.0)?;
    let mean = std::array::from_fn(|k| (reference[k] + sum[k] / wsum) as f32);
    let std = std::array::from_fn(|k| ((sq[k] / wsum - (sum[k] / wsum).powi(2)).max(0.0).sqrt()) as f32);
    Some(LabStats { mean, std })
}

fn pixels(n: usize) -> Vec<[f32; 4]> {
    let mut rng = crate::photo_util::Rng(7);
    let mut unit = move || (crate::photo_util::splitmix64(&mut rng.0) >> 40) as f32 / (1u32 << 24) as f32;
    (0..n).map(|i| [unit(), unit() * 0.5, unit() * 1.5 - 0.2, if i % 5 == 0 { 0.0 } else { unit() }]).collect()
}

fn bits(s: Option<LabStats>) -> Option<[[u32; 3]; 2]> {
    s.map(|s| [s.mean.map(f32::to_bits), s.std.map(f32::to_bits)])
}

#[test]
fn statistics_are_the_bits_of_one_pass_in_pixel_order() {
    // Past one block, so sums and mask positions carry over from block to block.
    let px = pixels(3 * LAB_BLOCK + 9001);
    let mask: Vec<f32> = (0..px.len()).map(|i| if i < 70_000 { 0.0 } else { (i % 256) as f32 / 255.0 }).collect();
    assert_eq!(bits(lab_stats(&px, None)), bits(stats_in_order(&px, None)));
    assert_eq!(bits(lab_stats(&px, Some(&mask))), bits(stats_in_order(&px, Some(&mask))));
    // A mask shorter than the pixels counts as 0 past its end.
    assert_eq!(bits(lab_stats(&px, Some(&mask[..80_000]))), bits(stats_in_order(&px, Some(&mask[..80_000]))));
    // One selected pixel, and a few rows, in a later block; the pixels around them don't count.
    for selected in [150_001..150_002, 130_000..199_000] {
        let few: Vec<f32> = (0..px.len()).map(|i| if selected.contains(&i) { 0.5 } else { 0.0 }).collect();
        let stats = lab_stats(&px, Some(&few));
        assert!(stats.is_some());
        assert_eq!(bits(stats), bits(stats_in_order(&px, Some(&few))));
        assert_eq!(bits(stats), bits(lab_stats(&px[selected.clone()], Some(&few[selected]))));
    }
    assert_eq!(lab_stats(&px, Some(&[])), None);
    assert_eq!(lab_stats(&[], None), None);
}

#[test]
fn matching_is_the_same_pixel_by_pixel() {
    let px = pixels(20_000);
    let (target, source) = (lab_stats(&px, None).unwrap(), lab_stats(&px[..500], None).unwrap());
    let o = MatchColor { luminance: 120.0, intensity: 80.0, fade: 25.0, neutralize: true };
    let mut all = px.clone();
    match_color(&mut all, &target, Some(&source), &o);
    for (i, (q, before)) in all.iter().zip(&px).enumerate() {
        let mut want = *before;
        if before[3] > 0.0 {
            let c = [before[0], before[1], before[2]];
            let lab = srgb_to_lab(c);
            let to = |k: usize, mean: f32| (lab[k] - target.mean[k]) * (source.std[k] / target.std[k]) + mean;
            let rgb = lab_to_srgb([(to(0, source.mean[0]) * (120.0 / 100.0)).clamp(0.0, 100.0), to(1, 0.0) * (80.0 / 100.0), to(2, 0.0) * (80.0 / 100.0)]);
            for k in 0..3 {
                want[k] = (rgb[k] + (c[k] - rgb[k]) * 0.25).clamp(0.0, 1.0);
            }
        }
        assert_eq!(q.map(f32::to_bits), want.map(f32::to_bits), "pixel {i}");
    }
}
