//! #26554: Black Clip and White Clip stretch the image with one levels mapping for all channels, set from every
//! channel value together, before the curves, as the reference application does: its measured results within 3
//! levels. Clips of 0 / 0 stretch nothing, and grays stay gray.

use super::{clip_levels, shadows_highlights};
use crate::tone::ShadowsHighlights;

const W: usize = 64;
const H: usize = 64;

/// A 64 × 64 8-bit document whose left half is `left` and right half `right`.
fn halves_document(left: [u8; 3], right: [u8; 3]) -> Vec<[f32; 4]> {
    (0..W * H)
        .map(|i| {
            let c = if i % W < W / 2 { left } else { right };
            [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0]
        })
        .collect()
}

/// The 8-bit levels of the two halves' middle pixels after Shadows/Highlights with `p`.
fn halves(left: [u8; 3], right: [u8; 3], p: &ShadowsHighlights) -> ([i32; 3], [i32; 3]) {
    let mut px = halves_document(left, right);
    shadows_highlights(&mut px, W, H, p);
    let at = |x: usize| {
        let q = px[H / 2 * W + x];
        [0, 1, 2].map(|c| (q[c] * 255.0).round() as i32)
    };
    (at(W / 4), at(3 * W / 4))
}

fn near(got: [i32; 3], want: [i32; 3], levels: i32) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() <= levels)
}

fn shadows(amount: f32) -> ShadowsHighlights {
    ShadowsHighlights { shadow_amount: amount, ..Default::default() }
}

/// The issue's document (60/40/30 | 200 gray) with the default clips of 0.01 %: the reference application's results.
#[test]
fn default_clips_stretch_like_the_reference() {
    for (amount, left, right) in [(1.0, [49, 16, 0], [255; 3]), (35.0, [70, 27, 6], [255; 3]), (100.0, [100, 47, 20], [255; 3])] {
        let (got_left, got_right) = halves([60, 40, 30], [200; 3], &shadows(amount));
        assert!(near(got_left, left, 3) && near(got_right, right, 3), "Shadows {amount}: {got_left:?} | {got_right:?}, reference {left:?} | {right:?}");
    }
}

/// The same colour document with no stretch, isolating the lift at the default radius (#27846).
#[test]
fn small_colour_document_keeps_the_measured_lift_without_clipping() {
    let (left, right) = halves([60, 40, 30], [200; 3], &ShadowsHighlights { black_clip: 0.0, white_clip: 0.0, ..shadows(100.0) });
    assert!(near(left, [128, 95, 78], 3) && near(right, [202; 3], 3), "{left:?} | {right:?}");
}

/// A gray document (45 | 200), Shadows 100: the default clips take its darkest level to black and its lightest to
/// about white (the reference's 0 | 254); clips of 0 / 0 stretch nothing (the reference's 116 | 202). It stays gray either way.
#[test]
fn a_gray_document_stays_gray_and_clips_of_zero_stretch_nothing() {
    let run = |black_clip, white_clip| {
        let (left, right) = halves([45; 3], [200; 3], &ShadowsHighlights { black_clip, white_clip, ..shadows(100.0) });
        assert!(left.iter().all(|&c| c == left[0]) && right.iter().all(|&c| c == right[0]), "grays stay gray: {left:?} | {right:?}");
        (left, right)
    };
    let (left, right) = run(0.01, 0.01);
    assert!(near(left, [0; 3], 3) && near(right, [254; 3], 3), "default clips: {left:?} | {right:?}");
    let (left, right) = run(0.0, 0.0);
    assert!(near(left, [116; 3], 3) && near(right, [202; 3], 3), "clips 0 / 0: {left:?} | {right:?}");
}

/// The issue's 512 x 256 test document: a ramp (rows 0-63, column x is level x/2), eight flat gray patches (rows
/// 64-127), a 40 | 200 step edge at x 256 (rows 128-191) and eight colour patches (rows 192-255).
fn test_document() -> Vec<[f32; 4]> {
    const COLOURS: [[u8; 3]; 8] = [[60, 20, 20], [20, 60, 20], [40, 40, 90], [120, 60, 30], [200, 60, 60], [60, 200, 60], [220, 200, 120], [230, 180, 200]];
    let pixel = |c: [u8; 3]| [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0];
    (0..DOC_W * DOC_H)
        .map(|i| {
            let (x, y) = (i % DOC_W, i / DOC_W);
            match y {
                0..64 => pixel([(x / 2) as u8; 3]),
                64..128 => pixel([PATCHES[x / 64]; 3]),
                128..192 => pixel([if x < 256 { 40 } else { 200 }; 3]),
                _ => pixel(COLOURS[x / 64]),
            }
        })
        .collect()
}

const DOC_W: usize = 512;
const DOC_H: usize = 256;
const PATCHES: [u8; 8] = [0, 16, 48, 80, 128, 176, 224, 255];

/// The eight gray patches of the test document after Shadows/Highlights with `p`, as 8-bit levels.
fn patches(p: &ShadowsHighlights) -> [i32; 8] {
    let mut px = test_document();
    shadows_highlights(&mut px, DOC_W, DOC_H, p);
    std::array::from_fn(|k| (px[96 * DOC_W + 32 + 64 * k][0] * 255.0).round() as i32)
}

