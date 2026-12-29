//! Alignment (#15236): a frame that really is shifted a pixel or two is still aligned.

use super::*;

const W: usize = 192;
const H: usize = 144;

/// A textured grey image: deterministic blobs on a gradient, in 0..1.
fn texture() -> Vec<f32> {
    texture_of(120)
}

/// [`texture`] with `blobs` blobs: few of them is sparse texture, many dense.
fn texture_of(blobs: usize) -> Vec<f32> {
    let mut z = 12345u64;
    let mut rnd = || {
        z = z.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (z >> 33) as f64 / (1u64 << 31) as f64
    };
    let mut g: Vec<f32> = (0..W * H).map(|i| 0.3 + 0.3 * (i % W) as f32 / W as f32).collect();
    for _ in 0..blobs {
        let (cx, cy, r, v) = (rnd() * W as f64, rnd() * H as f64, 3.0 + rnd() * 9.0, rnd() as f32);
        for y in 0..H {
            for x in 0..W {
                if (x as f64 - cx).hypot(y as f64 - cy) < r {
                    g[y * W + x] = v;
                }
            }
        }
    }
    g
}

/// `g` moved by `(dx, dy)`, then lit differently (a monotone change, as another exposure is).
fn moved_and_lit(g: &[f32], (dx, dy): (i32, i32), gamma: f32) -> Vec<f32> {
    (0..W * H)
        .map(|i| {
            let (x, y) = ((i % W) as i32 - dx, (i / W) as i32 - dy);
            let v = g[y.clamp(0, H as i32 - 1) as usize * W + x.clamp(0, W as i32 - 1) as usize];
            (v.powf(gamma) * 255.0).round() / 255.0
        })
        .collect()
}

#[test]
fn a_frame_shifted_a_pixel_or_two_is_aligned_across_exposures() {
    let base = texture();
    for shift in [(2, 1), (-1, -2), (1, 0), (0, -1)] {
        let found = mtb_offset(W, H, &base, &moved_and_lit(&base, shift, 2.0), 5);
        assert_eq!(found, (-shift.0, -shift.1), "a real shift of {shift:?}");
    }
}

/// Vertical bars: the image does not vary along y, so every vertical shift scores alike.
fn bars(along_x: bool) -> Vec<f32> {
    let mut z = 777u64;
    let mut rnd = || {
        z = z.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (z >> 33) as f64 / (1u64 << 31) as f64
    };
    let len = if along_x { W } else { H };
    let mut line = Vec::with_capacity(len);
    while line.len() < len {
        let (run, v) = (4 + (rnd() * 10.0) as usize, rnd() as f32);
        line.extend(std::iter::repeat_n(v, run));
    }
    (0..W * H).map(|i| if along_x { line[i % W] } else { line[i / W] }).collect()
}

#[test]
fn an_axis_the_content_does_not_vary_along_gets_no_offset() {
    for shift in [(3, 0), (-5, 0), (11, 0)] {
        let base = bars(true);
        let found = mtb_offset(W, H, &base, &moved_and_lit(&base, shift, 2.0), 5);
        assert_eq!(found, (-shift.0, 0), "a horizontal shift of {shift:?} must not gain a vertical offset");
    }
    for shift in [(0, 3), (0, -5), (0, 11)] {
        let base = bars(false);
        let found = mtb_offset(W, H, &base, &moved_and_lit(&base, shift, 2.0), 5);
        assert_eq!(found, (0, -shift.1), "a vertical shift of {shift:?} must not gain a horizontal offset");
    }
}

/// `img` with a `size` x `size` patch at `(x0, y0)` replaced by the content of the same place `(16, 11)` px away in
/// `base`, lit as `img` is: an object that moved between the frames.
fn with_moved_patch(mut img: Vec<f32>, base: &[f32], (x0, y0): (usize, usize), size: usize) -> Vec<f32> {
    let moved = moved_and_lit(base, (16, 11), 2.0);
    for y in y0..(y0 + size).min(H) {
        for x in x0..(x0 + size).min(W) {
            img[y * W + x] = moved[y * W + x];
        }
    }
    img
}

