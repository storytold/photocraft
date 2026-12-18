//! Sliding column histograms for byte-level Surface Blur.

use super::{Ctx, Image, Rect};
use photocraft_color::SampleType;
use photocraft_raster::{Surface, scratch};
use std::sync::OnceLock;

const SKIP: u16 = 256;

struct Weights {
    // Both products are rounded at f32 precision before promotion, as in the histogram sum.
    pairs: Vec<[f32; 2]>,
    support: Vec<[u64; 4]>,
}

impl Weights {
    fn new(t: f32, reach: usize) -> Self {
        let pairs: Vec<[f32; 2]> = (0..256)
            .flat_map(|center| {
                let v0 = center as f32 / 255.0;
                (0..256).map(move |k| {
                    let v = k as f32 / 255.0;
                    let w = (1.0 - (v - v0).abs() / t).max(0.0);
                    [v * w, w]
                })
            })
            .collect();
        let support = (0usize..256)
            .map(|center| {
                let mut mask = [0u64; 4];
                for k in center.saturating_sub(reach)..=(center + reach).min(255) {
                    if pairs[256 * center + k][1] > 0.0 {
                        mask[k / 64] |= 1 << (k % 64);
                    }
                }
                mask
            })
            .collect();
        Self { pairs, support }
    }
}

pub(crate) struct Plan {
    r: i32,
    t: f32,
    reach: usize,
    weights: OnceLock<Weights>,
}

impl Plan {
    pub(crate) fn for_filter(params: &super::FilterParams) -> Option<Self> {
        match *params {
            super::FilterParams::SurfaceBlur { radius, threshold } => Some(Self::new(radius, threshold)),
            _ => None,
        }
    }

    pub(crate) fn new(radius: f32, threshold: f32) -> Self {
        let r = radius.max(0.0).round() as i32;
        let t = threshold.max(1.0) / 255.0 * 2.5;
        let reach = ((t * 255.0).ceil() as usize).min(255);
        Self { r, t, reach, weights: OnceLock::new() }
    }

    fn side(&self) -> u64 {
        2 * self.r as u64 + 1
    }

    fn use_histogram(&self) -> bool {
        let side = self.side();
        side * side > 2 * self.reach as u64 + 1 + 4 * side
    }

    // Additional to the source and float result tiles already charged by working_bytes.
    pub(crate) fn scratch_bytes(&self, width: u64, height: u64, channels: u64, workers: u64) -> u64 {
        let side = self.side();
        if !self.use_histogram() {
            return 0;
        }
        let halo_w = width.saturating_add(side - 1);
        let halo_h = height.saturating_add(side - 1);
        let counter = if side <= 255 {
            1
        } else if side <= 65535 {
            2
        } else {
            4
        };
        let columns = halo_w.saturating_mul(256 * counter + 2 * 32);
        let levels = halo_w.saturating_mul(halo_h).saturating_mul(channels).saturating_mul(2);
        (256 * 256 * 8 + 256 * 32u64).saturating_add(workers.saturating_mul(levels.saturating_add(columns)))
    }

    fn exact_window(&self, out: Rect) -> Option<Rect> {
        let x0 = out.x0.checked_sub(self.r)?;
        let y0 = out.y0.checked_sub(self.r)?;
        let x1 = out.x1.checked_add(self.r)?;
        let y1 = out.y1.checked_add(self.r)?;
        Some(Rect::new(x0, y0, x1, y1))
    }

    pub(crate) fn filter(&self, src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
        if self.exact_window(out).is_none() {
            return super::surface_direct(src, out, ctx, self.r, self.t);
        }
        if self.use_histogram()
            && let Some(data) = self.histogram(src, out, ctx)
        {
            return data;
        }
        if self.r >= super::RANKED_MIN_RADIUS
            && let Some(data) = super::surface_ranked(src, out, ctx, self.r, self.t)
        {
            return data;
        }
        super::surface_direct(src, out, ctx, self.r, self.t)
    }

    // Interior tiles without selection can read and write stored bytes directly. Other tiles
    // follow the ordinary clamped halo and selection mix in the tiled dispatcher.
    pub(crate) fn encoded(&self, src: &Surface, out: Rect, extent: Option<Rect>) -> Option<Vec<u8>> {
        let fmt = src.format();
        let win = self.exact_window(out)?;
        if fmt.sample != SampleType::U8 || !self.use_histogram() || extent.is_some_and(|e| !e.contains_rect(&win)) {
            return None;
        }
        let n = fmt.channels();
        let stride = win.width() as usize;
        let bytes = src.to_interleaved(win);
        let mut result = Vec::with_capacity(out.size().area() as usize * n);
        let offset = (out.y0 - win.y0) as usize * stride + (out.x0 - win.x0) as usize;
        for y in 0..out.height() as usize {
            result.extend_from_slice(&bytes[(offset + y * stride) * n..][..out.width() as usize * n]);
        }
        let mut plane = vec![0u16; bytes.len() / n];
        for c in 0..n - usize::from(fmt.alpha) {
            for (level, px) in plane.iter_mut().zip(bytes.chunks_exact(n)) {
                *level = if fmt.alpha && px[n - 1] == 0 { SKIP } else { u16::from(px[c]) };
            }
            self.scan(&plane, stride, out, n, &mut result[c..]);
        }
        scratch::give(bytes);
        Some(result)
    }

