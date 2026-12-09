//! Alignment (#15236): a frame that really is shifted a pixel or two is still aligned.

use super::*;

const W: usize = 192;
const H: usize = 144;

/// A textured grey image: deterministic blobs on a gradient, in 0..1.
fn texture() -> Vec<f32> {
    let mut z = 12345u64;
    let mut rnd = || {
        z = z.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (z >> 33) as f64 / (1u64 << 31) as f64
    };
    let mut g: Vec<f32> = (0..W * H).map(|i| 0.3 + 0.3 * (i % W) as f32 / W as f32).collect();
    for _ in 0..120 {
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
