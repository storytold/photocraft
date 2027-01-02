//! Blurs: Gaussian, box, motion, radial, surface.

use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, scratch};

use crate::image::{Edge, Image, premultiply, unpremultiply};
use crate::photo_util::par_rows;
use crate::{Ctx, FilterParams, RadialMethod, RadialQuality};

#[cfg(test)]
use self::motion as motion_rows;

pub(crate) mod motion_apply;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod motion_bench;
mod motion_fft;
#[cfg(test)]
mod motion_fft_tests;
#[cfg(test)]
mod motion_tests;
pub(crate) mod radial;

/// Normalized Gaussian kernel with standard deviation `sigma` (radius 3σ).
pub(crate) fn gaussian_kernel(sigma: f32) -> Vec<f32> {
    if sigma < 0.05 {
        return vec![1.0];
    }
    let r = (sigma * 3.0).ceil() as i32;
    let k: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let s: f32 = k.iter().sum();
    k.into_iter().map(|v| v / s).collect()
}

/// Gaussian Blur's kernel for `radius` (its standard deviation). Sampling the curve at whole
/// pixels leaves a small radius almost no blur: at 0.3 the neighbour weight is about 0.004, a
/// tenth of the spread asked for (#8544). Below 1 the sampling width is instead chosen so the
/// kernel has exactly the variance `radius²`; from 1 up the sampled kernel is within about 0.4%
/// of it (its 3σ truncation), so larger radii are unchanged and the blur grows smoothly from 0.05.
pub(crate) fn gaussian_blur_kernel(radius: f32) -> Vec<f32> {
    if !(0.05..1.0).contains(&radius) {
        return gaussian_kernel(radius);
    }
    let variance = |k: &[f32]| {
        let r = (k.len() / 2) as f32;
        k.iter().enumerate().map(|(i, w)| w * (i as f32 - r).powi(2)).sum::<f32>()
    };
    // Sampled at `width` with one fixed half-width for every radius below 1: its variance then
    // rises steadily with `width` (the search can't settle on a step where taps are added), and
    // the blur grows without the dips a width chosen per radius made at 1/3 and 2/3. Three is the
    // half-width `gaussian_kernel` uses at radius 1, so the hand-over is smooth too.
    let half = 3;
    let sampled = |width: f32| {
        let k: Vec<f32> = (-half..=half).map(|i| (-(i * i) as f32 / (2.0 * width * width)).exp()).collect();
        let s: f32 = k.iter().sum();
        k.into_iter().map(|v| v / s).collect::<Vec<f32>>()
    };
    let target = radius * radius;
    // The sampled kernel's variance only falls short of sigma², so the width lies above `radius`.
    let (mut lo, mut hi) = (radius, radius + 1.0);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if variance(&sampled(mid)) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    sampled(0.5 * (lo + hi))
}

/// The blur measured in the reference application at small radii (#30321): each radius with its weights from the middle
/// outward, in 1/256. Those of 0.2 and 2.5 are worked out from the High Pass results at these radii.
const MEASURED_KERNELS: [(f32, &[f32]); 9] = [
    (0.1, &[256.0]),
    (0.2, &[238.0, 9.0]),
    (0.3, &[184.0, 36.0]),
    (0.5, &[146.0, 55.0]),
    (0.7, &[122.0, 60.0, 7.0]),
    (1.0, &[96.0, 60.0, 18.0, 2.0]),
    (1.5, &[72.0, 52.0, 28.0, 10.0, 2.0]),
    (2.0, &[58.0, 43.0, 30.0, 17.0, 7.0, 2.0]),
    (2.5, &[44.4, 39.3, 28.3, 18.9, 10.8, 5.3, 2.2, 0.8, 0.2]),
];

/// The kernel for `radius` as measured. Between two measured radii the weights change evenly, so a larger radius always
/// blurs more. It meets [`gaussian_kernel`] at 3 and is the same from there on.
pub(crate) fn measured_kernel(radius: f32) -> Vec<f32> {
    measured_kernel_to_gaussian(radius, 3.0)
}

/// Unsharp Mask uses the measured weights through radius 1.5 and blends into the sampled
/// Gaussian at radius 2, where it must match the original Gaussian sharpening (#32356).
pub(crate) fn unsharp_kernel(radius: f32) -> Vec<f32> {
    measured_kernel_to_gaussian(radius, 2.0)
}

fn measured_kernel_to_gaussian(radius: f32, gaussian_from: f32) -> Vec<f32> {
    if radius >= gaussian_from {
        return gaussian_kernel(radius);
    }
    let wide = gaussian_kernel(gaussian_from);
    let wide: Vec<f32> = wide[wide.len() / 2..].iter().map(|weight| weight * 256.0).collect();
    let kernels: Vec<(f32, &[f32])> = MEASURED_KERNELS.into_iter().take_while(|(at, _)| *at < gaussian_from).chain([(gaussian_from, &wide[..])]).collect();
    let pair = kernels.windows(2).find(|pair| radius < pair[1].0);
    let Some(&[(from, near), (to, far)]) = pair else { return gaussian_kernel(radius) };
    let share = ((radius - from) / (to - from)).max(0.0);
    let reach = if share > 0.0 { far.len() } else { near.len() } - 1;
    let weight = |kernel: &[f32], i: usize| kernel.get(i).map_or(0.0, |weight| weight / 256.0);
    (0..=2 * reach).map(|i| i.abs_diff(reach)).map(|i| weight(near, i) * (1.0 - share) + weight(far, i) * share).collect()
}