/// Something moved in the frame as well as the frame itself: the ghost's mismatch is no reason to leave a frame that
/// really shifted unaligned (the first version of the #15236 gate did).
#[test]
fn a_frame_that_shifted_is_aligned_although_something_moved_in_it() {
    for (blobs, patch) in [(40, 70), (120, 70), (120, 90), (300, 90)] {
        let base = texture_of(blobs);
        for shift in [(2, 1), (-1, -2)] {
            let img = with_moved_patch(moved_and_lit(&base, shift, 2.0), &base, (70, 40), patch);
            let found = mtb_offset(W, H, &base, &img, 5);
            assert_eq!(found, (-shift.0, -shift.1), "{blobs} blobs, a {patch} px patch moved, a real shift of {shift:?}");
        }
    }
}

/// Frames that did not shift, with something that moved: the ghost's edge does not become an alignment.
#[test]
fn a_frame_that_did_not_shift_stays_put_although_something_moved_in_it() {
    for (blobs, patch) in [(40, 70), (120, 70), (120, 90), (300, 90)] {
        let base = texture_of(blobs);
        let img = with_moved_patch(moved_and_lit(&base, (0, 0), 2.0), &base, (70, 40), patch);
        assert_eq!(mtb_offset(W, H, &base, &img, 5), (0, 0), "{blobs} blobs, a {patch} px patch moved");
    }
}

/// A 64 x 64 static background with a 16 x 16 object at `object` (the models from #21154 and #22744).
/// The object's texture is a fixed function of its own pixel, so it is the same whatever its position.
fn background_with_object(object: (usize, usize), bars: [usize; 2], bar_amount: f32) -> Vec<f32> {
    let mut g: Vec<f32> = (0..64 * 64)
        .map(|i| {
            let (x, y) = ((i % 64) as f32, (i / 64) as f32);
            let bar = if bars.contains(&(i % 64)) { bar_amount } else { 0.0 };
            0.8 * (0.25 + 0.5 * x / 63.0 + 0.3 * y / 63.0 + bar)
        })
        .collect();
    for y in 0..16 {
        for x in 0..16 {
            g[(object.1 + y) * 64 + object.0 + x] = 0.8 * (0.2 + 0.6 * ((x * 7 + y * 13) % 17) as f32 / 16.0);
        }
    }
    g
}

/// An object that moved explains the tiles it covers, but a shift that misaligns the static background is no
/// alignment (#21154 review).
#[test]
fn a_moving_object_does_not_make_a_shift_that_misaligns_the_static_background() {
    let (base, img) = (background_with_object((20, 20), [10, 50], 0.2), background_with_object((19, 18), [10, 50], 0.2));
    assert_eq!(mtb_offset(64, 64, &base, &img, 5), (0, 0), "the camera did not move");
}

/// #22744: the object moves one way, the camera moves another. The corrected background bars
/// agree across the frame while the object accounts for the newly disagreeing tiles.
#[test]
fn a_shift_of_sparse_background_texture_is_aligned_despite_a_moving_object() {
    let base = background_with_object((44, 12), [5, 11], 0.35);
    let moved_object = background_with_object((43, 11), [5, 11], 0.35);
    let img: Vec<_> = (0usize..64 * 64).map(|i| moved_object[(i / 64).saturating_sub(1) * 64 + (i % 64).saturating_sub(1)]).collect();
    assert_eq!(mtb_offset(64, 64, &base, &img, 5), (-1, -1), "the camera also moved");

    // The same evidence along columns rather than rows must also confirm the shift.
    let transpose = |g: &[f32]| (0..64 * 64).map(|i| g[(i % 64) * 64 + i / 64]).collect::<Vec<_>>();
    assert_eq!(mtb_offset(64, 64, &transpose(&base), &transpose(&img), 5), (-1, -1), "the camera also moved with horizontal bars");
}

/// A looser mismatch budget alone would let this object's motion misalign the stationary bars.
/// The object accounts for all the improved tiles, but covers too few rows and columns to confirm a camera shift.
#[test]
fn a_local_improvement_cannot_use_the_relaxed_budget() {
    let base = background_with_object((44, 12), [10, 50], 0.2);
    let img = background_with_object((42, 11), [10, 50], 0.2);
    assert_eq!(mtb_offset(64, 64, &base, &img, 5), (0, 0), "only the object moved");
}
