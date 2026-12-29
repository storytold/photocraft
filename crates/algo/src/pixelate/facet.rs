//! Reuse each 3×3 window across all nine output pixels that contain it, per channel.
//! Keep the two-pass f64 variance and relative tie tolerance identical to `facet_direct`.
use crate::fxutil::MAXC;
use crate::{Ctx, image::Image};
use photocraft_geom::Rect;

/// Relative tolerance matching variances whose difference is purely from `f32` sample rounding.
const TIE_REL: f64 = 1.0 + 1e-6;

/// Reading order for the eight outer 3×3 windows containing `(x, y)`, followed by the centred one
/// so centred wins any tie and later-in-reading-order wins otherwise.
pub(super) const WINDOW_OFFSETS: [(i32, i32); 9] = [(-2, -2), (-1, -2), (0, -2), (-2, -1), (0, -1), (-2, 0), (-1, 0), (0, 0), (-1, -1)];

#[derive(Clone, Copy)]
struct Window {
    var: [f64; MAXC],
    mean: [f32; MAXC],
}

impl Default for Window {
    fn default() -> Self {
        Self { var: [0.0; MAXC], mean: [0.0; MAXC] }
    }
}

#[inline]
pub(super) fn window_stats(samples: [f32; 9]) -> (f64, f32) {
    let first = samples[0];
    let mut sum = 0.0_f64;
    let mut flat = true;
    for v in samples {
        flat &= v == first;
        sum += f64::from(v);
    }
    if flat {
        return (0.0, first);
    }
    let mean = sum / 9.0;
    let mut ss = 0.0_f64;
    for v in samples {
        let d = f64::from(v) - mean;
        ss += d * d;
    }
    (ss / 9.0, mean as f32)
}

#[inline]
pub(super) fn pick_window(windows: [(f64, f32); 9]) -> f32 {
    let min_var = windows.iter().map(|w| w.0).fold(f64::MAX, f64::min);
    let limit = min_var * TIE_REL;
    let mut best = 0.0_f32;
    for &(var, mean) in &windows {
        if var <= limit {
            best = mean;
        }
    }
    best
}

pub(super) fn run(src: &Image, out: Rect, _ctx: &Ctx) -> Option<Vec<f32>> {
    let n = src.ch;
    if n == 0 || n > MAXC || out.is_empty() {
        return None;
    }
    let win = Rect::new(out.x0.checked_sub(2)?, out.y0.checked_sub(2)?, out.x1.checked_add(2)?, out.y1.checked_add(2)?);
    if win.intersect(&src.rect) != win {
        return None;
    }
    let (w, h) = (win.width() as usize, win.height() as usize);
    let len = w.checked_mul(h)?;
    // Bound scratch for explicit tile overrides.
    if len > 1024 * 1024 {
        return None;
    }
    let stride = (src.rect.width() as usize).checked_mul(n)?;
    let offset = (win.x0.abs_diff(src.rect.x0) as usize).checked_mul(n)?;
    let row = |y: i32| -> Option<&[f32]> {
        let start = (y.abs_diff(src.rect.y0) as usize).checked_mul(stride)?.checked_add(offset)?;
        src.data.get(start..start.checked_add(w.checked_mul(n)?)?)
    };
    let qw = w.checked_sub(2)?;
    let mut windows: [Vec<Window>; 3] = std::array::from_fn(|_| Vec::new());
    for line in &mut windows {
        line.try_reserve_exact(qw).ok()?;
        line.resize(qw, Window::default());
    }
    let build_row = |y: usize, line: &mut [Window]| -> Option<()> {
        let rows = [
            row(win.y0.checked_add(i32::try_from(y).ok()?)?)?,
            row(win.y0.checked_add(i32::try_from(y + 1).ok()?)?)?,
            row(win.y0.checked_add(i32::try_from(y + 2).ok()?)?)?,
        ];
        for (x, q) in line.iter_mut().enumerate() {
            let start = x.checked_mul(n)?;
            let end = start.checked_add(3 * n)?;
            let (s0, s1, s2) = (rows[0].get(start..end)?, rows[1].get(start..end)?, rows[2].get(start..end)?);
            for c in 0..n {
                let samples = [s0[c], s0[n + c], s0[2 * n + c], s1[c], s1[n + c], s1[2 * n + c], s2[c], s2[n + c], s2[2 * n + c]];
                (q.var[c], q.mean[c]) = window_stats(samples);
            }
        }
        Some(())
    };
    build_row(0, &mut windows[0])?;
    build_row(1, &mut windows[1])?;
    let width = out.width() as usize;
    let height = out.height() as usize;
    let mut result = Vec::new();
    result.try_reserve_exact(width.checked_mul(height)?.checked_mul(n)?).ok()?;
    for y in 0..height {
        build_row(y + 2, &mut windows[2])?;
        for x in 0..width {
            let (r0, r1, r2) = (windows[0].get(x..x + 3)?, windows[1].get(x..x + 3)?, windows[2].get(x..x + 3)?);
            for c in 0..n {
                result.push(pick_window([
                    (r0[0].var[c], r0[0].mean[c]),
                    (r0[1].var[c], r0[1].mean[c]),
                    (r0[2].var[c], r0[2].mean[c]),
                    (r1[0].var[c], r1[0].mean[c]),
                    (r1[2].var[c], r1[2].mean[c]),
                    (r2[0].var[c], r2[0].mean[c]),
                    (r2[1].var[c], r2[1].mean[c]),
                    (r2[2].var[c], r2[2].mean[c]),
                    (r1[1].var[c], r1[1].mean[c]),
                ]));
            }
        }
        windows.rotate_left(1);
    }
    Some(result)
}