/// Separable convolution of `src` (premultiplied internally) for `out`.
/// Samples outside `src` are transparent.
pub(crate) fn conv_sep(src: &Image, out: Rect, kx: &[f32], ky: &[f32], alpha: bool) -> Vec<f32> {
    let n = src.ch;
    let (rx, ry) = ((kx.len() / 2) as i32, (ky.len() / 2) as i32);
    let (ow, oh) = (out.width() as usize, out.height() as usize);
    let th = oh + 2 * ry as usize;
    if out.is_empty() {
        return Vec::new();
    }
    let win = Rect::new(out.x0 - rx, out.y0 - ry, out.x1 + rx, out.y1 + ry);
    let mut input = scratch::Buf::new(win.width() as usize * n, 0.0f32);
    // The horizontal pass consumes one source row at a time.
    let mut tmp = scratch::Buf::new(ow * th * n, 0.0f32);
    for ty in 0..th {
        let y = win.y0 + ty as i32;
        let span = Rect::new(win.x0, y, win.x1, y + 1);
        let row = if src.rect.contains_rect(&span) && !alpha {
            src.row(span)
        } else {
            let covered = src.rect.intersect(&span);
            if covered != span {
                input.fill(0.0);
            }
            if !covered.is_empty() {
                let start = (covered.x0 - span.x0) as usize * n;
                let samples = src.row(covered);
                input[start..start + samples.len()].copy_from_slice(samples);
            }
            premultiply(&mut input, n, alpha);
            &input[..]
        };
        let dst = &mut tmp[ty * ow * n..(ty + 1) * ow * n];
        match n {
            1 => conv_row::<1>(row, dst, kx),
            2 => conv_row::<2>(row, dst, kx),
            3 => conv_row::<3>(row, dst, kx),
            4 => conv_row::<4>(row, dst, kx),
            5 => conv_row::<5>(row, dst, kx),
            _ => {
                for ox in 0..ow {
                    let d = &mut dst[ox * n..(ox + 1) * n];
                    for (i, kv) in kx.iter().enumerate() {
                        let s = &row[(ox + i) * n..(ox + i + 1) * n];
                        for c in 0..n {
                            d[c] += s[c] * kv;
                        }
                    }
                }
            }
        }
    }
    // Vertical pass.
    let mut res = scratch::take(ow * oh * n, 0.0f32);
    for oy in 0..oh {
        let d = &mut res[oy * ow * n..(oy + 1) * ow * n];
        for (i, kv) in ky.iter().enumerate() {
            let s = &tmp[(oy + i) * ow * n..(oy + i + 1) * ow * n];
            for (dv, sv) in d.iter_mut().zip(s) {
                *dv += sv * kv;
            }
        }
    }
    unpremultiply(&mut res, n, alpha);
    res
}

// Fixed channel counts let LLVM keep one pixel's accumulators in registers and vectorize
// channels. The tap order is unchanged; unusual multichannel images keep the generic path.
fn conv_row<const N: usize>(src: &[f32], dst: &mut [f32], kernel: &[f32]) {
    let pixels = src.as_chunks::<N>().0;
    for (x, out) in dst.as_chunks_mut::<N>().0.iter_mut().enumerate() {
        let mut acc = [0.0f32; N];
        for (pixel, weight) in pixels.get(x..).unwrap_or(&[]).iter().zip(kernel) {
            for c in 0..N {
                acc[c] += pixel[c] * weight;
            }
        }
        *out = acc;
    }
}

pub(crate) fn gaussian(src: &Image, out: Rect, ctx: &Ctx, radius: f32) -> Vec<f32> {
    // Exact kernel for small radii; beyond that three box passes approximate the Gaussian with
    // cost independent of the radius (Kovesi, "Fast almost-Gaussian filtering", 2010). Built
    // from the description other devices run (`separable`), so they blur the same (#5772).
    match crate::separable::Separable::of(&FilterParams::GaussianBlur { radius }) {
        Some(crate::separable::Separable::Boxes(boxes)) => box_passes(src, out, ctx.alpha, &boxes, true),
        Some(crate::separable::Separable::Kernel(k)) => {
            let mut result = conv_sep(src, out, &k, &k, ctx.alpha);
            if src.ch == 1 {
                // Normalize by the response to white in the same tap order as both passes. The
                // rounded weights need not sum to exactly one, which would dim a white float mask.
                let row: f32 = k.iter().sum();
                let white: f32 = k.iter().map(|weight| row * weight).sum();
                if white != 1.0 {
                    for sample in &mut result {
                        *sample /= white;
                    }
                }
            }
            result
        }
        None => src.crop(out),
    }
}

/// Box widths (odd) whose `n`-fold convolution has standard deviation `sigma`.
fn boxes_for_gauss(sigma: f32, n: usize) -> Vec<usize> {
    let nf = n as f32;
    let w_ideal = (12.0 * sigma * sigma / nf + 1.0).sqrt();
    let mut wl = w_ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let m_ideal = (12.0 * sigma * sigma - nf * (wl * wl) as f32 - 4.0 * nf * wl as f32 - 3.0 * nf) / (-4.0 * wl as f32 - 4.0);
    let m = m_ideal.round().clamp(0.0, nf) as usize;
    (0..n).map(|i| if i < m { wl as usize } else { wu as usize }).collect()
}

/// Largest box-blur radius run (far beyond any real use).
const MAX_BOX_RADIUS: f32 = 16384.0;

/// The box widths (odd) a blur runs as running-sum passes along each axis, or `None` when it uses a
/// direct kernel (small radii, where the kernel is quicker).
pub(crate) fn box_widths(params: &FilterParams) -> Option<Vec<usize>> {
    match *params {
        // High Pass uses the same wide Gaussian approximation as Gaussian Blur.
        // Keep its existing direct kernel for ordinary sharpening radii.
        FilterParams::HighPass { radius } if (64.0..=1000.0).contains(&radius) => Some(boxes_for_gauss(radius, 3)),
        FilterParams::GaussianBlur { radius } if radius > 4.0 => Some(boxes_for_gauss(radius, 3)),
        FilterParams::BoxBlur { radius } => {
            // Capped: the line scratch grows with the radius, and `2 * r + 1` must not overflow
            // (Photoshop's largest Box Blur radius is 999).
            let r = box_radius(radius.min(MAX_BOX_RADIUS));
            (r > 4).then(|| vec![2 * r + 1])
        }
        _ => None,
    }
}

/// Scratch buffers of one worker for [`box_blur`].
struct Scratch {
    line: Vec<f32>,
    next: Vec<f32>,
    acc: Vec<f32>,
    /// The source row being read (horizontal passes only).
    row: Vec<f32>,
}

impl Scratch {
    /// Buffers with room for lines of `line` floats (and the shorter ones after the first pass).
    fn new(line: usize, row: usize) -> Self {
        Scratch { line: scratch::take_cap(line), next: scratch::take_cap(line), acc: Vec::new(), row: scratch::take_cap(row) }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        scratch::give(std::mem::take(&mut self.line));
        scratch::give(std::mem::take(&mut self.next));
        scratch::give(std::mem::take(&mut self.row));
    }
}