    pub(super) fn histogram(&self, src: &Image, out: Rect, ctx: &Ctx) -> Option<Vec<f32>> {
        let n = src.ch;
        let cc = n - usize::from(ctx.alpha);
        let win = self.exact_window(out)?;
        let inner = win.intersect(&src.rect);
        let stride = win.width() as usize;
        let size = stride * win.height() as usize;
        let mut planes = vec![if ctx.alpha { SKIP } else { 0 }; size * cc];
        let ow = out.width() as usize;
        if out.is_empty() {
            return Some(Vec::new());
        }
        for c in 0..cc {
            let plane = &mut planes[c * size..(c + 1) * size];
            for y in inner.y0..inner.y1 {
                let row = src.row(Rect::new(inner.x0, y, inner.x1, y + 1));
                let offset = (y - win.y0) as usize * stride + (inner.x0 - win.x0) as usize;
                for (dst, px) in plane[offset..].iter_mut().zip(row.chunks_exact(n)) {
                    let v = px[c];
                    let k = (v * 255.0).round();
                    if !(0.0..=255.0).contains(&k) || (k / 255.0).to_bits() != v.to_bits() {
                        return None;
                    }
                    *dst = if ctx.alpha && px[n - 1] <= 0.0 { SKIP } else { k as u16 };
                }
            }
        }
        let mut result = Vec::with_capacity(ow * out.height() as usize * n);
        for y in out.y0..out.y1 {
            result.extend_from_slice(src.row(Rect::new(out.x0, y, out.x1, y + 1)));
        }
        for (c, plane) in planes.chunks_exact(size).enumerate() {
            self.scan(plane, stride, out, n, &mut result[c..]);
        }
        Some(result)
    }

    fn scan<T: Sample>(&self, plane: &[u16], stride: usize, out: Rect, channels: usize, dst: &mut [T]) {
        let weights = self.weights.get_or_init(|| Weights::new(self.t, self.reach));
        let side = self.side() as usize;
        let width = out.width() as usize;
        let block = Block { plane, stride, side, weights, channels, pitch: width * channels };
        if side <= 255 {
            block.scan::<u8, T>(width, out.height() as usize, dst);
        } else if side <= 65535 {
            block.scan::<u16, T>(width, out.height() as usize, dst);
        } else {
            block.scan::<u32, T>(width, out.height() as usize, dst);
        }
    }
}

trait Sample: Copy {
    fn level(self) -> usize;
    fn from_mean(mean: f32) -> Self;
}
impl Sample for f32 {
    fn level(self) -> usize {
        (self * 255.0).round() as usize
    }
    fn from_mean(mean: f32) -> Self {
        mean
    }
}
impl Sample for u8 {
    fn level(self) -> usize {
        usize::from(self)
    }
    fn from_mean(mean: f32) -> Self {
        (mean.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    }
}

struct Block<'a> {
    plane: &'a [u16],
    stride: usize,
    side: usize,
    weights: &'a Weights,
    channels: usize,
    pitch: usize,
}

// A column contains at most `side` copies of a level. Use byte counters on normal
// filter radii, and preserve the wider public algorithm's count range.
trait Count: Copy + Default + Into<u32> + std::ops::AddAssign + std::ops::SubAssign + From<u8> {}
impl Count for u8 {}
impl Count for u16 {}
impl Count for u32 {}

