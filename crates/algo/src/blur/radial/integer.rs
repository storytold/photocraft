//! Sample adjacent output pixels together when they use the same transform table.

use photocraft_geom::Rect;
use photocraft_raster::Interrupt;

use super::{Plan, RadialMethod, Source, finish, sample_len};

type Pixel = [f32; 4];
const LANES: usize = 4;
const BLOCK: i32 = 64;

#[derive(Clone, Copy)]
struct Range(f32, f32);

impl Range {
    fn product(self, other: Self) -> Self {
        let (a, b, c, d) = (self.0 * other.0, self.0 * other.1, self.1 * other.0, self.1 * other.1);
        Self(a.min(b).min(c).min(d), a.max(b).max(c).max(d))
    }
}

pub(super) struct Transforms {
    sin: Range,
    cos: Range,
}

impl Transforms {
    pub(super) fn new(tables: &[(f32, f32)]) -> Option<Self> {
        let &(s, c) = tables.first()?;
        let mut limits = Self { sin: Range(s, s), cos: Range(c, c) };
        for &(s, c) in tables {
            limits.sin = Range(limits.sin.0.min(s), limits.sin.1.max(s));
            limits.cos = Range(limits.cos.0.min(c), limits.cos.1.max(c));
        }
        Some(limits)
    }

    fn footprint(&self, plan: &Plan, block: Rect) -> Option<Rect> {
        let (cx, cy) = plan.center;
        let dx = Range(block.x0 as f32 + 0.5 - cx, (block.x1 - 1) as f32 + 0.5 - cx);
        let dy = Range(block.y0 as f32 + 0.5 - cy, (block.y1 - 1) as f32 + 0.5 - cy);
        let xc = dx.product(self.cos);
        let yc = dy.product(self.cos);
        // Bound each operation in Plan::position with its actual coefficients,
        // in the same floating-point order. Include both bilinear neighbours.
        let (x, y) = match plan.method {
            RadialMethod::Spin => {
                let xs = dx.product(self.sin);
                let ys = dy.product(self.sin);
                (Range(cx + xc.0 - ys.1, cx + xc.1 - ys.0), Range(cy + xs.0 + yc.0, cy + xs.1 + yc.1))
            }
            RadialMethod::Zoom => (Range(cx + xc.0, cx + xc.1), Range(cy + yc.0, cy + yc.1)),
        };
        let pixels = |Range(lo, hi): Range| {
            let (lo, hi) = ((lo - 0.5).floor(), (hi - 0.5).floor());
            if !lo.is_finite() || !hi.is_finite() || lo < i32::MIN as f32 || hi >= i32::MAX as f32 {
                return None;
            }
            Some((lo as i32, (hi as i32).checked_add(2)?))
        };
        let (x0, x1) = pixels(x)?;
        let (y0, y1) = pixels(y)?;
        let rect = Rect::new(x0, y0, x1, y1);
        // Bound prep for small selections as well as full tiles. A 64 x 64
        // block uses at most 512 KiB of scratch on each active worker.
        (sample_len(rect, 1)? <= 8 * sample_len(block, 1)? && !rect.is_empty()).then_some(rect)
    }

    pub(super) fn filter(&self, plan: &Plan, src: &Source<'_>, out: Rect, ctl: &Interrupt<'_>, dst: &mut [f32]) -> Option<()> {
        let blocks = || {
            (out.y0..out.y1).step_by(BLOCK as usize).flat_map(|y| {
                (out.x0..out.x1).step_by(BLOCK as usize).map(move |x| Rect::new(x, y, x.saturating_add(BLOCK).min(out.x1), y.saturating_add(BLOCK).min(out.y1)))
            })
        };
        // Decline wide arcs before filtering any pixels. Reuse one allocation for every block in this tile.
        let capacity = blocks().try_fold(0, |largest, b| {
            if ctl.cancelled() {
                return None;
            }
            Some(largest.max(sample_len(self.footprint(plan, b)?, 1)?))
        })?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(capacity).ok()?;
        for block in blocks() {
            let rect = self.footprint(plan, block)?;
            pixels.clear();
            for y in rect.y0..rect.y1 {
                if ctl.cancelled() {
                    return None;
                }
                for x in rect.x0..rect.x1 {
                    let pixel = src.pixel(i64::from(x), i64::from(y)).and_then(|p| p.first_chunk::<4>()).copied().unwrap_or([0.0; 4]);
                    let [r, g, b, a] = pixel;
                    pixels.push([r * a, g * a, b * a, a]);
                }
            }
            let patch = Patch { pixels: &pixels, rect, width: rect.width() as usize };
            match (plan.method, rect.x0 >= 0 && rect.y0 >= 0) {
                (RadialMethod::Spin, true) => patch.filter::<true, true>(plan, block, out, ctl, dst),
                (RadialMethod::Spin, false) => patch.filter::<true, false>(plan, block, out, ctl, dst),
                (RadialMethod::Zoom, true) => patch.filter::<false, true>(plan, block, out, ctl, dst),
                (RadialMethod::Zoom, false) => patch.filter::<false, false>(plan, block, out, ctl, dst),
            }?;
        }
        Some(())
    }
}