/// One running-sum box pass of radius `r` along a line of elements of `w` floats each (a pixel's
/// channels, or a strip of a row): element `i` of `dst` is the mean of elements `i ..= i + 2r` of
/// `src`, which is `2r` elements longer.
fn box_pass(src: &[f32], dst: &mut [f32], w: usize, r: usize, acc: &mut Vec<f32>, gray_gaussian: bool) {
    // Pixels are short elements: fixed sizes let the compiler keep the sums in registers.
    match w {
        _ if gray_gaussian => gray_box_pass(src, dst, w, r),
        1 => box_pass_px::<1>(src, dst, r),
        2 => box_pass_px::<2>(src, dst, r),
        3 => box_pass_px::<3>(src, dst, r),
        4 => box_pass_px::<4>(src, dst, r),
        5 => box_pass_px::<5>(src, dst, r),
        0 => {}
        _ => {
            let norm = 1.0 / (2 * r + 1) as f32;
            acc.clear();
            acc.resize(w, 0.0);
            for e in src.chunks_exact(w).take(2 * r + 1) {
                for (a, s) in acc.iter_mut().zip(e) {
                    *a += s;
                }
            }
            for (i, d) in dst.chunks_exact_mut(w).enumerate() {
                for (d, a) in d.iter_mut().zip(acc.iter()) {
                    *d = a * norm;
                }
                let (add, sub) = ((i + 2 * r + 1) * w, i * w);
                if let (Some(add), Some(sub)) = (src.get(add..add + w), src.get(sub..sub + w)) {
                    for ((a, add), sub) in acc.iter_mut().zip(add).zip(sub) {
                        *a += add - sub;
                    }
                }
            }
        }
    }
}

/// [`box_pass`] for elements of `N` floats.
fn box_pass_px<const N: usize>(src: &[f32], dst: &mut [f32], r: usize) {
    let (src, dst) = (src.as_chunks::<N>().0, dst.as_chunks_mut::<N>().0);
    let norm = 1.0 / (2 * r + 1) as f32;
    let mut acc = [0.0f32; N];
    for e in src.iter().take(2 * r + 1) {
        for c in 0..N {
            acc[c] += e[c];
        }
    }
    for (i, d) in dst.iter_mut().enumerate() {
        for c in 0..N {
            d[c] = acc[c] * norm;
        }
        if let (Some(add), Some(sub)) = (src.get(i + 2 * r + 1), src.get(i)) {
            for c in 0..N {
                acc[c] += add[c] - sub[c];
            }
        }
    }
}

/// Single-channel Gaussian passes. Accumulate in double precision so that once a painted
/// sample leaves the window its rounding error doesn't follow it across a white mask.
fn gray_box_pass(src: &[f32], dst: &mut [f32], w: usize, r: usize) {
    let width = 2 * r + 1;
    let mut sums = [0.0f64; STRIP as usize];
    let sums = &mut sums[..w];
    let mut incoming = src.chunks_exact(w);
    for row in incoming.by_ref().take(width) {
        for (sum, &sample) in sums.iter_mut().zip(row) {
            *sum += f64::from(sample);
        }
    }
    for (row, outgoing) in dst.chunks_exact_mut(w).zip(src.chunks_exact(w)) {
        for (out, sum) in row.iter_mut().zip(sums.iter()) {
            *out = (*sum / width as f64) as f32;
        }
        let Some(next) = incoming.next() else { break };
        for ((sum, &new), &old) in sums.iter_mut().zip(next).zip(outgoing) {
            *sum += f64::from(new) - f64::from(old);
        }
    }
}

/// Box passes of the given radii in turn along the line in `s.line` (`w`-float elements, as many
/// as `dst` holds plus twice the radii's sum; consumed), ending in `dst`. Stops early (leaving
/// `dst` unfinished) when `ctl` is cancelled before a pass: a column strip's passes take tens of
/// milliseconds on a tall image, too long to finish once cancelled (#6205).
fn line_passes(dst: &mut [f32], w: usize, radii: &[usize], s: &mut Scratch, gray_gaussian: bool, ctl: &Interrupt) {
    let Scratch { line, next, acc, .. } = s;
    let Some(len) = dst.len().checked_div(w) else { return };
    let mut tail: usize = radii.iter().sum();
    for (k, &r) in radii.iter().enumerate() {
        if ctl.cancelled() {
            return;
        }
        tail -= r;
        if k + 1 == radii.len() {
            box_pass(line, dst, w, r, acc, gray_gaussian);
        } else {
            next.resize((len + 2 * tail) * w, 0.0);
            box_pass(line, next, w, r, acc, gray_gaussian);
            std::mem::swap(line, next);
        }
    }
}

/// Rows of the horizontal passes handed to one worker (they share its scratch buffers).
const ROWS_PER_TASK: usize = 8;
/// Width in pixels of the column strips the vertical passes work on (a divisor of the tile size).
pub(crate) const STRIP: i32 = 64;

/// Samples of a column strip of an output area.
pub(crate) type Strip = (Rect, Vec<f32>);