impl Block<'_> {
    fn scan<C: Count, T: Sample>(&self, width: usize, height: usize, dst: &mut [T]) {
        let side = self.side;
        let cols = self.stride;
        let mut counts = vec![[C::default(); 256]; cols];
        let mut occupied = vec![[0u64; 4]; cols];
        let mut suffix = vec![[0u64; 4]; cols];
        for row in self.plane.chunks_exact(cols).take(side) {
            for ((col, mask), &v) in counts.iter_mut().zip(&mut occupied).zip(row) {
                let k = usize::from(v);
                if let Some(bin) = col.get_mut(k) {
                    *bin += C::from(1);
                    mask[k / 64] |= 1 << (k % 64);
                }
            }
        }
        for y in 0..height {
            if y > 0 {
                let old = &self.plane[(y - 1) * cols..][..cols];
                let new = &self.plane[(y + side - 1) * cols..][..cols];
                shift_columns(&mut counts, &mut occupied, old, new);
            }
            // A window spans the suffix of a side-wide block and the prefix of the next.
            // Their union gives exactly the nonempty levels, independent of radius.
            for (src, dst) in occupied.chunks(side).zip(suffix.chunks_mut(side)) {
                let mut mask = [0u64; 4];
                for (m, d) in src.iter().zip(dst).rev() {
                    for i in 0..4 {
                        mask[i] |= m[i];
                    }
                    *d = mask;
                }
            }
            let mut groups = [Group::default(); 4];
            for begin in (0..width).step_by(side) {
                let mut prefix = [0u64; 4];
                for x in begin..width.min(begin + side) {
                    if x != begin {
                        for (p, b) in prefix.iter_mut().zip(occupied[x + side - 1]) {
                            *p |= b;
                        }
                    }
                    let dest = &mut dst[y * self.pitch + x * self.channels];
                    self.mean(dest, std::array::from_fn(|g| prefix[g] | suffix[x][g]), &mut groups, &counts, x);
                }
            }
        }
    }
    #[inline]
    fn mean<C: Count, T: Sample>(&self, dest: &mut T, occupied: [u64; 4], groups: &mut [Group; 4], counts: &[[C; 256]], x: usize) {
        let center = dest.level();
        let weights = &self.weights.pairs[256 * center..][..256];
        let mut active: [u64; 4] = std::array::from_fn(|g| occupied[g] & self.weights.support[center][g]);
        // The centre level has unit weight. With only that level present its
        // weighted mean rounds to the centre, including positive zero at level 0.
        let center_bit = 1u64 << (center % 64);
        if active[center / 64] & center_bit != 0 {
            active[center / 64] ^= center_bit;
            if active == [0; 4] {
                *dest = T::from_mean(center as f32 / 255.0);
                return;
            }
            active[center / 64] |= center_bit;
        }
        let (mut acc, mut sum) = (0.0, 0.0);
        for (g, mut bits) in active.into_iter().enumerate() {
            if bits == 0 {
                continue;
            }
            let bins = groups[g].at(counts, x, self.side, g * 64);
            if bits.count_ones() > 32 {
                let first = bits.trailing_zeros() as usize;
                let end = 64 - bits.leading_zeros() as usize;
                for (&cnt, &[vw, w]) in bins[first..end].iter().zip(&weights[g * 64 + first..g * 64 + end]) {
                    acc += f64::from(vw) * f64::from(cnt);
                    sum += f64::from(w) * f64::from(cnt);
                }
                continue;
            }
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                let cnt = f64::from(bins[bit]);
                let [vw, w] = weights[g * 64 + bit];
                acc += f64::from(vw) * cnt;
                sum += f64::from(w) * cnt;
                bits &= bits - 1;
            }
        }
        if sum > 0.0 {
            *dest = T::from_mean((acc / sum) as f32);
        }
    }
}

fn shift_columns<C: Count>(counts: &mut [[C; 256]], occupied: &mut [[u64; 4]], old: &[u16], new: &[u16]) {
    for (((col, mask), &prev), &next) in counts.iter_mut().zip(occupied).zip(old).zip(new) {
        if prev != next {
            let k = usize::from(prev);
            if let Some(bin) = col.get_mut(k) {
                *bin -= C::from(1);
                if (*bin).into() == 0 {
                    mask[k / 64] &= !(1 << (k % 64));
                }
            }
            let k = usize::from(next);
            if let Some(bin) = col.get_mut(k) {
                *bin += C::from(1);
                mask[k / 64] |= 1 << (k % 64);
            }
        }
    }
}

// Move a 64-level group to the requested window only when that group contributes.
// Rebuild after a gap wider than the window itself.
#[derive(Clone, Copy)]
struct Group {
    x: Option<usize>,
    hist: [u32; 64],
}
impl Default for Group {
    fn default() -> Self {
        Self { x: None, hist: [0; 64] }
    }
}
impl Group {
    fn at<C: Count>(&mut self, columns: &[[C; 256]], x: usize, side: usize, first: usize) -> &[u32; 64] {
        if let Some(last) = self.x.filter(|last| x - last < side) {
            for (remove, add) in columns[last..x].iter().zip(&columns[last + side..x + side]) {
                for ((h, a), b) in self.hist.iter_mut().zip(&remove[first..]).zip(&add[first..]) {
                    *h = *h - (*a).into() + (*b).into();
                }
            }
        } else {
            self.hist.fill(0);
            for column in &columns[x..x + side] {
                for (h, v) in self.hist.iter_mut().zip(&column[first..]) {
                    *h += (*v).into();
                }
            }
        }
        self.x = Some(x);
        &self.hist
    }
}