struct Patch<'a> {
    pixels: &'a [Pixel],
    rect: Rect,
    width: usize,
}

impl Patch<'_> {
    fn filter<const SPIN: bool, const POSITIVE: bool>(&self, plan: &Plan, block: Rect, out: Rect, ctl: &Interrupt<'_>, dst: &mut [f32]) -> Option<()> {
        let dst = dst.as_chunks_mut::<4>().0;
        for y in block.y0..block.y1 {
            if ctl.cancelled() {
                return None;
            }
            let dy = y as f32 + 0.5 - plan.center.1;
            let index = (i64::from(y) - i64::from(out.y0)) as usize * out.width() as usize + (i64::from(block.x0) - i64::from(out.x0)) as usize;
            let row = &mut dst[index..index + block.width() as usize];
            let dx = |i: usize| (block.x0 + i as i32) as f32 + 0.5 - plan.center.0;
            let mut x = 0;
            while x < row.len() {
                let table = plan.table(dx(x), dy)?;
                let mut end = x + 1;
                while end < row.len() && plan.table(dx(end), dy)?.len() == table.len() {
                    end += 1;
                }
                let scale = 1.0 / table.len() as f32;
                let (groups, tail) = row[x..end].as_chunks_mut::<LANES>();
                for group in groups {
                    let ds = std::array::from_fn(|i| dx(x + i));
                    let mut sums = [[0.0; 4]; LANES];
                    for &tap in table {
                        self.sample::<SPIN, POSITIVE, LANES>(plan, ds, dy, tap, &mut sums);
                    }
                    for (dest, mut sum) in group.iter_mut().zip(sums) {
                        finish(&mut sum, scale, true);
                        *dest = sum;
                    }
                    x += LANES;
                }
                for dest in tail {
                    let mut sums = [[0.0; 4]; 1];
                    for &tap in table {
                        self.sample::<SPIN, POSITIVE, 1>(plan, [dx(x)], dy, tap, &mut sums);
                    }
                    finish(&mut sums[0], scale, true);
                    *dest = sums[0];
                    x += 1;
                }
            }
        }
        Some(())
    }

    #[inline(always)]
    fn sample<const SPIN: bool, const POSITIVE: bool, const N: usize>(&self, plan: &Plan, dx: [f32; N], dy: f32, tap: (f32, f32), sums: &mut [Pixel; N]) {
        let positions = dx.map(|x| plan.position::<SPIN>(x, dy, tap));
        let fx = positions.map(|p| p.0 - 0.5);
        let fy = positions.map(|p| p.1 - 0.5);
        let floor = |f: f32| if POSITIVE { f as i32 } else { f.floor() as i32 };
        let ix = fx.map(floor);
        let iy = fy.map(floor);
        let offsets: [usize; N] = std::array::from_fn(|i| (iy[i] - self.rect.y0) as usize * self.width + (ix[i] - self.rect.x0) as usize);
        let mut add = |i: usize, top: &[Pixel], bottom: &[Pixel]| {
            let (ax, ay) = (fx[i] - ix[i] as f32, fy[i] - iy[i] as f32);
            let weights = [(1.0 - ax) * (1.0 - ay), ax * (1.0 - ay), (1.0 - ax) * ay, ax * ay];
            let sample: Pixel =
                std::array::from_fn(|c| top[0][c] * weights[0] + top[1][c] * weights[1] + bottom[0][c] * weights[2] + bottom[1][c] * weights[3]);
            // All source channels are normalized integers. Preserve the exact
            // unpremultiply/premultiply round trip, including zero alpha.
            let a = sample[3];
            let divisor = if a > 0.0 { a } else { 1.0 };
            let divide = [divisor, divisor, divisor, 1.0];
            let multiply = [a, a, a, 1.0];
            for c in 0..4 {
                sums[i][c] += (sample[c] / divide[c]) * multiply[c];
            }
        };
        if (1..N).all(|i| offsets[i] == offsets[0] + i) {
            let start = offsets[0];
            let top = &self.pixels[start..start + N + 1];
            let start = start + self.width;
            let bottom = &self.pixels[start..start + N + 1];
            for i in 0..N {
                add(i, &top[i..i + 2], &bottom[i..i + 2]);
            }
        } else {
            for (i, start) in offsets.into_iter().enumerate() {
                add(i, &self.pixels[start..start + 2], &self.pixels[start + self.width..start + self.width + 2]);
            }
        }
    }
}