/// Box blurs of the given (odd) widths, one after another along each axis, of the `n`-channel
/// pixels of `src` extended beyond it by repeating its edge pixels (alpha-weighted when `alpha`).
/// `read(row, buf)` fills `buf` with the samples of a one-pixel-high rectangle inside `src`.
///
/// Running sums make the cost independent of the widths, and only `src`'s own rows and the output
/// columns are blurred: the repeated edges are never read or blurred as 2-D margins, so a huge
/// radius costs about what a small one does. Returns the straight results for `out` as column
/// strips (`None` when `ctl` was cancelled).
pub(crate) fn box_blur(
    src: Rect,
    read: &(dyn Fn(Rect, &mut Vec<f32>) + Sync),
    out: Rect,
    (n, alpha): (usize, bool),
    boxes: &[usize],
    gaussian: bool,
    ctl: &Interrupt,
) -> Option<Vec<Strip>> {
    let gray_gaussian = gaussian && n == 1;
    let radii: Vec<usize> = boxes.iter().map(|w| w / 2).collect();
    let reach = i32::try_from(radii.iter().sum::<usize>()).unwrap_or(i32::MAX);
    let (ow, oh) = (out.width() as usize, out.height() as usize);
    let used = src.intersect(&out.inflate(reach));
    if used.is_empty() || n == 0 {
        // Nothing to read: transparent, as `Image::get` reads outside an image.
        return Some(strips(out).map(|t| (t, vec![0.0; t.width() as usize * oh * n])).collect());
    }
    // Store the horizontal pass in the output strips themselves (#1637). Each row task
    // borrows disjoint rows of every strip until the vertical passes take over.
    let rows = used.height() as usize;
    let mut done: Vec<Strip> = strips(out)
        .map(|t| {
            let w = t.width() as usize * n;
            let mut data = scratch::take_cap(rows.max(oh) * w);
            data.resize(rows * w, 0.0);
            (t, data)
        })
        .collect();
    let mut tasks: Vec<_> = (0..rows.div_ceil(ROWS_PER_TASK)).map(|_| Vec::with_capacity(done.len())).collect();
    for (t, data) in &mut done {
        let w = t.width() as usize * n;
        for (task, chunk) in tasks.iter_mut().zip(data.chunks_mut(w * ROWS_PER_TASK)) {
            task.push((w, chunk));
        }
    }

    // Horizontal passes over `used`'s rows only (the repeated rows above and below it would just
    // repeat their results), for the output columns. Each row is extended to the passes' reach by
    // repeating its end pixels.
    let (left, right) = ((used.x0 - out.x0.saturating_sub(reach)) as usize, (out.x1.saturating_add(reach) - used.x1) as usize);
    par_rows(&mut tasks, 1, 1, |task, chunks| {
        let mut s = Scratch::new((used.width() as usize + left + right) * n, used.width() as usize * n);
        let mut dst = scratch::Buf::new(ow * n, 0.0f32);
        for k in 0..ROWS_PER_TASK.min(rows - task * ROWS_PER_TASK) {
            if ctl.cancelled() {
                return;
            }
            let y = used.y0 + (task * ROWS_PER_TASK + k) as i32;
            read(Rect::new(used.x0, y, used.x1, y + 1), &mut s.row);
            premultiply(&mut s.row, n, alpha);
            let (Some(first), Some(last)) = (s.row.get(..n), s.row.get(s.row.len().saturating_sub(n)..)) else { return };
            s.line.clear();
            (0..left).for_each(|_| s.line.extend_from_slice(first));
            s.line.extend_from_slice(&s.row);
            (0..right).for_each(|_| s.line.extend_from_slice(last));
            line_passes(&mut dst, n, &radii, &mut s, gray_gaussian, ctl);
            let mut row = &dst[..];
            for (w, strip) in chunks.iter_mut().flatten() {
                let w = *w;
                strip[k * w..(k + 1) * w].copy_from_slice(&row[..w]);
                row = &row[w..];
            }
        }
    });
    drop(tasks);

    // Once the input rows are in the worker's line buffer, the same strip can hold
    // the result, even if the output and input have different heights.
    let (top, bottom) = ((used.y0 - out.y0.saturating_sub(reach)) as usize, (out.y1.saturating_add(reach) - used.y1) as usize);
    par_rows(&mut done, 1, 1, |_, strip| {
        if ctl.cancelled() {
            return;
        }
        let (t, data) = &mut strip[0];
        let w = t.width() as usize * n;
        let mut s = Scratch::new((rows + top + bottom) * w, 0);
        (0..top).for_each(|_| s.line.extend_from_slice(&data[..w]));
        s.line.extend_from_slice(data);
        (0..bottom).for_each(|_| s.line.extend_from_slice(&data[data.len() - w..]));
        data.resize(oh * w, 0.0);
        line_passes(data, w, &radii, &mut s, gray_gaussian, ctl);
        if !ctl.cancelled() {
            unpremultiply(data, n, alpha);
        }
    });
    (!ctl.cancelled()).then_some(done)
}

/// Column strips of `out` at multiples of [`STRIP`], so each lies inside one tile column.
fn strips(out: Rect) -> impl Iterator<Item = Rect> {
    (out.x0.div_euclid(STRIP) * STRIP..out.x1)
        .step_by(STRIP as usize)
        .map(move |x| Rect::new(x.max(out.x0), out.y0, x.saturating_add(STRIP).min(out.x1), out.y1))
}
const _: () = assert!(photocraft_geom::TILE_SIZE % STRIP == 0);

/// [`box_blur`] of an image (edges repeated) into one interleaved buffer for `out`.
pub(crate) fn box_passes(src: &Image, out: Rect, alpha: bool, boxes: &[usize], gaussian: bool) -> Vec<f32> {
    let n = src.ch;
    let read = |r: Rect, buf: &mut Vec<f32>| {
        buf.clear();
        buf.extend_from_slice(src.row(r));
    };
    let ow = out.width() as usize * n;
    let mut res = scratch::take(ow * out.height() as usize, 0.0f32);
    if res.is_empty() {
        return res;
    }
    for (t, data) in box_blur(src.rect, &read, out, (n, alpha), boxes, gaussian, &Interrupt::NONE).unwrap_or_default() {
        let (x0, w) = ((t.x0 - out.x0) as usize * n, t.width() as usize * n);
        for (dst, s) in res.chunks_exact_mut(ow).zip(data.chunks_exact(w)) {
            dst[x0..x0 + w].copy_from_slice(s);
        }
        scratch::give(data);
    }
    res
}

/// The whole-pixel reach of a Box Blur: Photoshop drops the fraction, so 2.6 px is the same
/// 5-wide box as 2 px (#14918).
fn box_radius(radius: f32) -> usize {
    radius.max(0.0).floor() as usize
}

pub(crate) fn boxed(src: &Image, out: Rect, ctx: &Ctx, radius: f32) -> Vec<f32> {
    match box_widths(&FilterParams::BoxBlur { radius }) {
        Some(boxes) => box_passes(src, out, ctx.alpha, &boxes, false),
        None => {
            let r = box_radius(radius);
            let k = vec![1.0 / (2 * r + 1) as f32; 2 * r + 1];
            conv_sep(src, out, &k, &k, ctx.alpha)
        }
    }
}

