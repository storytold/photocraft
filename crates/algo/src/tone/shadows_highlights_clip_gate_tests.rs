//! #26552: with Shadows and Highlights at 0, Black Clip, White Clip and Color do nothing, as in the
//! reference application: Midtone 0 leaves the image unchanged and Midtone alone changes only the
//! middle tones. A non-zero amount still stretches the result to the clips.

use super::shadows_highlights;
use crate::tone::ShadowsHighlights;

const W: usize = 64;
const H: usize = 64;
const LEFT: [u8; 3] = [60, 40, 30];
const RIGHT: [u8; 3] = [200, 200, 200];

/// The issue's 64 × 64 8-bit document: the left half 60, 40, 30, the right half 200 grey.
fn document() -> Vec<[f32; 4]> {
    (0..W * H)
        .map(|i| {
            let c = if i % W < W / 2 { LEFT } else { RIGHT };
            [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0]
        })
        .collect()
}

/// The 8-bit levels of the two halves' middle pixels after Shadows/Highlights with `p`.
fn halves(p: &ShadowsHighlights) -> ([i32; 3], [i32; 3]) {
    let mut px = document();
    shadows_highlights(&mut px, W, H, p);
    let at = |x: usize| {
        let q = px[H / 2 * W + x];
        [0, 1, 2].map(|c| (q[c] * 255.0).round() as i32)
    };
    (at(W / 4), at(3 * W / 4))
}

fn no_amounts() -> ShadowsHighlights {
    ShadowsHighlights { shadow_amount: 0.0, highlight_amount: 0.0, ..Default::default() }
}

#[test]
fn no_amounts_and_no_midtone_leave_the_pixels_unchanged_whatever_the_clips_and_color() {
    for (color, black_clip, white_clip) in [(20.0, 0.01, 0.01), (0.0, 5.0, 5.0), (100.0, 50.0, 50.0), (-100.0, 0.0, 10.0)] {
        let p = ShadowsHighlights { color, black_clip, white_clip, ..no_amounts() };
        let mut px = document();
        shadows_highlights(&mut px, W, H, &p);
        assert!(px == document(), "Color {color}, clips {black_clip} / {white_clip}: {:?}", halves(&p));
    }
}

#[test]
fn midtone_alone_changes_only_the_middle_tones() {
    let p = ShadowsHighlights { midtone: 10.0, black_clip: 5.0, white_clip: 5.0, ..no_amounts() };
    let (left, right) = halves(&p);
    // The reference application's 59/38/27 and 203/203/203, within 2 levels.
    for (got, want) in [(left, [59, 38, 27]), (right, [203, 203, 203])] {
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 2), "{got:?} vs {want:?}");
    }
}

#[test]
fn a_non_zero_amount_still_applies_the_clips() {
    for p in [ShadowsHighlights { shadow_amount: 1.0, ..no_amounts() }, ShadowsHighlights { highlight_amount: 1.0, ..no_amounts() }] {
        let (left, right) = halves(&p);
        let (unclipped_left, unclipped_right) = halves(&ShadowsHighlights { black_clip: 0.0, white_clip: 0.0, ..p });
        // Default clips of 0.01 %: the two halves are stretched apart, the light one to about white
        // and the dark one's darkest channel to black (the reference: 49/16/0 | 255, 45/15/0 | 255).
        assert!(right[0] >= 250 && right[0] > unclipped_right[0] + 40, "{right:?}, unclipped {unclipped_right:?}");
        assert!(left[2] == 0 && unclipped_left[2] > 20, "{left:?}, unclipped {unclipped_left:?}");
    }
}
