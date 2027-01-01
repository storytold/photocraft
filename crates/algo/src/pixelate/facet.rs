//! Reuse each 3×3 window across all nine output pixels that contain it, per channel.
//! Keep the two-pass f64 spread and the sample-rounding tie rule identical to `facet_direct`.
use crate::fxutil::MAXC;
use crate::{Ctx, image::Image};
use photocraft_geom::Rect;

/// Largest relative error of one sample stored as `f32` (half an ulp).
const SAMPLE_REL_ERR: f64 = 1.0 / 16_777_216.0;

/// Reading order for the eight outer 3×3 windows containing `(x, y)`, followed by the centred one
/// so centred wins any tie and later-in-reading-order wins otherwise.
pub(super) const WINDOW_OFFSETS: [(i32, i32); 9] = [(-2, -2), (-1, -2), (0, -2), (-2, -1), (0, -1), (-2, 0), (-1, 0), (0, 0), (-1, -1)];

/// One window's spread and mean. `sd` is the standard deviation and `err` bounds how far `f32`
/// rounding of the samples can move it: the deviation is 1-Lipschitz in the samples' max-norm,
/// so it moves by at most the largest sample error.
#[derive(Clone, Copy, Default)]
pub(super) struct Stats {
    sd: f64,
    err: f64,
    mean: f32,
}

#[derive(Clone, Copy, Default)]
struct Window {
    sd: [f64; MAXC],
    err: [f64; MAXC],
    mean: [f32; MAXC],
}

impl Window {
    #[inline]
    fn stats(&self, c: usize) -> Stats {
        Stats { sd: self.sd[c], err: self.err[c], mean: self.mean[c] }
    }
}

#[inline]
pub(super) fn window_stats(samples: [f32; 9]) -> Stats {
    let first = samples[0];
    let mut sum = 0.0_f64;
    let mut flat = true;
    let mut peak = 0.0_f64;
    for v in samples {
        flat &= v == first;
        sum += f64::from(v);
        peak = peak.max(f64::from(v).abs());
    }
    if flat {
        // Equal samples come from equal source values, so the true spread is exactly zero.
        return Stats { sd: 0.0, err: 0.0, mean: first };
    }
    let mean = sum / 9.0;
    let mut ss = 0.0_f64;
    for v in samples {
        let d = f64::from(v) - mean;
        ss += d * d;
    }
    Stats { sd: (ss / 9.0).sqrt(), err: peak * SAMPLE_REL_ERR, mean: mean as f32 }
}

/// The mean of the last window, centred one last, whose spread cannot be told apart from the
/// lowest one once the rounding error of the samples is allowed for. Windows whose spread ranges
/// overlap the tightest upper bound tie, so exact ties in the source values stay ties.
#[inline]
pub(super) fn pick_window(windows: [Stats; 9]) -> f32 {
    let ceiling = windows.iter().map(|w| w.sd + w.err).fold(f64::MAX, f64::min);
    let mut best = 0.0_f32;
    for w in &windows {
        if w.sd - w.err <= ceiling {
            best = w.mean;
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
                let st = window_stats(samples);
                (q.sd[c], q.err[c], q.mean[c]) = (st.sd, st.err, st.mean);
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
                    r0[0].stats(c),
                    r0[1].stats(c),
                    r0[2].stats(c),
                    r1[0].stats(c),
                    r1[2].stats(c),
                    r2[0].stats(c),
                    r2[1].stats(c),
                    r2[2].stats(c),
                    r1[1].stats(c),
                ]));
            }
        }
        windows.rotate_left(1);
    }
    Some(result)
}