/// The mean of `src` at the points `offsets` gives for each output pixel. A point past `area`
/// reads as `edge` says (Radial Blur repeats its frame's edge pixels; the motion reference reads
/// transparency past the source).
fn average_samples(src: &Image, out: Rect, ctx: &Ctx, (edge, area): (Edge, Rect), offsets: impl Fn(f32, f32, &mut Vec<(f32, f32)>) + Sync) -> Vec<f32> {
    let n = src.ch;
    let (ow, oh) = (out.width() as usize, out.height() as usize);
    let mut res = vec![0.0; ow * oh * n];
    if ow == 0 || oh == 0 || n == 0 {
        return res;
    }
    let process_row = |y: i32, row: &mut [f32]| {
        let mut pts = Vec::new();
        let mut tmp = vec![0.0f32; n];
        let mut acc = vec![0.0f32; n];
        for x in out.x0..out.x1 {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            pts.clear();
            offsets(cx, cy, &mut pts);
            for a in acc.iter_mut() {
                *a = 0.0;
            }
            for &(sx, sy) in &pts {
                src.sample(sx, sy, edge, area, ctx.alpha, &mut tmp);
                // Accumulate premultiplied.
                let a = if ctx.alpha { tmp[n - 1] } else { 1.0 };
                for c in 0..n {
                    acc[c] += if ctx.alpha && c < n - 1 { tmp[c] * a } else { tmp[c] };
                }
            }
            let k = 1.0 / pts.len().max(1) as f32;
            for (dst, value) in row[(x - out.x0) as usize * n..][..n].iter_mut().zip(&acc) {
                *dst = *value * k;
            }
            if ctx.alpha {
                let alpha = acc[n - 1] * k;
                let dst = &mut row[(x - out.x0) as usize * n..][..n];
                for value in dst.iter_mut().take(n - 1) {
                    *value = if alpha > 1e-7 { *value / alpha } else { 0.0 };
                }
            }
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        res.par_chunks_mut(ow * n).enumerate().for_each(|(row, data)| process_row(out.y0 + row as i32, data));
    }
    #[cfg(target_arch = "wasm32")]
    {
        res.chunks_mut(ow * n).enumerate().for_each(|(row, data)| process_row(out.y0 + row as i32, data));
    }
    res
}

/// Sample offsets of a motion blur of `distance` at `angle`, relative to the pixel centre.
///
/// A fractional distance keeps the samples evenly spread and centred on the pixel. An integer
/// distance uses whole-pixel steps along a direction with x >= 0 (or y >= 0 when |sin| > |cos|), at
/// offsets `-floor(d/2) ..= +ceil(d/2)` steps. An odd integer distance is therefore off-centre by
/// half a pixel along the line at every angle, not only the axis angles: the extra sample lies on
/// the +x side (or the +y, downward side when |sin| > |cos|). Because the direction is picked per
/// quadrant, the extra sample changes sides at 45° and 225° (the streak moves about one pixel along
/// the line there); the -45°/135° diagonal stays continuous. Even integer distances stay centred.
fn motion_offsets(angle: f32, distance: f32) -> Vec<(f32, f32)> {
    let d = distance.abs();
    let steps = d.ceil() as i32;
    if steps == 0 {
        return vec![(0.0, 0.0)];
    }
    let (s, c) = angle.to_radians().sin_cos();
    if d.fract() == 0.0 {
        let (ux, uy) = if c.abs() >= s.abs() {
            if c < 0.0 { (-c, s) } else { (c, -s) }
        } else if -s < 0.0 {
            (-c, s)
        } else {
            (c, -s)
        };
        let step = d / steps as f32;
        let half = steps / 2;
        (0..=steps)
            .map(|i| {
                let offset = (i - half) as f32 * step;
                (ux * offset, uy * offset)
            })
            .collect()
    } else {
        (0..=steps)
            .map(|i| {
                let t = i as f32 / steps as f32 - 0.5;
                (c * d * t, -s * d * t)
            })
            .collect()
    }
}

/// Motion blur: the mean of bilinear samples along a line through the pixel. The line is centred on
/// the pixel for even or fractional distances; for an odd integer distance it extends one more pixel
/// on one side (`-floor(d/2) ..= +ceil(d/2)` along the direction; see `motion_offsets`). The offsets are the
/// same for every pixel, so their bilinear taps are merged once into a fixed kernel, which is
/// applied tap by tap to whole rows of a premultiplied window (the same premultiplied mean the
/// per-sample loop takes, summed in another order).
pub(crate) fn motion(src: &Image, out: Rect, ctx: &Ctx, angle: f32, distance: f32) -> Vec<f32> {
    if distance.abs() < 0.5 {
        return src.crop(out);
    }
    let offs = motion_offsets(angle, distance);
    let k = 1.0 / offs.len() as f32;
    // Merged taps (dx, dy, weight), in the order first seen.
    let mut taps: Vec<(i32, i32, f32)> = Vec::new();
    let mut slot = std::collections::HashMap::new();
    for &(ox, oy) in &offs {
        let (x0, y0) = (ox.floor(), oy.floor());
        let (ax, ay) = (ox - x0, oy - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        for (dx, dy, w) in [(0, 0, (1.0 - ax) * (1.0 - ay)), (1, 0, ax * (1.0 - ay)), (0, 1, (1.0 - ax) * ay), (1, 1, ax * ay)] {
            if w <= 0.0 {
                continue;
            }
            let i = *slot.entry((x0 + dx, y0 + dy)).or_insert_with(|| {
                taps.push((x0 + dx, y0 + dy, 0.0));
                taps.len() - 1
            });
            taps[i].2 += w * k;
        }
    }
    let reach = taps.iter().map(|t| t.0.abs().max(t.1.abs())).max().unwrap_or(0);
    let n = src.ch;
    let win = out.inflate(reach);
    let ww = win.width() as usize;
    // Premultiplied window; outside the source reads as transparent, as the sampler does.
    let mut pw = vec![0.0f32; ww * win.height() as usize * n];
    for y in win.y0..win.y1 {
        for x in win.x0..win.x1 {
            let i = ((y - win.y0) as usize * ww + (x - win.x0) as usize) * n;
            let a = if ctx.alpha { src.get(x, y, n - 1) } else { 1.0 };
            for c in 0..n {
                let v = src.get(x, y, c);
                pw[i + c] = if ctx.alpha && c < n - 1 { v * a } else { v };
            }
        }
    }
    let (ow, oh) = (out.width() as usize, out.height() as usize);
    let mut res = vec![0.0f32; ow * oh * n];
    let r = reach as usize;
    for (oy, row) in res.chunks_exact_mut(ow * n).enumerate() {
        for &(dx, dy, w) in &taps {
            let start = ((oy + r).wrapping_add_signed(dy as isize) * ww + r.wrapping_add_signed(dx as isize)) * n;
            for (o, v) in row.iter_mut().zip(&pw[start..start + ow * n]) {
                *o += w * v;
            }
        }
        if ctx.alpha {
            for px in row.chunks_exact_mut(n) {
                let a = px[n - 1];
                for v in px.iter_mut().take(n - 1) {
                    *v = if a > 1e-7 { *v / a } else { 0.0 };
                }
            }
        }
    }
    res
}

/// Stratified sample counts for Draft and Good Radial Blur (#30125).
pub(crate) const RADIAL_DRAFT_SAMPLES: usize = 4;
pub(crate) const RADIAL_GOOD_SAMPLES: usize = 16;
/// Sub-bins per stratum for precomputed radial tables (power of 2).
pub(crate) const RADIAL_STRATUM_BINS: usize = 256;

/// Deterministic sub-bin index in `0..RADIAL_STRATUM_BINS` for global pixel centre `(x, y)` and
/// stratum `k`. Uses global coordinates so tiling never changes the output, and does not depend
/// on the channel so every channel of a pixel samples the same positions.
#[inline]
pub(crate) fn radial_jitter_bin(x: f32, y: f32, k: usize) -> usize {
    let mut h = u64::from(x.to_bits()).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ u64::from(y.to_bits()).wrapping_mul(0xbf58_476d_1ce4_e5b9)
        ^ (k as u64).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    (h as usize) & (RADIAL_STRATUM_BINS - 1)
}

/// Normalised path position in `(0, 1)` for stratum `k` and sub-bin `bin` of `samples` strata.
#[inline]
pub(crate) fn radial_stratified_u(k: usize, bin: usize, samples: usize) -> f32 {
    ((k * RADIAL_STRATUM_BINS + bin) as f32 + 0.5) / (samples * RADIAL_STRATUM_BINS) as f32
}

fn radial_intervals(path_length: f32, quality: RadialQuality) -> usize {
    match quality {
        RadialQuality::Draft => RADIAL_DRAFT_SAMPLES,
        RadialQuality::Good => RADIAL_GOOD_SAMPLES,
        RadialQuality::Best => {
            if path_length.is_nan() {
                return 1;
            }
            path_length.ceil().clamp(1.0, 4096.0) as usize
        }
    }
}

// Fit to the measured Zoom streaks (#30121): sample up to amount/500 of the radius
// on each side. The interval count uses the full span, as it does for Spin.
fn zoom_span(amount: f32) -> f32 {
    amount / 250.0
}

fn zoom_scale(span: f32, i: usize, n: usize) -> f32 {
    1.0 + (i as f32 / n as f32 - 0.5) * span
}

/// One coordinate of a Zoom sample: `center + offset * scale`. Scales above 1 can push the
/// product of an extreme finite centre's offset past `f32::MAX`; that case is recomputed in `f64`
/// (the true position is in range, as the scale is within 0.8..=1.2) so the sample isn't lost.
/// Ordinary coordinates keep the plain `f32` result.
#[inline]
fn zoom_coord(center: f32, offset: f32, scale: f32) -> f32 {
    let p = center + offset * scale;
    if p.is_finite() || !center.is_finite() || !offset.is_finite() || !scale.is_finite() {
        return p;
    }
    (f64::from(center) + f64::from(offset) * f64::from(scale)).clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32
}

pub(crate) fn radial(src: &Image, out: Rect, ctx: &Ctx, amount: f32, method: RadialMethod, quality: RadialQuality, center: (f32, f32)) -> Vec<f32> {
    let b = ctx.bounds;
    let (cx, cy) = (b.x0 as f32 + b.width() as f32 * center.0, b.y0 as f32 + b.height() as f32 * center.1);
    let amount = amount.clamp(0.0, 100.0);
    // Samples past the frame repeat its edge pixels, as Photoshop's do: a Spin arc leaves the
    // canvas near its corners, and reading transparency there faded an opaque layer's corners
    // (#10542).
    average_samples(src, out, ctx, (Edge::Repeat, ctx.bounds), |x, y, pts| {
        let (dx, dy) = (x - cx, y - cy);
        match quality {
            RadialQuality::Best => {
                let r = (dx * dx + dy * dy).sqrt();
                match method {
                    RadialMethod::Spin => {
                        // Arc of `amount` degrees centred on the pixel.
                        let arc = amount.to_radians();
                        let n = radial_intervals(arc * r, quality);
                        for i in 0..=n {
                            let t = (i as f32 / n as f32 - 0.5) * arc;
                            let (s, c) = t.sin_cos();
                            pts.push((cx + dx * c - dy * s, cy + dx * s + dy * c));
                        }
                    }
                    RadialMethod::Zoom => {
                        let span = zoom_span(amount);
                        let n = radial_intervals(span * r, quality);
                        for i in 0..=n {
                            let k = zoom_scale(span, i, n);
                            pts.push((zoom_coord(cx, dx, k), zoom_coord(cy, dy, k)));
                        }
                    }
                }
            }
            RadialQuality::Draft | RadialQuality::Good => {
                let samples = radial_intervals(0.0, quality);
                match method {
                    RadialMethod::Spin => {
                        let arc = amount.to_radians();
                        for k in 0..samples {
                            let u = radial_stratified_u(k, radial_jitter_bin(x, y, k), samples);
                            let (s, c) = ((u - 0.5) * arc).sin_cos();
                            pts.push((cx + dx * c - dy * s, cy + dx * s + dy * c));
                        }
                    }
                    RadialMethod::Zoom => {
                        let span = zoom_span(amount);
                        for k in 0..samples {
                            let u = radial_stratified_u(k, radial_jitter_bin(x, y, k), samples);
                            let scale = 1.0 + (u - 0.5) * span;
                            pts.push((zoom_coord(cx, dx, scale), zoom_coord(cy, dy, scale)));
                        }
                    }
                }
            }
        }
    })
}

/// [`surface`] for 8-bit samples (every colour sample in the window is `k / 255`; `None`
/// otherwise): a 256-bin histogram of each channel over the window slides along the row, adding
/// and removing one column per step, so a pixel costs O(radius + levels) instead of O(radius^2).
/// Each level is weighted with the same expression as the direct sum.
fn surface_8bit(src: &Image, out: Rect, ctx: &Ctx, r: i32, t: f32, reach: usize) -> Option<Vec<f32>> {
    let n = src.ch;
    let cc = if ctx.alpha { n - 1 } else { n };
    let win = out.inflate(r);
    let (ww, wh) = (win.width() as usize, win.height() as usize);
    // Level of every colour sample in the window; `SKIP` where the pixel is transparent (the
    // direct sum skips those). Outside the source reads as 0, as `Image::get` does.
    const SKIP: u16 = 256;
    let mut lv = vec![0u16; ww * wh * cc];
    for y in win.y0..win.y1 {
        for x in win.x0..win.x1 {
            let i = ((y - win.y0) as usize * ww + (x - win.x0) as usize) * cc;
            let skip = ctx.alpha && src.get(x, y, n - 1) <= 0.0;
            for c in 0..cc {
                let v = src.get(x, y, c);
                let k = (v * 255.0).round();
                if !(0.0..=255.0).contains(&k) || (k / 255.0).to_bits() != v.to_bits() {
                    return None;
                }
                lv[i + c] = if skip { SKIP } else { k as u16 };
            }
        }
    }
    let (ow, oh) = (out.width() as usize, out.height() as usize);
    let side = (2 * r + 1) as usize;
    let mut res = vec![0.0f32; ow * oh * n];
    let mut hist = [0u32; 257];
    for oy in 0..oh {
        for c in 0..cc {
            hist.fill(0);
            // Window of output column 0: window rows oy..oy + side, columns 0..side.
            let col = |hist: &mut [u32; 257], wx: usize, add: bool| {
                for wy in oy..oy + side {
                    let k = lv[(wy * ww + wx) * cc + c] as usize;
                    if add {
                        hist[k] += 1;
                    } else {
                        hist[k] -= 1;
                    }
                }
            };
            for wx in 0..side {
                col(&mut hist, wx, true);
            }
            for ox in 0..ow {
                let p = src.px(out.x0 + ox as i32, out.y0 + oy as i32);
                let v0 = p[c];
                let k0 = (v0 * 255.0).round() as usize;
                let (mut acc, mut wsum) = (0.0f64, 0.0f64);
                for (k, &cnt) in hist.iter().enumerate().take(256.min(k0 + reach + 1)).skip(k0.saturating_sub(reach)) {
                    if cnt == 0 {
                        continue;
                    }
                    let v = k as f32 / 255.0;
                    let w = (1.0 - (v - v0).abs() / t).max(0.0);
                    acc += f64::from(v * w) * f64::from(cnt);
                    wsum += f64::from(w) * f64::from(cnt);
                }
                res[(oy * ow + ox) * n + c] = if wsum > 0.0 { (acc / wsum) as f32 } else { v0 };
                if ox + 1 < ow {
                    col(&mut hist, ox, false);
                    col(&mut hist, ox + side, true);
                }
            }
        }
        if ctx.alpha {
            for ox in 0..ow {
                res[(oy * ow + ox) * n + n - 1] = src.px(out.x0 + ox as i32, out.y0 + oy as i32)[n - 1];
            }
        }
    }
    Some(res)
}

/// The dialog maximum for Surface Blur's radius; the kernel holds stored or
/// direct parameters to it, as Smart Blur and Lens Blur already do.
pub(crate) const MAX_SURFACE_RADIUS: f32 = 100.0;

pub(crate) fn surface(src: &Image, out: Rect, ctx: &Ctx, radius: f32, threshold: f32) -> Vec<f32> {
    // `clamp` propagates NaN, but the NaN then casts to a 0 radius (identity),
    // as `max` gave before the cap.
    let r = radius.clamp(0.0, MAX_SURFACE_RADIUS).round() as i32;
    let t = (threshold.max(1.0) / 255.0) * 2.5;
    // Levels within the threshold of the centre (the only ones with any weight), on each side.
    let reach = ((t * 255.0).ceil() as usize).min(255);
    let side = (2 * r + 1) as usize;
    if side * side > 2 * reach + 1 + 4 * side
        && let Some(res) = surface_8bit(src, out, ctx, r, t, reach)
    {
        return res;
    }
    // 16-bit and float (and 8-bit where the histogram declined): the ranked sums overtake the
    // direct sum near radius 8 on a 256 px tile and are about 10x faster at radius 100.
    if r >= RANKED_MIN_RADIUS
        && let Some(res) = surface_ranked(src, out, ctx, r, t)
    {
        return res;
    }
    surface_direct(src, out, ctx, r, t)
}

/// Radius from which [`surface_ranked`] beats [`surface_direct`] (measured by `surface_timing`).
const RANKED_MIN_RADIUS: i32 = 10;

/// Fenwick tree over value ranks, each node holding (count, Σv, Σv²) of its range.
struct RankSums(Vec<[f64; 3]>);

impl RankSums {
    fn add(&mut self, rank: usize, sign: f64, v: f64) {
        let mut i = rank + 1;
        while let Some(node) = self.0.get_mut(i) {
            node[0] += sign;
            node[1] += sign * v;
            node[2] += sign * v * v;
            i += i & i.wrapping_neg();
        }
    }

    /// Sums over the ranks `0..end`.
    fn prefix(&self, end: usize) -> [f64; 3] {
        let mut acc = [0.0; 3];
        let mut i = end.min(self.0.len().saturating_sub(1));
        while i > 0 {
            if let Some(node) = self.0.get(i) {
                acc[0] += node[0];
                acc[1] += node[1];
                acc[2] += node[2];
            }
            i -= i & i.wrapping_neg();
        }
        acc
    }

    /// Sums over the ranks `start..end`.
    fn range(&self, start: usize, end: usize) -> [f64; 3] {
        let (a, b) = (self.prefix(start), self.prefix(end));
        [b[0] - a[0], b[1] - a[1], b[2] - a[2]]
    }
}

/// [`surface`] at any bit depth. The weight `1 - |v - v0| / t` is linear in `v` on each side of
/// the centre value, so over the samples within the threshold below it `Σw = ((t - v0)·n + Σv) / t`
/// and `Σv·w = ((t - v0)·Σv + Σv²) / t`, and symmetrically above it. A Fenwick tree over the
/// window's distinct values holds the count, Σv and Σv² and slides along the row (one column out
/// and one in per step), so a pixel costs O(radius · log n) instead of O(radius^2). `None` when a
/// sample isn't finite; the direct sum handles those.
fn surface_ranked(src: &Image, out: Rect, ctx: &Ctx, r: i32, t: f32) -> Option<Vec<f32>> {
    let n = src.ch;
    let cc = if ctx.alpha { n - 1 } else { n };
    let win = out.inflate(r);
    let (ww, wh) = (win.width() as usize, win.height() as usize);
    // Every colour sample of the window (outside the source reads as 0, as `Image::get` does),
    // and whether its pixel counts (the direct sum skips transparent ones).
    let mut vals = Vec::with_capacity(ww * wh * cc);
    let mut opaque = Vec::with_capacity(ww * wh);
    for y in win.y0..win.y1 {
        for x in win.x0..win.x1 {
            opaque.push(!(ctx.alpha && src.get(x, y, n - 1) <= 0.0));
            for c in 0..cc {
                let v = src.get(x, y, c);
                if !v.is_finite() {
                    return None;
                }
                // `+ 0.0` turns -0.0 into 0.0, so equal values share a rank.
                vals.push(v + 0.0);
            }
        }
    }
    let mut levels = vals.clone();
    levels.sort_unstable_by(f32::total_cmp);
    levels.dedup();
    let rank: Vec<usize> = vals.iter().map(|v| levels.partition_point(|l| l < v)).collect();
    let mut tree = RankSums(vec![[0.0; 3]; levels.len() + 1]);
    let (ow, oh) = (out.width() as usize, out.height() as usize);
    if ow == 0 || oh == 0 {
        return Some(Vec::new());
    }
    let side = (2 * r + 1) as usize;
    let t64 = f64::from(t);
    let mut res = vec![0.0f32; ow * oh * n];
    for oy in 0..oh {
        for c in 0..cc {
            let column = |tree: &mut RankSums, wx: usize, sign: f64| {
                for wy in oy..oy + side {
                    let p = wy * ww + wx;
                    if opaque.get(p) == Some(&true)
                        && let (Some(&k), Some(&v)) = (rank.get(p * cc + c), vals.get(p * cc + c))
                    {
                        tree.add(k, sign, f64::from(v));
                    }
                }
            };
            for wx in 0..side {
                column(&mut tree, wx, 1.0);
            }
            for ox in 0..ow {
                let v0 = src.px(out.x0 + ox as i32, out.y0 + oy as i32)[c];
                // Ranks strictly within the threshold below v0 (and v0 itself), then above it.
                let lo = levels.partition_point(|&l| 1.0 - (l - v0).abs() / t <= 0.0 && l < v0);
                let mid = levels.partition_point(|&l| l <= v0);
                let hi = levels.partition_point(|&l| l <= v0 || 1.0 - (l - v0).abs() / t > 0.0);
                let (below, above) = (tree.range(lo, mid), tree.range(mid, hi));
                let v0d = f64::from(v0);
                let wsum = ((t64 - v0d) * below[0] + below[1] + (t64 + v0d) * above[0] - above[1]) / t64;
                let acc = ((t64 - v0d) * below[1] + below[2] + (t64 + v0d) * above[1] - above[2]) / t64;
                res[(oy * ow + ox) * n + c] = if below[0] + above[0] > 0.0 && wsum > 0.0 { (acc / wsum) as f32 } else { v0 };
                if ox + 1 < ow {
                    column(&mut tree, ox, -1.0);
                    column(&mut tree, ox + side, 1.0);
                }
            }
            // Empty the tree for the next row and channel.
            for wx in ow - 1..ow - 1 + side {
                column(&mut tree, wx, -1.0);
            }
        }
        if ctx.alpha {
            for ox in 0..ow {
                res[(oy * ow + ox) * n + n - 1] = src.px(out.x0 + ox as i32, out.y0 + oy as i32)[n - 1];
            }
        }
    }
    Some(res)
}

/// [`surface`] by summing the whole (2r + 1)^2 window of every pixel.
fn surface_direct(src: &Image, out: Rect, ctx: &Ctx, r: i32, t: f32) -> Vec<f32> {
    let n = src.ch;
    let cc = if ctx.alpha { n - 1 } else { n };
    let mut res = Vec::with_capacity(out.width() as usize * out.height() as usize * n);
    for y in out.y0..out.y1 {
        for x in out.x0..out.x1 {
            let p = src.px(x, y);
            for (c, &v0) in p.iter().enumerate().take(cc) {
                let (mut acc, mut wsum) = (0.0, 0.0);
                for yy in y - r..=y + r {
                    for xx in x - r..=x + r {
                        if ctx.alpha && src.get(xx, yy, n - 1) <= 0.0 {
                            continue;
                        }
                        let v = src.get(xx, yy, c);
                        let w = (1.0 - (v - v0).abs() / t).max(0.0);
                        acc += v * w;
                        wsum += w;
                    }
                }
                res.push(if wsum > 0.0 { acc / wsum } else { v0 });
            }
            if ctx.alpha {
                res.push(p[n - 1]);
            }
        }
    }
    res
}

#[cfg(test)]
#[test]
fn surface_blur_radius_is_held_to_the_dialog_maximum() {
    let rect = Rect::new(0, 0, 8, 8);
    let mut img = Image::new(rect, 1);
    for (i, v) in img.data.iter_mut().enumerate() {
        *v = (i % 17) as f32 / 16.0;
    }
    let ctx = Ctx { bounds: rect, mode: crate::ColorMode::Grayscale, alpha: false };
    let at_max = surface(&img, rect, &ctx, MAX_SURFACE_RADIUS, 15.0);
    for radius in [MAX_SURFACE_RADIUS + 1.0, 1e9, f32::INFINITY] {
        assert_eq!(surface(&img, rect, &ctx, radius, 15.0), at_max, "radius {radius}");
        let params = FilterParams::SurfaceBlur { radius, threshold: 15.0 };
        assert_eq!(params.halo(), crate::Halo::Radius(MAX_SURFACE_RADIUS as i32 + 1), "halo for radius {radius}");
    }
    // NaN maps to a 0 radius (identity): `clamp` propagates it and the cast is 0.
    assert_eq!(surface(&img, rect, &ctx, f32::NAN, 15.0), surface(&img, rect, &ctx, 0.0, 15.0));
    assert_eq!(FilterParams::SurfaceBlur { radius: f32::NAN, threshold: 15.0 }.halo(), crate::Halo::Radius(1));
}

#[cfg(test)]
mod tests;