/// The test document's gray patches follow the reference application's for large clips, within 3 levels. Where the
/// reference shows its black floor (3..8 for a patch a Black Clip takes to black, not explained by the measurements),
/// the patch only has to be that dark; without a Black Clip the 3 levels hold for every patch.
#[test]
fn large_clips_stretch_the_test_document_like_the_reference() {
    let highlights = ShadowsHighlights { shadow_amount: 0.0, highlight_amount: 100.0, ..Default::default() };
    for (name, base, black_clip, white_clip, reference) in [
        ("Shadows 100, Black Clip 5", shadows(100.0), 5.0, 0.0, [7, 6, 112, 126, 136, 173, 221, 254]),
        ("Shadows 100, Black Clip 20", shadows(100.0), 20.0, 0.0, [7, 6, 41, 102, 122, 164, 218, 254]),
        ("Shadows 100, White Clip 20", shadows(100.0), 0.0, 20.0, [0, 98, 154, 153, 175, 225, 255, 255]),
        ("Shadows 100, Black Clip 50, White Clip 50", shadows(100.0), 50.0, 50.0, [7, 6, 5, 3, 255, 255, 255, 255]),
        ("Highlights 100, White Clip 5", highlights.clone(), 0.0, 5.0, [0, 17, 50, 82, 113, 125, 194, 255]),
        ("Highlights 100, White Clip 20", highlights, 0.0, 20.0, [0, 20, 60, 96, 135, 172, 255, 255]),
    ] {
        let got = patches(&ShadowsHighlights { black_clip, white_clip, ..base });
        let fits = got.iter().zip(reference).all(|(&g, r)| if black_clip > 0.0 && (3..=8).contains(&r) { g <= 8 } else { (g - r).abs() <= 3 });
        assert!(fits, "{name}: {got:?}, reference {reference:?}");
    }
}

/// A clip that comes to a whole number of values leaves all of them outside, from the black end and from the white
/// end: 29 % of 3000 values, the default 0.01 % of 30000 and a scripted 0.009 % of 300000. The levels then come from
/// the gray 0.5 next to them, which so goes to the clipped end.
#[test]
fn a_clip_of_a_whole_number_of_values_leaves_all_of_them_outside() {
    for (clip, pixels, outliers) in [(29.0, 1000, 290), (0.01, 10_000, 1), (0.009, 100_000, 9)] {
        for (outlier, black_clip, white_clip) in [(0.0, clip, 0.0), (1.0, 0.0, clip)] {
            let mut px: Vec<[f32; 4]> = (0..pixels).map(|i| if i < outliers { [outlier, outlier, outlier, 1.0] } else { [0.5, 0.5, 0.5, 1.0] }).collect();
            clip_levels(&mut px, black_clip, white_clip);
            assert_eq!(px[outliers][0], outlier, "clips {black_clip} / {white_clip} on {pixels} pixels");
        }
    }
}

/// Black Clip 50 with White Clip 50 thresholds any image of two gray levels, the lower to black and the upper to
/// white: with unequal shares, an odd number of pixels, levels closer than the smallest range the stretch
/// accepts, and levels closer than a 12-bit step. An image of one level has no side to send anywhere and comes out as it does without clips.
#[test]
fn clips_of_fifty_each_threshold_unbalanced_and_close_levels() {
    const SIDE: (usize, usize) = (9, 7);
    let run = |dark_pixels: usize, dark: f32, light: f32, clip: f32| {
        let mut px: Vec<[f32; 4]> = (0..SIDE.0 * SIDE.1).map(|i| if i < dark_pixels { [dark, dark, dark, 1.0] } else { [light, light, light, 1.0] }).collect();
        shadows_highlights(&mut px, SIDE.0, SIDE.1, &ShadowsHighlights { black_clip: clip, white_clip: clip, ..shadows(1.0) });
        px
    };
    for (dark_pixels, dark, light) in [(21, 0.2, 0.8), (42, 0.2, 0.8), (31, 0.2, 0.8), (31, 0.5, 0.5006), (42, 0.5, 0.5006), (31, 0.5, 0.5001)] {
        let px = run(dark_pixels, dark, light, 50.0);
        let (darks, lights) = px.split_at(dark_pixels);
        assert!(
            darks.iter().all(|q| q[0] < 0.05) && lights.iter().all(|q| q[0] > 0.95),
            "{dark_pixels} of 63 pixels at {dark}, the rest at {light}: {:?} | {:?}",
            darks[0],
            lights[0]
        );
    }
    assert_eq!(run(0, 0.5, 0.5, 50.0), run(0, 0.5, 0.5, 0.0), "one level");
}

/// The clips take their two levels from the channel values themselves: two 16-bit levels a few thousandths apart,
/// which lie between the centres of the bins that find them, still go to black and to white with the default clips.
#[test]
fn close_levels_stretch_to_black_and_white() {
    let (dark, light) = (32767.0 / 65535.0, 32835.0 / 65535.0);
    let mut px: Vec<[f32; 4]> = (0..W * H).map(|i| if i % W < W / 2 { [dark, dark, dark, 1.0] } else { [light, light, light, 1.0] }).collect();
    shadows_highlights(&mut px, W, H, &shadows(1.0));
    let (left, right) = (px[H / 2 * W + W / 4][0], px[H / 2 * W + 3 * W / 4][0]);
    assert!(left < 0.05 && right > 0.95, "{left} | {right}");
}
